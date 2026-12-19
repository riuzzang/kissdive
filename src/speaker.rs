//! Telling the owner's voice from other voices, so that only the owner's commands are carried out.
//!
//! A small model turns a stretch of speech into a list of numbers that depends on who is speaking
//! and hardly on what is said. The owner speaks for a while once (enrolling); after that each
//! utterance is compared with what was kept. It all happens on this computer.

use anyhow::{anyhow, bail, Context, Result};
use serde_json::{json, Value};
use sherpa_onnx::{SpeakerEmbeddingExtractor, SpeakerEmbeddingExtractorConfig};
use std::path::PathBuf;
use std::sync::Mutex;

use crate::audio::WHISPER_RATE;

/// WeSpeaker ResNet34, trained on many thousands of speakers in many languages (about 25 MB).
const MODEL_FILE: &str = "wespeaker_en_voxceleb_resnet34_LM.onnx";
const MODEL_URL: &str =
    "https://github.com/k2-fsa/sherpa-onnx/releases/download/speaker-recongition-models/wespeaker_en_voxceleb_resnet34_LM.onnx";

/// How alike an utterance must be to the owner's voice to be taken as theirs: 1 is the same
/// voice, 0 unrelated. On one desk microphone the owner's commands measured 0.51 to 0.60 against
/// an 18 second enrolment, a video's speaker and synthetic voices -0.12 to 0.14.
const DEFAULT_THRESHOLD: f32 = 0.35;
/// Speech shorter than this says too little about the voice to compare.
const MIN_SECONDS: f32 = 0.5;
/// How much speech enrolling collects.
pub const ENROLL_SECONDS: f32 = 15.0;

fn model_path() -> PathBuf {
    crate::platform::data_dir().join("models").join(MODEL_FILE)
}

fn profile_path() -> PathBuf {
    crate::platform::data_dir().join("voice.json")
}

/// The owner's voice as kept on disk, and whether other voices are to be ignored.
#[derive(Clone, Debug, PartialEq)]
pub struct Profile {
    pub embedding: Vec<f32>,
    pub owner_only: bool,
}

impl Profile {
    fn to_json(&self) -> Value {
        json!({"model": MODEL_FILE, "owner_only": self.owner_only, "embedding": self.embedding})
    }

    /// `None` for anything that is not a profile made with the model in use.
    fn from_json(value: &Value) -> Option<Self> {
        if value.get("model").and_then(Value::as_str) != Some(MODEL_FILE) {
            return None;
        }
        let embedding: Vec<f32> = value
            .get("embedding")?
            .as_array()?
            .iter()
            .map(|v| v.as_f64().map(|v| v as f32).filter(|v| v.is_finite()))
            .collect::<Option<_>>()?;
        if embedding.is_empty() {
            return None;
        }
        Some(Self { embedding, owner_only: value.get("owner_only").and_then(Value::as_bool).unwrap_or(true) })
    }
}

static PROFILE: Mutex<Option<Profile>> = Mutex::new(None);

fn profile() -> std::sync::MutexGuard<'static, Option<Profile>> {
    PROFILE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Read the kept voice, if there is one. Called once when the bar starts.
pub fn init() {
    let loaded = std::fs::read_to_string(profile_path())
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|value| Profile::from_json(&value));
    *profile() = loaded;
}

fn save(new: &Profile) -> Result<()> {
    let path = profile_path();
    std::fs::create_dir_all(path.parent().unwrap_or(&path)).context("creating the data folder")?;
    std::fs::write(&path, new.to_json().to_string()).context("saving the voice")
}

/// True when the owner's voice has been enrolled.
pub fn enrolled() -> bool {
    profile().is_some()
}

/// True when voices other than the owner's are being ignored.
pub fn owner_only() -> bool {
    profile().as_ref().is_some_and(|p| p.owner_only)
}

/// Switch ignoring other voices on or off. Does nothing before a voice is enrolled.
pub fn set_owner_only(on: bool) -> Result<()> {
    let mut guard = profile();
    let Some(current) = guard.as_ref() else {
        return Ok(());
    };
    let new = Profile { owner_only: on, ..current.clone() };
    save(&new)?;
    *guard = Some(new);
    Ok(())
}

fn threshold() -> f32 {
    std::env::var("KISSDIVE_VOICE_MATCH").ok().and_then(|v| v.parse().ok()).unwrap_or(DEFAULT_THRESHOLD)
}

/// The words for the bar while the model downloads.
pub fn download_caption(done: u64, total: u64) -> String {
    let mb = |bytes: u64| bytes / (1 << 20);
    if total > 0 {
        let what = crate::lang::pick("목소리 구분 모델 받는 중", "Getting the voice model");
        format!("{what} {}% ({} / {} MB)", done * 100 / total, mb(done), mb(total))
    } else {
        format!("{} ({} MB)", crate::lang::pick("목소리 구분 모델 받는 중", "Getting the voice model"), mb(done))
    }
}

/// Scale to length 1, so that comparing two of them is a plain dot product.
fn normalized(v: &[f32]) -> Vec<f32> {
    let length = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if length <= f32::EPSILON {
        return v.to_vec();
    }
    v.iter().map(|x| x / length).collect()
}

