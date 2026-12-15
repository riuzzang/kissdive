//! Telling the user's voice from the PC's own sound.
//!
//! Whatever the PC plays (a video, music, KissDive's own voice) comes out of the speakers and back
//! into the microphone. The program can listen to exactly what is being played (loopback capture),
//! so an echo canceller can take that sound out of the microphone signal and leave the person.

use anyhow::{anyhow, Context, Result};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use sonora::config::EchoCanceller;
use sonora::{AudioProcessing, Config, StreamConfig};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use crate::audio::{Downsampler, WHISPER_RATE};

/// The canceller works on 10 ms pieces.
pub const FRAME: usize = (WHISPER_RATE / 100) as usize;
/// The microphone is held back this many pieces, so that the played sound always reaches the
/// canceller before its echo does, whichever of the two streams Windows happens to deliver first.
const MIC_DELAY_FRAMES: usize = 8;
/// Played sound waiting to be matched; more than this means the microphone stopped asking.
const MAX_QUEUED: usize = WHISPER_RATE as usize / 2;

pub struct Canceller {
    apm: AudioProcessing,
    played: Arc<Mutex<VecDeque<f32>>>,
    held: VecDeque<Vec<f32>>,
}

impl Canceller {
    /// One 10 ms piece of microphone sound in, the same length out with the PC's sound removed.
    /// The output runs `MIC_DELAY_FRAMES` pieces behind the input.
    pub fn process(&mut self, mic: &[f32]) -> Vec<f32> {
        let mut render = vec![0.0f32; FRAME];
        {
            let mut played = self.played.lock().unwrap();
            for slot in render.iter_mut() {
                match played.pop_front() {
                    Some(s) => *slot = s,
                    None => break,
                }
            }
        }
        let mut unused = vec![0.0f32; FRAME];
        let _ = self.apm.process_render_f32(&[&render], &mut [&mut unused]);

        self.held.push_back(mic.to_vec());
        if self.held.len() <= MIC_DELAY_FRAMES {
            return vec![0.0; FRAME];
        }
        let delayed = self.held.pop_front().unwrap();
        let mut clean = vec![0.0f32; FRAME];
        match self.apm.process_capture_f32(&[&delayed], &mut [&mut clean]) {
            Ok(_) => clean,
            Err(_) => delayed,
        }
    }
}

/// Start listening to what the PC plays, and build a canceller fed by it.
/// The stream must be kept alive for as long as the canceller is used.
pub fn start() -> Result<(Canceller, cpal::Stream)> {
    let device = cpal::default_host()
        .default_output_device()
        .context("no speaker device found")?;
    let supported = device.default_output_config().map_err(|e| anyhow!("speaker device: {e}"))?;
    let format = supported.sample_format();
    let config: cpal::StreamConfig = supported.into();
    let channels = config.channels as usize;
    let rate = u32::from(config.sample_rate);

    let played = Arc::new(Mutex::new(VecDeque::<f32>::new()));
    let queue = played.clone();
    let mut down = Downsampler::new(rate, WHISPER_RATE)?;
    let mut feed = move |mono: &mut dyn Iterator<Item = f32>| {
        let mut queue = queue.lock().unwrap();
        for s in mono {
            if let Some(s) = down.push(s) {
                queue.push_back(s);
            }
        }
        while queue.len() > MAX_QUEUED {
            queue.pop_front();
        }
    };
    // Windows reports a dropped buffer now and then; once in the log is enough.
    let on_error = |e| {
        static SAID: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if !SAID.swap(true, std::sync::atomic::Ordering::Relaxed) {
            crate::log::line(format!("kissdive: loopback error (later ones are not logged): {e}"));
        }
    };

    // Opening an input stream on an output device is how WASAPI gives loopback capture.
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
        other => return Err(anyhow!("speaker sample format {other:?} is not supported")),
    }
    .map_err(|e| anyhow!("opening loopback capture: {e}"))?;
    stream.play().map_err(|e| anyhow!("starting loopback capture: {e}"))?;

    let apm = AudioProcessing::builder()
        .config(Config { echo_canceller: Some(EchoCanceller::default()), ..Default::default() })
        .capture_config(StreamConfig::new(WHISPER_RATE, 1))
        .render_config(StreamConfig::new(WHISPER_RATE, 1))
        .build();
    Ok((Canceller { apm, played, held: VecDeque::new() }, stream))
}

/// False when the user turned it off with KISSDIVE_AEC=off.
pub fn enabled() -> bool {
    !std::env::var("KISSDIVE_AEC").is_ok_and(|v| v.eq_ignore_ascii_case("off"))
}
