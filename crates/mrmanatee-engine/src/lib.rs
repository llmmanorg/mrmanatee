//! The engine ties the pieces together: audio gate, llmman transcription,
//! wake phrase, llmman interpretation, music hand-off. It has no UI and no
//! device dependency; a front end supplies audio chunks and an event sink.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use mrmanatee_audio::gate::{Gate, GateConfig};
use mrmanatee_audio::wav;
use mrmanatee_audio::window::{Window, WindowConfig, Windower};
use mrmanatee_core::{
    first_sentence, looks_like_command, Action, Config, Error, Event, Intent, IntentCatalog,
    Platform, Resolution, Result, Say, State, StateMachine, WakeMatcher,
};
use mrmanatee_llmman::LlmmanClient;
use mrmanatee_music::{Launcher, Resolver};
use mrmanatee_player::{Hub, PlayResult};
use serde::Serialize;

/// Opens the web UI in a browser (desktop) when a play command arrives and no
/// page is connected.
pub type UiOpener = Arc<dyn Fn() -> Result<()> + Send + Sync>;

/// How long the engine waits for a page to connect after opening the UI.
pub const PAGE_WAIT: Duration = Duration::from_secs(20);

/// How long after a bare wake phrase the next utterance counts as the command.
pub const AWAKE_WINDOW: Duration = Duration::from_secs(8);

/// While the player plays, a command that may have been cut off at the end of
/// a listening window waits at most this long for the next window.
pub const HOLD_MAX: Duration = Duration::from_secs(4);

/// What listening cost so far: audio sent to llmman for transcription.
#[derive(Debug, Clone, Copy, Default, Serialize)]
pub struct ListenStats {
    /// Listening windows (while the player plays) sent for transcription.
    pub windows: u64,
    /// Utterances (player silent) sent for transcription.
    pub utterances: u64,
    /// Seconds of audio sent, windows and utterances together.
    pub audio_seconds: f64,
    /// Seconds spent waiting for llmman's transcriptions.
    pub transcribe_seconds: f64,
}

#[derive(Default)]
struct Counters {
    windows: AtomicU64,
    utterances: AtomicU64,
    audio_ms: AtomicU64,
    transcribe_ms: AtomicU64,
}

struct Pending {
    rest: String,
    transcript: String,
    matched: String,
    since: Instant,
    at_start: bool,
}

