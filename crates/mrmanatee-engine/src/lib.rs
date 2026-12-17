//! The engine ties the pieces together: audio gate, llmman transcription,
//! wake phrase, llmman interpretation, music hand-off. It has no UI and no
//! device dependency; a front end supplies audio chunks and an event sink.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use mrmanatee_audio::gate::{Gate, GateConfig};
use mrmanatee_audio::wav;
use mrmanatee_core::{
    Action, Config, Error, Event, IntentCatalog, Platform, Resolution, Result, State, StateMachine,
    WakeMatcher,
};
use mrmanatee_llmman::LlmmanClient;
use mrmanatee_music::{Launcher, Resolver};
use serde::Serialize;

/// How long after a bare wake phrase the next utterance counts as the command.
pub const AWAKE_WINDOW: Duration = Duration::from_secs(8);

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum Outcome {
    /// Speech that did not start with the wake phrase. Nothing happened.
    Ignored { transcript: String },
    /// Only the wake phrase was said; the next utterance is the command.
    WakeOnly { transcript: String, matched: String },
    Command {
        transcript: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        wake_matched: Option<String>,
        resolution: Box<Resolution>,
    },
}

#[derive(Debug, Clone)]
pub enum EngineEvent {
    State(State),
    /// The microphone (or its stand-in) is being read.
    Mic {
        live: bool,
    },
    Heard {
        transcript: String,
        woke: bool,
    },
    Resolved(Box<Resolution>),
    /// Reply audio from llmman's speech endpoint, when configured.
    ReplyAudio(Vec<u8>),
}

pub type EventSink = Arc<dyn Fn(EngineEvent) + Send + Sync>;

pub struct Engine {
    cfg: Config,
    llmman: LlmmanClient,
    catalog: IntentCatalog,
    resolver: Resolver,
    launcher: Arc<dyn Launcher>,
    wake: WakeMatcher,
    machine: Mutex<StateMachine>,
    awake_until: Mutex<Option<Instant>>,
    sink: EventSink,
    dry_run: bool,
}

impl Engine {
    pub fn new(
        cfg: Config,
        platform: Platform,
        launcher: Arc<dyn Launcher>,
        sink: EventSink,
        dry_run: bool,
    ) -> Result<Engine> {
        let cfg = cfg.cleaned();
        Ok(Engine {
            llmman: LlmmanClient::new(&cfg.llmman)?,
            catalog: IntentCatalog::default(),
            resolver: Resolver::new(platform, cfg.music.youtube_api_key.as_deref()),
            wake: WakeMatcher::new(&cfg.wake.phrase)?,
            launcher,
            machine: Mutex::new(StateMachine::default()),
            awake_until: Mutex::new(None),
            sink,
            dry_run,
            cfg,
        })
    }

    pub fn config(&self) -> &Config {
        &self.cfg
    }

    pub fn llmman(&self) -> &LlmmanClient {
        &self.llmman
    }

    pub fn wake_phrase(&self) -> &str {
        self.wake.phrase()
    }

    pub fn emit(&self, e: EngineEvent) {
        (self.sink)(e);
    }

    pub fn state(&self) -> State {
        self.machine.lock().unwrap().state().clone()
    }

    fn apply(&self, ev: Event) {
        let changed = self.machine.lock().unwrap().apply(ev).cloned();
        if let Some(s) = changed {
            self.emit(EngineEvent::State(s));
        }
    }

    /// A front end started capturing audio for a push-to-talk request.
    pub fn capture_started(&self) {
        self.apply(Event::Capture);
    }

    /// A front end gave up on a capture without submitting anything.
    pub fn capture_cancelled(&self) {
        self.apply(Event::Done);
    }

    pub fn fail(&self, e: &Error) {
        self.apply(Event::Failed(e.user_message()));
    }

    pub fn reset(&self) {
        self.apply(Event::Reset);
    }

    /// A typed command: no wake phrase needed.
    pub async fn handle_text(&self, text: &str) -> Result<Outcome> {
        self.apply(Event::Submitted);
        self.command(text, None).await
    }

    /// Push to talk: the whole clip is the command, no wake phrase needed.
    pub async fn handle_clip(&self, pcm: &[i16]) -> Result<Outcome> {
        self.apply(Event::Submitted);
        let transcript = match self.llmman.transcribe(wav::encode_16k(pcm)).await {
            Ok(t) => t,
            Err(e) => {
                self.fail(&e);
                return Err(e);
            }
        };
        self.emit(EngineEvent::Heard {
            transcript: transcript.clone(),
            woke: true,
        });
        self.command(&transcript, None).await
    }

