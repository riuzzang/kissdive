//! Microphone capture, cut into utterances by loudness.

use anyhow::{anyhow, Context, Result};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::collections::VecDeque;

pub const WHISPER_RATE: u32 = 16_000;

/// Sound is looked at in slices this long.
const FRAME_MS: u32 = 20;
/// Sound kept from before speech was noticed, so a soft first syllable is not cut off.
const PRE_ROLL_MS: u32 = 600;
const END_SILENCE_MS: u32 = 900;
const MIN_SPEECH_MS: u32 = 250;
const MAX_UTTERANCE_MS: u32 = 20_000;
const MIN_THRESHOLD: f32 = 0.015;

pub enum Heard {
    /// Speech just started.
    Started,
    /// A whole utterance, 16 kHz mono.
    Utterance(Vec<f32>),
}

/// What to do with the sound right now.
#[derive(Clone, Copy, PartialEq)]
pub enum Gate {
    /// Listen for commands.
    Open,
    /// KissDive is talking: listen only for someone clearly talking over it.
    Strict,
    /// Busy acting: throw the sound away.
    Closed,
}

/// Gets each 10 ms piece twice: as the microphone heard it, and with the PC's own sound removed.
pub type Tap = Box<dyn FnMut(&[f32], &[f32]) + Send>;

/// Keeps the microphone (and the loopback capture, if any) open while it lives.
pub struct Recorder {
    _stream: cpal::Stream,
    _loopback: Option<cpal::Stream>,
}

/// Everything between the raw microphone samples and whole utterances.
struct Front {
    down: Downsampler,
    frame: Vec<f32>,
    canceller: Option<crate::echo::Canceller>,
    cutter: Cutter,
    tap: Option<Tap>,
}

impl Front {
    fn push(&mut self, sample: f32, gate: Gate, on_heard: &impl Fn(Heard)) {
        let Some(sample) = self.down.push(sample) else {
            return;
        };
        self.frame.push(sample);
        if self.frame.len() < crate::echo::FRAME {
            return;
        }
        // The canceller is fed even when nobody is listened to, so it stays tuned to the room.
        let clean = match &mut self.canceller {
            Some(canceller) => canceller.process(&self.frame),
            None => self.frame.clone(),
        };
        if let Some(tap) = &mut self.tap {
            tap(&self.frame, &clean);
        }
        self.frame.clear();
        if gate == Gate::Closed {
            self.cutter.reset();
            return;
        }
        self.cutter.strict = gate == Gate::Strict;
        for s in clean {
            if let Some(heard) = self.cutter.push(s) {
                on_heard(heard);
            }
        }
    }
}

impl Recorder {
    pub fn start(
        gate: impl Fn() -> Gate + Send + 'static,
        tap: Option<Tap>,
        on_heard: impl Fn(Heard) + Send + 'static,
    ) -> Result<Self> {
        let device = cpal::default_host()
            .default_input_device()
            .context("no microphone found")?;
        let supported = device.default_input_config().map_err(|e| anyhow!("microphone: {e}"))?;
        let format = supported.sample_format();
        let config: cpal::StreamConfig = supported.into();
        let channels = config.channels as usize;
        let rate = u32::from(config.sample_rate);

        // Without loopback capture it still works, it just cannot tell the PC's sound from a person.
        let (canceller, loopback) = if crate::echo::enabled() {
            match crate::echo::start() {
                Ok((canceller, stream)) => (Some(canceller), Some(stream)),
                Err(e) => {
                    crate::log::line(format!("kissdive: echo cancelling is off: {e:#}"));
                    (None, None)
                }
            }
        } else {
            (None, None)
        };

        let mut front = Front {
            down: Downsampler::new(rate, WHISPER_RATE)?,
            frame: Vec::with_capacity(crate::echo::FRAME),
            canceller,
            cutter: Cutter::new(WHISPER_RATE),
            tap,
        };
        let mut feed = move |mono: &mut dyn Iterator<Item = f32>| {
            let gate = gate();
            for s in mono {
                front.push(s, gate, &on_heard);
            }
        };
        let on_error = |e| crate::log::line(format!("kissdive: microphone error: {e}"));

        let stream = match format {
            cpal::SampleFormat::F32 => device.build_input_stream(
                config,
                move |data: &[f32], _: &cpal::InputCallbackInfo| {
                    feed(&mut data.chunks(channels).map(|c| c.iter().sum::<f32>() / channels as f32));
                },
                on_error,
                None,
            ),
            cpal::SampleFormat::I16 => device.build_input_stream(
                config,
                move |data: &[i16], _: &cpal::InputCallbackInfo| {
                    feed(&mut data.chunks(channels).map(|c| {
                        c.iter().map(|v| *v as f32 / 32768.0).sum::<f32>() / channels as f32
                    }));
                },
                on_error,
                None,
            ),
            other => return Err(anyhow!("microphone sample format {other:?} is not supported")),
        }
        .map_err(|e| anyhow!("opening microphone: {e}"))?;
        stream.play().map_err(|e| anyhow!("starting microphone: {e}"))?;
        Ok(Self { _stream: stream, _loopback: loopback })
    }
}

