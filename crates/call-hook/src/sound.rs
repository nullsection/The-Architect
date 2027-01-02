//! Sound between the devices' formats and the pipe's: 48 kHz, mono, 16 bits.

use std::collections::VecDeque;
use std::sync::{Mutex, MutexGuard};

pub const RATE: u32 = 48_000;
/// Kept before the other program's voice starts, against uneven delivery.
const LEAD: usize = RATE as usize * 60 / 1000;
/// Older sound than this is dropped, so delay cannot build up.
const LIMIT: usize = RATE as usize * 400 / 1000;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sample {
    F32,
    I16,
    /// Also 24 bits in the upper part of 32.
    I32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Format {
    pub rate: u32,
    pub channels: usize,
    pub sample: Sample,
}
impl Format {
    pub fn frame(&self) -> usize {
        self.channels * if self.sample == Sample::I16 { 2 } else { 4 }
    }
    fn read(&self, frame: &[u8]) -> f32 {
        let sum: f32 = match self.sample {
            Sample::F32 => (frame.as_chunks().0.iter())
                .map(|b| f32::from_le_bytes(*b))
                .sum(),
            Sample::I16 => (frame.as_chunks().0.iter())
                .map(|b| i16::from_le_bytes(*b) as f32 / 32768.0)
                .sum(),
            Sample::I32 => (frame.as_chunks().0.iter())
                .map(|b| i32::from_le_bytes(*b) as f32 / 2147483648.0)
                .sum(),
        };
        sum / self.channels as f32
    }
    fn write(&self, frame: &mut [u8], v: f32) {
        match self.sample {
            Sample::F32 => (frame.as_chunks_mut().0.iter_mut()).for_each(|b| *b = v.to_le_bytes()),
            Sample::I16 => (frame.as_chunks_mut().0.iter_mut())
                .for_each(|b| *b = ((v * 32767.0) as i16).to_le_bytes()),
            Sample::I32 => (frame.as_chunks_mut().0.iter_mut())
                .for_each(|b| *b = ((v * 2147483520.0) as i32).to_le_bytes()),
        }
    }
}

/// Changes the rate by drawing lines between samples, which is enough for speech.
#[derive(Default)]
struct Resampler {
    last: f32,
    next: f32,
    at: f64,
}
impl Resampler {
    /// The next output sample. `input` is asked for samples as they are needed.
    fn pull(&mut self, step: f64, mut input: impl FnMut() -> f32) -> f32 {
        while self.at >= 1.0 {
            self.last = self.next;
            self.next = input();
            self.at -= 1.0;
        }
        let v = self.last + (self.next - self.last) * self.at as f32;
        self.at += step;
        v
    }
    /// Takes one input sample and hands out what follows from it.
    fn push(&mut self, step: f64, v: f32, mut output: impl FnMut(f32)) {
        self.last = self.next;
        self.next = v;
        while self.at < 1.0 {
            output(self.last + (self.next - self.last) * self.at as f32);
            self.at += step;
        }
        self.at -= 1.0;
    }
}

/// The two directions of a call, as the other program hears and speaks them.
pub struct Line {
    /// Another program carries the call, or did. It never goes back to the
    /// microphone: nobody would expect that one to be live then.
    pub taken: bool,
    connected: bool,
    voice: VecDeque<i16>,
    /// Enough has arrived to start, and it has not run out since.
    flowing: bool,
    to_microphone: Resampler,
    reply: VecDeque<i16>,
    from_speaker: Resampler,
}

static LINE: Mutex<Line> = Mutex::new(Line::new());
pub fn line() -> MutexGuard<'static, Line> {
    LINE.lock().unwrap_or_else(|e| e.into_inner())
}

impl Line {
    pub const fn new() -> Self {
        const STILL: Resampler = Resampler {
            last: 0.0,
            next: 0.0,
            at: 0.0,
        };
        Self {
            taken: false,
            connected: false,
            voice: VecDeque::new(),
            flowing: false,
            to_microphone: STILL,
            reply: VecDeque::new(),
            from_speaker: STILL,
        }
    }
    pub fn connect(&mut self, connected: bool) {
        *self = Self::new();
        self.taken = true;
        self.connected = connected;
    }

    #[cfg(test)]
    pub fn is_connected(&self) -> bool {
        self.connected
    }

    /// The other program spoke.
    pub fn hear(&mut self, pcm: &[u8]) {
        let samples = pcm.as_chunks().0.iter();
        self.voice.extend(samples.map(|b| i16::from_le_bytes(*b)));
        let extra = self.voice.len().saturating_sub(LIMIT);
        self.voice.drain(..extra);
        self.flowing |= self.voice.len() >= LEAD;
    }
    /// What the microphone "recorded". Silence while nothing arrives.
    pub fn microphone(&mut self, format: Format, buffer: &mut [u8]) {
        let step = RATE as f64 / format.rate as f64;
        for frame in buffer.chunks_exact_mut(format.frame()) {
            let (voice, flowing) = (&mut self.voice, &mut self.flowing);
            let v = self.to_microphone.pull(step, || {
                let next = if *flowing { voice.pop_front() } else { None };
                *flowing &= next.is_some();
                next.unwrap_or(0) as f32 / 32768.0
            });
            format.write(frame, v);
        }
    }

