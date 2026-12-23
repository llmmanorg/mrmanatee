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

/// A file written to the folder is taken only when it has not changed for
/// this long, so a clip that is still being copied in is never read half way.
const SETTLE: Duration = Duration::from_millis(250);

fn settled(path: &Path) -> bool {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .map(|t| t.elapsed().unwrap_or_default() >= SETTLE)
        .unwrap_or(false)
}

fn next_clip(dir: &Path) -> Option<PathBuf> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "wav") && settled(p))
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
            let decoded = decode_to_16k(&bytes);
            let mut done = p.clone().into_os_string();
            done.push(if decoded.is_ok() {
                ".played"
            } else {
                ".rejected"
            });
            let _ = std::fs::rename(&p, &done);
            decoded.ok()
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_clip_still_being_copied_in_is_not_read_half_way() {
        let dir = std::env::temp_dir().join(format!("mm-feed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let rx = spawn_dir_feed(&dir).unwrap();
        let pcm: Vec<i16> = (0..16_000).map(|i| ((i % 100) as i16 - 50) * 200).collect();
        let wav = crate::wav::encode_16k(&pcm);
        let target = dir.join("a.wav");
        let half = wav.len() / 2;
        std::fs::write(&target, &wav[..half]).unwrap();
        std::thread::sleep(Duration::from_millis(120));
        let mut f = std::fs::OpenOptions::new()
            .append(true)
            .open(&target)
            .unwrap();
        std::io::Write::write_all(&mut f, &wav[half..]).unwrap();
        drop(f);
        let mut got = 0usize;
        let end = Instant::now() + Duration::from_secs(4);
        while Instant::now() < end && got < pcm.len() {
            if let Ok(c) = rx.recv_timeout(Duration::from_millis(100)) {
                got += c.iter().filter(|s| **s != 0).count();
            }
        }
        assert!(
            got > pcm.len() * 9 / 10,
            "{got} of {} samples arrived",
            pcm.len()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