/// Brings a stream of samples down to a lower rate, one sample at a time. Each output sample is
/// the average of the input it covers.
pub struct Downsampler {
    step: f64,
    position: f64,
    sum: f32,
    count: u32,
}

impl Downsampler {
    pub fn new(from: u32, to: u32) -> Result<Self> {
        if from < to {
            return Err(anyhow!("audio device runs at {from} Hz; at least {to} Hz is needed"));
        }
        Ok(Self { step: from as f64 / to as f64, position: 0.0, sum: 0.0, count: 0 })
    }

    pub fn push(&mut self, sample: f32) -> Option<f32> {
        self.sum += sample;
        self.count += 1;
        self.position += 1.0;
        if self.position < self.step {
            return None;
        }
        self.position -= self.step;
        let out = self.sum / self.count as f32;
        self.sum = 0.0;
        self.count = 0;
        Some(out)
    }
}

/// Finds where speech starts and ends in a stream of mono samples.
pub struct Cutter {
    rate: u32,
    frame_len: usize,
    frame: Vec<f32>,
    pre_roll: VecDeque<f32>,
    speech: Vec<f32>,
    in_speech: bool,
    loud_ms: u32,
    quiet_ms: u32,
    noise: f32,
    /// Ask for more before calling it speech: louder and longer.
    pub strict: bool,
}

impl Cutter {
    pub fn new(rate: u32) -> Self {
        let frame_len = (rate * FRAME_MS / 1000).max(1) as usize;
        Self {
            rate,
            frame_len,
            frame: Vec::with_capacity(frame_len),
            pre_roll: VecDeque::new(),
            speech: Vec::new(),
            in_speech: false,
            loud_ms: 0,
            quiet_ms: 0,
            noise: 0.003,
            strict: false,
        }
    }

    pub fn reset(&mut self) {
        self.frame.clear();
        self.pre_roll.clear();
        self.speech.clear();
        self.in_speech = false;
        self.loud_ms = 0;
        self.quiet_ms = 0;
    }

    pub fn push(&mut self, sample: f32) -> Option<Heard> {
        self.frame.push(sample);
        if self.frame.len() < self.frame_len {
            return None;
        }
        let frame = std::mem::take(&mut self.frame);
        let rms = (frame.iter().map(|s| s * s).sum::<f32>() / frame.len() as f32).sqrt();
        let bar = (self.noise * 3.5).max(MIN_THRESHOLD);
        let loud = rms > if self.strict { bar * 2.5 } else { bar };

        if !self.in_speech {
            if !loud {
                // Follow the room's background level slowly.
                self.noise = self.noise * 0.95 + rms * 0.05;
                self.loud_ms = 0;
            } else {
                self.loud_ms += FRAME_MS;
            }
            self.pre_roll.extend(frame.iter());
            let keep = (self.rate * PRE_ROLL_MS / 1000) as usize;
            while self.pre_roll.len() > keep {
                self.pre_roll.pop_front();
            }
            // Two loud slices in a row, so a single click or pop does not count.
            if self.loud_ms >= FRAME_MS * if self.strict { 12 } else { 2 } {
                self.in_speech = true;
                self.quiet_ms = 0;
                self.speech = self.pre_roll.drain(..).collect();
                return Some(Heard::Started);
            }
            return None;
        }

        self.speech.extend(frame.iter());
        if loud {
            self.loud_ms += FRAME_MS;
            self.quiet_ms = 0;
        } else {
            self.quiet_ms += FRAME_MS;
        }
        let total_ms = (self.speech.len() as u64 * 1000 / self.rate as u64) as u32;
        if self.quiet_ms < END_SILENCE_MS && total_ms < MAX_UTTERANCE_MS {
            return None;
        }
        let speech = std::mem::take(&mut self.speech);
        let loud_ms = self.loud_ms;
        self.reset();
        if loud_ms < MIN_SPEECH_MS {
            return None;
        }
        Some(Heard::Utterance(resample(&speech, self.rate, WHISPER_RATE)))
    }
}

