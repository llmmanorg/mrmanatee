use super::*;
use mrmanatee_audio::window::Window;
use mrmanatee_core::config::PlaybackMode;
use mrmanatee_core::{Intent, LlmmanConfig, MusicConfig, PlayRequest, Transport, WakeConfig};
use mrmanatee_music::RecordingLauncher;
use mrmanatee_music::{Resolver, YoutubeApi};
use mrmanatee_player::{PageCommand, PlayerState, Report};
use serde_json::json;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

struct Rig {
    engine: Engine,
    launcher: Arc<RecordingLauncher>,
    events: Arc<Mutex<Vec<EngineEvent>>>,
    _server: MockServer,
}

async fn rig(transcript: &str, intent_json: &str, phrase: &str, dry_run: bool) -> Rig {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/audio/transcriptions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"text": transcript})))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({"choices":[{"message":{"role":"assistant","content":intent_json}}]}),
        ))
        .mount(&server)
        .await;
    let cfg = Config {
        llmman: LlmmanConfig {
            base_url: server.uri(),
            ..LlmmanConfig::default()
        },
        wake: WakeConfig {
            phrase: phrase.into(),
        },
        music: MusicConfig {
            playback: PlaybackMode::Handoff,
            ..MusicConfig::default()
        },
        ..Config::default()
    };
    let launcher = Arc::new(RecordingLauncher::default());
    let events: Arc<Mutex<Vec<EngineEvent>>> = Arc::default();
    let ev = events.clone();
    let sink: EventSink = Arc::new(move |e| ev.lock().unwrap().push(e));
    let engine = Engine::new(cfg, Platform::Desktop, launcher.clone(), sink, dry_run).unwrap();
    Rig {
        engine,
        launcher,
        events,
        _server: server,
    }
}

const PLAY_NIRVANA: &str = r#"{"skill":"music.play","artist":"Nirvana","song":null,"album":null,"playlist":null,"query":null}"#;

