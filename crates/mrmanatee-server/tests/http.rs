//! The HTTP side against a real server on a free port and a mocked llmman:
//! the web UI is served, the JSON API works, a bind that is not loopback
//! needs a key, and cross-site or wrong-Host requests are refused.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use mrmanatee_core::{Action, Config, LlmmanConfig, Platform, ServerConfig};
use mrmanatee_music::RecordingLauncher;
use mrmanatee_server::{start, App, AppOptions, RunningServer};
use serde_json::{json, Value};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const PLAY_NIRVANA: &str = r#"{"skill":"music.play","artist":"Nirvana","song":null,"album":null,"playlist":null,"query":null}"#;

struct Rig {
    server: RunningServer,
    app: Arc<App>,
    launcher: Arc<RecordingLauncher>,
    base: String,
    cfg_path: PathBuf,
    _llmman: MockServer,
    _dir: TempDir,
}

struct TempDir(PathBuf);
impl TempDir {
    fn new(tag: &str) -> TempDir {
        let p = std::env::temp_dir().join(format!(
            "mrmanatee-{tag}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        TempDir(p)
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

async fn llmman(transcript: &str) -> MockServer {
    let s = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/audio/transcriptions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"text": transcript})))
        .mount(&s)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({"choices":[{"message":{"role":"assistant","content":PLAY_NIRVANA}}]}),
        ))
        .mount(&s)
        .await;
    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"data":[{"id":"model-a"},{"id":"model-b"}]})),
        )
        .mount(&s)
        .await;
    s
}

async fn rig_with(server_cfg: ServerConfig, feed: Option<PathBuf>, transcript: &str) -> Rig {
    let dir = TempDir::new("http");
    let llm = llmman(transcript).await;
    let cfg = Config {
        llmman: LlmmanConfig {
            base_url: llm.uri(),
            api_key: Some("llm-secret-value".into()),
            ..LlmmanConfig::default()
        },
        music: mrmanatee_core::MusicConfig {
            youtube_api_key: Some("yt-secret-value".into()),
            playback: mrmanatee_core::PlaybackMode::Handoff,
            ..Default::default()
        },
        server: server_cfg.clone(),
        ..Config::default()
    };
    let launcher = Arc::new(RecordingLauncher::default());
    let cfg_path = dir.0.join("config.toml");
    let mut opts = AppOptions::new(cfg_path.clone(), Platform::Desktop, launcher.clone());
    opts.feed_dir = feed;
    let app = App::new(opts, cfg).unwrap();
    let server = start(app.clone(), server_cfg).await.unwrap();
    let base = format!("http://127.0.0.1:{}", server.addr.port());
    Rig {
        server,
        app,
        launcher,
        base,
        cfg_path,
        _llmman: llm,
        _dir: dir,
    }
}

async fn rig() -> Rig {
    rig_with(
        ServerConfig {
            port: 0,
            ..ServerConfig::default()
        },
        None,
        "",
    )
    .await
}

fn client() -> reqwest::Client {
    reqwest::Client::builder().no_proxy().build().unwrap()
}

