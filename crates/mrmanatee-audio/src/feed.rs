//! A stand-in for the microphone that reads WAV files. A directory is
//! watched; each `*.wav` placed in it is played into the pipeline at real
//! time speed, then renamed to `*.wav.played`. Between clips the feed emits
//! silence, so the stream looks like a live microphone to everything behind
//! it. Used by the demo, the screenshots and headless runs.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender};
use std::time::{Duration, Instant};

use mrmanatee_core::{Error, Result};

use crate::wav::decode_to_16k;

pub const CHUNK: usize = 320; // 20 ms at 16 kHz

fn next_clip(dir: &Path) -> Option<PathBuf> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "wav"))
        .collect();
    files.sort();
    files.into_iter().next()
}

fn pace(start: Instant, chunks_sent: u64) {
    let due = start + Duration::from_millis(chunks_sent * 20);
    if let Some(wait) = due.checked_duration_since(Instant::now()) {
        std::thread::sleep(wait);
    }
}

/// Starts the feed thread. The thread ends when the receiver is dropped.
pub fn spawn_dir_feed(dir: &Path) -> Result<Receiver<Vec<i16>>> {
    std::fs::create_dir_all(dir).map_err(|e| Error::Audio(format!("{}: {e}", dir.display())))?;
    let dir = dir.to_path_buf();
    let (tx, rx) = sync_channel::<Vec<i16>>(64);
    std::thread::Builder::new()
        .name("audio-feed".into())
        .spawn(move || run(dir, tx))
        .map_err(|e| Error::Audio(e.to_string()))?;
    Ok(rx)
}

fn run(dir: PathBuf, tx: SyncSender<Vec<i16>>) {
    let start = Instant::now();
    let mut sent: u64 = 0;
    let silence = vec![0i16; CHUNK];
    loop {
        let clip = next_clip(&dir).and_then(|p| {
            let bytes = std::fs::read(&p).ok()?;
            let mut played = p.clone().into_os_string();
            played.push(".played");
            let _ = std::fs::rename(&p, &played);
            decode_to_16k(&bytes).ok()
        });
        let mut samples = clip.unwrap_or_default();
        if samples.is_empty() {
            samples = silence.clone();
        } else {
            samples.extend(std::iter::repeat_n(0i16, 16_000));
        }
        for chunk in samples.chunks(CHUNK) {
            let mut c = chunk.to_vec();
            c.resize(CHUNK, 0);
            pace(start, sent);
            sent += 1;
            if tx.send(c).is_err() {
                return;
            }
        }
    }
}
