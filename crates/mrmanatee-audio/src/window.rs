//! Listening windows for while the player is playing sound.
//!
//! The [`Gate`](crate::gate::Gate) ends an utterance at silence. When the
//! music has singing in it there is no silence, so one utterance would never
//! end. While the player plays, the stream is cut into overlapping windows of
//! a fixed length instead, on the audio clock: a window is handed out every
//! hop while the newest audio contains voice, and at once when a voice stops
//! (a pause long enough to be the end of a phrase). Windows that hold no voice
//! (instrumental sound) are never handed out, so they cost nothing downstream.
//!
//! The overlap is longer than a wake phrase plus a command, so one window holds
//! the whole request wherever it falls. The window gate recognises no words.

use std::collections::VecDeque;

use earshot::Detector;

use crate::gate::FRAME;

const FRAME_MS: u32 = 16;

#[derive(Debug, Clone)]
pub struct WindowConfig {
    /// Length of a window.
    pub window_ms: u32,
    /// A window is due this long after the previous one while voice continues.
    pub hop_ms: u32,
    /// A voice that stops for this long makes a window due at once.
    pub settle_ms: u32,
    /// A window needs at least this much voice in it.
    pub min_voiced_ms: u32,
    /// And at least this much voice since the previous window.
    pub min_new_voiced_ms: u32,
    /// A window is "settled" when its last audio is this long without voice.
    pub quiet_tail_ms: u32,
    /// Windows shorter than this are not handed out.
    pub min_window_ms: u32,
    /// Steady voice (singing, a talk programme) is sent only this often...
    pub idle_hop_ms: u32,
    /// ...unless the sound rises above its recent median level by this ratio
    /// in power (1.8 is about 2.5 dB), which is what someone speaking over
    /// it does. 0 turns the rule off: a window every `hop_ms` while voice lasts.
    pub rise_ratio: f32,
    /// The rise must last this long to count, and its end makes a window due.
    pub rise_min_ms: u32,
}

