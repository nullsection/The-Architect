//! Microphone capture, open only while talking, converted to 16 kHz mono.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{ErrorKind, FromSample, Sample, SampleFormat, SizedSample};

use crate::session::{lock, Repaint};
use crate::voice::SAMPLE_RATE;

/// Input device names. Can take a moment, so call it off the UI thread.
pub fn input_devices() -> Vec<String> {
    let Ok(devices) = cpal::default_host().input_devices() else {
        return Vec::new();
    };
    let mut names: Vec<String> = devices.filter_map(|d| name(&d)).collect();
    names.sort();
    names.dedup();
    names
}
fn name(device: &cpal::Device) -> Option<String> {
    device.description().ok().map(|d| d.name().to_owned())
}

/// Where the audio goes, until the first block of it arrives.
type Unclaimed = Arc<Mutex<Option<Sender<Vec<i16>>>>>;

/// An open microphone. Dropping it closes the device and ends the audio.
pub struct Mic {
    _close: Sender<()>,
    pcm: Unclaimed,
    level: Arc<AtomicU32>,
    error: Arc<Mutex<Option<String>>>,
}

impl Mic {
    /// `device`: a name from `input_devices`, or `None` for the Windows default.
    pub fn open(device: Option<String>, repaint: Repaint) -> (Self, Receiver<Vec<i16>>) {
        let (pcm, samples) = channel();
        let (close, closed) = channel::<()>();
        let mic = Mic {
            _close: close,
            pcm: Arc::new(Mutex::new(Some(pcm))),
            level: Arc::default(),
            error: Arc::default(),
        };
        let (pcm, level, error) = (mic.pcm.clone(), mic.level.clone(), mic.error.clone());
        // Streams are not Send, so this thread owns one until `closed` hangs up.
        std::thread::spawn(move || {
            match stream(
                device.as_deref(),
                pcm.clone(),
                level,
                error.clone(),
                repaint.clone(),
            ) {
                Ok(_stream) => {
                    let _ = closed.recv();
                }
                Err(e) => {
                    *lock(&error) = Some(e);
                    lock(&pcm).take();
                    repaint();
                }
            }
        });
        (mic, samples)
    }
    /// Peak of the latest block, 0 to 1.
    pub fn level(&self) -> f32 {
        f32::from_bits(self.level.load(Ordering::Relaxed))
    }
    pub fn error(&self) -> Option<String> {
        lock(&self.error).clone()
    }
}

impl Drop for Mic {
    fn drop(&mut self) {
        // Released before any audio came, perhaps while the device was still
        // opening. Otherwise the converter finishes what was captured.
        lock(&self.pcm).take();
    }
}

fn stream(
    wanted: Option<&str>,
    unclaimed: Unclaimed,
    level: Arc<AtomicU32>,
    error: Arc<Mutex<Option<String>>>,
    repaint: Repaint,
) -> Result<cpal::Stream, String> {
    let host = cpal::default_host();
    let device = match wanted {
        Some(w) => host
            .input_devices()
            .map_err(|e| e.to_string())?
            .find(|d| name(d).as_deref() == Some(w))
            .ok_or_else(|| format!("Microphone \"{w}\" is not connected"))?,
        None => host.default_input_device().ok_or("No microphone found")?,
    };
    let supported = device
        .default_input_config()
        .map_err(|e| format!("Microphone: {e}"))?;
    let config = supported.config();
    let (rate, channels) = (config.sample_rate, config.channels as usize);

    // The capture callback is time-critical, so it only copies. Converting
    // happens here, and ends when the stream is dropped.
    let (raw, blocks) = channel::<Vec<f32>>();
    let failed = repaint.clone();
    std::thread::spawn(move || {
        let mut blocks = blocks.into_iter().peekable();
        if blocks.peek().is_none() {
            return;
        }
        let Some(pcm) = lock(&unclaimed).take() else {
            return;
        };
        let mut convert = To16k::new(rate, channels);
        for block in blocks {
            let peak = block.iter().fold(0f32, |p, s| p.max(s.abs()));
            level.store(peak.min(1.0).to_bits(), Ordering::Relaxed);
            let out = convert.push(block.into_iter());
            if !out.is_empty() && pcm.send(out).is_err() {
                break;
            }
            repaint();
        }
    });
    let on_error = move |e: cpal::Error| {
        if is_fatal(e.kind()) {
            *lock(&error) = Some(format!("Microphone: {e}"));
            failed();
        }
    };

    // A roomier buffer rides out short stalls; not every driver accepts one.
    let roomy = cpal::StreamConfig {
        buffer_size: cpal::BufferSize::Fixed(rate / 10),
        ..config
    };
    let format = supported.sample_format();
    let stream = build_any(&device, roomy, format, raw.clone(), on_error.clone())
        .or_else(|_| build_any(&device, config, format, raw, on_error))
        .map_err(|e| format!("Microphone: {e}"))?;
    stream.play().map_err(|e| format!("Microphone: {e}"))?;
    Ok(stream)
}

/// Notices after which the stream keeps recording are not failures.
fn is_fatal(kind: ErrorKind) -> bool {
    !matches!(
        kind,
        ErrorKind::Xrun | ErrorKind::DeviceChanged | ErrorKind::RealtimeDenied
    )
}

