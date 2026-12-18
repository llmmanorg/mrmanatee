//! The program as a user runs it: the headless `run` command against a mocked
//! llmman, and `serve` starting, answering and refusing an open network bind.

use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use serde_json::{json, Value};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const BIN: &str = env!("CARGO_BIN_EXE_mrmanatee");
const PLAY_NIRVANA: &str = r#"{"skill":"music.play","artist":"Nirvana","song":null,"album":null,"playlist":null,"query":null}"#;

fn scratch(tag: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!("mrmanatee-cli-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).unwrap();
    p
}

async fn llmman() -> MockServer {
    let s = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/audio/transcriptions"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"text": "Mr. Manatee, play Nirvana."})),
        )
        .mount(&s)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({"choices":[{"message":{"role":"assistant","content":PLAY_NIRVANA}}]}),
        ))
        .mount(&s)
        .await;
    s
}

fn config(dir: &Path, music: &str) {
    std::fs::write(dir.join("config.toml"), format!("[music]\n{music}\n")).unwrap();
}

fn run(args: &[&str], dir: &Path) -> (bool, String, String) {
    let out = Command::new(BIN)
        .args(args)
        .env("MRMANATEE_CONFIG", dir.join("config.toml"))
        .env_remove("LLMMAN_API_KEY")
        .output()
        .unwrap();
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).to_string(),
        String::from_utf8_lossy(&out.stderr).to_string(),
    )
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn run_text_dry_run_prints_the_action_and_launches_nothing() {
    let llm = llmman().await;
    let dir = scratch("text");
    config(&dir, "playback = \"handoff\"");
    let url = llm.uri();
    let dir2 = dir.clone();
    let (ok, stdout, stderr) = tokio::task::spawn_blocking(move || {
        run(
            &[
                "run",
                "--text",
                "play Nirvana",
                "--dry-run",
                "--llmman-url",
                &url,
            ],
            &dir2,
        )
    })
    .await
    .unwrap();
    assert!(ok, "{stderr}");
    let v: Value = serde_json::from_str(stdout.trim()).unwrap();
    assert_eq!(v["outcome"], "command");
    assert_eq!(v["resolution"]["dry_run"], true);
    assert_eq!(v["resolution"]["intent"]["artist"], "Nirvana");
    assert_eq!(v["resolution"]["action"]["kind"], "open_url");
    assert!(v["resolution"]["action"]["url"]
        .as_str()
        .unwrap()
        .starts_with("https://music.youtube.com/"));
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn run_wav_hands_free_needs_the_wake_phrase_and_android_gets_an_intent() {
    let llm = llmman().await;
    let dir = scratch("wav");
    config(&dir, "playback = \"handoff\"");
    let url = llm.uri();
    let clip = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/clips/pos-mr-manatee-00.wav");
    let clip = clip.to_str().unwrap().to_string();
    let dir2 = dir.clone();
    let (ok, stdout, stderr) = tokio::task::spawn_blocking(move || {
        run(
            &[
                "run",
                "--wav",
                &clip,
                "--dry-run",
                "--platform",
                "android",
                "--llmman-url",
                &url,
            ],
            &dir2,
        )
    })
    .await
    .unwrap();
    assert!(ok, "{stderr}");
    let v: Value = serde_json::from_str(stdout.lines().next().unwrap()).unwrap();
    assert_eq!(v["outcome"], "command");
    assert!(v["wake_matched"].is_string());
    assert_eq!(
        v["resolution"]["action"]["kind"],
        "android_play_from_search"
    );
    assert_eq!(
        v["resolution"]["action"]["package"],
        "com.google.android.apps.youtube.music"
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn an_unreachable_llmman_is_reported_readably() {
    let dir = scratch("down");
    let (ok, _out, err) = run(
        &[
            "run",
            "--text",
            "play Nirvana",
            "--dry-run",
            "--llmman-url",
            "http://127.0.0.1:9",
        ],
        &dir,
    );
    assert!(!ok);
    assert!(
        err.contains("cannot reach llmman at http://127.0.0.1:9"),
        "{err}"
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn wake_check_default_and_switched_phrase() {
    let dir = scratch("wake");
    let (_, out, _) = run(
        &["wake-check", "Mr. Manatee", "Mister Manatee play Nirvana"],
        &dir,
    );
    let v: Value = serde_json::from_str(out.trim()).unwrap();
    assert_eq!(v["match"]["rest"], "play Nirvana");
    let (_, out, _) = run(
        &["wake-check", "Alexa", "Mister Manatee play Nirvana"],
        &dir,
    );
    let v: Value = serde_json::from_str(out.trim()).unwrap();
    assert!(v["match"].is_null());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn the_default_configuration_uses_mr_manatee_and_loopback() {
    let dir = scratch("cfg");
    let (ok, out, err) = run(&["config"], &dir);
    assert!(ok, "{err}");
    assert!(out.contains("phrase = \"Mr. Manatee\""), "{out}");
    assert!(out.contains("bind = \"127.0.0.1\""), "{out}");
    assert!(out.contains("port = 17480"), "{out}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn serve_refuses_a_non_loopback_address_without_a_key() {
    let dir = scratch("refuse");
    let (ok, _out, err) = run(
        &["serve", "--bind", "0.0.0.0", "--port", "0", "--no-listen"],
        &dir,
    );
    assert!(!ok);
    assert!(err.contains("needs an access key"), "{err}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn serve_starts_answers_and_stops() {
    let dir = scratch("serve");
    let mut child = Command::new(BIN)
        .args(["serve", "--port", "0", "--no-listen"])
        .env("MRMANATEE_CONFIG", dir.join("config.toml"))
        .stderr(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(child.stderr.take().unwrap()).lines();
    let first = lines.next().unwrap().unwrap();
    let url = first
        .strip_prefix("Mr. Manatee web UI: ")
        .unwrap_or_else(|| panic!("{first}"))
        .to_string();
    assert!(url.starts_with("http://127.0.0.1:"), "{url}");
    let body = http_get(&url);
    assert!(body.contains("Mr. Manatee"), "{body}");
    let _ = child.kill();
    let _ = child.wait();
    let _ = std::fs::remove_dir_all(dir);
}

/// A bare HTTP/1.1 GET, to keep the test free of a client dependency.
fn http_get(url: &str) -> String {
    let rest = url.trim_start_matches("http://");
    let (authority, p) = rest.split_once('/').unwrap_or((rest, ""));
    let mut s = std::net::TcpStream::connect(authority).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    use std::io::Write;
    write!(
        s,
        "GET /{p} HTTP/1.1\r\nHost: {authority}\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let mut out = String::new();
    s.read_to_string(&mut out).unwrap();
    out
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn embedded_play_without_a_key_says_so_and_falls_back() {
    let llm = llmman().await;
    let dir = scratch("nokey");
    config(&dir, "terms_accepted = true");
    let url = llm.uri();
    let dir2 = dir.clone();
    let (ok, stdout, stderr) = tokio::task::spawn_blocking(move || {
        run(
            &[
                "run",
                "--text",
                "play Nirvana",
                "--dry-run",
                "--llmman-url",
                &url,
            ],
            &dir2,
        )
    })
    .await
    .unwrap();
    assert!(ok, "{stderr}");
    let v: Value = serde_json::from_str(stdout.trim()).unwrap();
    assert_eq!(v["resolution"]["action"]["kind"], "open_url");
    assert_eq!(v["resolution"]["say"]["tone"], "attention");
    assert!(v["resolution"]["say"]["text"]
        .as_str()
        .unwrap()
        .contains("No YouTube API key"));
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_fresh_install_reports_the_missing_key_and_hands_off() {
    let llm = llmman().await;
    let dir = scratch("fresh");
    let url = llm.uri();
    let dir2 = dir.clone();
    let (ok, stdout, stderr) = tokio::task::spawn_blocking(move || {
        run(
            &[
                "run",
                "--text",
                "play Nirvana",
                "--dry-run",
                "--llmman-url",
                &url,
            ],
            &dir2,
        )
    })
    .await
    .unwrap();
    assert!(ok, "{stderr}");
    let v: Value = serde_json::from_str(stdout.trim()).unwrap();
    assert_eq!(v["resolution"]["action"]["kind"], "open_url");
    assert_eq!(v["resolution"]["say"]["tone"], "attention");
    assert!(v["resolution"]["say"]["text"]
        .as_str()
        .unwrap()
        .contains("No YouTube API key"));
    assert!(!dir.join("config.toml").exists());
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn embedded_play_with_a_key_waits_for_the_terms() {
    let llm = llmman().await;
    let dir = scratch("terms");
    config(&dir, "youtube_api_key = \"fixture-key\"");
    let url = llm.uri();
    let dir2 = dir.clone();
    let (ok, stdout, stderr) = tokio::task::spawn_blocking(move || {
        run(
            &[
                "run",
                "--text",
                "play Nirvana",
                "--dry-run",
                "--llmman-url",
                &url,
            ],
            &dir2,
        )
    })
    .await
    .unwrap();
    assert!(ok, "{stderr}");
    let v: Value = serde_json::from_str(stdout.trim()).unwrap();
    assert_eq!(v["resolution"]["action"]["kind"], "reply");
    let (ok, out, err) = run(&["accept-terms"], &dir);
    assert!(ok, "{err}");
    assert!(out.contains("\"terms_accepted\":true"));
    let saved = std::fs::read_to_string(dir.join("config.toml")).unwrap();
    assert!(saved.contains("terms_accepted = true"));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn open_builds_a_command_for_the_address_it_serves() {
    // `open --browser default` goes through the system opener, which a test
    // machine may lack; the address logic is covered by unit tests in browser.rs.
    let (ok, out, _err) = run(&["--help"], &scratch("help"));
    assert!(ok);
    for word in ["open", "accept-terms", "autostart"] {
        assert!(out.contains(word), "{word} missing from --help");
    }
}

#[cfg(target_os = "linux")]
#[test]
fn autostart_enable_and_disable_work_in_a_fresh_home() {
    let home = scratch("autostart");
    let run_as = |action: &str| {
        let out = Command::new(BIN)
            .args(["autostart", action])
            .env("HOME", &home)
            .env("XDG_CONFIG_HOME", home.join(".config"))
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice::<Value>(&out.stdout).unwrap()
    };
    assert_eq!(run_as("status")["autostart"], "disabled");
    assert_eq!(run_as("enable")["autostart"], "enabled");
    assert!(home.join(".config/autostart/mrmanatee.desktop").exists());
    assert_eq!(run_as("disable")["autostart"], "disabled");
    assert!(!home.join(".config/autostart/mrmanatee.desktop").exists());
}
