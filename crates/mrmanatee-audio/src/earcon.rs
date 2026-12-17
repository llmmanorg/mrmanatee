//! Earcons made here: short sine chimes with a fade in and out. Nothing is
//! sampled or taken from another work.

use crate::wav;

pub const EARCON_RATE: u32 = 24_000;

fn tone(hz: f32, ms: u32, gain: f32) -> Vec<f32> {
    let n = (EARCON_RATE as u64 * ms as u64 / 1000) as usize;
    (0..n)
        .map(|i| {
            let t = i as f32 / EARCON_RATE as f32;
            let fade = (i.min(n - 1 - i) as f32 / (n as f32 * 0.25)).min(1.0);
            ((t * hz * std::f32::consts::TAU).sin()
                + 0.3 * (t * hz * 2.0 * std::f32::consts::TAU).sin())
                * fade
                * gain
        })
        .collect()
}

/// Rising two-note chime: the assistant is listening.
pub fn listening() -> Vec<i16> {
    let mut s = tone(660.0, 90, 0.25);
    s.extend(tone(990.0, 120, 0.25));
    wav::to_i16(&s)
}

/// Falling two-note chime: the request was handed off or finished.
pub fn done() -> Vec<i16> {
    let mut s = tone(990.0, 90, 0.25);
    s.extend(tone(660.0, 140, 0.25));
    wav::to_i16(&s)
}

/// Low single note: something went wrong.
pub fn error() -> Vec<i16> {
    wav::to_i16(&tone(220.0, 260, 0.3))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn earcons_are_short_and_audible() {
        for e in [listening(), done(), error()] {
            let ms = e.len() as u32 * 1000 / EARCON_RATE;
            assert!((200..=300).contains(&ms), "{ms}");
            assert!(e.iter().any(|s| s.abs() > 3000));
        }
    }
}
