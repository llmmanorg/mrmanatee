//! Mr. Manatee. `mrmanatee serve` runs the voice pipeline and serves the web
//! UI and its JSON API on a port; `mrmanatee run` is the headless entry point
//! that takes a WAV file or a text command and prints the resolved action as
//! JSON (`--dry-run` launches nothing).

mod browser;

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use clap::{Args, Parser, Subcommand};
use mrmanatee_audio::gate::{Gate, GateConfig};
use mrmanatee_audio::wav;
use mrmanatee_audio::window::{WindowConfig, Windower};
use mrmanatee_core::config::config_path;
use mrmanatee_core::{Config, Error, Platform, ServerConfig, UiLaunch, WakeMatcher};
use mrmanatee_engine::{Engine, EventSink, Outcome};
use mrmanatee_music::{DesktopLauncher, Launcher, RecordingLauncher};
use mrmanatee_server::{App, AppOptions};
use serde_json::json;

#[derive(Parser)]
#[command(
    name = "mrmanatee",
    version,
    about = "Mr. Manatee, a voice assistant that plays music in YouTube Music"
)]
struct Cli {
    /// Configuration file (default: the user's configuration directory).
    #[arg(long, env = "MRMANATEE_CONFIG", global = true)]
    config: Option<PathBuf>,
    #[command(flatten)]
    over: Overrides,
    #[command(subcommand)]
    command: Cmd,
}

#[derive(Args)]
struct Overrides {
    /// llmman base URL.
    #[arg(long, global = true)]
    llmman_url: Option<String>,
    #[arg(long, env = "LLMMAN_API_KEY", global = true, hide_env_values = true)]
    llmman_api_key: Option<String>,
    #[arg(long, global = true)]
    speech_model: Option<String>,
    #[arg(long, global = true)]
    chat_model: Option<String>,
    /// Wake phrase for this run.
    #[arg(long, global = true)]
    wake_phrase: Option<String>,
    #[arg(
        long,
        env = "MRMANATEE_YOUTUBE_API_KEY",
        global = true,
        hide_env_values = true
    )]
    youtube_api_key: Option<String>,
}

#[derive(Args)]
struct ServeArgs {
    /// Address to listen on. Anything but a loopback address needs an access key.
    #[arg(long, env = "MRMANATEE_BIND")]
    bind: Option<String>,
    /// Port to listen on (default 17480).
    #[arg(long, env = "MRMANATEE_PORT")]
    port: Option<u16>,
    /// Key every API request must present as `Authorization: Bearer <key>`.
    #[arg(long, env = "MRMANATEE_ACCESS_KEY", hide_env_values = true)]
    access_key: Option<String>,
    /// Extra Host name to accept (repeatable; `*` matches any substring).
    #[arg(long = "allowed-host")]
    allowed_hosts: Vec<String>,
    /// Extra Origin to accept (repeatable; `*` matches any substring).
    #[arg(long = "allowed-origin")]
    allowed_origins: Vec<String>,
    /// Do not start hands-free listening (push to talk and typing still work).
    #[arg(long)]
    no_listen: bool,
    /// Read audio from *.wav files dropped into this directory instead of the
    /// microphone (demos, tests, machines without audio hardware).
    #[arg(long, env = "MRMANATEE_AUDIO_FEED_DIR")]
    audio_feed_dir: Option<PathBuf>,
    /// Resolve and show, launch nothing.
    #[arg(long)]
    dry_run: bool,
    /// Minimum time the web UI keeps each state on screen, in milliseconds.
    #[arg(
        long,
        env = "MRMANATEE_UI_DWELL_MS",
        default_value_t = 900,
        hide = true
    )]
    dwell_ms: u64,
}