    /// Hands-free: one utterance cut out by the gate.
    pub async fn handle_utterance(&self, pcm: &[i16]) -> Result<Outcome> {
        self.apply(Event::Submitted);
        let transcript = match self.llmman.transcribe(wav::encode_16k(pcm)).await {
            Ok(t) => t,
            Err(e) => {
                self.fail(&e);
                return Err(e);
            }
        };
        let awake = {
            let mut a = self.awake_until.lock().unwrap();
            let live = a.is_some_and(|t| Instant::now() < t);
            *a = None;
            live
        };
        match self.wake.find(&transcript) {
            Some(m) if !m.rest.is_empty() => {
                self.emit(EngineEvent::Heard {
                    transcript: transcript.clone(),
                    woke: true,
                });
                let rest = m.rest.clone();
                self.command(&rest, Some((transcript, m.matched))).await
            }
            Some(m) => {
                *self.awake_until.lock().unwrap() = Some(Instant::now() + AWAKE_WINDOW);
                self.emit(EngineEvent::Heard {
                    transcript: transcript.clone(),
                    woke: true,
                });
                self.apply(Event::Done);
                Ok(Outcome::WakeOnly {
                    transcript,
                    matched: m.matched,
                })
            }
            None if awake && !transcript.trim().is_empty() => {
                self.emit(EngineEvent::Heard {
                    transcript: transcript.clone(),
                    woke: true,
                });
                self.command(&transcript.clone(), Some((transcript, String::new())))
                    .await
            }
            None => {
                self.emit(EngineEvent::Heard {
                    transcript: transcript.clone(),
                    woke: false,
                });
                self.apply(Event::Done);
                Ok(Outcome::Ignored { transcript })
            }
        }
    }

    async fn command(&self, text: &str, heard: Option<(String, String)>) -> Result<Outcome> {
        let (transcript, wake_matched) = match &heard {
            Some((t, m)) => (t.clone(), (!m.is_empty()).then(|| m.clone())),
            None => (text.to_string(), None),
        };
        let intent = match self.llmman.interpret(&self.catalog, text).await {
            Ok(i) => i,
            Err(e) => {
                self.fail(&e);
                return Err(e);
            }
        };
        let mut res = self.resolver.resolve(Some(text), intent).await;
        res.dry_run = self.dry_run;
        if !matches!(res.action, Action::Reply { .. }) {
            self.apply(Event::HandOff);
            if !self.dry_run {
                if let Err(e) = self.launcher.launch(&res.action) {
                    self.fail(&e);
                    return Err(e);
                }
            }
        }
        self.emit(EngineEvent::Resolved(Box::new(res.clone())));
        if let Action::Reply { text } = &res.action {
            match self.llmman.speak(text).await {
                Ok(Some(audio)) => self.emit(EngineEvent::ReplyAudio(audio)),
                Ok(None) => {}
                Err(e) => {
                    self.fail(&e);
                    return Err(e);
                }
            }
        }
        self.apply(Event::Done);
        Ok(Outcome::Command {
            transcript,
            wake_matched,
            resolution: Box::new(res),
        })
    }
}

/// Shared switches for a running listener.
#[derive(Default)]
pub struct ListenControl {
    /// Ends the listener.
    pub stop: AtomicBool,
    /// The next utterance is a command; no wake phrase is needed (push to talk).
    pub command_next: AtomicBool,
    /// Ends the utterance in progress now instead of waiting for silence.
    pub end_now: AtomicBool,
    /// The listener ends after one utterance was handled, or after
    /// `ONE_SHOT_WAIT` without speech (push to talk with the hands-free
    /// listener off).
    pub one_shot: AtomicBool,
}

/// How long a one-shot listener waits for the user to start speaking.
pub const ONE_SHOT_WAIT: Duration = Duration::from_secs(12);

/// Reads 16 kHz mono chunks until the sender is dropped, cuts utterances with
/// the gate and runs each through the engine returned by `engine`, which is
/// asked again for every utterance so that a changed configuration (a new
/// wake phrase, say) applies at once. Blocks the calling thread.
pub fn run_listener<F>(
    engine: F,
    chunks: Receiver<Vec<i16>>,
    handle: tokio::runtime::Handle,
    ctl: Arc<ListenControl>,
) where
    F: Fn() -> Arc<Engine>,
{
    let mut gate = Gate::new(GateConfig::default());
    let mut was_speaking = false;
    let started = Instant::now();
    while !ctl.stop.load(Ordering::Relaxed) {
        if ctl.one_shot.load(Ordering::Relaxed)
            && !was_speaking
            && started.elapsed() > ONE_SHOT_WAIT
        {
            let e = engine();
            if e.state() == State::Listening {
                e.capture_cancelled();
            }
            break;
        }
        let chunk = match chunks.recv_timeout(Duration::from_millis(200)) {
            Ok(c) => c,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
            Err(_) => break,
        };
        let mut utterances = gate.push(&chunk);
        if ctl.end_now.swap(false, Ordering::Relaxed) {
            utterances.extend(gate.flush());
        }
        let speaking = gate.in_speech();
        if speaking != was_speaking {
            was_speaking = speaking;
            let e = engine();
            if speaking {
                e.apply(Event::Capture);
            } else if utterances.is_empty() && e.state() == State::Listening {
                e.apply(Event::Done);
            }
        }
        for u in utterances {
            let e = engine();
            if ctl.command_next.swap(false, Ordering::Relaxed) {
                let _ = handle.block_on(e.handle_clip(&u));
            } else {
                let _ = handle.block_on(e.handle_utterance(&u));
            }
            if ctl.one_shot.load(Ordering::Relaxed) {
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests;
