use super::*;
use mrmanatee_core::{Intent, LlmmanConfig, PlayRequest, WakeConfig};
use mrmanatee_music::RecordingLauncher;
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
