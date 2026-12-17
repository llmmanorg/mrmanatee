use mrmanatee_core::{Error, Result};
use rubato::audioadapter_buffers::direct::InterleavedSlice;
use rubato::{Fft, FixedSync, Resampler};

fn err(e: impl std::fmt::Display) -> Error {
    Error::Audio(format!("resampling: {e}"))
}

/// Resamples a whole mono clip.
pub fn resample_all(input: &[f32], from: u32, to: u32) -> Result<Vec<f32>> {
    if from == to || input.is_empty() {
        return Ok(input.to_vec());
    }
    let mut rs =
        Fft::<f32>::new(from as usize, to as usize, 1024, 1, FixedSync::Input).map_err(err)?;
    let buf = InterleavedSlice::new(input, 1, input.len()).map_err(err)?;
    let out = rs.process_all(&buf, input.len(), None).map_err(err)?;
    Ok(out.take_data())
}

/// Streaming mono resampler for a capture callback: feed device samples as
/// they arrive, get samples at the target rate.
pub struct StreamResampler {
    rs: Option<Fft<f32>>,
    pending: Vec<f32>,
    out: Vec<f32>,
}

impl StreamResampler {
    pub fn new(from: u32, to: u32) -> Result<Self> {
        let rs = if from == to {
            None
        } else {
            Some(
                Fft::<f32>::new(from as usize, to as usize, 1024, 1, FixedSync::Input)
                    .map_err(err)?,
            )
        };
        let out = rs
            .as_ref()
            .map(|r| vec![0.0; r.output_frames_max()])
            .unwrap_or_default();
        Ok(StreamResampler {
            rs,
            pending: Vec::new(),
            out,
        })
    }

    pub fn push(&mut self, input: &[f32]) -> Result<Vec<f32>> {
        let Some(rs) = self.rs.as_mut() else {
            return Ok(input.to_vec());
        };
        self.pending.extend_from_slice(input);
        let mut result = Vec::new();
        loop {
            let need = rs.input_frames_next();
            if self.pending.len() < need {
                break;
            }
            let inb = InterleavedSlice::new(&self.pending[..need], 1, need).map_err(err)?;
            let out_len = self.out.len();
            let mut outb = InterleavedSlice::new_mut(&mut self.out, 1, out_len).map_err(err)?;
            let (used, produced) = rs.process_into_buffer(&inb, &mut outb, None).map_err(err)?;
            result.extend_from_slice(&self.out[..produced]);
            self.pending.drain(..used);
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(rate: u32, secs: f32, hz: f32) -> Vec<f32> {
        (0..(rate as f32 * secs) as usize)
            .map(|i| (i as f32 / rate as f32 * hz * std::f32::consts::TAU).sin() * 0.5)
            .collect()
    }

    #[test]
    fn whole_clip_has_the_right_length_and_keeps_the_tone() {
        let out = resample_all(&sine(48_000, 1.0, 440.0), 48_000, 16_000).unwrap();
        assert!((out.len() as i64 - 16_000).abs() < 8, "{}", out.len());
        let peak = out.iter().cloned().fold(0.0, f32::max);
        assert!(peak > 0.4 && peak < 0.6);
    }

    #[test]
    fn stream_matches_whole_clip_length() {
        let input = sine(44_100, 2.0, 300.0);
        let mut s = StreamResampler::new(44_100, 16_000).unwrap();
        let mut n = 0;
        for chunk in input.chunks(441) {
            n += s.push(chunk).unwrap().len();
        }
        let expect = (input.len() as f64 * 16_000.0 / 44_100.0) as i64;
        assert!((n as i64 - expect).abs() < 2048, "{n} vs {expect}");
    }

    #[test]
    fn same_rate_is_a_copy() {
        let a = sine(16_000, 0.1, 100.0);
        assert_eq!(resample_all(&a, 16_000, 16_000).unwrap(), a);
        assert_eq!(
            StreamResampler::new(16_000, 16_000)
                .unwrap()
                .push(&a)
                .unwrap(),
            a
        );
    }
}
