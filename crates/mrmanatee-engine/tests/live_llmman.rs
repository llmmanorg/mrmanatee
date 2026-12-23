//! Tests against a real llmman. They are `#[ignore]`d so a plain `cargo test`
//! reports them as ignored, never as passed. Run them with
//!
//!   MRMANATEE_TEST_LLMMAN_URL=http://127.0.0.1:17434 cargo test -p mrmanatee-engine --test live_llmman -- --ignored --nocapture
//!
//! Optional: MRMANATEE_TEST_API_KEY, MRMANATEE_TEST_SPEECH_MODEL,
//! MRMANATEE_TEST_CHAT_MODEL, MRMANATEE_MEASURE_OUT (a JSON file to write).

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use mrmanatee_audio::gate::{Gate, GateConfig};
use mrmanatee_audio::wav;
use mrmanatee_core::config::LlmmanConfig;
use mrmanatee_core::{Action, Config, Intent, IntentCatalog, Platform, WakeMatcher};
use mrmanatee_engine::{Engine, EventSink, Outcome};
use mrmanatee_llmman::LlmmanClient;
use mrmanatee_music::RecordingLauncher;
use serde_json::{json, Value};

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures")
}

fn llmman_config() -> LlmmanConfig {
    let url = std::env::var("MRMANATEE_TEST_LLMMAN_URL").unwrap_or_else(|_| {
        panic!("NOT RUN: these tests need a running llmman; set MRMANATEE_TEST_LLMMAN_URL")
    });
    let mut c = LlmmanConfig {
        base_url: url,
        api_key: std::env::var("MRMANATEE_TEST_API_KEY").ok(),
        ..LlmmanConfig::default()
    };
    if let Ok(m) = std::env::var("MRMANATEE_TEST_SPEECH_MODEL") {
        c.speech_model = m;
    }
    if let Ok(m) = std::env::var("MRMANATEE_TEST_CHAT_MODEL") {
        c.chat_model = m;
    }
    c
}

fn read_manifest() -> Vec<Value> {
    let text = std::fs::read_to_string(fixtures().join("clips/manifest.json")).unwrap();
    serde_json::from_str::<Value>(&text).unwrap()["clips"]
        .as_array()
        .unwrap()
        .clone()
}

fn write_measure(key: &str, value: Value) {
    if let Ok(path) = std::env::var("MRMANATEE_MEASURE_OUT") {
        let mut all: Value = std::fs::read_to_string(&path)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_else(|| json!({}));
        all[key] = value;
        std::fs::write(path, serde_json::to_string_pretty(&all).unwrap()).unwrap();
    }
}

#[tokio::test]
#[ignore = "needs a running llmman: set MRMANATEE_TEST_LLMMAN_URL"]
async fn spoken_mr_manatee_play_nirvana_resolves_to_a_nirvana_search() {
    // This test covers the hand-off path; the embedded path is covered by the
    // browser checks.
    let cfg = Config {
        llmman: llmman_config(),
        music: mrmanatee_core::MusicConfig {
            playback: mrmanatee_core::PlaybackMode::Handoff,
            ..Default::default()
        },
        ..Config::default()
    };
    let launcher = Arc::new(RecordingLauncher::default());
    let sink: EventSink = Arc::new(|_| {});
    let engine = Engine::new(cfg, Platform::Desktop, launcher.clone(), sink, true).unwrap();

    let bytes = std::fs::read(fixtures().join("clips/pos-mr-manatee-00.wav")).unwrap();
    let pcm = wav::decode_to_16k(&bytes).unwrap();
    let mut gate = Gate::new(GateConfig::default());
    let mut utterances = gate.push(&pcm);
    utterances.extend(gate.push(&vec![0; 16_000]));
    assert_eq!(
        utterances.len(),
        1,
        "the gate should cut exactly one utterance"
    );

    let started = Instant::now();
    let out = engine.handle_utterance(&utterances[0]).await.unwrap();
    println!(
        "round trip (transcribe + interpret): {} ms",
        started.elapsed().as_millis()
    );
    let Outcome::Command {
        transcript,
        resolution,
        wake_matched,
        ..
    } = out
    else {
        panic!("expected a command, got {out:?}")
    };
    println!("transcript: {transcript:?}; wake matched: {wake_matched:?}");
    assert!(wake_matched.is_some());
    match &resolution.intent {
        Intent::Play(p) => assert_eq!(
            p.artist.as_deref().map(str::to_lowercase),
            Some("nirvana".into())
        ),
        other => panic!("{other:?}"),
    }
    assert_eq!(
        resolution.action,
        Action::OpenUrl {
            url: "https://music.youtube.com/search?q=Nirvana".into()
        }
    );
}