#[tokio::test]
async fn the_web_ui_is_served() {
    let r = rig().await;
    let c = client();
    let page = c.get(format!("{}/", r.base)).send().await.unwrap();
    assert_eq!(page.status(), 200);
    assert!(page.headers()["content-type"]
        .to_str()
        .unwrap()
        .starts_with("text/html"));
    let csp = page.headers()["content-security-policy"]
        .to_str()
        .unwrap()
        .to_string();
    assert!(csp.contains("frame-ancestors 'none'"));
    // Scripts and frames only from this page and the player's documented origin.
    assert!(
        csp.contains("script-src 'self' https://www.youtube.com;"),
        "{csp}"
    );
    assert!(csp.contains("frame-src https://www.youtube.com;"), "{csp}");
    assert!(!csp.contains('*'), "{csp}");
    assert!(!csp.contains("music.youtube.com"));
    assert!(!csp.contains("unsafe-inline"));
    // The embedded player needs the Referer: it must not be suppressed.
    assert_eq!(
        page.headers()["referrer-policy"],
        "strict-origin-when-cross-origin"
    );
    let html = page.text().await.unwrap();
    assert!(html.contains("<title>Mr. Manatee</title>"));
    for asset in [
        "/app.js",
        "/player.js",
        "/providers/youtube.js",
        "/style.css",
        "/manatee.svg",
    ] {
        let a = c.get(format!("{}{asset}", r.base)).send().await.unwrap();
        assert_eq!(a.status(), 200, "{asset}");
    }
    assert_eq!(
        c.get(format!("{}/nope", r.base))
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    r.server.stop().await;
}

#[tokio::test]
async fn the_json_api_works_and_never_returns_secrets() {
    let r = rig().await;
    let c = client();
    let snap: Value = c
        .get(format!("{}/api/snapshot", r.base))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(snap["wake_phrase"], "Mr. Manatee");
    assert_eq!(snap["state"]["state"], "idle");
    assert_eq!(snap["secrets"]["llmman_api_key"], true);
    assert_eq!(snap["secrets"]["youtube_api_key"], true);
    assert_eq!(snap["secrets"]["access_key"], false);
    let text = snap.to_string();
    assert!(!text.contains("llm-secret-value") && !text.contains("yt-secret-value"));

    let out: Value = c
        .post(format!("{}/api/command", r.base))
        .json(&json!({"text": "play Nirvana"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(out["outcome"], "command");
    assert_eq!(out["resolution"]["intent"]["artist"], "Nirvana");
    let launched = r.launcher.launched.lock().unwrap().clone();
    assert!(
        matches!(launched.as_slice(), [Action::OpenUrl { url }] if url.starts_with("https://music.youtube.com/"))
    );

    let events: Value = c
        .get(format!("{}/api/events?after=0", r.base))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let states: Vec<String> = events["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["type"] == "state")
        .map(|e| e["state"]["state"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(states, ["interpreting", "handing_off", "idle"]);

    let models: Value = c
        .post(format!("{}/api/llmman/check", r.base))
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(models["models"], json!(["model-a", "model-b"]));

    let bad = c
        .post(format!("{}/api/command", r.base))
        .json(&json!({"text": "  "}))
        .send()
        .await
        .unwrap();
    assert_eq!(bad.status(), 400);
    r.server.stop().await;
}

#[tokio::test]
async fn long_poll_returns_when_an_event_arrives() {
    let r = rig().await;
    let c = client();
    let url = format!("{}/api/events?after=0&wait=10", r.base);
    let waiter = tokio::spawn({
        let c = c.clone();
        async move {
            c.get(url)
                .send()
                .await
                .unwrap()
                .json::<Value>()
                .await
                .unwrap()
        }
    });
    tokio::time::sleep(Duration::from_millis(200)).await;
    r.app.handle_text("play Nirvana").await.unwrap();
    let v = tokio::time::timeout(Duration::from_secs(5), waiter)
        .await
        .unwrap()
        .unwrap();
    assert!(!v["events"].as_array().unwrap().is_empty());
    r.server.stop().await;
}

#[tokio::test]
async fn settings_change_the_wake_phrase_and_persist() {
    let r = rig().await;
    let c = client();
    let put = |body: Value| {
        let c = c.clone();
        let url = format!("{}/api/settings", r.base);
        async move { c.put(url).json(&body).send().await.unwrap() }
    };
    let resp = put(json!({"wake": {"phrase": "Alexa"}})).await;
    assert_eq!(resp.status(), 200);
    let snap: Value = resp.json().await.unwrap();
    assert_eq!(snap["wake_phrase"], "Alexa");
    // secrets that were not sent stay
    assert_eq!(snap["secrets"]["llmman_api_key"], true);
    let saved = Config::load(&r.cfg_path).unwrap();
    assert_eq!(saved.wake.phrase, "Alexa");
    assert_eq!(saved.llmman.api_key.as_deref(), Some("llm-secret-value"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&r.cfg_path).unwrap().permissions().mode();
        assert_eq!(
            mode & 0o077,
            0,
            "the config file holds keys and must be private"
        );
    }
    // an empty string clears a secret
    let snap: Value = put(json!({"music": {"youtube_api_key": ""}}))
        .await
        .json()
        .await
        .unwrap();
    assert_eq!(snap["secrets"]["youtube_api_key"], false);
    // a bad phrase is refused and nothing changes
    let bad = put(json!({"wake": {"phrase": "a"}})).await;
    assert_eq!(bad.status(), 400);
    assert_eq!(r.app.snapshot().wake_phrase, "Alexa");
    // a server section that could not start is refused
    let bad = put(json!({"server": {"bind": "0.0.0.0"}})).await;
    assert_eq!(bad.status(), 400);
    assert_eq!(Config::load(&r.cfg_path).unwrap().server.bind, "127.0.0.1");
    r.server.stop().await;
}

#[tokio::test]
async fn a_bind_that_is_not_loopback_needs_an_access_key() {
    let dir = TempDir::new("bind");
    let launcher = Arc::new(RecordingLauncher::default());
    let cfg = Config::default();
    let opts = AppOptions::new(dir.0.join("c.toml"), Platform::Desktop, launcher);
    let app = App::new(opts, cfg).unwrap();
    for bind in ["0.0.0.0", "::", "192.168.1.20"] {
        let refused = start(
            app.clone(),
            ServerConfig {
                bind: bind.into(),
                port: 0,
                ..ServerConfig::default()
            },
        )
        .await;
        let err = refused.err().expect("must refuse").to_string();
        assert!(err.contains("access key"), "{bind}: {err}");
    }
    let ok = start(
        app,
        ServerConfig {
            bind: "0.0.0.0".into(),
            port: 0,
            access_key: Some("k".into()),
            ..ServerConfig::default()
        },
    )
    .await
    .unwrap();
    ok.stop().await;
}

#[tokio::test]
async fn the_access_key_is_required_on_every_api_request() {
    let r = rig_with(
        ServerConfig {
            port: 0,
            access_key: Some("open-sesame".into()),
            ..ServerConfig::default()
        },
        None,
        "",
    )
    .await;
    let c = client();
    // the page itself is only files: it loads so that it can ask for the key
    assert_eq!(
        c.get(format!("{}/", r.base)).send().await.unwrap().status(),
        200
    );
    for (m, p) in [
        ("GET", "/api/snapshot"),
        ("GET", "/api/events"),
        ("POST", "/api/command"),
        ("PUT", "/api/settings"),
        ("POST", "/api/listening"),
        ("POST", "/api/ptt/start"),
        ("POST", "/api/page/register"),
        ("POST", "/api/page/claim"),
        ("POST", "/api/player/report"),
        ("GET", "/api/say/1.wav"),
        ("GET", "/api/earcon/info.wav"),
    ] {
        let req = c
            .request(m.parse().unwrap(), format!("{}{p}", r.base))
            .header("content-type", "application/json")
            .body("{}");
        let resp = req.send().await.unwrap();
        assert_eq!(resp.status(), 401, "{m} {p}");
        assert!(resp.headers().contains_key("www-authenticate"));
    }
    let wrong = c
        .get(format!("{}/api/snapshot", r.base))
        .bearer_auth("nope")
        .send()
        .await
        .unwrap();
    assert_eq!(wrong.status(), 401);
    let right = c
        .get(format!("{}/api/snapshot", r.base))
        .bearer_auth("open-sesame")
        .send()
        .await
        .unwrap();
    assert_eq!(right.status(), 200);
    let snap: Value = right.json().await.unwrap();
    assert_eq!(snap["secrets"]["access_key"], true);
    assert!(!snap.to_string().contains("open-sesame"));
    let header = c
        .get(format!("{}/api/snapshot", r.base))
        .header("x-api-key", "open-sesame")
        .send()
        .await
        .unwrap();
    assert_eq!(header.status(), 200);
    assert!(r.launcher.launched.lock().unwrap().is_empty());
    r.server.stop().await;
}

#[tokio::test]
async fn cross_site_and_wrong_host_requests_are_refused() {
    let r = rig().await;
    let c = client();
    let url = format!("{}/api/command", r.base);
    let body = json!({"text": "play Nirvana"});

    // another site's page: the browser sends its Origin
    for origin in [
        "https://evil.example",
        "http://localhost:3000",
        "null",
        "http://127.0.0.1:1",
    ] {
        let resp = c
            .post(&url)
            .header("origin", origin)
            .json(&body)
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 403, "origin {origin}");
    }
    // Fetch Metadata says the same without an Origin
    for site in ["cross-site", "same-site"] {
        let resp = c
            .get(format!("{}/api/snapshot", r.base))
            .header("sec-fetch-site", site)
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 403, "sec-fetch-site {site}");
    }
    // DNS rebinding: the name resolves to 127.0.0.1 but the Host is the attacker's
    for host in [
        "evil.example",
        "evil.example:17480",
        "127.0.0.1.evil.example",
    ] {
        let resp = c
            .get(format!("{}/api/snapshot", r.base))
            .header("host", host)
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 403, "host {host}");
        let page = c
            .get(format!("{}/", r.base))
            .header("host", host)
            .send()
            .await
            .unwrap();
        assert_eq!(page.status(), 403, "page, host {host}");
    }
    // a form post cannot set a JSON content type
    let resp = c
        .post(&url)
        .header("content-type", "text/plain")
        .body(r#"{"text":"play Nirvana"}"#)
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 415);
    let resp = c
        .post(&url)
        .header("content-type", "application/x-www-form-urlencoded")
        .body("text=play+Nirvana")
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 415);
    // no CORS headers are ever sent, so a browser never lets another page read a reply
    let ok = c
        .get(format!("{}/api/snapshot", r.base))
        .send()
        .await
        .unwrap();
    assert!(!ok
        .headers()
        .keys()
        .any(|k| k.as_str().starts_with("access-control-")));
    // the same origin and a plain request still work
    let same = c
        .post(&url)
        .header("origin", r.base.clone())
        .json(&body)
        .send()
        .await
        .unwrap();
    assert_eq!(same.status(), 200);
    // nothing was launched by the refused requests
    assert_eq!(r.launcher.launched.lock().unwrap().len(), 1);
    r.server.stop().await;
}

#[tokio::test]
async fn allowed_origins_and_hosts_can_be_added() {
    let r = rig_with(
        ServerConfig {
            port: 0,
            allowed_hosts: vec!["box.lan".into()],
            allowed_origins: vec!["http://box.lan:*".into()],
            ..ServerConfig::default()
        },
        None,
        "",
    )
    .await;
    let c = client();
    let resp = c
        .get(format!("{}/api/snapshot", r.base))
        .header("host", "box.lan:17480")
        .header("origin", "http://box.lan:17480")
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    r.server.stop().await;
}

fn feed_with(clip: &str) -> TempDir {
    let d = TempDir::new("feed");
    let src = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/clips")
        .join(clip);
    std::fs::copy(src, d.0.join("clip.wav")).unwrap();
    d
}

async fn wait_for_launch(r: &Rig, secs: u64) -> bool {
    for _ in 0..secs * 10 {
        if !r.launcher.launched.lock().unwrap().is_empty() {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    false
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hands_free_listening_from_the_audio_feed_plays_without_a_browser() {
    let feed = feed_with("pos-mr-manatee-00.wav");
    let r = rig_with(
        ServerConfig {
            port: 0,
            ..ServerConfig::default()
        },
        Some(feed.0.clone()),
        "Mr. Manatee, play Nirvana.",
    )
    .await;
    assert!(!r.app.mic_live());
    r.app.start_if_configured(None);
    assert!(
        r.app.mic_live(),
        "listening starts with the program by default"
    );
    assert!(wait_for_launch(&r, 20).await, "no hand-off happened");
    r.app.shutdown();
    assert!(!r.app.mic_live());
    r.server.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hands_free_ignores_speech_without_the_wake_phrase() {
    let feed = feed_with("pos-mr-manatee-00.wav");
    let r = rig_with(
        ServerConfig {
            port: 0,
            ..ServerConfig::default()
        },
        Some(feed.0.clone()),
        "play Nirvana please",
    )
    .await;
    r.app.set_listening(true).unwrap();
    tokio::time::sleep(Duration::from_secs(8)).await;
    assert!(r.launcher.launched.lock().unwrap().is_empty());
    r.app.shutdown();
    r.server.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn push_to_talk_needs_no_wake_phrase_and_releases_the_microphone() {
    let feed = feed_with("pos-mr-manatee-00.wav");
    let r = rig_with(
        ServerConfig {
            port: 0,
            ..ServerConfig::default()
        },
        Some(feed.0.clone()),
        "play Nirvana",
    )
    .await;
    let c = client();
    let resp = c
        .post(format!("{}/api/ptt/start", r.base))
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    assert!(r.app.mic_live());
    assert!(wait_for_launch(&r, 20).await, "no hand-off happened");
    for _ in 0..50 {
        if !r.app.mic_live() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(
        !r.app.mic_live(),
        "the one-shot listener must end and release the microphone"
    );
    r.server.stop().await;
}

async fn post(c: &reqwest::Client, base: &str, path: &str, body: Value) -> Value {
    c.post(format!("{base}{path}"))
        .json(&body)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap()
}

#[tokio::test]
async fn the_first_page_is_the_active_player_and_others_can_take_over() {
    let r = rig().await;
    let c = client();
    let a = post(
        &c,
        &r.base,
        "/api/page/register",
        json!({"page":"page-a","visible":true}),
    )
    .await;
    assert_eq!(a["active"], true);
    let b = post(
        &c,
        &r.base,
        "/api/page/register",
        json!({"page":"page-b","visible":true}),
    )
    .await;
    assert_eq!(b["active"], false);
    let snap: Value = c
        .get(format!("{}/api/snapshot", r.base))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(snap["player"]["active"], "page-a");
    assert_eq!(snap["player"]["pages"].as_array().unwrap().len(), 2);
    let claim = post(&c, &r.base, "/api/page/claim", json!({"page":"page-b"})).await;
    assert_eq!(claim["active"], true);
    let snap: Value = c
        .get(format!("{}/api/snapshot", r.base))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(snap["player"]["active"], "page-b");
    // A page that is not registered cannot claim.
    let nope = c
        .post(format!("{}/api/page/claim", r.base))
        .json(&json!({"page":"ghost"}))
        .send()
        .await
        .unwrap();
    assert_eq!(nope.status(), 404);
    r.server.stop().await;
}

#[tokio::test]
async fn only_the_active_page_can_report_and_reports_reach_the_snapshot() {
    let r = rig().await;
    let c = client();
    post(&c, &r.base, "/api/page/register", json!({"page":"a"})).await;
    post(&c, &r.base, "/api/page/register", json!({"page":"b"})).await;
    let report = json!({"kind":"state","state":"playing","index":0,"title":"Fixture title","volume":55,"muted":false});
    let from_b = post(
        &c,
        &r.base,
        "/api/player/report",
        json!({"page":"b","report":report}),
    )
    .await;
    assert_eq!(from_b["accepted"], false);
    let from_a = post(
        &c,
        &r.base,
        "/api/player/report",
        json!({"page":"a","report":report}),
    )
    .await;
    assert_eq!(from_a["accepted"], true);
    let snap: Value = c
        .get(format!("{}/api/snapshot", r.base))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(snap["player"]["state"], "playing");
    assert_eq!(snap["player"]["title"], "Fixture title");
    assert_eq!(snap["player"]["volume"], 55);
    let bad = c
        .post(format!("{}/api/player/report", r.base))
        .json(&json!({"page":"a","report":{"kind":"nonsense"}}))
        .send()
        .await
        .unwrap();
    assert_eq!(bad.status(), 400);
    let no_id = c
        .post(format!("{}/api/page/register", r.base))
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(no_id.status(), 400);
    r.server.stop().await;
}

#[tokio::test]
async fn page_commands_travel_in_the_event_log_addressed_to_the_active_page() {
    let r = rig().await;
    let c = client();
    post(&c, &r.base, "/api/page/register", json!({"page":"a"})).await;
    r.app.hub().play(
        "youtube",
        vec![mrmanatee_core::Track {
            id: "FIX".into(),
            title: "Fixture".into(),
        }],
    );
    let ev: Value = c
        .get(format!("{}/api/events?after=0", r.base))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let cmds: Vec<&Value> = ev["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["type"] == "page_command")
        .collect();
    assert_eq!(cmds.len(), 1);
    assert_eq!(cmds[0]["target"], "a");
    assert_eq!(cmds[0]["cmd"]["cmd"], "load");
    assert_eq!(cmds[0]["cmd"]["tracks"][0]["id"], "FIX");
    r.server.stop().await;
}

#[tokio::test]
async fn earcons_are_served_as_distinct_wav_files_and_unknown_replies_are_404() {
    let r = rig().await;
    let c = client();
    let mut bodies = Vec::new();
    for tone in ["info", "error", "attention"] {
        let resp = c
            .get(format!("{}/api/earcon/{tone}.wav", r.base))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 200);
        assert_eq!(resp.headers()["content-type"], "audio/wav");
        let b = resp.bytes().await.unwrap();
        assert_eq!(&b[..4], b"RIFF");
        bodies.push(b);
    }
    assert!(bodies[0] != bodies[1] && bodies[1] != bodies[2]);
    assert_eq!(
        c.get(format!("{}/api/earcon/other.wav", r.base))
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    assert_eq!(
        c.get(format!("{}/api/say/99.wav", r.base))
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    r.server.stop().await;
}

#[tokio::test]
async fn the_new_player_routes_need_the_access_key_and_refuse_cross_site_use() {
    let r = rig_with(
        ServerConfig {
            port: 0,
            access_key: Some("open-sesame".into()),
            ..ServerConfig::default()
        },
        None,
        "",
    )
    .await;
    let c = client();
    for p in [
        "/api/page/register",
        "/api/page/heartbeat",
        "/api/page/claim",
        "/api/player/report",
    ] {
        let resp = c
            .post(format!("{}{p}", r.base))
            .json(&json!({"page":"a"}))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 401, "{p}");
    }
    assert_eq!(
        c.get(format!("{}/api/earcon/info.wav", r.base))
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    let cross = c
        .post(format!("{}/api/page/register", r.base))
        .bearer_auth("open-sesame")
        .header("origin", "http://evil.example")
        .json(&json!({"page":"a"}))
        .send()
        .await
        .unwrap();
    assert_eq!(cross.status(), 403);
    let ok = c
        .post(format!("{}/api/page/register", r.base))
        .bearer_auth("open-sesame")
        .json(&json!({"page":"a"}))
        .send()
        .await
        .unwrap();
    assert_eq!(ok.status(), 200);
    r.server.stop().await;
}