/// How alike two voices are: 1 the same, 0 unrelated.
pub fn similarity(a: &[f32], b: &[f32]) -> f32 {
    if a.len() != b.len() {
        return 0.0;
    }
    normalized(a).iter().zip(normalized(b)).map(|(x, y)| x * y).sum()
}

/// One voice out of several stretches of the same person's speech.
fn average(embeddings: &[Vec<f32>]) -> Option<Vec<f32>> {
    let first = embeddings.first()?;
    let mut sum = vec![0.0f32; first.len()];
    for embedding in embeddings.iter().filter(|e| e.len() == first.len()) {
        for (total, x) in sum.iter_mut().zip(normalized(embedding)) {
            *total += x;
        }
    }
    Some(normalized(&sum))
}

/// What comparing an utterance with the owner's voice came to.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Verdict {
    /// Nobody is enrolled, or the check is switched off.
    NotChecked,
    Owner(f32),
    Other(f32),
    /// Too short to tell; let through, since it is the short commands ("엔터") that are short.
    TooShort,
}

impl Verdict {
    pub fn is_other(self) -> bool {
        matches!(self, Verdict::Other(_))
    }
}

pub struct Speaker {
    extractor: SpeakerEmbeddingExtractor,
}

impl Speaker {
    /// Load the model, downloading it first (about 25 MB) when it is not on the computer yet.
    pub fn load(progress: &dyn Fn(u64, u64)) -> Result<Self> {
        let path = model_path();
        crate::fetch::download(MODEL_URL, &path, "the voice model", progress)?;
        let config = SpeakerEmbeddingExtractorConfig {
            model: Some(path.to_str().ok_or_else(|| anyhow!("model path is not valid text"))?.to_string()),
            num_threads: 2,
            ..Default::default()
        };
        let extractor = SpeakerEmbeddingExtractor::create(&config).context("loading the voice model")?;
        Ok(Self { extractor })
    }

    /// `samples`: 16 kHz mono speech.
    pub fn embed(&self, samples: &[f32]) -> Result<Vec<f32>> {
        let stream = self.extractor.create_stream().context("starting a voice comparison")?;
        stream.accept_waveform(WHISPER_RATE as i32, samples);
        stream.input_finished();
        if !self.extractor.is_ready(&stream) {
            bail!("too little speech to tell the voice from");
        }
        self.extractor.compute(&stream).map(|e| normalized(&e)).context("working out the voice")
    }

    /// Is this utterance the owner speaking?
    pub fn check(&self, samples: &[f32]) -> Verdict {
        let Some(owner) = profile().as_ref().filter(|p| p.owner_only).map(|p| p.embedding.clone()) else {
            return Verdict::NotChecked;
        };
        if (samples.len() as f32) < MIN_SECONDS * WHISPER_RATE as f32 {
            return Verdict::TooShort;
        }
        match self.embed(samples) {
            Ok(embedding) => {
                let score = similarity(&owner, &embedding);
                if score >= threshold() { Verdict::Owner(score) } else { Verdict::Other(score) }
            }
            Err(_) => Verdict::TooShort,
        }
    }

    /// Keep the voice heard in `utterances` as the owner's, and start ignoring other voices.
    pub fn enroll(&self, utterances: &[Vec<f32>]) -> Result<()> {
        let embeddings: Vec<Vec<f32>> = utterances.iter().filter_map(|u| self.embed(u).ok()).collect();
        let embedding = average(&embeddings).context("there was too little speech to learn the voice from")?;
        let new = Profile { embedding, owner_only: true };
        save(&new)?;
        *profile() = Some(new);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_direction_is_fully_alike_and_a_right_angle_not_at_all() {
        assert!((similarity(&[1.0, 2.0, 3.0], &[2.0, 4.0, 6.0]) - 1.0).abs() < 1e-5);
        assert!(similarity(&[1.0, 0.0], &[0.0, 5.0]).abs() < 1e-6);
        assert_eq!(similarity(&[1.0, 0.0], &[1.0, 0.0, 0.0]), 0.0);
    }

    #[test]
    fn the_average_gives_every_stretch_the_same_weight() {
        let voice = average(&[vec![10.0, 0.0], vec![0.0, 0.1]]).unwrap();
        assert!((voice[0] - voice[1]).abs() < 1e-5, "{voice:?}");
        assert!((voice.iter().map(|x| x * x).sum::<f32>() - 1.0).abs() < 1e-5);
        assert_eq!(average(&[]), None);
    }

    #[test]
    fn a_profile_survives_being_saved_and_read_back() {
        let kept = Profile { embedding: vec![0.25, -0.5, 1.0], owner_only: false };
        assert_eq!(Profile::from_json(&kept.to_json()), Some(kept));
    }

    #[test]
    fn a_profile_from_another_model_or_a_broken_one_is_not_used() {
        assert_eq!(Profile::from_json(&json!({"model": "other.onnx", "embedding": [1.0]})), None);
        assert_eq!(Profile::from_json(&json!({"model": MODEL_FILE, "embedding": []})), None);
        assert_eq!(Profile::from_json(&json!({"model": MODEL_FILE, "embedding": ["x"]})), None);
        assert_eq!(Profile::from_json(&json!({"model": MODEL_FILE})), None);
    }

    #[test]
    fn download_caption_shows_percent_and_megabytes() {
        assert_eq!(download_caption(5 << 20, 25 << 20), "목소리 구분 모델 받는 중 20% (5 / 25 MB)");
    }
}
