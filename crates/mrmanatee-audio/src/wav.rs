use std::io::Cursor;

use mrmanatee_core::{Error, Result};

use crate::resample::resample_all;
use crate::SAMPLE_RATE;

/// 16 kHz mono 16 bit samples.
pub type Pcm16 = Vec<i16>;

pub fn to_i16(samples: &[f32]) -> Pcm16 {
    samples
        .iter()
        .map(|s| (s.clamp(-1.0, 1.0) * 32767.0).round() as i16)
        .collect()
}

pub fn to_f32(samples: &[i16]) -> Vec<f32> {
    samples.iter().map(|s| *s as f32 / 32768.0).collect()
}

/// Decodes any PCM or float WAV, mixes down to mono and resamples to 16 kHz.
pub fn decode_to_16k(bytes: &[u8]) -> Result<Pcm16> {
    let mut reader = hound::WavReader::new(Cursor::new(bytes))
        .map_err(|e| Error::Audio(format!("not a readable WAV file: {e}")))?;
    let spec = reader.spec();
    let channels = spec.channels.max(1) as usize;
    let interleaved: Vec<f32> = match (spec.sample_format, spec.bits_per_sample) {
        (hound::SampleFormat::Float, _) => reader
            .samples::<f32>()
            .collect::<std::result::Result<_, _>>()
            .map_err(|e| Error::Audio(e.to_string()))?,
        (hound::SampleFormat::Int, bits) if bits <= 32 => {
            let scale = (1u64 << (bits - 1)) as f32;
            reader
                .samples::<i32>()
                .map(|s| s.map(|v| v as f32 / scale))
                .collect::<std::result::Result<_, _>>()
                .map_err(|e| Error::Audio(e.to_string()))?
        }
        (_, bits) => {
            return Err(Error::Audio(format!(
                "unsupported WAV sample size: {bits} bits"
            )))
        }
    };
    let mono: Vec<f32> = interleaved
        .chunks(channels)
        .map(|f| f.iter().sum::<f32>() / channels as f32)
        .collect();
    Ok(to_i16(&resample_all(&mono, spec.sample_rate, SAMPLE_RATE)?))
}

pub fn encode_16k(samples: &[i16]) -> Vec<u8> {
    encode(samples, SAMPLE_RATE)
}

pub fn encode(samples: &[i16], rate: u32) -> Vec<u8> {
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: rate,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut cur = Cursor::new(Vec::new());
    {
        let mut w = hound::WavWriter::new(&mut cur, spec).expect("in-memory WAV header");
        for s in samples {
            w.write_sample(*s).expect("in-memory WAV write");
        }
        w.finalize().expect("in-memory WAV finalize");
    }
    cur.into_inner()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_downmix() {
        let mono: Vec<i16> = (0..3200).map(|i| ((i % 100) as i16 - 50) * 100).collect();
        let bytes = encode_16k(&mono);
        let back = decode_to_16k(&bytes).unwrap();
        assert_eq!(back, mono);
    }

    #[test]
    fn resamples_other_rates_and_rejects_garbage() {
        let tone: Vec<i16> = (0..32_000)
            .map(|i| ((i as f32 / 32_000.0 * 500.0 * std::f32::consts::TAU).sin() * 8000.0) as i16)
            .collect();
        let back = decode_to_16k(&encode(&tone, 32_000)).unwrap();
        assert!((back.len() as i64 - 16_000).abs() < 8);
        assert!(decode_to_16k(b"not a wav").is_err());
    }
}