fn states(r: &Rig) -> Vec<State> {
    r.events
        .lock()
        .unwrap()
        .iter()
        .filter_map(|e| match e {
            EngineEvent::State(s) => Some(s.clone()),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn typed_command_reaches_youtube_music_and_walks_the_states() {
    let r = rig("", PLAY_NIRVANA, "Mr. Manatee", false).await;
    let out = r.engine.handle_text("play Nirvana").await.unwrap();
    let Outcome::Command { resolution, .. } = out else {
        panic!()
    };
    assert!(
        matches!(resolution.intent, Intent::Play(PlayRequest { artist: Some(ref a), .. }) if a == "Nirvana")
    );
    let launched = r.launcher.launched.lock().unwrap().clone();
    assert_eq!(
        launched,
        vec![Action::OpenUrl {
            url: "https://music.youtube.com/search?q=Nirvana".into()
        }]
    );
    assert_eq!(
        states(&r),
        vec![State::Interpreting, State::HandingOff, State::Idle]
    );
}

#[tokio::test]
async fn dry_run_launches_nothing() {
    let r = rig("", PLAY_NIRVANA, "Mr. Manatee", true).await;
    let out = r.engine.handle_text("play Nirvana").await.unwrap();
    let Outcome::Command { resolution, .. } = out else {
        panic!()
    };
    assert!(resolution.dry_run);
    assert!(r.launcher.launched.lock().unwrap().is_empty());
}

#[tokio::test]
async fn hands_free_with_the_default_phrase_plays() {
    let r = rig(
        "Mr. Manatee, play Nirvana.",
        PLAY_NIRVANA,
        "Mr. Manatee",
        false,
    )
    .await;
    let out = r.engine.handle_utterance(&[0; 1600]).await.unwrap();
    assert!(matches!(
        out,
        Outcome::Command {
            wake_matched: Some(_),
            ..
        }
    ));
    assert_eq!(r.launcher.launched.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn switching_the_phrase_stops_the_old_one_from_waking() {
    let old = rig("Mr. Manatee, play Nirvana.", PLAY_NIRVANA, "Alexa", false).await;
    let out = old.engine.handle_utterance(&[0; 1600]).await.unwrap();
    assert!(matches!(out, Outcome::Ignored { .. }));
    assert!(old.launcher.launched.lock().unwrap().is_empty());

    let new = rig("Alexa, play Nirvana.", PLAY_NIRVANA, "Alexa", false).await;
    let out = new.engine.handle_utterance(&[0; 1600]).await.unwrap();
    assert!(matches!(out, Outcome::Command { .. }));
}

#[tokio::test]
async fn a_bare_wake_phrase_arms_the_next_utterance() {
    let r = rig("Mister Manatee", PLAY_NIRVANA, "Mr. Manatee", false).await;
    let out = r.engine.handle_utterance(&[0; 1600]).await.unwrap();
    assert!(matches!(out, Outcome::WakeOnly { .. }));
    assert!(r.launcher.launched.lock().unwrap().is_empty());
    // The next utterance is taken as the command although it lacks the phrase.
    assert!(r.engine.awake_until.lock().unwrap().is_some());
}

#[tokio::test]
async fn unsupported_requests_get_an_honest_answer_and_launch_nothing() {
    let r = rig(
        "",
        r#"{"skill":"none","artist":null,"song":null,"album":null,"playlist":null,"query":null}"#,
        "Mr. Manatee",
        false,
    )
    .await;
    let out = r.engine.handle_text("what is the weather").await.unwrap();
    let Outcome::Command { resolution, .. } = out else {
        panic!()
    };
    assert!(
        matches!(resolution.action, Action::Reply { ref text } if text.contains("only play music"))
    );
    assert!(r.launcher.launched.lock().unwrap().is_empty());
}

#[tokio::test]
async fn an_unreachable_llmman_becomes_a_readable_error_state() {
    let cfg = Config {
        llmman: LlmmanConfig {
            base_url: "http://127.0.0.1:9".into(),
            timeout_secs: 2,
            ..LlmmanConfig::default()
        },
        ..Config::default()
    };
    let events: Arc<Mutex<Vec<EngineEvent>>> = Arc::default();
    let ev = events.clone();
    let sink: EventSink = Arc::new(move |e| ev.lock().unwrap().push(e));
    let engine = Engine::new(
        cfg,
        Platform::Desktop,
        Arc::new(RecordingLauncher::default()),
        sink,
        false,
    )
    .unwrap();
    assert!(engine.handle_text("play Nirvana").await.is_err());
    match engine.state() {
        State::Error { reason } => assert!(
            reason.starts_with("cannot reach llmman at http://127.0.0.1:9"),
            "{reason}"
        ),
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn a_failing_launcher_is_reported() {
    let mut r = rig("", PLAY_NIRVANA, "Mr. Manatee", false).await;
    let failing = Arc::new(RecordingLauncher {
        fail_with: Some("no browser".into()),
        ..Default::default()
    });
    r.engine.launcher = failing;
    assert!(r.engine.handle_text("play Nirvana").await.is_err());
    assert!(
        matches!(r.engine.state(), State::Error { ref reason } if reason.contains("no browser"))
    );
}

// ---- embedded playback -------------------------------------------------

const PAUSE: &str = r#"{"skill":"playback.control","command":"pause","level":null,"artist":null,"song":null,"album":null,"playlist":null,"query":null}"#;
const WHATS_PLAYING: &str =
    r#"{"skill":"playback.control","command":"whats_playing","level":null}"#;
const SET_VOLUME: &str = r#"{"skill":"playback.control","command":"set_volume","level":"thirty"}"#;

struct Embedded {
    engine: Engine,
    hub: Arc<mrmanatee_player::Hub>,
    commands: Arc<Mutex<Vec<(String, PageCommand)>>>,
    events: Arc<Mutex<Vec<EngineEvent>>>,
    opened: Arc<Mutex<u32>>,
    _llm: MockServer,
    _yt: MockServer,
}

// The YouTube JSON below is a fixture written for these tests.
async fn embedded(intent_json: &str, key: bool, open_connects: Option<&'static str>) -> Embedded {
    let llm = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({"choices":[{"message":{"role":"assistant","content":intent_json}}]}),
        ))
        .mount(&llm)
        .await;
    let yt = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/youtube/v3/search"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"items":[
            {"id":{"videoId":"FIXA"},"snippet":{"title":"Fixture A"}},
            {"id":{"videoId":"FIXB"},"snippet":{"title":"Fixture B"}}
        ]})))
        .mount(&yt)
        .await;
    Mock::given(method("GET"))
        .and(path("/youtube/v3/videos"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"items":[
            {"id":"FIXA","status":{"embeddable":true,"madeForKids":false}},
            {"id":"FIXB","status":{"embeddable":true,"madeForKids":false}}
        ]})))
        .mount(&yt)
        .await;
    let cfg = Config {
        llmman: LlmmanConfig {
            base_url: llm.uri(),
            ..LlmmanConfig::default()
        },
        music: MusicConfig {
            terms_accepted: true,
            ..MusicConfig::default()
        },
        ..Config::default()
    };
    let commands: Arc<Mutex<Vec<(String, PageCommand)>>> = Arc::default();
    let c = commands.clone();
    let hub = Arc::new(mrmanatee_player::Hub::new(
        Arc::new(move |e| {
            if let mrmanatee_player::HubEvent::Command { target, cmd } = e {
                c.lock().unwrap().push((target, cmd));
            }
        }),
        10,
        20,
    ));
    let events: Arc<Mutex<Vec<EngineEvent>>> = Arc::default();
    let ev = events.clone();
    let sink: EventSink = Arc::new(move |e| ev.lock().unwrap().push(e));
    let opened = Arc::new(Mutex::new(0u32));
    let (o, h2) = (opened.clone(), hub.clone());
    let opener: UiOpener = Arc::new(move || {
        *o.lock().unwrap() += 1;
        if let Some(id) = open_connects {
            let h = h2.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(50));
                h.register(id, true);
            });
        }
        Ok(())
    });
    let api = key.then(|| YoutubeApi::with_base("fixture-key", &yt.uri()));
    let engine = Engine::new(
        cfg,
        Platform::Desktop,
        Arc::new(RecordingLauncher::default()),
        sink,
        false,
    )
    .unwrap()
    .with_page_wait(Duration::from_secs(2))
    .with_resolver(Resolver::with_api(Platform::Desktop, api))
    .with_player(hub.clone(), Some(opener));
    Embedded {
        engine,
        hub,
        commands,
        events,
        opened,
        _llm: llm,
        _yt: yt,
    }
}

