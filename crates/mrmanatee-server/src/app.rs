//! The running assistant: configuration, the engine, the listener threads,
//! push to talk and the event log that the web UI follows. It has no HTTP in
//! it; `http.rs` is a thin layer on top.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex, RwLock};
use std::thread::JoinHandle;
use std::time::Duration;

use mrmanatee_audio::feed;
use mrmanatee_core::{
    Config, Error, Platform, Result, Say, State, Tone, WakeMatcher, DEFAULT_WAKE_PHRASE,
    WAKE_PRESETS,
};
use mrmanatee_engine::{
    run_listener, Engine, EngineEvent, EventSink, ListenControl, Outcome, UiOpener,
};
use mrmanatee_music::Launcher;
use mrmanatee_player::{Hub, HubEvent, PlayerSnapshot, Report};
use serde::Serialize;
use serde_json::{json, Value};
use tokio::sync::watch;

use crate::security;

const LOG_CAPACITY: usize = 256;

const BLOCKED_SAY: &str = "Your browser blocked sound. Click anywhere on the Mr. Manatee page \
    once, and the music will start.";

/// Identifies this program to the provider's embedded player, which asks
/// embedding pages to identify themselves (reverse-DNS application id).
pub const APP_ID: &str = "org.llmman.mrmanatee";
pub const YOUTUBE_TERMS_URL: &str = "https://www.youtube.com/t/terms";

/// Audio chunks, and whatever must stay alive while they are read (the open microphone).
type Source = (Receiver<Vec<i16>>, Option<Box<dyn Send>>);

/// Asked before the microphone is opened. Android needs a runtime permission.
pub type MicPermission = Arc<dyn Fn() -> Result<()> + Send + Sync>;

pub struct AppOptions {
    pub config_path: PathBuf,
    pub platform: Platform,
    pub launcher: Arc<dyn Launcher>,
    /// Read audio from `*.wav` files dropped into this directory instead of
    /// the microphone. For demos, tests and machines without audio hardware.
    pub feed_dir: Option<PathBuf>,
    /// Resolve and report, launch nothing.
    pub dry_run: bool,
    /// How long the web UI keeps each state on screen at least.
    pub dwell_ms: u64,
    pub mic_permission: Option<MicPermission>,
    /// Opens the web UI in a browser when a play command arrives and no page
    /// is connected (desktop). The mobile apps are their own page.
    pub ui_opener: Option<UiOpener>,
}

impl AppOptions {
    pub fn new(config_path: PathBuf, platform: Platform, launcher: Arc<dyn Launcher>) -> Self {
        AppOptions {
            config_path,
            platform,
            launcher,
            feed_dir: None,
            dry_run: false,
            dwell_ms: 900,
            mic_permission: None,
            ui_opener: None,
        }
    }
}

#[derive(Default)]
struct Log {
    next: u64,
    events: VecDeque<(u64, Value)>,
}

/// Ordered events with ids, so that a client that polls never misses one.
struct EventLog {
    inner: Mutex<Log>,
    latest: watch::Sender<u64>,
}

impl EventLog {
    fn new() -> EventLog {
        EventLog {
            inner: Mutex::new(Log::default()),
            latest: watch::channel(0).0,
        }
    }

    fn push(&self, mut value: Value) {
        let id = {
            let mut l = self.inner.lock().unwrap();
            l.next += 1;
            let id = l.next;
            value["id"] = json!(id);
            l.events.push_back((id, value));
            while l.events.len() > LOG_CAPACITY {
                l.events.pop_front();
            }
            id
        };
        self.latest.send_replace(id);
    }

    fn after(&self, after: u64) -> Vec<Value> {
        let l = self.inner.lock().unwrap();
        l.events
            .iter()
            .filter(|(id, _)| *id > after)
            .map(|(_, v)| v.clone())
            .collect()
    }

    fn last_id(&self) -> u64 {
        self.inner.lock().unwrap().next
    }
}