    /// Takes what was about to be played.
    pub fn speaker(&mut self, format: Format, buffer: &[u8]) {
        let step = format.rate as f64 / RATE as f64;
        for frame in buffer.chunks_exact(format.frame()) {
            let reply = &mut self.reply;
            self.from_speaker.push(step, format.read(frame), |v| {
                reply.push_back((v.clamp(-1.0, 1.0) * 32767.0) as i16)
            });
        }
        if !self.connected {
            self.reply.clear();
        }
        let extra = self.reply.len().saturating_sub(LIMIT);
        self.reply.drain(..extra);
    }
    /// What to send to the other program now.
    pub fn take_reply(&mut self, pcm: &mut Vec<u8>) {
        pcm.clear();
        pcm.extend(self.reply.drain(..).flat_map(i16::to_le_bytes));
    }
}
impl Default for Line {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(rate: u32, seconds: f64) -> Vec<f32> {
        let n = (rate as f64 * seconds) as usize;
        (0..n)
            .map(|i| (i as f64 / rate as f64 * 440.0 * std::f64::consts::TAU).sin() as f32 * 0.5)
            .collect()
    }
    /// How often the signal goes up through zero, per second.
    fn pitch(s: &[f32], rate: u32) -> f64 {
        let ups = s.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count();
        ups as f64 / (s.len() as f64 / rate as f64)
    }
    fn formats() -> impl Iterator<Item = Format> {
        [(48_000, 2), (44_100, 2), (96_000, 1), (16_000, 8)]
            .into_iter()
            .flat_map(|(rate, channels)| {
                [Sample::F32, Sample::I16, Sample::I32].map(|sample| Format {
                    rate,
                    channels,
                    sample,
                })
            })
    }

    #[test]
    fn a_voice_reaches_the_microphone_in_any_format() {
        for f in formats() {
            let mut line = Line::new();
            line.connect(true);
            let pcm: Vec<u8> = tone(RATE, 1.0)
                .iter()
                .flat_map(|v| ((v * 32767.0) as i16).to_le_bytes())
                .collect();
            let mut heard = Vec::new();
            for chunk in pcm.chunks(960 * 2) {
                line.hear(chunk);
                let mut buffer = vec![1; f.rate as usize / 50 * f.frame()];
                line.microphone(f, &mut buffer);
                heard.extend(buffer.chunks_exact(f.frame()).map(|b| f.read(b)));
            }
            let steady = &heard[heard.len() / 2..];
            assert!((pitch(steady, f.rate) - 440.0).abs() < 5.0, "{f:?}");
            let peak = steady.iter().fold(0f32, |a, b| a.max(b.abs()));
            assert!((peak - 0.5).abs() < 0.03, "{f:?}: {peak}");
        }
    }

    #[test]
    fn a_reply_is_taken_from_the_speaker_in_any_format() {
        for f in formats() {
            let (mut line, mut got, mut pcm) = (Line::new(), Vec::new(), Vec::new());
            line.connect(true);
            for part in tone(f.rate, 1.0).chunks(f.rate as usize / 100) {
                let mut buffer = vec![0; part.len() * f.frame()];
                for (b, v) in buffer.chunks_exact_mut(f.frame()).zip(part) {
                    f.write(b, *v);
                }
                line.speaker(f, &buffer);
                line.take_reply(&mut pcm);
                got.extend_from_slice(&pcm);
            }
            let s: Vec<f32> = got
                .as_chunks()
                .0
                .iter()
                .map(|b| i16::from_le_bytes(*b) as f32 / 32768.0)
                .collect();
            assert!((s.len() as i64 - RATE as i64).abs() < 50, "{f:?}");
            assert!((pitch(&s, RATE) - 440.0).abs() < 5.0, "{f:?}");
        }
    }

    #[test]
    fn a_lost_connection_leaves_silence() {
        let f = Format {
            rate: RATE,
            channels: 1,
            sample: Sample::I16,
        };
        let mut line = Line::new();
        assert!(!line.taken);
        line.connect(true);
        line.hear(&[1; 20_000]);
        line.connect(false);
        let mut buffer = [9; 960];
        line.microphone(f, &mut buffer);
        assert!(line.taken && buffer.iter().all(|b| *b == 0));
        let mut pcm = Vec::new();
        line.speaker(f, &[9; 960]);
        line.take_reply(&mut pcm);
        assert!(pcm.is_empty());
    }

    #[test]
    fn delay_cannot_build_up_and_gaps_are_silent() {
        let f = Format {
            rate: RATE,
            channels: 1,
            sample: Sample::I16,
        };
        let mut line = Line::new();
        line.hear(&[1; 200_000]);
        assert_eq!(line.voice.len(), LIMIT);
        let mut all = vec![0; (LIMIT + 480) * 2];
        line.microphone(f, &mut all);
        assert!(all[all.len() - 400..].iter().all(|b| *b == 0));
        // A little is not enough to start again.
        line.hear(&[1; 960]);
        let mut next = [9; 480];
        line.microphone(f, &mut next);
        assert!(next.iter().all(|b| *b == 0));
    }
}