#[derive(Subcommand)]
enum Cmd {
    /// Run the voice pipeline and serve the web UI on a port.
    Serve(ServeArgs),
    /// Resolve a command and print the action as JSON.
    Run {
        /// A typed command, e.g. "play Nirvana".
        #[arg(long, conflicts_with = "wav")]
        text: Option<String>,
        /// A WAV file of any rate. Hands-free by default: the clip is cut
        /// into utterances and only one that starts with the wake phrase acts.
        #[arg(long)]
        wav: Option<PathBuf>,
        /// With --wav: treat the whole clip as the command (push to talk).
        #[arg(long, requires = "wav")]
        no_wake: bool,
        /// Resolve and print, launch nothing.
        #[arg(long)]
        dry_run: bool,
        #[arg(long, value_parser = ["desktop", "android", "ios"], default_value = "desktop")]
        platform: String,
        /// With --wav: listen as the program does while the player plays
        /// sound: overlapping windows, the phrase anywhere in one.
        #[arg(long, requires = "wav", conflicts_with = "no_wake")]
        while_playing: bool,
        /// With --while-playing: print one line per window.
        #[arg(long, requires = "while_playing")]
        trace: bool,
        /// With --while-playing: a window every 1.5 s while voice lasts
        /// (measurement only; the program uses the adaptive rule).
        #[arg(long, requires = "while_playing", hide = true)]
        plain_windows: bool,
    },
    /// Test the wake phrase matcher on text.
    WakeCheck { phrase: String, text: String },
    /// Convert any WAV to 16 kHz mono 16 bit.
    Convert { input: PathBuf, output: PathBuf },
    /// Ask llmman which models it offers.
    Check,
    /// Print the effective configuration as TOML (keys hidden).
    Config,
    /// Print a random access key for `serve --access-key`.
    GenKey,
    /// Open the web UI of the running program in a browser window with
    /// sound allowed to start for this page (see the README for each browser).
    Open {
        /// `app`: a window of an installed browser with autoplay permitted
        /// (Chromium family switch, or a Firefox profile of its own);
        /// `default`: the system's default browser.
        #[arg(long, value_parser = ["app", "default"], default_value = "app")]
        browser: String,
    },
    /// Record that you accepted the YouTube Terms of Service and read the
    /// privacy notice (the web page asks for the same once).
    AcceptTerms,
    /// Start mrmanatee when you log in (macOS, Linux, Windows).
    Autostart {
        #[arg(value_parser = ["enable", "disable", "status"])]
        action: String,
    },
}

fn config_file(cli: &Cli) -> Option<PathBuf> {
    cli.config
        .clone()
        .or_else(|| dirs::config_dir().map(|d| config_path(&d.join("mrmanatee"))))
}

fn load_config(cli: &Cli) -> Result<Config, Error> {
    let mut cfg = match config_file(cli) {
        Some(p) => Config::load(&p)?,
        None => Config::default(),
    };
    let o = &cli.over;
    if let Some(v) = &o.llmman_url {
        cfg.llmman.base_url = v.clone();
    }
    if let Some(v) = &o.llmman_api_key {
        cfg.llmman.api_key = Some(v.clone());
    }
    if let Some(v) = &o.speech_model {
        cfg.llmman.speech_model = v.clone();
    }
    if let Some(v) = &o.chat_model {
        cfg.llmman.chat_model = v.clone();
    }
    if let Some(v) = &o.wake_phrase {
        cfg.wake.phrase = v.clone();
    }
    if let Some(v) = &o.youtube_api_key {
        cfg.music.youtube_api_key = Some(v.clone());
    }
    Ok(cfg.cleaned())
}

/// The address the web UI is served on, as a browser on this machine opens it.
fn ui_url(server: &ServerConfig) -> String {
    let host = match server.bind.trim() {
        "0.0.0.0" | "::" | "[::]" | "" => "127.0.0.1".to_string(),
        h if h.contains(':') && !h.starts_with('[') => format!("[{h}]"),
        h => h.to_string(),
    };
    let key = server
        .access_key
        .as_deref()
        .map(|k| format!("#key={k}"))
        .unwrap_or_default();
    format!("http://{host}:{}/{key}", server.port)
}

fn autostart(action: &str) -> Result<(), Error> {
    let exe = std::env::current_exe().map_err(|e| Error::Other(e.to_string()))?;
    let exe = exe.to_string_lossy().into_owned();
    let launch = auto_launch::AutoLaunchBuilder::new()
        .set_app_name("mrmanatee")
        .set_app_path(&exe)
        .set_args(&["serve"])
        .build()
        .map_err(|e| Error::Other(format!("autostart: {e}")))?;
    match action {
        "enable" => {
            // The library writes ~/.config/autostart/mrmanatee.desktop but
            // does not create the folder, which a fresh account may lack.
            #[cfg(target_os = "linux")]
            if let Some(dir) = dirs::config_dir() {
                std::fs::create_dir_all(dir.join("autostart"))
                    .map_err(|e| Error::Other(format!("autostart: {e}")))?;
            }
            launch
                .enable()
                .map_err(|e| Error::Other(format!("autostart: {e}")))?
        }
        "disable" => launch
            .disable()
            .map_err(|e| Error::Other(format!("autostart: {e}")))?,
        _ => {}
    }
    let on = launch
        .is_enabled()
        .map_err(|e| Error::Other(format!("autostart: {e}")))?;
    print(
        &json!({"autostart": if on { "enabled" } else { "disabled" }, "runs": format!("{exe} serve")}),
    );
    Ok(())
}

fn print(v: &impl serde::Serialize) {
    println!("{}", serde_json::to_string(v).expect("json"));
}

