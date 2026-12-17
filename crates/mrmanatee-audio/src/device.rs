//! Microphone capture and earcon playback through the operating system.
//! Capture converts whatever the device delivers (any rate, any channel
//! count, any sample format) to 16 kHz mono 16 bit. Audio stays in memory.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, Sample, SampleFormat, SizedSample};
use mrmanatee_core::{Error, Result};

use crate::resample::StreamResampler;
use crate::wav::to_i16;
use crate::SAMPLE_RATE;

fn audio_err(what: &str, e: impl std::fmt::Display) -> Error {
    Error::Audio(format!("{what}: {e}"))
}

pub struct Capture {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    pub device_name: String,
}

impl Drop for Capture {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn build<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    tx: SyncSender<Vec<i16>>,
) -> Result<cpal::Stream>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let channels = config.channels.max(1) as usize;
    let mut rs = StreamResampler::new(config.sample_rate, SAMPLE_RATE)?;
    device
        .build_input_stream(
            config,
            move |data: &[T], _| {
                let mono: Vec<f32> = data
                    .chunks(channels)
                    .map(|f| f.iter().map(|s| f32::from_sample(*s)).sum::<f32>() / channels as f32)
                    .collect();
                if let Ok(out) = rs.push(&mono) {
                    if !out.is_empty() {
                        let _ = tx.try_send(to_i16(&out));
                    }
                }
            },
            |e| eprintln!("microphone stream error: {e}"),
            None,
        )
        .map_err(|e| audio_err("cannot open the microphone", e))
}

/// Opens the default input device. The returned receiver yields 16 kHz mono
/// chunks while the `Capture` is alive. The microphone is released when it is
/// dropped.
pub fn start_capture() -> Result<(Capture, Receiver<Vec<i16>>)> {
    let (tx, rx) = sync_channel::<Vec<i16>>(256);
    let (ready_tx, ready_rx) = std::sync::mpsc::channel::<Result<String>>();
    let stop = Arc::new(AtomicBool::new(false));
    let stop2 = stop.clone();
    let thread = std::thread::Builder::new()
        .name("mic-capture".into())
        .spawn(move || {
            let started = (|| -> Result<(cpal::Stream, String)> {
                let host = cpal::default_host();
                let device = host
                    .default_input_device()
                    .ok_or_else(|| Error::Audio("no microphone found".into()))?;
                let name = device
                    .id()
                    .map(|i| i.to_string())
                    .unwrap_or_else(|_| "default input".into());
                let supported = device
                    .default_input_config()
                    .map_err(|e| audio_err("no usable microphone format", e))?;
                let format = supported.sample_format();
                let config: cpal::StreamConfig = supported.into();
                let stream = match format {
                    SampleFormat::F32 => build::<f32>(&device, config, tx)?,
                    SampleFormat::I16 => build::<i16>(&device, config, tx)?,
                    SampleFormat::U16 => build::<u16>(&device, config, tx)?,
                    SampleFormat::I32 => build::<i32>(&device, config, tx)?,
                    other => {
                        return Err(Error::Audio(format!(
                            "unsupported microphone sample format {other}"
                        )))
                    }
                };
                stream
                    .play()
                    .map_err(|e| audio_err("cannot start the microphone", e))?;
                Ok((stream, name))
            })();
            match started {
                Ok((stream, name)) => {
                    let _ = ready_tx.send(Ok(name));
                    while !stop2.load(Ordering::Relaxed) {
                        std::thread::sleep(Duration::from_millis(50));
                    }
                    drop(stream);
                }
                Err(e) => {
                    let _ = ready_tx.send(Err(e));
                }
            }
        })
        .map_err(|e| audio_err("thread", e))?;
    match ready_rx.recv_timeout(Duration::from_secs(10)) {
        Ok(Ok(name)) => Ok((
            Capture {
                stop,
                thread: Some(thread),
                device_name: name,
            },
            rx,
        )),
        Ok(Err(e)) => Err(e),
        Err(_) => Err(Error::Audio("the microphone did not start in time".into())),
    }
}

fn write<T>(out: &mut [T], channels: usize, samples: &mut dyn Iterator<Item = f32>)
where
    T: Sample + FromSample<f32>,
{
    for frame in out.chunks_mut(channels) {
        let v: T = T::from_sample(samples.next().unwrap_or(0.0));
        frame.iter_mut().for_each(|s| *s = v);
    }
}

/// Plays mono samples on the default output device and returns when done.
pub fn play_blocking(samples: &[i16], rate: u32) -> Result<()> {
    let host = cpal::default_host();
    let device = host
        .default_output_device()
        .ok_or_else(|| Error::Audio("no speaker found".into()))?;
    let supported = device
        .default_output_config()
        .map_err(|e| audio_err("no usable speaker format", e))?;
    let format = supported.sample_format();
    let config: cpal::StreamConfig = supported.into();
    let channels = config.channels.max(1) as usize;
    let floats: Vec<f32> = samples.iter().map(|s| *s as f32 / 32768.0).collect();
    let floats = crate::resample::resample_all(&floats, rate, config.sample_rate)?;
    let total = floats.len();
    let mut it = floats.into_iter();
    let err_fn = |e| eprintln!("speaker stream error: {e}");
    macro_rules! out {
        ($t:ty) => {
            device.build_output_stream(
                config.clone(),
                move |data: &mut [$t], _| write::<$t>(data, channels, &mut it),
                err_fn,
                None,
            )
        };
    }
    let stream = match format {
        SampleFormat::F32 => out!(f32),
        SampleFormat::I16 => out!(i16),
        SampleFormat::U16 => out!(u16),
        SampleFormat::I32 => out!(i32),
        other => {
            return Err(Error::Audio(format!(
                "unsupported speaker sample format {other}"
            )))
        }
    }
    .map_err(|e| audio_err("cannot open the speaker", e))?;
    stream
        .play()
        .map_err(|e| audio_err("cannot start the speaker", e))?;
    let ms = total as u64 * 1000 / config.sample_rate as u64 + 150;
    std::thread::sleep(Duration::from_millis(ms));
    Ok(())
}