impl Default for WindowConfig {
    fn default() -> Self {
        WindowConfig {
            window_ms: 6_000,
            hop_ms: 1_500,
            settle_ms: 600,
            min_voiced_ms: 320,
            min_new_voiced_ms: 250,
            quiet_tail_ms: 400,
            min_window_ms: 1_000,
            idle_hop_ms: 5_000,
            rise_ratio: 1.8,
            rise_min_ms: 400,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Window {
    pub pcm: Vec<i16>,
    /// Position of the window's end on the audio clock.
    pub end_ms: u64,
    /// Voiced audio in the window.
    pub voiced_ms: u32,
    /// The window ends in quiet: nobody was talking over its last stretch.
    pub settled: bool,
}

pub struct Windower {
    cfg: WindowConfig,
    detector: Box<Detector>,
    partial: Vec<i16>,
    frames: VecDeque<[i16; FRAME]>,
    voiced: VecDeque<bool>,
    total: u64,
    cutoff: u64,
    since_eval: u32,
    new_voiced: u32,
    /// Frames since the first voiced frame after the previous window.
    voice_age: u32,
    silent_run: u32,
    followup: bool,
    /// Mean power of the last ~0.75 s, and the history of 0.5 s levels.
    recent: VecDeque<f32>,
    levels: VecDeque<f32>,
    level_acc: (f32, u32),
    rise_frames: u32,
    calm_run: u32,
    rise_done: bool,
}

/// Frames in the "recent level" average and per entry of the level history.
const RECENT_FRAMES: usize = 47;
const LEVEL_FRAMES: u32 = 31;
const LEVEL_HISTORY: usize = 40;
/// Power below which sound is taken as quiet whatever the ratio.
const POWER_FLOOR: f32 = 150.0 * 150.0;

impl Windower {
    pub fn new(cfg: WindowConfig) -> Windower {
        Windower {
            cfg,
            detector: Detector::default_boxed(),
            partial: Vec::new(),
            frames: VecDeque::new(),
            voiced: VecDeque::new(),
            total: 0,
            cutoff: 0,
            since_eval: 0,
            new_voiced: 0,
            voice_age: 0,
            silent_run: 0,
            followup: false,
            recent: VecDeque::new(),
            levels: VecDeque::new(),
            level_acc: (0.0, 0),
            rise_frames: 0,
            calm_run: 0,
            rise_done: false,
        }
    }

    fn window_frames(&self) -> u64 {
        (self.cfg.window_ms / FRAME_MS) as u64
    }

    /// Forgets everything heard so far: the next windows hold only audio that
    /// arrives from now on (used after a request was acted on, so the same
    /// words are not read twice).
    pub fn restart(&mut self) {
        self.cutoff = self.total;
        self.since_eval = 0;
        self.new_voiced = 0;
        self.voice_age = 0;
        self.followup = false;
        self.rise_frames = 0;
        self.rise_done = false;
    }

    /// The next hop yields a window even if no new voice arrived.
    pub fn request_followup(&mut self) {
        self.followup = true;
    }

    /// Feeds 16 kHz mono samples; returns every window that became due.
    pub fn push(&mut self, samples: &[i16]) -> Vec<Window> {
        self.partial.extend_from_slice(samples);
        let mut due = Vec::new();
        while self.partial.len() >= FRAME {
            let mut frame = [0i16; FRAME];
            frame.copy_from_slice(&self.partial[..FRAME]);
            self.partial.drain(..FRAME);
            if let Some(w) = self.frame(frame) {
                due.push(w);
            }
        }
        due
    }

    /// Keeps the recent level and the history, and notes when the sound rises
    /// above its median and when that rise ends.
    fn track_level(&mut self, frame: &[i16; FRAME]) {
        let power = frame.iter().map(|s| (*s as f32) * (*s as f32)).sum::<f32>() / FRAME as f32;
        self.recent.push_back(power);
        if self.recent.len() > RECENT_FRAMES {
            self.recent.pop_front();
        }
        self.level_acc.0 += power;
        self.level_acc.1 += 1;
        if self.level_acc.1 >= LEVEL_FRAMES {
            self.levels
                .push_back(self.level_acc.0 / self.level_acc.1 as f32);
            self.level_acc = (0.0, 0);
            if self.levels.len() > LEVEL_HISTORY {
                self.levels.pop_front();
            }
        }
        if self.levels.len() < 8 || self.recent.len() < RECENT_FRAMES {
            return;
        }
        let mut sorted: Vec<f32> = self.levels.iter().copied().collect();
        sorted.sort_by(|a, b| a.total_cmp(b));
        let median = sorted[sorted.len() / 2];
        let now = self.recent.iter().sum::<f32>() / self.recent.len() as f32;
        let rising = now > median * self.cfg.rise_ratio && now > POWER_FLOOR;
        if rising {
            self.rise_frames += 1;
            self.calm_run = 0;
        } else if self.rise_frames > 0 {
            self.calm_run += 1;
            if self.calm_run * FRAME_MS >= 300 {
                if self.rise_frames * FRAME_MS >= self.cfg.rise_min_ms {
                    self.rise_done = true;
                }
                self.rise_frames = 0;
                self.calm_run = 0;
            }
        }
    }

    fn frame(&mut self, frame: [i16; FRAME]) -> Option<Window> {
        let voiced = self.detector.predict(&frame[..]).is_voice();
        self.frames.push_back(frame);
        self.voiced.push_back(voiced);
        while self.frames.len() as u64 > self.window_frames() {
            self.frames.pop_front();
            self.voiced.pop_front();
        }
        self.total += 1;
        self.since_eval += 1;
        self.track_level(&frame);
        if self.new_voiced > 0 {
            self.voice_age += 1;
        }
        if voiced {
            self.new_voiced += 1;
            self.silent_run = 0;
        } else {
            self.silent_run += 1;
        }
        let avail = (self.total - self.cutoff).min(self.frames.len() as u64) as usize;
        if (avail as u32) * FRAME_MS < self.cfg.min_window_ms {
            return None;
        }
        let new_ms = self.new_voiced * FRAME_MS;
        let settle = self.silent_run == self.cfg.settle_ms.div_ceil(FRAME_MS)
            && new_ms >= self.cfg.min_new_voiced_ms;
        let hop = if self.followup {
            self.since_eval * FRAME_MS >= self.cfg.hop_ms
        } else if new_ms < self.cfg.min_new_voiced_ms {
            false
        } else if self.cfg.rise_ratio <= 0.0 || self.levels.len() < 8 {
            self.voice_age * FRAME_MS >= self.cfg.hop_ms
        } else {
            let rising = self.rise_frames * FRAME_MS >= self.cfg.rise_min_ms;
            (self.rise_done)
                || (rising && self.voice_age * FRAME_MS >= self.cfg.hop_ms)
                || self.since_eval * FRAME_MS >= self.cfg.idle_hop_ms
        };
        if !(settle || hop) {
            return None;
        }
        let skip = self.frames.len() - avail;
        let voiced_frames = self.voiced.iter().skip(skip).filter(|v| **v).count() as u32;
        let voiced_ms = voiced_frames * FRAME_MS;
        self.since_eval = 0;
        self.new_voiced = 0;
        self.voice_age = 0;
        self.rise_done = false;
        if voiced_ms < self.cfg.min_voiced_ms && !self.followup {
            return None;
        }
        self.followup = false;
        let pcm: Vec<i16> = self.frames.iter().skip(skip).flatten().copied().collect();
        Some(Window {
            pcm,
            end_ms: self.total * FRAME_MS as u64,
            voiced_ms,
            settled: self.silent_run * FRAME_MS >= self.cfg.quiet_tail_ms,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wav::decode_to_16k;

    fn clip(name: &str) -> Vec<i16> {
        let path = format!(
            "{}/../../tests/fixtures/clips/{name}",
            env!("CARGO_MANIFEST_DIR")
        );
        decode_to_16k(&std::fs::read(path).unwrap()).unwrap()
    }

    fn feed(w: &mut Windower, pcm: &[i16]) -> Vec<Window> {
        pcm.chunks(320).flat_map(|c| w.push(c)).collect()
    }

    #[test]
    fn silence_never_yields_a_window() {
        let mut w = Windower::new(WindowConfig::default());
        assert!(feed(&mut w, &vec![0i16; 16_000 * 20]).is_empty());
    }

    #[test]
    fn steady_noise_without_voice_is_not_sent() {
        let mut w = Windower::new(WindowConfig::default());
        let hiss: Vec<i16> = (0..16_000 * 20u64)
            .map(|i| (((i * 2654435761) >> 7) % 400) as i16 - 200)
            .collect();
        assert!(feed(&mut w, &hiss).is_empty());
    }

    #[test]
    fn one_spoken_request_yields_a_window_that_holds_it_once_the_voice_stops() {
        let mut w = Windower::new(WindowConfig::default());
        let mut pcm = vec![0i16; 16_000 * 3];
        pcm.extend(clip("pos-mr-manatee-00.wav"));
        pcm.extend(vec![0i16; 16_000 * 3]);
        let out = feed(&mut w, &pcm);
        assert!(!out.is_empty());
        let last = out.last().unwrap();
        assert!(last.settled);
        assert!(last.voiced_ms >= 320);
        assert!(last.pcm.len() <= 6_000 * 16);
    }

    #[test]
    fn continuous_voice_yields_overlapping_windows_every_hop_when_the_rise_rule_is_off() {
        let mut w = Windower::new(WindowConfig {
            rise_ratio: 0.0,
            ..WindowConfig::default()
        });
        let one = clip("pos-mr-manatee-01.wav");
        let mut pcm = Vec::new();
        while pcm.len() < 16_000 * 24 {
            pcm.extend(&one);
        }
        let out = feed(&mut w, &pcm);
        assert!(out.len() >= 10, "{} windows", out.len());
        for win in &out {
            assert!(win.pcm.len() <= 6_000 * 16);
        }
        let gaps: Vec<u64> = out.windows(2).map(|p| p[1].end_ms - p[0].end_ms).collect();
        assert!(gaps.iter().all(|g| *g >= 250), "{gaps:?}");
    }

    #[test]
    fn restart_drops_earlier_audio_from_later_windows() {
        let mut w = Windower::new(WindowConfig::default());
        feed(&mut w, &vec![0i16; 16_000 * 10]);
        w.restart();
        w.request_followup();
        let out = feed(&mut w, &vec![0i16; 16_000 * 3]);
        assert_eq!(out.len(), 1);
        assert!(out[0].pcm.len() <= 16_000 * 3);
        assert!(out[0].settled);
    }

    #[test]
    fn followup_forces_a_window_without_new_voice() {
        let mut w = Windower::new(WindowConfig::default());
        feed(&mut w, &vec![0i16; 16_000 * 4]);
        w.request_followup();
        let out = feed(&mut w, &vec![0i16; 16_000 * 2]);
        assert_eq!(out.len(), 1);
    }

    fn steady_voice(seconds: usize, gain: f32) -> Vec<i16> {
        let one = clip("pos-mr-manatee-01.wav");
        let mut pcm = Vec::new();
        while pcm.len() < 16_000 * seconds {
            pcm.extend(one.iter().map(|s| (*s as f32 * gain) as i16));
        }
        pcm.truncate(16_000 * seconds);
        pcm
    }

    #[test]
    fn steady_voice_is_sent_rarely_but_a_louder_voice_over_it_is_sent_soon() {
        let mut w = Windower::new(WindowConfig::default());
        let quiet = steady_voice(30, 0.15);
        let out = feed(&mut w, &quiet);
        let rate = out.len() as f32 / 30.0;
        assert!(rate <= 0.45, "{} windows in 30 s", out.len());
        let mut loud = steady_voice(3, 1.0);
        loud.extend(steady_voice(8, 0.15));
        let out = feed(&mut w, &loud);
        let first = out.first().expect("a window after the louder voice");
        assert!(first.end_ms <= 30_000 + 3_000 + 1_500, "{}", first.end_ms);
    }
}