async fn shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        if let Ok(mut term) = signal(SignalKind::terminate()) {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {}
                _ = term.recv() => {}
            }
            return;
        }
    }
    let _ = tokio::signal::ctrl_c().await;
}

async fn serve(cli: &Cli, args: &ServeArgs, mut cfg: Config) -> Result<(), Error> {
    if let Some(v) = &args.bind {
        cfg.server.bind = v.clone();
    }
    if let Some(v) = args.port {
        cfg.server.port = v;
    }
    if let Some(v) = &args.access_key {
        cfg.server.access_key = Some(v.clone());
    }
    cfg.server.allowed_hosts.extend(args.allowed_hosts.clone());
    cfg.server
        .allowed_origins
        .extend(args.allowed_origins.clone());
    let cfg = cfg.cleaned();
    // Refuse before touching the microphone or the network.
    mrmanatee_server::security::check_bind(&cfg.server.bind, cfg.server.access_key.as_deref())
        .map_err(Error::Config)?;
    let path =
        config_file(cli).ok_or_else(|| Error::Config("no configuration directory".into()))?;
    let config_dir = path
        .parent()
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    let ui_url = ui_url(&cfg.server);
    let app_window = cfg.ui.launch == UiLaunch::App;
    let mut opts = AppOptions::new(path, Platform::current(), Arc::new(DesktopLauncher));
    {
        let url = ui_url.clone();
        let dir = config_dir.clone();
        opts.ui_opener = Some(Arc::new(move || {
            browser::open(&url, app_window, &dir)
                .map(|how| eprintln!("Opened the web UI in a {how}."))
        }));
    }
    opts.feed_dir = args.audio_feed_dir.clone();
    opts.dry_run = args.dry_run;
    opts.dwell_ms = args.dwell_ms;
    let server_cfg = cfg.server.clone();
    let listen = !args.no_listen && cfg.audio.listen_on_start;
    let open_on_start = cfg.ui.open_on_start;
    let app = App::new(opts, cfg)?;
    let mut server = mrmanatee_server::start(app.clone(), server_cfg.clone()).await?;
    let host = if server.addr.ip().is_unspecified() {
        "localhost".to_string()
    } else if server.addr.is_ipv6() {
        format!("[{}]", server.addr.ip())
    } else {
        server.addr.ip().to_string()
    };
    eprintln!("Mr. Manatee web UI: http://{host}:{}/", server.addr.port());
    if let Some(k) = &server_cfg.access_key {
        use std::io::IsTerminal;
        if std::io::stderr().is_terminal() {
            eprintln!(
                "Open it with the key: http://{host}:{}/#key={k}",
                server.addr.port()
            );
        } else {
            eprintln!("An access key is required; the page asks for it.");
        }
    }
    app.start_if_configured(Some(listen));
    if open_on_start {
        match browser::open(&ui_url, app_window, &config_dir) {
            Ok(how) => eprintln!("Opened the web UI in a {how}."),
            Err(e) => eprintln!("Could not open the web UI: {}", e.user_message()),
        }
    }
    match app.mic_live() {
        true => eprintln!("Microphone is live (source: {:?}).", app.mic_source()),
        false => eprintln!("Microphone is off."),
    }
    tokio::select! {
        _ = shutdown_signal() => {}
        _ = server.wait() => {}
    }
    app.shutdown();
    server.stop().await;
    Ok(())
}