fn said(e: &Embedded) -> Vec<(String, mrmanatee_core::Tone)> {
    e.events
        .lock()
        .unwrap()
        .iter()
        .filter_map(|ev| match ev {
            EngineEvent::Say { say, .. } => Some((say.text.clone(), say.tone)),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn play_loads_the_queue_into_the_active_page() {
    let e = embedded(PLAY_NIRVANA, true, None).await;
    e.hub.register("page-1", true);
    let out = e.engine.handle_text("play Nirvana").await.unwrap();
    let Outcome::Command { resolution, .. } = out else {
        panic!()
    };
    assert!(matches!(resolution.action, Action::PlayQueue { ref items, .. } if items.len() == 2));
    let cmds = e.commands.lock().unwrap().clone();
    assert!(matches!(
        cmds.as_slice(),
        [(t, PageCommand::Load { autoplay: true, tracks, .. })] if t == "page-1" && tracks[0].id == "FIXA"
    ));
    assert_eq!(*e.opened.lock().unwrap(), 0);
    assert!(said(&e).is_empty());
}

#[tokio::test]
async fn with_no_page_the_ui_is_opened_and_then_the_music_plays() {
    let e = embedded(PLAY_NIRVANA, true, Some("opened-page")).await;
    e.engine.handle_text("play Nirvana").await.unwrap();
    assert_eq!(*e.opened.lock().unwrap(), 1);
    let cmds = e.commands.lock().unwrap().clone();
    assert!(cmds
        .iter()
        .any(|(t, c)| t == "opened-page" && matches!(c, PageCommand::Load { autoplay: true, .. })));
}

#[tokio::test]
async fn if_no_page_connects_the_failure_is_said() {
    let e = embedded(PLAY_NIRVANA, true, None).await;
    let r = e.engine.handle_text("play Nirvana").await;
    assert!(r.is_err());
    let said = said(&e);
    assert!(said[0].0.contains("did not connect"), "{said:?}");
    assert_eq!(said[0].1, mrmanatee_core::Tone::Error);
}

#[tokio::test]
async fn without_a_key_the_user_is_told_and_the_hand_off_is_the_fallback() {
    let e = embedded(PLAY_NIRVANA, false, None).await;
    let out = e.engine.handle_text("play Nirvana").await.unwrap();
    let Outcome::Command { resolution, .. } = out else {
        panic!()
    };
    assert!(matches!(resolution.action, Action::OpenUrl { .. }));
    let said = said(&e);
    assert_eq!(said.len(), 1);
    assert!(said[0].0.contains("No YouTube API key"));
    assert_eq!(said[0].1, mrmanatee_core::Tone::Attention);
    assert!(e.commands.lock().unwrap().is_empty());
}

#[tokio::test]
async fn pause_acts_on_the_player_and_confirms_briefly() {
    let e = embedded(PAUSE, true, None).await;
    e.hub.register("p", true);
    e.hub.play(
        "youtube",
        vec![mrmanatee_core::Track {
            id: "x".into(),
            title: "T".into(),
        }],
    );
    e.commands.lock().unwrap().clear();
    let out = e.engine.handle_text("pause").await.unwrap();
    let Outcome::Command { resolution, .. } = out else {
        panic!()
    };
    assert_eq!(
        resolution.action,
        Action::Transport {
            command: Transport::Pause
        }
    );
    assert_eq!(e.commands.lock().unwrap()[0].1, PageCommand::Pause);
    assert_eq!(said(&e)[0].0, "Paused.");
}

#[tokio::test]
async fn volume_and_whats_playing_are_answered_aloud() {
    let e = embedded(SET_VOLUME, true, None).await;
    e.hub.register("p", true);
    e.hub.play(
        "youtube",
        vec![mrmanatee_core::Track {
            id: "x".into(),
            title: "T".into(),
        }],
    );
    e.engine
        .handle_text("set the volume to thirty")
        .await
        .unwrap();
    assert!(e
        .commands
        .lock()
        .unwrap()
        .iter()
        .any(|(_, c)| *c == PageCommand::SetVolume { level: 30 }));
    assert_eq!(said(&e)[0].0, "Volume 30 percent.");

    let e = embedded(WHATS_PLAYING, true, None).await;
    e.hub.register("p", true);
    e.hub.play(
        "youtube",
        vec![mrmanatee_core::Track {
            id: "x".into(),
            title: "T".into(),
        }],
    );
    e.hub.report(
        "p",
        Report::State {
            state: PlayerState::Playing,
            index: 0,
            title: Some("Reported".into()),
            volume: None,
            muted: None,
        },
    );
    e.engine.handle_text("what is playing").await.unwrap();
    assert_eq!(said(&e)[0].0, "Now playing Reported.");
}

#[tokio::test]
async fn control_with_nothing_playing_says_so() {
    let e = embedded(PAUSE, true, None).await;
    e.engine.handle_text("pause").await.unwrap();
    assert_eq!(said(&e)[0].0, "Nothing is playing.");
}

#[tokio::test]
async fn the_terms_must_be_accepted_before_music_plays_in_the_page() {
    let e = embedded(PLAY_NIRVANA, true, None).await;
    let mut cfg = e.engine.config().clone();
    cfg.music.terms_accepted = false;
    cfg.music.youtube_api_key = Some("fixture-key".into());
    let engine = Engine::new(
        cfg,
        Platform::Desktop,
        Arc::new(RecordingLauncher::default()),
        Arc::new(|_| {}),
        false,
    )
    .unwrap()
    .with_player(e.hub.clone(), None);
    let out = engine.handle_text("play Nirvana").await.unwrap();
    let Outcome::Command { resolution, .. } = out else {
        panic!()
    };
    assert!(
        matches!(resolution.action, Action::Reply { ref text } if text.contains("accept the YouTube terms"))
    );
}

#[tokio::test]
async fn a_fresh_configuration_reports_the_missing_key_and_hands_off() {
    let e = embedded(PLAY_NIRVANA, false, None).await;
    let mut cfg = e.engine.config().clone();
    cfg.music.terms_accepted = false;
    cfg.music.youtube_api_key = None;
    let launcher = Arc::new(RecordingLauncher::default());
    let engine = Engine::new(
        cfg,
        Platform::Desktop,
        launcher.clone(),
        Arc::new(|_| {}),
        false,
    )
    .unwrap()
    .with_player(e.hub.clone(), None);
    let out = engine.handle_text("play Nirvana").await.unwrap();
    let Outcome::Command { resolution, .. } = out else {
        panic!()
    };
    assert!(matches!(resolution.action, Action::OpenUrl { .. }));
    let say = resolution.say.expect("the no-key notice is spoken");
    assert!(say.text.contains("No YouTube API key"), "{}", say.text);
    assert_eq!(say.tone, mrmanatee_core::Tone::Attention);
}

fn window(settled: bool) -> Window {
    Window {
        pcm: vec![0; 3200],
        end_ms: 6000,
        voiced_ms: 3000,
        settled,
    }
}

fn heard_count(r: &Rig) -> usize {
    r.events
        .lock()
        .unwrap()
        .iter()
        .filter(|e| matches!(e, EngineEvent::Heard { .. }))
        .count()
}

const NONE_INTENT: &str =
    r#"{"skill":"none","artist":null,"song":null,"album":null,"playlist":null,"query":null}"#;

#[tokio::test]
async fn a_window_with_the_phrase_in_the_middle_acts_on_the_words_after_the_last_occurrence() {
    let r = rig(
        "And then she told me the train was late. Mister Manatee, play Nirvana. We are going to take a break.",
        PLAY_NIRVANA,
        "Mr. Manatee",
        false,
    )
    .await;
    let v = r.engine.handle_window(&window(true)).await.unwrap();
    let Outcome::Command { resolution, .. } = v.outcome else {
        panic!("{:?}", v.outcome)
    };
    assert!(
        matches!(resolution.intent, Intent::Play(PlayRequest { artist: Some(ref a), .. }) if a == "Nirvana")
    );
    assert!(v.restart);
    assert_eq!(r.launcher.launched.lock().unwrap().len(), 1);
    assert_eq!(r.engine.stats().windows, 1);
}

#[tokio::test]
async fn a_window_that_may_end_inside_the_command_is_held_for_the_next_one() {
    let r = rig(
        "Mr. Manatee, play Nirvana.",
        PLAY_NIRVANA,
        "Mr. Manatee",
        false,
    )
    .await;
    let v = r.engine.handle_window(&window(false)).await.unwrap();
    assert!(matches!(v.outcome, Outcome::Held { .. }));
    assert!(v.followup && !v.restart);
    assert!(r.launcher.launched.lock().unwrap().is_empty());
    assert!(r.engine.tick_due());
    let v = r.engine.handle_window(&window(false)).await.unwrap();
    assert!(matches!(v.outcome, Outcome::Command { .. }));
    assert!(v.restart);
    assert_eq!(r.launcher.launched.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn singing_the_phrase_with_words_that_cannot_be_a_request_does_nothing_at_all() {
    let r = rig(
        "She sang about Mister Manatee swimming in the bay all summer long.",
        PLAY_NIRVANA,
        "Mr. Manatee",
        false,
    )
    .await;
    let v = r.engine.handle_window(&window(true)).await.unwrap();
    assert!(matches!(v.outcome, Outcome::Ignored { .. }));
    assert_eq!(heard_count(&r), 0);
    assert!(states(&r).is_empty());
    assert!(r.launcher.launched.lock().unwrap().is_empty());
}

#[tokio::test]
async fn singing_that_sounds_like_a_request_but_is_not_one_is_dropped_without_an_answer() {
    let r = rig(
        "And she cried Mister Manatee, play the game of love with me.",
        NONE_INTENT,
        "Mr. Manatee",
        false,
    )
    .await;
    let v = r.engine.handle_window(&window(true)).await.unwrap();
    assert!(matches!(v.outcome, Outcome::Ignored { .. }));
    assert!(r.launcher.launched.lock().unwrap().is_empty());
    assert!(!r
        .events
        .lock()
        .unwrap()
        .iter()
        .any(|e| matches!(e, EngineEvent::Say { .. })));
    assert_eq!(states(&r).last(), Some(&State::Idle));
}

#[tokio::test]
async fn windows_without_the_phrase_cost_a_transcription_and_nothing_else() {
    let r = rig("la la la, take me home", PLAY_NIRVANA, "Mr. Manatee", false).await;
    for _ in 0..3 {
        let v = r.engine.handle_window(&window(false)).await.unwrap();
        assert!(matches!(v.outcome, Outcome::Ignored { .. }));
    }
    assert_eq!(heard_count(&r), 0);
    assert!(states(&r).is_empty());
    let st = r.engine.stats();
    assert_eq!(st.windows, 3);
    assert!(st.audio_seconds > 0.0);
}

#[tokio::test]
async fn a_bare_phrase_in_a_window_keeps_the_player_lowered_until_a_command_or_the_timeout() {
    let r = rig(
        "la la la. Mister Manatee.",
        PLAY_NIRVANA,
        "Mr. Manatee",
        false,
    )
    .await;
    let v = r.engine.handle_window(&window(true)).await.unwrap();
    assert!(matches!(v.outcome, Outcome::WakeOnly { .. }));
    assert!(v.restart);
    assert_eq!(r.engine.state(), State::Listening);
    assert!(r.engine.tick_due());
    *r.engine.awake_until.lock().unwrap() = Some(Instant::now() - Duration::from_secs(1));
    r.engine.tick().await;
    assert_eq!(r.engine.state(), State::Idle);
}