/// How loud the speech itself is, in dB: the level of the loudest fifth of the sound, so that the
/// quiet stretches before, after and between words do not count against it.
pub fn speech_level_db(samples: &[f32]) -> f32 {
    let frame = (WHISPER_RATE * FRAME_MS / 1000) as usize;
    let mut levels: Vec<f32> = samples
        .chunks(frame)
        .map(|c| (c.iter().map(|s| s * s).sum::<f32>() / c.len() as f32).sqrt())
        .collect();
    if levels.is_empty() {
        return -180.0;
    }
    levels.sort_by(|a, b| b.total_cmp(a));
    let top = &levels[..(levels.len() / 5).max(1)];
    20.0 * (top.iter().sum::<f32>() / top.len() as f32).max(1e-9).log10()
}

/// Make quiet speech as loud as loud speech; Whisper hears a quiet microphone worse.
pub fn normalize(samples: &mut [f32]) {
    let peak = samples.iter().fold(0.0f32, |m, s| m.max(s.abs()));
    if peak > 0.001 && peak < 0.8 {
        let gain = (0.8 / peak).min(8.0);
        samples.iter_mut().for_each(|s| *s *= gain);
    }
}

/// Write 16-bit mono WAV, for listening to what the microphone really picked up.
pub fn write_wav(path: &std::path::Path, samples: &[f32], rate: u32) -> std::io::Result<()> {
    let data_len = (samples.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + samples.len() * 2);
    out.extend(b"RIFF");
    out.extend((36 + data_len).to_le_bytes());
    out.extend(b"WAVEfmt ");
    out.extend(16u32.to_le_bytes());
    out.extend(1u16.to_le_bytes());
    out.extend(1u16.to_le_bytes());
    out.extend(rate.to_le_bytes());
    out.extend((rate * 2).to_le_bytes());
    out.extend(2u16.to_le_bytes());
    out.extend(16u16.to_le_bytes());
    out.extend(b"data");
    out.extend(data_len.to_le_bytes());
    for s in samples {
        out.extend(((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
    }
    std::fs::write(path, out)
}

/// Change the sample rate. Going down, each output sample is the average of the input it covers.
pub fn resample(input: &[f32], from: u32, to: u32) -> Vec<f32> {
    if from == to || input.is_empty() {
        return input.to_vec();
    }
    let step = from as f64 / to as f64;
    let out_len = (input.len() as f64 / step).floor() as usize;
    (0..out_len)
        .map(|i| {
            let start = i as f64 * step;
            if step >= 1.0 {
                let a = start as usize;
                let b = (((i + 1) as f64 * step) as usize).clamp(a + 1, input.len());
                input[a..b].iter().sum::<f32>() / (b - a) as f32
            } else {
                let a = start as usize;
                let b = (a + 1).min(input.len() - 1);
                let t = (start - a as f64) as f32;
                input[a] * (1.0 - t) + input[b] * t
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(rate: u32, ms: u32, amp: f32) -> Vec<f32> {
        (0..rate * ms / 1000)
            .map(|i| amp * (i as f32 * 440.0 * std::f32::consts::TAU / rate as f32).sin())
            .collect()
    }

    #[test]
    fn resample_48k_to_16k_keeps_duration() {
        let out = resample(&tone(48_000, 1000, 0.5), 48_000, 16_000);
        assert_eq!(out.len(), 16_000);
    }

    #[test]
    fn normalize_lifts_quiet_sound_and_leaves_loud_alone() {
        let mut quiet = vec![0.0, 0.1, -0.2];
        normalize(&mut quiet);
        assert!((quiet[2] + 0.8).abs() < 1e-4);
        // Very faint sound is lifted only so far, so noise does not become a shout.
        let mut faint = vec![0.0, 0.01];
        normalize(&mut faint);
        assert!((faint[1] - 0.08).abs() < 1e-4);
    }

    #[test]
    fn speech_level_ignores_the_silence_around_the_words() {
        let mut signal = vec![0.0f32; 32_000];
        signal.extend(tone(16_000, 2000, 0.2));
        signal.extend(vec![0.0f32; 32_000]);
        // A 0.2 sine has an RMS of about 0.141, which is -17 dB, however much silence surrounds it.
        assert!((speech_level_db(&signal) + 17.0).abs() < 0.5, "{}", speech_level_db(&signal));
        // Measured over everything, the same sound comes out several dB lower.
        let overall = 10.0 * (signal.iter().map(|s| s * s).sum::<f32>() / signal.len() as f32).log10();
        assert!(overall < -21.0, "{overall}");
        let mut loud = vec![0.5, -0.9];
        normalize(&mut loud);
        assert_eq!(loud, vec![0.5, -0.9]);
    }

    #[test]
    fn downsampler_keeps_duration_and_level() {
        let mut down = Downsampler::new(48_000, 16_000).unwrap();
        let out: Vec<f32> = vec![0.5f32; 48_000].into_iter().filter_map(|s| down.push(s)).collect();
        assert_eq!(out.len(), 16_000);
        assert!(out.iter().all(|s| (s - 0.5).abs() < 1e-6));
        assert!(Downsampler::new(8_000, 16_000).is_err());
    }

    #[test]
    fn strict_cutter_ignores_a_short_burst_that_normally_counts() {
        let rate = 16_000;
        let mut signal = vec![0.0f32; 8000];
        signal.extend(tone(rate, 150, 0.3));
        signal.extend(vec![0.0f32; 32_000]);
        let started = |strict: bool| {
            let mut cutter = Cutter::new(rate);
            cutter.strict = strict;
            signal.iter().filter(|s| matches!(cutter.push(**s), Some(Heard::Started))).count()
        };
        assert_eq!(started(false), 1);
        assert_eq!(started(true), 0);
    }

    #[test]
    fn resample_same_rate_is_identity() {
        let input = vec![0.1, 0.2, 0.3];
        assert_eq!(resample(&input, 16_000, 16_000), input);
    }

    #[test]
    fn cutter_emits_one_utterance_for_speech_between_silence() {
        let rate = 16_000;
        let mut cutter = Cutter::new(rate);
        let mut started = 0;
        let mut utterances = Vec::new();
        let silence = |ms: u32| vec![0.0f32; (rate * ms / 1000) as usize];
        let mut signal = silence(500);
        signal.extend(tone(rate, 800, 0.3));
        signal.extend(silence(1500));
        for s in signal {
            match cutter.push(s) {
                Some(Heard::Started) => started += 1,
                Some(Heard::Utterance(u)) => utterances.push(u),
                None => {}
            }
        }
        assert_eq!(started, 1);
        assert_eq!(utterances.len(), 1);
        let ms = utterances[0].len() as u32 * 1000 / WHISPER_RATE;
        assert!((1800..=2500).contains(&ms), "utterance was {ms} ms");
    }

    #[test]
    fn cutter_ignores_a_short_pop() {
        let rate = 16_000;
        let mut cutter = Cutter::new(rate);
        let mut signal = vec![0.0f32; 8000];
        signal.extend(tone(rate, 60, 0.5));
        signal.extend(vec![0.0f32; 32_000]);
        let utterances = signal
            .into_iter()
            .filter(|s| matches!(cutter.push(*s), Some(Heard::Utterance(_))))
            .count();
        assert_eq!(utterances, 0);
    }
}
