//! Audio for Mr. Manatee. Everything here except the `device` module works
//! without a microphone, a speaker or a display.

pub mod earcon;
pub mod feed;
pub mod gate;
pub mod resample;
pub mod wav;
pub mod window;

#[cfg(feature = "device")]
pub mod device;

/// The only format llmman is sent: 16 kHz, mono, 16 bit.
pub const SAMPLE_RATE: u32 = 16_000;
