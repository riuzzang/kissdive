//! Speech to text with a local Whisper model.

use anyhow::{anyhow, bail, Result};
use std::path::{Path, PathBuf};
use whisper_rs::{FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters};

/// Best first. The full large-v3 hears short Korean phrases better than the turbo one.
pub const MODEL_FILES: &[&str] = &["ggml-large-v3-q5_0.bin", "ggml-large-v3-turbo-q5_0.bin"];

/// Lines Whisper makes up when it is given noise or silence.
const MADE_UP: &[&str] = &[
    "시청해주셔서 감사합니다",
    "시청해 주셔서 감사합니다",
    "구독과 좋아요",
    "MBC 뉴스",
    "한글자막 by",
    "자막 제공",
    "감사합니다.",
];

pub fn model_path() -> PathBuf {
    if let Ok(p) = std::env::var("KISSDIVE_MODEL_PATH") {
        return PathBuf::from(p);
    }
    let base = std::env::var("LOCALAPPDATA").unwrap_or_else(|_| ".".into());
    let dir = Path::new(&base).join("kissdive").join("models");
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
    use std::io::{Read, Write};
    // Only one download at a time; a second caller waits here and then finds the file.
    static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());

    let path = model_path();
    if path.exists() {
        return Ok(path);
    }
    let dir = path.parent().ok_or_else(|| anyhow!("model path has no folder"))?;
    std::fs::create_dir_all(dir).map_err(|e| anyhow!("creating {}: {e}", dir.display()))?;

    let agent: ureq::Agent = ureq::Agent::config_builder()
        .ip_family(ureq::config::IpFamily::Ipv4Only)
        .timeout_connect(Some(std::time::Duration::from_secs(20)))
        .build()
        .into();
    let response = agent.get(MODEL_URL).call().map_err(|e| anyhow!("downloading the speech model: {e}"))?;
    let total = response.body().content_length().unwrap_or(0);
    let mut reader = response.into_body().into_with_config().limit(u64::MAX).reader();

    // Written under another name first, so a download that was cut off is never taken for a model.
    let part = path.with_extension("part");
    let mut file = std::fs::File::create(&part).map_err(|e| anyhow!("creating {}: {e}", part.display()))?;
    let mut buffer = vec![0u8; 1 << 18];
    let (mut done, mut reported) = (0u64, 0u64);
    loop {
        let n = reader.read(&mut buffer).map_err(|e| anyhow!("downloading the speech model: {e}"))?;
        if n == 0 {
            break;
        }
        file.write_all(&buffer[..n]).map_err(|e| anyhow!("saving the speech model: {e}"))?;
        done += n as u64;
        if done - reported >= 4 << 20 {
            reported = done;
            progress(done, total);
        }
    }
    file.flush().map_err(|e| anyhow!("saving the speech model: {e}"))?;
    drop(file);
    if total > 0 && done != total {
        let _ = std::fs::remove_file(&part);
        bail!("the speech model download stopped early ({done} of {total} bytes)");
    }
    std::fs::rename(&part, &path).map_err(|e| anyhow!("saving the speech model: {e}"))?;
    Ok(path)
}

/// The words for the bar while the model downloads.
pub fn download_caption(done: u64, total: u64) -> String {
    let mb = |bytes: u64| bytes / (1 << 20);
    if total > 0 {
        format!("음성 모델 받는 중 {}% ({} / {} MB)", done * 100 / total, mb(done), mb(total))
    } else {
        format!("음성 모델 받는 중 ({} MB)", mb(done))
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
        params.set_language(Some("ko"));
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
        params.set_initial_prompt("계산기, 크롬, 메모장, 유튜브, 파일 탐색기, 카카오톡.");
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
    if MADE_UP.iter().any(|m| text == *m || (m.chars().count() > 6 && text.contains(m))) {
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