struct Listener {
    ctl: Arc<ListenControl>,
    done: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Listener {
    fn active(&self) -> bool {
        !self.done.load(Ordering::Relaxed)
    }

    fn stop(mut self) {
        self.ctl.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MicSource {
    Device,
    Feed,
    None,
}

pub struct App {
    opts: AppOptions,
    hub: Arc<Hub>,
    says: Arc<Mutex<Says>>,
    engine: Arc<RwLock<Option<Arc<Engine>>>>,
    log: Arc<EventLog>,
    hands_free: Mutex<Option<Listener>>,
    one_shot: Mutex<Option<Listener>>,
    last_resolution: Arc<Mutex<Option<Value>>>,
    handle: tokio::runtime::Handle,
}

fn play_async(pcm: Vec<i16>, rate: u32) {
    #[cfg(feature = "device")]
    std::thread::spawn(move || {
        let _ = mrmanatee_audio::device::play_blocking(&pcm, rate);
    });
    #[cfg(not(feature = "device"))]
    let _ = (pcm, rate);
}

fn tone_name(t: Tone) -> &'static str {
    match t {
        Tone::Info => "info",
        Tone::Error => "error",
        Tone::Attention => "attention",
    }
}

/// The last few spoken replies, kept in memory for the page to fetch.
#[derive(Default)]
pub struct Says {
    next: u64,
    items: VecDeque<(u64, Vec<u8>)>,
}

impl Says {
    fn store(&mut self, wav: Option<Vec<u8>>) -> u64 {
        self.next += 1;
        if let Some(w) = wav {
            self.items.push_back((self.next, w));
            while self.items.len() > 8 {
                self.items.pop_front();
            }
        }
        self.next
    }
}

fn make_sink(
    log: Arc<EventLog>,
    last: Arc<Mutex<Option<Value>>>,
    hub: Arc<Hub>,
    says: Arc<Mutex<Says>>,
) -> EventSink {
    Arc::new(move |e: EngineEvent| {
        let payload = match e {
            EngineEvent::State(s) => {
                use mrmanatee_audio::earcon;
                match &s {
                    State::Listening => {
                        hub.duck(true);
                        play_async(earcon::listening(), earcon::EARCON_RATE)
                    }
                    State::Idle | State::HandingOff | State::Error { .. } => hub.duck(false),
                    State::Interpreting => {}
                }
                json!({"type": "state", "state": s})
            }
            EngineEvent::Mic { live } => json!({"type": "mic", "live": live}),
            EngineEvent::Heard { transcript, woke } => {
                json!({"type": "heard", "transcript": transcript, "woke": woke})
            }
            EngineEvent::Resolved(r) => {
                let v = serde_json::to_value(&*r).unwrap_or(Value::Null);
                *last.lock().unwrap() = Some(v.clone());
                json!({"type": "resolved", "resolution": v})
            }
            EngineEvent::Say { say, audio } => {
                use mrmanatee_audio::earcon;
                let tone = tone_name(say.tone);
                let has_audio = audio.is_some();
                if !hub.has_active_page() {
                    match audio.as_deref().map(mrmanatee_audio::wav::decode_to_16k) {
                        Some(Ok(pcm)) => play_async(pcm, mrmanatee_audio::SAMPLE_RATE),
                        _ => play_async(earcon::for_tone(tone), earcon::EARCON_RATE),
                    }
                }
                let id = says.lock().unwrap().store(audio);
                json!({"type": "say", "audio_id": id, "text": say.text, "tone": tone, "audio": has_audio})
            }
        };
        log.push(payload);
    })
}

/// Merges `patch` into `base` object by object; anything else replaces.
fn merge(base: &mut Value, patch: &Value) {
    match (base, patch) {
        (Value::Object(b), Value::Object(p)) => {
            for (k, v) in p {
                match b.get_mut(k) {
                    Some(slot) => merge(slot, v),
                    None => {
                        b.insert(k.clone(), v.clone());
                    }
                }
            }
        }
        (slot, v) => *slot = v.clone(),
    }
}

#[derive(Serialize)]
pub struct Snapshot {
    pub config: Config,
    pub secrets: Secrets,
    pub state: State,
    pub mic_live: bool,
    pub mic_source: MicSource,
    pub presets: &'static [&'static str],
    pub default_phrase: &'static str,
    pub platform: Platform,
    pub wake_phrase: String,
    pub version: &'static str,
    pub dwell_ms: u64,
    pub dry_run: bool,
    pub config_path: String,
    pub last_event: u64,
    pub last_resolution: Option<Value>,
    pub player: PlayerSnapshot,
    /// The app identifier used to identify the page to the embedded player.
    pub app_id: &'static str,
    pub terms_url: &'static str,
    /// Audio sent to llmman for transcription since the last configuration change.
    pub listen: mrmanatee_engine::ListenStats,
    /// Hands-free listening currently works on windows because the player plays.
    pub listening_in_windows: bool,
}

/// Which secrets are set. Their values are never sent to the browser.
#[derive(Serialize)]
pub struct Secrets {
    pub llmman_api_key: bool,
    pub youtube_api_key: bool,
    pub access_key: bool,
}

impl App {
    pub fn new(opts: AppOptions, cfg: Config) -> Result<Arc<App>> {
        let handle = tokio::runtime::Handle::try_current()
            .map_err(|_| Error::Other("the app must be created inside a tokio runtime".into()))?;
        let log = Arc::new(EventLog::new());
        let last = Arc::new(Mutex::new(None));
        let says = Arc::new(Mutex::new(Says::default()));
        let engine_slot: Arc<RwLock<Option<Arc<Engine>>>> = Arc::new(RwLock::new(None));
        let hub_slot: Arc<std::sync::OnceLock<std::sync::Weak<Hub>>> = Arc::default();
        let hub = Arc::new(Hub::new(
            Self::hub_sink(
                log.clone(),
                engine_slot.clone(),
                hub_slot.clone(),
                handle.clone(),
            ),
            cfg.music.volume_step,
            cfg.music.duck_percent,
        ));
        let _ = hub_slot.set(Arc::downgrade(&hub));
        let engine = match Self::build_engine(&opts, cfg, &log, &last, &hub, &says) {
            Ok(e) => e,
            Err(_) => Self::build_engine(&opts, Config::default(), &log, &last, &hub, &says)?,
        };
        *engine_slot.write().unwrap() = Some(Arc::new(engine));
        let app = Arc::new(App {
            opts,
            engine: engine_slot,
            hub: hub.clone(),
            says,
            log,
            hands_free: Mutex::new(None),
            one_shot: Mutex::new(None),
            last_resolution: last,
            handle: handle.clone(),
        });
        let weak = Arc::downgrade(&hub);
        let expiring = app.last_resolution.clone();
        handle.spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(5)).await;
                match weak.upgrade() {
                    Some(h) => {
                        h.prune(mrmanatee_player::hub::PAGE_TIMEOUT);
                        if h.expire_queue(mrmanatee_player::hub::QUEUE_TTL) {
                            *expiring.lock().unwrap() = None;
                        }
                    }
                    None => break,
                }
            }
        });
        Ok(app)
    }

    /// What the hub tells the rest of the app: commands for pages and state
    /// changes go to the event log; a blocked start or an unplayable queue is
    /// said aloud.
    fn hub_sink(
        log: Arc<EventLog>,
        engine: Arc<RwLock<Option<Arc<Engine>>>>,
        hub: Arc<std::sync::OnceLock<std::sync::Weak<Hub>>>,
        handle: tokio::runtime::Handle,
    ) -> Arc<dyn Fn(HubEvent) + Send + Sync> {
        Arc::new(move |e: HubEvent| {
            let announce = |say: Say| {
                if let Some(engine) = engine.read().unwrap().clone() {
                    handle.spawn(async move { engine.say(say).await });
                }
            };
            match e {
                HubEvent::Command { target, cmd } => {
                    log.push(json!({"type": "page_command", "target": target, "cmd": cmd}))
                }
                HubEvent::Changed => {
                    if let Some(h) = hub.get().and_then(std::sync::Weak::upgrade) {
                        log.push(json!({"type": "player", "player": h.snapshot()}));
                    }
                }
                HubEvent::ItemRefused { index, code } => {
                    log.push(json!({"type": "item_refused", "index": index, "code": code}))
                }
                HubEvent::Blocked { .. } => announce(Say::attention(BLOCKED_SAY)),
                HubEvent::NothingPlayable => announce(Say::error(
                    "None of those results can be played in an embedded player. Try another request.",
                )),
            }
        })
    }

    fn build_engine(
        opts: &AppOptions,
        cfg: Config,
        log: &Arc<EventLog>,
        last: &Arc<Mutex<Option<Value>>>,
        hub: &Arc<Hub>,
        says: &Arc<Mutex<Says>>,
    ) -> Result<Engine> {
        hub.configure(cfg.music.volume_step, cfg.music.duck_percent);
        let engine = Engine::new(
            cfg,
            opts.platform,
            opts.launcher.clone(),
            make_sink(log.clone(), last.clone(), hub.clone(), says.clone()),
            opts.dry_run,
        )?;
        Ok(engine.with_player(hub.clone(), opts.ui_opener.clone()))
    }

    /// The error is shown and said (an earcon without a speech model).
    fn fail_aloud(&self, e: &Error) {
        let engine = self.engine();
        let e = Error::Other(e.user_message());
        self.handle.spawn(async move { engine.fail_say(&e).await });
    }

    pub fn engine(&self) -> Arc<Engine> {
        self.engine
            .read()
            .unwrap()
            .clone()
            .expect("the engine is set when the app is built")
    }

    pub fn config(&self) -> Config {
        self.engine().config().clone()
    }

    pub fn mic_source(&self) -> MicSource {
        if self.opts.feed_dir.is_some() {
            MicSource::Feed
        } else if cfg!(feature = "device") {
            MicSource::Device
        } else {
            MicSource::None
        }
    }

    pub fn mic_live(&self) -> bool {
        let live =
            |m: &Mutex<Option<Listener>>| m.lock().unwrap().as_ref().is_some_and(Listener::active);
        live(&self.hands_free) || live(&self.one_shot)
    }

    fn emit_mic(&self) {
        self.engine().emit(EngineEvent::Mic {
            live: self.mic_live(),
        });
    }

    pub fn snapshot(&self) -> Snapshot {
        let e = self.engine();
        let mut config = e.config().clone();
        let secrets = Secrets {
            llmman_api_key: config.llmman.api_key.take().is_some(),
            youtube_api_key: config.music.youtube_api_key.take().is_some(),
            access_key: config.server.access_key.take().is_some(),
        };
        Snapshot {
            config,
            secrets,
            state: e.state(),
            mic_live: self.mic_live(),
            mic_source: self.mic_source(),
            presets: WAKE_PRESETS,
            default_phrase: DEFAULT_WAKE_PHRASE,
            platform: self.opts.platform,
            wake_phrase: e.wake_phrase().to_string(),
            version: env!("CARGO_PKG_VERSION"),
            dwell_ms: self.opts.dwell_ms,
            dry_run: self.opts.dry_run,
            config_path: self.opts.config_path.display().to_string(),
            last_event: self.log.last_id(),
            last_resolution: self.last_resolution.lock().unwrap().clone(),
            player: self.hub.snapshot(),
            app_id: APP_ID,
            terms_url: YOUTUBE_TERMS_URL,
            listen: e.stats(),
            listening_in_windows: e.playing(),
        }
    }

    pub fn hub(&self) -> &Arc<Hub> {
        &self.hub
    }

    /// Audio of a spoken reply, while it is still kept.
    pub fn say_audio(&self, id: u64) -> Option<Vec<u8>> {
        let st = self.says.lock().unwrap();
        st.items
            .iter()
            .find(|(i, _)| *i == id)
            .map(|(_, a)| a.clone())
    }

    pub fn register_page(&self, page: &str, visible: bool) -> bool {
        self.hub.register(page, visible).active
    }

    pub fn page_report(&self, page: &str, report: Report) -> bool {
        self.hub.report(page, report)
    }

    /// Events with an id greater than `after`; waits up to `wait` for one.
    pub async fn events_after(&self, after: u64, wait: Duration) -> (Vec<Value>, u64) {
        let mut rx = self.log.latest.subscribe();
        let deadline = tokio::time::Instant::now() + wait;
        loop {
            let found = self.log.after(after);
            if !found.is_empty() {
                let last = found.last().and_then(|v| v["id"].as_u64()).unwrap_or(after);
                return (found, last);
            }
            if tokio::time::timeout_at(deadline, rx.changed())
                .await
                .is_err()
            {
                return (Vec::new(), after);
            }
        }
    }

    /// Applies a settings change. `patch` holds only what changes; a secret
    /// that is absent stays as it is, an empty string clears it. The new
    /// wake phrase and llmman endpoint apply at once; the server address,
    /// port and access key apply the next time the program starts.
    pub fn save_settings(&self, patch: &Value) -> Result<Snapshot> {
        let current = self.config();
        let mut value = serde_json::to_value(&current).map_err(|e| Error::Config(e.to_string()))?;
        merge(&mut value, patch);
        let mut next: Config = serde_json::from_value(value)
            .map_err(|e| Error::Config(format!("settings not understood: {e}")))?;
        // It is where the API key is sent: only the config file sets it.
        next.music.youtube_api_base = current.music.youtube_api_base.clone();
        let next = next.cleaned();
        WakeMatcher::new(&next.wake.phrase)?;
        security::check_bind(&next.server.bind, next.server.access_key.as_deref())
            .map_err(Error::Config)?;
        let engine = Self::build_engine(
            &self.opts,
            next.clone(),
            &self.log,
            &self.last_resolution,
            &self.hub,
            &self.says,
        )?;
        next.save(&self.opts.config_path)?;
        *self.engine.write().unwrap() = Some(Arc::new(engine));
        Ok(self.snapshot())
    }

    pub async fn handle_text(&self, text: &str) -> Result<Outcome> {
        self.engine().handle_text(text).await
    }

    pub fn dismiss_error(&self) {
        self.engine().reset();
    }

    #[cfg(feature = "device")]
    fn open_source(&self) -> Result<Source> {
        if let Some(dir) = &self.opts.feed_dir {
            return Ok((feed::spawn_dir_feed(dir)?, None));
        }
        if let Some(ask) = &self.opts.mic_permission {
            ask()?;
        }
        let (capture, rx) = mrmanatee_audio::device::start_capture()?;
        Ok((rx, Some(Box::new(capture))))
    }

    #[cfg(not(feature = "device"))]
    fn open_source(&self) -> Result<Source> {
        match &self.opts.feed_dir {
            Some(dir) => Ok((feed::spawn_dir_feed(dir)?, None)),
            None => Err(Error::Audio(
                "this build has no microphone support; build with the `device` feature \
                 or use --audio-feed-dir"
                    .into(),
            )),
        }
    }

    /// Opens the audio source and runs a listener on its own thread. The
    /// thread owns the microphone and releases it when it ends.
    fn spawn_listener(self: &Arc<Self>, one_shot: bool, command_next: bool) -> Result<Listener> {
        let (rx, guard) = self.open_source()?;
        let ctl = Arc::new(ListenControl::default());
        ctl.one_shot.store(one_shot, Ordering::Relaxed);
        ctl.command_next.store(command_next, Ordering::Relaxed);
        let done = Arc::new(AtomicBool::new(false));
        let (me, ctl2, done2) = (self.clone(), ctl.clone(), done.clone());
        let handle = self.handle.clone();
        let thread = std::thread::Builder::new()
            .name("listener".into())
            .spawn(move || {
                let app = me.clone();
                run_listener(move || app.engine(), rx, handle, ctl2);
                drop(guard);
                done2.store(true, Ordering::Relaxed);
                me.emit_mic();
            })
            .map_err(|e| Error::Audio(e.to_string()))?;
        Ok(Listener {
            ctl,
            done,
            thread: Some(thread),
        })
    }

    /// Starts or stops hands-free listening for the wake phrase.
    pub fn set_listening(self: &Arc<Self>, on: bool) -> Result<()> {
        if on {
            let mut slot = self.hands_free.lock().unwrap();
            if slot.as_ref().is_some_and(Listener::active) {
                return Ok(());
            }
            match self.spawn_listener(false, false) {
                Ok(l) => *slot = Some(l),
                Err(e) => {
                    drop(slot);
                    self.fail_aloud(&e);
                    return Err(e);
                }
            }
            drop(slot);
            self.emit_mic();
        } else {
            let l = self.hands_free.lock().unwrap().take();
            if let Some(l) = l {
                l.stop();
            }
            let e = self.engine();
            if e.state() == State::Listening {
                e.capture_cancelled();
            }
            self.emit_mic();
        }
        Ok(())
    }

    /// Push to talk: the next thing the user says is the command, with no
    /// wake phrase. Uses the hands-free listener when it runs, otherwise
    /// opens the microphone for this one request.
    pub fn ptt_start(self: &Arc<Self>) -> Result<()> {
        let engine = self.engine();
        {
            let hf = self.hands_free.lock().unwrap();
            if let Some(l) = hf.as_ref().filter(|l| l.active()) {
                l.ctl.command_next.store(true, Ordering::Relaxed);
                engine.capture_started();
                return Ok(());
            }
        }
        let mut slot = self.one_shot.lock().unwrap();
        if let Some(l) = slot.as_ref().filter(|l| l.active()) {
            l.ctl.command_next.store(true, Ordering::Relaxed);
            return Ok(());
        }
        let old = slot.take();
        drop(slot);
        if let Some(old) = old {
            old.stop();
        }
        let mut slot = self.one_shot.lock().unwrap();
        match self.spawn_listener(true, true) {
            Ok(l) => *slot = Some(l),
            Err(e) => {
                drop(slot);
                self.fail_aloud(&e);
                return Err(e);
            }
        }
        drop(slot);
        engine.capture_started();
        self.emit_mic();
        Ok(())
    }

    /// The user is done talking: hand what was captured to llmman now.
    pub fn ptt_stop(&self) {
        for m in [&self.hands_free, &self.one_shot] {
            if let Some(l) = m.lock().unwrap().as_ref().filter(|l| l.active()) {
                l.ctl.end_now.store(true, Ordering::Relaxed);
            }
        }
    }

    pub async fn check_llmman(&self) -> Result<Vec<String>> {
        self.engine().llmman().models().await
    }

    /// Stops every listener and releases the microphone.
    pub fn shutdown(&self) {
        for m in [&self.hands_free, &self.one_shot] {
            let l = m.lock().unwrap().take();
            if let Some(l) = l {
                l.stop();
            }
        }
    }

    /// Starts hands-free listening when the configuration asks for it.
    pub fn start_if_configured(self: &Arc<Self>, force: Option<bool>) {
        let want = force.unwrap_or(self.config().audio.listen_on_start);
        if want {
            let _ = self.set_listening(true);
        }
    }
}
