//! Speech to text with a local Whisper model.

use anyhow::{anyhow, Result};
use std::path::PathBuf;
use whisper_rs::{FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters};

/// Best first. The full large-v3 hears short Korean phrases better than the turbo one.
pub const MODEL_FILES: &[&str] = &["ggml-large-v3-q5_0.bin", "ggml-large-v3-turbo-q5_0.bin"];

/// Lines Whisper makes up when it is given noise or silence.
const MADE_UP: &[&str] = &[
    "시청해주셔서 감사합니다",
    "시청해 주셔서 감사합니다",
    "구독과 좋아요",
    "한글자막 by",
    "Thanks for watching",
    "Thank you for watching",
    "Please subscribe",
    "Subtitles by",
];

/// Made-up lines short enough to be part of a real sentence: dropped only when they are all there is.
const MADE_UP_ALONE: &[&str] = &["감사합니다.", "MBC 뉴스", "자막 제공", "Thank you.", "Thank you", "you", "Bye.", "."];

pub fn model_path() -> PathBuf {
    if let Ok(p) = std::env::var("KISSDIVE_MODEL_PATH") {
        return PathBuf::from(p);
    }
    let dir = crate::platform::data_dir().join("models");
    MODEL_FILES
        .iter()
        .map(|f| dir.join(f))
        .find(|p| p.exists())
        .unwrap_or_else(|| dir.join(MODEL_FILES[0]))
}

/// Where the model is fetched from when it is not on the PC yet.
const MODEL_URL: &str = "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-large-v3-q5_0.bin";

/// Make sure a speech model is on the PC, downloading it (about 1.1 GB) on first use.
/// `progress` is called with bytes received and bytes expected.
pub fn ensure_model(progress: &dyn Fn(u64, u64)) -> Result<PathBuf> {
    let path = model_path();
    crate::fetch::download(MODEL_URL, &path, "the speech model", progress)?;
    Ok(path)
}

/// The words for the bar while the model downloads.
pub fn download_caption(done: u64, total: u64) -> String {
    let mb = |bytes: u64| bytes / (1 << 20);
    if total > 0 {
        let what = crate::lang::pick("음성 모델 받는 중", "Getting the speech model");
        format!("{what} {}% ({} / {} MB)", done * 100 / total, mb(done), mb(total))
    } else {
        format!("{} ({} MB)", crate::lang::pick("음성 모델 받는 중", "Getting the speech model"), mb(done))
    }
}

pub struct Stt {
    ctx: WhisperContext,
}

impl Stt {
    pub fn load() -> Result<Self> {
        // Downloads it first if this is a fresh PC.
        let path = ensure_model(&|_, _| {})?;
        let ctx = WhisperContext::new_with_params(
            path.to_str().ok_or_else(|| anyhow!("model path is not valid text"))?,
            WhisperContextParameters::default(),
        )
        .map_err(|e| anyhow!("loading speech model: {e}"))?;
        Ok(Self { ctx })
    }

    /// `samples`: 16 kHz mono. Returns an empty string when nothing real was said.
    pub fn transcribe(&self, samples: &[f32]) -> Result<String> {
        // Faint sound is leftover from the speakers or room noise, not someone giving a command, and
        // it is exactly what Whisper invents sentences for.
        if crate::audio::speech_level_db(samples) < min_level_db() {
            return Ok(String::new());
        }
        let mut state = self.ctx.create_state().map_err(|e| anyhow!("speech state: {e}"))?;
        let mut params = FullParams::new(SamplingStrategy::BeamSearch { beam_size: 5, patience: -1.0 });
        params.set_language(Some(crate::lang::code()));
        params.set_n_threads(std::thread::available_parallelism().map_or(4, |n| n.get().min(8)) as i32);
        params.set_no_context(true);
        params.set_suppress_blank(true);
        params.set_suppress_nst(true);
        params.set_print_progress(false);
        params.set_print_realtime(false);
        params.set_print_special(false);
        params.set_print_timestamps(false);
        // Names only, to help spelling. Never put a command here: given noise, Whisper repeats this
        // text back, and a repeated "엔터 눌러줘" would be carried out.
        params.set_initial_prompt(crate::lang::pick(
            "계산기, 크롬, 메모장, 유튜브, 파일 탐색기, 카카오톡.",
            "Calculator, Chrome, Notepad, YouTube, File Explorer.",
        ));
        // Half a second of quiet in front: Whisper tends to mishear a word that starts right at the edge.
        let mut padded = vec![0.0f32; 8000];
        padded.extend_from_slice(samples);
        crate::audio::normalize(&mut padded);
        let samples = &padded[..];
        state.full(params, samples).map_err(|e| anyhow!("speech recognition: {e}"))?;

        let mut text = String::new();
        for segment in state.as_iter() {
            if segment.no_speech_probability() > 0.6 {
                continue;
            }
            text.push_str(&segment.to_str_lossy().map_err(|e| anyhow!("{e}"))?);
        }
        Ok(clean(&text))
    }
}

/// Utterances whose loudest part is quieter than this are ignored. Real speech into a desk
/// microphone measured -17 to -28 dB, soft speech included; the sound Whisper made sentences up
/// from measured -33 dB and below.
fn min_level_db() -> f32 {
    std::env::var("KISSDIVE_MIN_LEVEL_DB").ok().and_then(|v| v.parse().ok()).unwrap_or(-31.0)
}

pub fn clean(text: &str) -> String {
    let text = text.trim();
    let lower = text.to_lowercase();
    if MADE_UP_ALONE.iter().any(|m| lower == m.to_lowercase()) || MADE_UP.iter().any(|m| lower.contains(&m.to_lowercase())) {
        return String::new();
    }
    // Sounds are reported in brackets: (박수), [음악].
    if (text.starts_with('(') && text.ends_with(')')) || (text.starts_with('[') && text.ends_with(']')) {
        return String::new();
    }
    text.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_drops_made_up_lines_and_sound_tags() {
        assert_eq!(clean(" 시청해주셔서 감사합니다. "), "");
        assert_eq!(clean("감사합니다."), "");
        assert_eq!(clean("(박수)"), "");
        assert_eq!(clean("[음악]"), "");
    }

    #[test]
    fn download_caption_shows_percent_and_megabytes() {
        assert_eq!(download_caption(512 << 20, 1024 << 20), "음성 모델 받는 중 50% (512 / 1024 MB)");
        assert_eq!(download_caption(10 << 20, 0), "음성 모델 받는 중 (10 MB)");
    }

    #[test]
    fn clean_keeps_real_commands() {
        assert_eq!(clean(" 크롬 열어줘. "), "크롬 열어줘.");
        assert_eq!(clean("메일 보내줘서 감사합니다 라고 써줘"), "메일 보내줘서 감사합니다 라고 써줘");
    }
}
