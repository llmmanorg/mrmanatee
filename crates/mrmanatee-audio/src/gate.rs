//! The on-device gate. It decides only *when* to send audio to llmman: a
//! voice activity detector (earshot) cuts the stream into utterances. It
//! recognises no words; wake phrase and command both come from llmman's
//! transcription.

use std::collections::VecDeque;

use earshot::Detector;

pub const FRAME: usize = 256;
const FRAME_MS: u32 = 16;

#[derive(Debug, Clone)]
pub struct GateConfig {
    /// Silence that ends an utterance.
    pub end_silence_ms: u32,
    /// Shorter bursts are discarded as clicks and coughs.
    pub min_speech_ms: u32,
    /// An utterance is cut here even without silence.
    pub max_utterance_ms: u32,
    /// Audio kept from before the detector fired, so word starts survive.
    pub preroll_ms: u32,
    /// Consecutive voiced frames needed to start an utterance.
    pub start_frames: u32,
}

impl Default for GateConfig {
    fn default() -> Self {
        GateConfig {
            end_silence_ms: 700,
            min_speech_ms: 250,
            max_utterance_ms: 15_000,
            preroll_ms: 320,
            start_frames: 4,
        }
    }
}

pub struct Gate {
    cfg: GateConfig,
    detector: Box<Detector>,
    partial: Vec<i16>,
    preroll: VecDeque<[i16; FRAME]>,
    voiced_run: u32,
    speaking: bool,
    utterance: Vec<i16>,
    silent_frames: u32,
    voiced_frames: u32,
}

impl Gate {
    pub fn new(cfg: GateConfig) -> Gate {
        Gate {
            cfg,
            detector: Detector::default_boxed(),
            partial: Vec::new(),
            preroll: VecDeque::new(),
            voiced_run: 0,
            speaking: false,
            utterance: Vec::new(),
            silent_frames: 0,
            voiced_frames: 0,
        }
    }

    /// True while an utterance is being collected.
    pub fn in_speech(&self) -> bool {
        self.speaking
    }

    /// Feeds 16 kHz mono samples; returns every utterance that finished.
    pub fn push(&mut self, samples: &[i16]) -> Vec<Vec<i16>> {
        self.partial.extend_from_slice(samples);
        let mut done = Vec::new();
        while self.partial.len() >= FRAME {
            let mut frame = [0i16; FRAME];
            frame.copy_from_slice(&self.partial[..FRAME]);
            self.partial.drain(..FRAME);
            if let Some(u) = self.frame(frame) {
                done.push(u);
            }
        }
        done
    }

    /// Ends the current utterance, if any (end of a file or of the stream).
    pub fn flush(&mut self) -> Option<Vec<i16>> {
        if !self.partial.is_empty() {
            let mut frame = [0i16; FRAME];
            let n = self.partial.len();
            frame[..n].copy_from_slice(&self.partial);
            self.partial.clear();
            self.frame(frame);
        }
        self.finish()
    }

    fn finish(&mut self) -> Option<Vec<i16>> {
        let was = self.speaking;
        self.speaking = false;
        self.voiced_run = 0;
        self.preroll.clear();
        self.detector.reset();
        let silent = self.silent_frames;
        let voiced = self.voiced_frames;
        self.silent_frames = 0;
        self.voiced_frames = 0;
        let mut u = std::mem::take(&mut self.utterance);
        if !was || voiced * FRAME_MS < self.cfg.min_speech_ms {
            return None;
        }
        let keep_tail = (200 / FRAME_MS).min(silent) as usize;
        let drop = (silent as usize - keep_tail) * FRAME;
        u.truncate(u.len().saturating_sub(drop));
        Some(u)
    }

    fn frame(&mut self, frame: [i16; FRAME]) -> Option<Vec<i16>> {
        let voiced = self.detector.predict(&frame[..]).is_voice();
        if !self.speaking {
            let max_pre = (self.cfg.preroll_ms / FRAME_MS) as usize;
            self.preroll.push_back(frame);
            while self.preroll.len() > max_pre.max(1) + self.cfg.start_frames as usize {
                self.preroll.pop_front();
            }
            self.voiced_run = if voiced { self.voiced_run + 1 } else { 0 };
            if self.voiced_run >= self.cfg.start_frames {
                self.speaking = true;
                self.voiced_frames = self.voiced_run;
                self.silent_frames = 0;
                self.utterance = self.preroll.drain(..).flatten().collect();
            }
            return None;
        }
        self.utterance.extend_from_slice(&frame);
        if voiced {
            self.voiced_frames += 1;
            self.silent_frames = 0;
        } else {
            self.silent_frames += 1;
        }
        let too_long = self.utterance.len() as u32 * 1000 / 16_000 >= self.cfg.max_utterance_ms;
        if self.silent_frames * FRAME_MS >= self.cfg.end_silence_ms || too_long {
            return self.finish();
        }
        None
    }
}