fn build_any(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    format: SampleFormat,
    raw: Sender<Vec<f32>>,
    on_error: impl FnMut(cpal::Error) + Send + 'static,
) -> Result<cpal::Stream, cpal::Error> {
    match format {
        SampleFormat::F32 => build::<f32>(device, config, raw, on_error),
        SampleFormat::I16 => build::<i16>(device, config, raw, on_error),
        SampleFormat::I24 => build::<cpal::I24>(device, config, raw, on_error),
        SampleFormat::I32 => build::<i32>(device, config, raw, on_error),
        SampleFormat::U8 => build::<u8>(device, config, raw, on_error),
        _ => Err(ErrorKind::UnsupportedConfig.into()),
    }
}

fn build<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    raw: Sender<Vec<f32>>,
    on_error: impl FnMut(cpal::Error) + Send + 'static,
) -> Result<cpal::Stream, cpal::Error>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    device.build_input_stream(
        config,
        move |data: &[T], _: &_| {
            let _ = raw.send(data.iter().map(|s| f32::from_sample(*s)).collect());
        },
        on_error,
        None,
    )
}

/// Streaming downmix and windowed-sinc resampler to 16 kHz.
pub struct To16k {
    channels: usize,
    frame: Vec<f32>,
    /// Input samples per output sample.
    step: f64,
    /// Low-pass cutoff in cycles per input sample, just under 8 kHz.
    cutoff: f64,
    half: usize,
    history: Vec<f32>,
    /// Position of the next output within `history`.
    position: f64,
}

impl To16k {
    pub fn new(rate: u32, channels: usize) -> Self {
        let step = rate as f64 / SAMPLE_RATE as f64;
        let half = (24.0 * step.max(1.0)).ceil() as usize;
        Self {
            channels: channels.max(1),
            frame: Vec::new(),
            step,
            cutoff: 0.5 * 0.92 / step.max(1.0),
            half,
            history: vec![0.0; half],
            position: half as f64,
        }
    }

    pub fn push(&mut self, interleaved: impl Iterator<Item = f32>) -> Vec<i16> {
        for sample in interleaved {
            self.frame.push(sample);
            if self.frame.len() == self.channels {
                self.history
                    .push(self.frame.iter().sum::<f32>() / self.channels as f32);
                self.frame.clear();
            }
        }
        let mut out = Vec::new();
        while self.position as usize + self.half < self.history.len() {
            out.push((self.sample_at(self.position).clamp(-1.0, 1.0) * 32767.0) as i16);
            self.position += self.step;
        }
        let used = (self.position as usize)
            .saturating_sub(self.half)
            .min(self.history.len());
        self.history.drain(..used);
        self.position -= used as f64;
        out
    }

    fn sample_at(&self, t: f64) -> f64 {
        use std::f64::consts::PI;
        let centre = t as usize;
        let first = (centre + 1).saturating_sub(self.half);
        self.history[first..=centre + self.half]
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let x = (first + i) as f64 - t;
                let window = 0.5 + 0.5 * (PI * x / self.half as f64).clamp(-PI, PI).cos();
                let phase = 2.0 * PI * self.cutoff * x;
                let sinc = if phase.abs() < 1e-9 {
                    1.0
                } else {
                    phase.sin() / phase
                };
                *s as f64 * 2.0 * self.cutoff * sinc * window
            })
            .sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Converts one second of a stereo tone in uneven blocks.
    fn tone(rate: u32, hz: f64) -> Vec<i16> {
        let input: Vec<f32> = (0..rate)
            .flat_map(|n| {
                let s = 0.5 * (std::f64::consts::TAU * hz * n as f64 / rate as f64).sin() as f32;
                [s, s]
            })
            .collect();
        let mut c = To16k::new(rate, 2);
        input
            .chunks(961)
            .flat_map(|b| c.push(b.iter().copied()))
            .collect()
    }
    fn rms(s: &[i16]) -> f64 {
        let s = &s[200..s.len() - 200];
        (s.iter().map(|v| (*v as f64 / 32767.0).powi(2)).sum::<f64>() / s.len() as f64).sqrt()
    }

    #[test]
    fn releasing_early_ends_the_audio_at_once() {
        let (pcm, samples) = channel();
        let mic = Mic {
            _close: channel().0,
            pcm: Arc::new(Mutex::new(Some(pcm))),
            level: Arc::default(),
            error: Arc::default(),
        };
        let still_opening = mic.pcm.clone();
        drop(mic);
        assert!(samples.recv().is_err());
        assert!(lock(&still_opening).is_none());
    }
    #[test]
    fn a_dropout_is_not_a_failure() {
        assert!(!is_fatal(ErrorKind::Xrun));
        assert!(is_fatal(ErrorKind::DeviceNotAvailable));
    }
    #[test]
    fn keeps_speech_and_length() {
        for rate in [8_000, 16_000, 44_100, 48_000, 96_000] {
            let out = tone(rate, 1_000.0);
            assert!(
                (15_900..=16_000).contains(&out.len()),
                "{rate}: {}",
                out.len()
            );
            assert!(
                (rms(&out) - 0.5 / 2f64.sqrt()).abs() < 0.01,
                "{rate}: {}",
                rms(&out)
            );
        }
    }
    #[test]
    fn matches_an_ideal_tone() {
        let out = tone(44_100, 1_000.0);
        for (n, s) in out.iter().enumerate().skip(100).take(15_000) {
            let ideal = 0.5 * (std::f64::consts::TAU * 1_000.0 * n as f64 / 16_000.0).sin();
            assert!((*s as f64 / 32767.0 - ideal).abs() < 0.01, "sample {n}");
        }
    }
    #[test]
    fn removes_aliases() {
        for rate in [44_100, 48_000, 96_000] {
            assert!(rms(&tone(rate, 10_000.0)) < 0.003, "{rate}");
        }
    }
}