#[tokio::test]
#[ignore = "needs a running llmman: set MRMANATEE_TEST_LLMMAN_URL"]
async fn wake_phrase_measurements() {
    let client = LlmmanClient::new(&llmman_config()).unwrap();
    let manifest = read_manifest();
    let mut transcripts: Vec<(Value, String, u128)> = vec![];
    for clip in &manifest {
        let bytes = std::fs::read(
            fixtures()
                .join("clips")
                .join(clip["file"].as_str().unwrap()),
        )
        .unwrap();
        let t = Instant::now();
        let text = client.transcribe(bytes).await.unwrap();
        transcripts.push((clip.clone(), text, t.elapsed().as_millis()));
    }
    let wer = |reference: &str, hyp: &str| -> (usize, usize) {
        let norm = |t: &str| -> Vec<String> {
            t.split_whitespace()
                .map(|w| {
                    w.chars()
                        .filter(|c| c.is_alphanumeric())
                        .collect::<String>()
                        .to_lowercase()
                })
                .filter(|w| !w.is_empty())
                .map(|w| if w == "mr" { "mister".to_string() } else { w })
                .collect()
        };
        let (r, h) = (norm(reference), norm(hyp));
        let errors =
            strsim::generic_levenshtein::<Vec<String>, Vec<String>, &String, &String>(&r, &h);
        (errors, r.len())
    };
    let (errs, words) = transcripts.iter().fold((0, 0), |a, t| {
        let (e, n) = wer(t.0["text"].as_str().unwrap(), &t.1);
        (a.0 + e, a.1 + n)
    });
    println!(
        "word error rate on {} clips: {errs}/{words} = {:.1}%",
        transcripts.len(),
        100.0 * errs as f64 / words as f64
    );
    let mean_ms = transcripts.iter().map(|t| t.2).sum::<u128>() / transcripts.len() as u128;

    let mut report = vec![];
    for (slug, phrase) in [
        ("mr-manatee", "Mr. Manatee"),
        ("alexa", "Alexa"),
        ("sunny-lagoon", "Sunny Lagoon"),
    ] {
        let m = WakeMatcher::new(phrase).unwrap();
        let (mut tp, mut fnn, mut fp, mut tn) = (0, 0, 0, 0);
        let mut misses = vec![];
        for (clip, text, _) in &transcripts {
            let should = clip["kind"] == "positive" && clip["phrase_slug"] == slug;
            let woke = m.find(text).is_some();
            match (should, woke) {
                (true, true) => tp += 1,
                (true, false) => {
                    fnn += 1;
                    misses.push(format!("missed: {text:?}"));
                }
                (false, true) => {
                    fp += 1;
                    misses.push(format!("false wake: {text:?}"));
                }
                (false, false) => tn += 1,
            }
        }
        println!(
            "{phrase:14} woke on {tp}/{} spoken, false wakes {fp}/{} others; {misses:?}",
            tp + fnn,
            fp + tn
        );
        report.push(json!({"phrase": phrase, "true_wakes": tp, "positives": tp + fnn, "false_wakes": fp, "negatives": fp + tn, "details": misses}));
        assert!(
            tp * 10 >= (tp + fnn) * 7,
            "{phrase}: fewer than 70% of spoken phrases woke the app"
        );
        assert!(fp * 10 <= (fp + tn), "{phrase}: more than 10% false wakes");
    }
    println!(
        "mean transcription time per clip: {mean_ms} ms over {} clips",
        transcripts.len()
    );
    write_measure(
        "wake",
        json!({"clips": transcripts.len(), "mean_transcribe_ms": mean_ms, "word_errors": errs, "reference_words": words, "phrases": report,
               "transcripts": transcripts.iter().map(|t| json!({"file": t.0["file"], "text": t.1})).collect::<Vec<_>>()}),
    );
}

#[tokio::test]
#[ignore = "needs a running llmman: set MRMANATEE_TEST_LLMMAN_URL"]
async fn intent_accuracy() {
    let cfg = llmman_config();
    let client = LlmmanClient::new(&cfg).unwrap();
    let catalog = IntentCatalog::default();
    let data: Value =
        serde_json::from_str(&std::fs::read_to_string(fixtures().join("intents.json")).unwrap())
            .unwrap();
    let norm = |s: Option<&str>| s.map(|s| s.to_lowercase());
    // Warm-up: the first request loads the model.
    let _ = client.interpret(&catalog, "play Nirvana").await.unwrap();
    let (mut ok, mut total, mut times) = (0, 0, vec![]);
    let mut wrong = vec![];
    for case in data["cases"].as_array().unwrap() {
        let said = case["said"].as_str().unwrap();
        let t = Instant::now();
        let got = client.interpret(&catalog, said).await.unwrap();
        times.push(t.elapsed().as_millis());
        total += 1;
        let good = match (&got, case["skill"].as_str().unwrap()) {
            (Intent::Play(p), "music.play") => {
                let want = |k: &str| case.get(k).and_then(Value::as_str).map(str::to_lowercase);
                norm(p.artist.as_deref()) == want("artist")
                    && norm(p.song.as_deref()) == want("song")
                    && norm(p.album.as_deref()) == want("album")
                    && norm(p.playlist.as_deref()) == want("playlist")
                    && match want("query") {
                        Some(q) => norm(p.query.as_deref())
                            .is_some_and(|g| g.contains(&q) || q.contains(&g)),
                        None => true,
                    }
            }
            (Intent::Control(t), "playback.control") => {
                let name = case["command"].as_str().unwrap();
                let level = case.get("level").and_then(Value::as_u64).map(|l| l as u8);
                let want = match mrmanatee_core::Transport::from_name(name).unwrap() {
                    mrmanatee_core::Transport::SetVolume { .. } => {
                        mrmanatee_core::Transport::SetVolume { level }
                    }
                    other => other,
                };
                *t == want
            }
            (Intent::Unsupported { .. }, "none") => true,
            _ => false,
        };
        if good {
            ok += 1;
        } else {
            wrong.push(format!("{said:?} -> {got:?}"));
        }
    }
    times.sort();
    let median = times[times.len() / 2];
    println!(
        "{}: {ok}/{total} correct, median {median} ms, max {} ms",
        cfg.chat_model,
        times.last().unwrap()
    );
    for w in &wrong {
        println!("  wrong: {w}");
    }
    write_measure(
        &format!("intent {}", cfg.chat_model),
        json!({"correct": ok, "total": total, "median_ms": median, "max_ms": times.last(), "wrong": wrong}),
    );
    assert!(ok * 10 >= total * 7, "fewer than 70% correct");
}