async fn run(cli: Cli) -> Result<(), Error> {
    if let Cmd::GenKey = cli.command {
        println!(
            "{}",
            mrmanatee_server::security::generate_key().map_err(Error::Other)?
        );
        return Ok(());
    }
    let mut cfg = load_config(&cli)?;
    match &cli.command {
        Cmd::GenKey => Ok(()),
        Cmd::Autostart { action } => autostart(action),
        Cmd::AcceptTerms => {
            let path = config_file(&cli)
                .ok_or_else(|| Error::Config("no configuration directory".into()))?;
            let mut stored = Config::load(&path)?;
            stored.music.terms_accepted = true;
            stored.save(&path)?;
            print(&json!({"terms_accepted": true, "config": path.display().to_string()}));
            Ok(())
        }
        Cmd::Open { browser: how } => {
            let path = config_file(&cli)
                .ok_or_else(|| Error::Config("no configuration directory".into()))?;
            let dir = path.parent().map(PathBuf::from).unwrap_or_default();
            let used = browser::open(&ui_url(&cfg.server), how == "app", &dir)?;
            print(
                &json!({"opened": ui_url(&ServerConfig { access_key: None, ..cfg.server.clone() }), "with": used}),
            );
            Ok(())
        }
        Cmd::Serve(args) => serve(&cli, args, cfg).await,
        Cmd::WakeCheck { phrase, text } => {
            let m = WakeMatcher::new(phrase)?;
            print(&json!({
                "phrase": phrase,
                "match": m.find(text).map(|w| json!({"matched": w.matched, "rest": w.rest})),
            }));
            Ok(())
        }
        Cmd::Convert { input, output } => {
            let bytes = std::fs::read(input)
                .map_err(|e| Error::Audio(format!("{}: {e}", input.display())))?;
            let pcm = wav::decode_to_16k(&bytes)?;
            std::fs::write(output, wav::encode_16k(&pcm))
                .map_err(|e| Error::Audio(e.to_string()))?;
            print(&json!({"samples": pcm.len(), "seconds": pcm.len() as f32 / 16000.0}));
            Ok(())
        }
        Cmd::Check => {
            let c = mrmanatee_llmman::LlmmanClient::new(&cfg.llmman)?;
            let models = c.models().await?;
            print(&json!({
                "base_url": c.base_url(),
                "models": models,
                "speech_model_present": models.contains(&cfg.llmman.speech_model),
                "chat_model_present": models.contains(&cfg.llmman.chat_model),
            }));
            Ok(())
        }
        Cmd::Config => {
            cfg.llmman.api_key = cfg.llmman.api_key.map(|_| "<hidden>".into());
            cfg.music.youtube_api_key = cfg.music.youtube_api_key.map(|_| "<hidden>".into());
            print!("{}", cfg.to_toml()?);
            Ok(())
        }
        Cmd::Run {
            text,
            wav: wav_path,
            no_wake,
            dry_run,
            platform,
            while_playing,
            trace,
            plain_windows,
        } => {
            let (dry_run, no_wake) = (*dry_run, *no_wake);
            if !dry_run {
                // A one-shot run has no page to play in: hand the request over.
                cfg.music.playback = mrmanatee_core::config::PlaybackMode::Handoff;
            }
            let platform = match platform.as_str() {
                "android" => Platform::Android,
                "ios" => Platform::Ios,
                _ => Platform::Desktop,
            };
            let launcher: Arc<dyn Launcher> = if dry_run {
                Arc::new(RecordingLauncher::default())
            } else {
                Arc::new(DesktopLauncher)
            };
            let sink: EventSink = Arc::new(|_| {});
            let engine = Engine::new(cfg, platform, launcher, sink, dry_run)?;
            match (text.as_deref(), wav_path.as_deref()) {
                (Some(t), None) => print(&engine.handle_text(t).await?),
                (None, Some(p)) => {
                    let bytes = std::fs::read(p)
                        .map_err(|e| Error::Audio(format!("{}: {e}", p.display())))?;
                    let pcm = wav::decode_to_16k(&bytes)?;
                    if no_wake {
                        print(&engine.handle_clip(&pcm).await?);
                    } else if *while_playing {
                        let cfg = if *plain_windows {
                            WindowConfig {
                                rise_ratio: 0.0,
                                hop_ms: 1_500,
                                ..WindowConfig::default()
                            }
                        } else {
                            WindowConfig::default()
                        };
                        let mut windower = Windower::new(cfg);
                        let tail = vec![0i16; 16_000 * 2];
                        for chunk in pcm.chunks(320).chain(tail.chunks(320)) {
                            for w in windower.push(chunk) {
                                let v = engine.handle_window(&w).await?;
                                if v.restart {
                                    windower.restart();
                                }
                                if v.followup {
                                    windower.request_followup();
                                }
                                if *trace || !matches!(v.outcome, Outcome::Ignored { .. }) {
                                    print(&json!({"end_ms": w.end_ms, "voiced_ms": w.voiced_ms,
                                        "settled": w.settled, "verdict": v}));
                                }
                            }
                        }
                        if let Some(v) = engine.flush_pending().await {
                            print(&json!({"flushed": true, "verdict": v}));
                        }
                        print(&json!({"stats": engine.stats()}));
                    } else {
                        let mut gate = Gate::new(GateConfig::default());
                        let mut utterances = gate.push(&pcm);
                        utterances.extend(gate.push(&vec![0i16; 16_000]));
                        utterances.extend(gate.flush());
                        if utterances.is_empty() {
                            print(&json!({"outcome": "no_speech"}));
                        }
                        for u in utterances {
                            let out: Outcome = engine.handle_utterance(&u).await?;
                            print(&out);
                        }
                    }
                }
                _ => return Err(Error::Other("give exactly one of --text or --wav".into())),
            }
            Ok(())
        }
    }
}

#[tokio::main]
async fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(cli).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {}", e.user_message());
            ExitCode::FAILURE
        }
    }
}