/// What the engine decided about one listening window, and what the
/// window cutter should do next.
#[derive(Debug, Clone, Serialize)]
pub struct WindowVerdict {
    pub outcome: Outcome,
    /// The next windows should hold only audio from now on.
    pub restart: bool,
    /// The next window is wanted soon even if nobody speaks.
    pub followup: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum Outcome {
    /// Speech that did not start with the wake phrase. Nothing happened.
    Ignored { transcript: String },
    /// While the player plays: the phrase and a command were heard but the
    /// window may have ended before the command did; the next window decides.
    Held { transcript: String, command: String },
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
    /// Something to say aloud. `audio` is llmman's spoken version (a WAV
    /// file) when a speech model is configured and answered; otherwise the
    /// front end signals `say.tone` with an earcon.
    Say {
        say: Say,
        audio: Option<Vec<u8>>,
    },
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
    hub: Option<Arc<Hub>>,
    opener: Option<UiOpener>,
    page_wait: Duration,
    pending: Mutex<Option<Pending>>,
    holding_listen: AtomicBool,
    window_failed: AtomicBool,
    counters: Counters,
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
            resolver: Resolver::new(platform, &cfg.music),
            wake: WakeMatcher::new(&cfg.wake.phrase)?,
            launcher,
            machine: Mutex::new(StateMachine::default()),
            awake_until: Mutex::new(None),
            sink,
            dry_run,
            hub: None,
            opener: None,
            page_wait: PAGE_WAIT,
            pending: Mutex::new(None),
            holding_listen: AtomicBool::new(false),
            window_failed: AtomicBool::new(false),
            counters: Counters::default(),
            cfg,
        })
    }

    /// Connects the embedded player: play and transport actions go to `hub`;
    /// `opener` opens the web UI when a page is needed and none is connected.
    pub fn with_player(mut self, hub: Arc<Hub>, opener: Option<UiOpener>) -> Engine {
        self.hub = Some(hub);
        self.opener = opener;
        self
    }

    /// How long to wait for a page after opening the web UI.
    pub fn with_page_wait(mut self, wait: Duration) -> Engine {
        self.page_wait = wait;
        self
    }

    /// Replaces the resolver (tests serve the YouTube API from fixtures).
    pub fn with_resolver(mut self, resolver: Resolver) -> Engine {
        self.resolver = resolver;
        self
    }

    /// Says `say` aloud: llmman's speech when a speech model is set (an
    /// unreachable llmman or a failing model leaves only the earcon).
    pub async fn say(&self, say: Say) {
        let audio = self.llmman.speak(&say.text).await.ok().flatten();
        self.emit(EngineEvent::Say { say, audio });
    }

    /// Fails the request with a readable reason, shown and said.
    pub async fn fail_say(&self, e: &Error) {
        self.fail(e);
        self.say(Say::error(e.user_message())).await;
    }

    /// Lowers or restores the player volume while the assistant listens.
    pub fn duck(&self, on: bool) {
        if let Some(h) = &self.hub {
            h.duck(on);
        }
    }

    pub fn hub(&self) -> Option<&Arc<Hub>> {
        self.hub.as_ref()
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
                self.fail_say(&e).await;
                return Err(e);
            }
        };
        self.emit(EngineEvent::Heard {
            transcript: transcript.clone(),
            woke: true,
        });
        self.command(&transcript, None).await
    }

    async fn transcribe_counted(&self, pcm: &[i16], window: bool) -> Result<String> {
        let started = Instant::now();
        let r = self.llmman.transcribe(wav::encode_16k(pcm)).await;
        let c = &self.counters;
        let ms = |n: u128| n.min(u64::MAX as u128) as u64;
        c.audio_ms
            .fetch_add(pcm.len() as u64 * 1000 / 16_000, Ordering::Relaxed);
        c.transcribe_ms
            .fetch_add(ms(started.elapsed().as_millis()), Ordering::Relaxed);
        let counter = if window { &c.windows } else { &c.utterances };
        counter.fetch_add(1, Ordering::Relaxed);
        r
    }

    pub fn stats(&self) -> ListenStats {
        let c = &self.counters;
        ListenStats {
            windows: c.windows.load(Ordering::Relaxed),
            utterances: c.utterances.load(Ordering::Relaxed),
            audio_seconds: c.audio_ms.load(Ordering::Relaxed) as f64 / 1000.0,
            transcribe_seconds: c.transcribe_ms.load(Ordering::Relaxed) as f64 / 1000.0,
        }
    }

    /// True while the embedded player is playing sound and listening while it
    /// plays is on: hands-free listening then works on windows.
    pub fn playing(&self) -> bool {
        self.cfg.audio.listen_while_playing && self.hub.as_ref().is_some_and(|h| h.is_playing())
    }

    /// One listening window cut by [`Windower`] while the player plays. The
    /// phrase may be anywhere in it and the command is what follows its last
    /// occurrence, up to the end of that sentence. See ADR 0002.
    pub async fn handle_window(&self, w: &Window) -> Result<WindowVerdict> {
        let transcript = match self.transcribe_counted(&w.pcm, true).await {
            Ok(t) => {
                self.window_failed.store(false, Ordering::Relaxed);
                t
            }
            Err(e) => {
                if !self.window_failed.swap(true, Ordering::Relaxed) {
                    self.fail_say(&e).await;
                }
                return Err(e);
            }
        };
        let awake = {
            let mut a = self.awake_until.lock().unwrap();
            let live = a.is_some_and(|t| Instant::now() < t);
            *a = None;
            live
        };
        let verdict = |outcome, restart, followup| WindowVerdict {
            outcome,
            restart,
            followup,
        };
        let hit = self.wake.find_anywhere(&transcript);
        let pending = self.pending.lock().unwrap().take();
        match hit {
            Some(h)
                if !h.at_start
                    && !h.rest.is_empty()
                    && !looks_like_command(&h.rest)
                    && pending.is_none() =>
            {
                // The phrase inside other speech, followed by words that cannot be
                // a request (song lyrics, say): nothing happens, not even a duck.
                Ok(verdict(Outcome::Ignored { transcript }, false, awake))
            }
            Some(h) => {
                let command = first_sentence(&h.rest);
                self.emit(EngineEvent::Heard {
                    transcript: transcript.clone(),
                    woke: true,
                });
                if command.is_empty() {
                    if let Some(p) = pending {
                        return self.run_pending(p).await;
                    }
                    *self.awake_until.lock().unwrap() = Some(Instant::now() + AWAKE_WINDOW);
                    self.holding_listen.store(true, Ordering::Relaxed);
                    self.apply(Event::Capture);
                    return Ok(verdict(
                        Outcome::WakeOnly {
                            transcript,
                            matched: h.matched,
                        },
                        true,
                        false,
                    ));
                }
                if w.settled || pending.is_some() {
                    self.holding_listen.store(false, Ordering::Relaxed);
                    self.apply(Event::Capture);
                    self.apply(Event::Submitted);
                    let out = self
                        .command_in(&command, Some((transcript, h.matched)), !h.at_start)
                        .await?;
                    return Ok(verdict(out, true, false));
                }
                *self.pending.lock().unwrap() = Some(Pending {
                    rest: command.clone(),
                    transcript: transcript.clone(),
                    matched: h.matched,
                    since: Instant::now(),
                    at_start: h.at_start,
                });
                self.apply(Event::Capture);
                Ok(verdict(
                    Outcome::Held {
                        transcript,
                        command,
                    },
                    false,
                    true,
                ))
            }
            None => {
                if let Some(p) = pending {
                    return self.run_pending(p).await;
                }
                if awake && !transcript.trim().is_empty() {
                    let command = first_sentence(&transcript);
                    self.emit(EngineEvent::Heard {
                        transcript: transcript.clone(),
                        woke: true,
                    });
                    self.holding_listen.store(false, Ordering::Relaxed);
                    self.apply(Event::Capture);
                    self.apply(Event::Submitted);
                    let out = self
                        .command_in(&command, Some((transcript, String::new())), true)
                        .await?;
                    return Ok(verdict(out, true, false));
                }
                if awake {
                    *self.awake_until.lock().unwrap() = Some(Instant::now() + AWAKE_WINDOW);
                }
                Ok(verdict(Outcome::Ignored { transcript }, false, awake))
            }
        }
    }

    async fn run_pending(&self, p: Pending) -> Result<WindowVerdict> {
        self.holding_listen.store(false, Ordering::Relaxed);
        self.apply(Event::Capture);
        self.apply(Event::Submitted);
        let out = self
            .command_in(&p.rest, Some((p.transcript, p.matched)), !p.at_start)
            .await?;
        Ok(WindowVerdict {
            outcome: out,
            restart: true,
            followup: false,
        })
    }

    /// Carries out a held command now (the end of the audio came).
    pub async fn flush_pending(&self) -> Option<WindowVerdict> {
        let p = self.pending.lock().unwrap().take()?;
        self.run_pending(p).await.ok()
    }

    /// True when [`tick`](Self::tick) has something to do.
    pub fn tick_due(&self) -> bool {
        self.pending.lock().unwrap().is_some() || self.holding_listen.load(Ordering::Relaxed)
    }

    /// Time based work while the player plays: a held command whose next
    /// window never came is carried out, and a bare wake phrase that no
    /// command followed is given up (the music comes back up).
    pub async fn tick(&self) -> Option<WindowVerdict> {
        let due = {
            let mut p = self.pending.lock().unwrap();
            if p.as_ref().is_some_and(|p| p.since.elapsed() >= HOLD_MAX) {
                p.take()
            } else {
                None
            }
        };
        if let Some(p) = due {
            return self.run_pending(p).await.ok();
        }
        if self.holding_listen.load(Ordering::Relaxed) {
            let live = self
                .awake_until
                .lock()
                .unwrap()
                .is_some_and(|t| Instant::now() < t);
            if !live {
                self.holding_listen.store(false, Ordering::Relaxed);
                if self.state() == State::Listening {
                    self.apply(Event::Done);
                }
            }
        }
        None
    }

    /// Hands-free: one utterance cut out by the gate.
    pub async fn handle_utterance(&self, pcm: &[i16]) -> Result<Outcome> {
        self.apply(Event::Submitted);
        let transcript = match self.transcribe_counted(pcm, false).await {
            Ok(t) => t,
            Err(e) => {
                self.fail_say(&e).await;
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

    /// Hands the queue to the page. With no page connected, opens the web UI
    /// and waits for it.
    async fn start_embedded(
        &self,
        provider: &str,
        items: Vec<mrmanatee_core::Track>,
    ) -> Result<()> {
        let Some(hub) = &self.hub else {
            return Err(Error::Other(
                "this run has no embedded player; use the web UI (mrmanatee serve)".into(),
            ));
        };
        if hub.play(provider, items) == PlayResult::Sent {
            return Ok(());
        }
        match &self.opener {
            Some(open) => open().map_err(|e| {
                Error::Other(format!(
                    "no Mr. Manatee page is open and I could not open one: {}",
                    e.user_message()
                ))
            })?,
            None => {
                return Err(Error::Other(
                    "no Mr. Manatee page is open; open the web UI to play music".into(),
                ))
            }
        }
        if hub.wait_for_page(self.page_wait).await {
            Ok(())
        } else {
            Err(Error::Other(
                "I opened the Mr. Manatee page but it did not connect".into(),
            ))
        }
    }

    async fn command(&self, text: &str, heard: Option<(String, String)>) -> Result<Outcome> {
        self.command_in(text, heard, false).await
    }

    /// Interprets and carries out a command. With `quiet_unsupported`, a
    /// command that is neither a music request nor a player command is
    /// dropped without a word (speech picked up from the playback itself).
    async fn command_in(
        &self,
        text: &str,
        heard: Option<(String, String)>,
        quiet_unsupported: bool,
    ) -> Result<Outcome> {
        let (transcript, wake_matched) = match &heard {
            Some((t, m)) => (t.clone(), (!m.is_empty()).then(|| m.clone())),
            None => (text.to_string(), None),
        };
        let intent = match self.llmman.interpret(&self.catalog, text).await {
            Ok(i) => i,
            Err(e) => {
                self.fail_say(&e).await;
                return Err(e);
            }
        };
        if quiet_unsupported && matches!(intent, Intent::Unsupported { .. }) {
            self.apply(Event::Done);
            return Ok(Outcome::Ignored { transcript });
        }
        let mut res = self.resolver.resolve(Some(text), intent).await;
        res.dry_run = self.dry_run;
        match res.action.clone() {
            Action::Reply { text } => {
                if res.say.is_none() {
                    res.say = Some(Say::info(text));
                }
            }
            Action::PlayQueue {
                provider, items, ..
            } => {
                self.apply(Event::HandOff);
                if !self.dry_run {
                    if let Err(e) = self.start_embedded(&provider, items).await {
                        self.fail_say(&e).await;
                        return Err(e);
                    }
                }
            }
            Action::Transport { command } => {
                self.apply(Event::HandOff);
                if !self.dry_run {
                    res.say = match &self.hub {
                        Some(hub) => hub.control(command).say,
                        None => Some(Say::error(
                            "There is no embedded player in this run, so nothing can be controlled.",
                        )),
                    };
                }
            }
            action => {
                self.apply(Event::HandOff);
                if !self.dry_run {
                    if let Err(e) = self.launcher.launch(&action) {
                        self.fail_say(&e).await;
                        return Err(e);
                    }
                }
            }
        }
        self.emit(EngineEvent::Resolved(Box::new(res.clone())));
        if let Some(say) = res.say.clone() {
            if !self.dry_run {
                self.say(say).await;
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
/// wake phrase, say) applies at once. While the player plays sound the stream
/// is cut into overlapping windows instead (see `mrmanatee_audio::window`).
/// Blocks the calling thread.
pub fn run_listener<F>(
    engine: F,
    chunks: Receiver<Vec<i16>>,
    handle: tokio::runtime::Handle,
    ctl: Arc<ListenControl>,
) where
    F: Fn() -> Arc<Engine>,
{
    let mut gate = Gate::new(GateConfig::default());
    let mut windower = Windower::new(WindowConfig::default());
    let mut was_speaking = false;
    let mut windowed = false;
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
        let first = match chunks.recv_timeout(Duration::from_millis(200)) {
            Ok(c) => Some(c),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => None,
            Err(_) => break,
        };
        let e = engine();
        if e.tick_due() {
            if let Some(v) = handle.block_on(e.tick()) {
                if v.restart {
                    windower.restart();
                }
            }
        }
        let Some(first) = first else { continue };
        let mut batch = first;
        while batch.len() < 16_000 * 4 {
            match chunks.try_recv() {
                Ok(c) => batch.extend(c),
                Err(_) => break,
            }
        }
        let use_windows = e.playing() && !ctl.command_next.load(Ordering::Relaxed);
        if use_windows != windowed {
            windowed = use_windows;
            gate = Gate::new(GateConfig::default());
            was_speaking = false;
            windower.restart();
        }
        let due = windower.push(&batch);
        let mut utterances = gate.push(&batch);
        if ctl.end_now.swap(false, Ordering::Relaxed) {
            utterances.extend(gate.flush());
        }
        if windowed {
            if let Some(w) = due.last() {
                if let Ok(v) = handle.block_on(e.handle_window(w)) {
                    if v.restart {
                        windower.restart();
                    }
                    if v.followup {
                        windower.request_followup();
                    }
                }
            }
            continue;
        }
        let speaking = gate.in_speech();
        if speaking != was_speaking {
            was_speaking = speaking;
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
