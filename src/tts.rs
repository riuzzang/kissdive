//! Speaking answers aloud. By default with the voice that comes with the system (in
//! `platform::tts`), so nothing leaves the PC; with an ElevenLabs key, with a voice fetched from there.

use anyhow::{anyhow, Result};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use crate::platform::tts::{play, Native};

/// Whether answers are spoken. Switched from the tray menu; starts off with KISSDIVE_VOICE=off.
pub static VOICE_ON: AtomicBool = AtomicBool::new(true);

pub fn init_setting() {
    if std::env::var("KISSDIVE_VOICE").is_ok_and(|v| v.eq_ignore_ascii_case("off")) {
        VOICE_ON.store(false, Ordering::Relaxed);
    }
}

/// A young, bright Korean female voice from the ElevenLabs library ("Yeonmi").
const DEFAULT_VOICE_ID: &str = "QibK7gjlNpN82Hv6VOSk";
/// The quick model; it speaks Korean.
const DEFAULT_TTS_MODEL: &str = "eleven_flash_v2_5";
pub const PCM_RATE: u32 = 24_000;

struct Eleven {
    key: String,
    voice_id: String,
    model: String,
    agent: ureq::Agent,
}

impl Eleven {
    fn from_env() -> Option<Self> {
        let key = std::env::var("ELEVENLABS_API_KEY")
            .ok()
            .filter(|k| !k.trim().is_empty())
            .or_else(|| {
                let file = std::env::var("ELEVENLABS_API_KEY_FILE").ok()?;
                key_from_file(&std::fs::read_to_string(file).ok()?)
            })
            // An app started from Finder or the Start menu sees no environment variables the user
            // set in a terminal, so the key is also looked for in a file in the data folder.
            .or_else(|| key_from_file(&std::fs::read_to_string(key_file()).ok()?))?;
        let agent = ureq::Agent::config_builder()
            // IPv4 only: with both families a stalled IPv6 route held every request until it timed out.
            .ip_family(ureq::config::IpFamily::Ipv4Only)
            .timeout_global(Some(Duration::from_secs(15)))
            .build()
            .into();
        Some(Self {
            key: key.trim().to_string(),
            voice_id: std::env::var("KISSDIVE_VOICE_ID").unwrap_or_else(|_| DEFAULT_VOICE_ID.into()),
            model: std::env::var("KISSDIVE_TTS_MODEL").unwrap_or_else(|_| DEFAULT_TTS_MODEL.into()),
            agent,
        })
    }

    /// Fetch the speech as a WAV file in memory.
    fn fetch(&self, text: &str) -> Result<Vec<u8>> {
        let url = format!(
            "https://api.elevenlabs.io/v1/text-to-speech/{}?output_format=pcm_{PCM_RATE}",
            self.voice_id
        );
        let body = serde_json::json!({"text": text, "model_id": self.model, "language_code": "ko"});
        let mut response = self
            .agent
            .post(&url)
            .header("xi-api-key", &self.key)
            .header("content-type", "application/json")
            .send(body.to_string())
            .map_err(|e| anyhow!("ElevenLabs: {e}"))?;
        let pcm = response.body_mut().read_to_vec().map_err(|e| anyhow!("ElevenLabs: {e}"))?;
        if pcm.len() < 2 {
            return Err(anyhow!("ElevenLabs sent no sound"));
        }
        Ok(wav(&pcm))
    }
}

/// Where the key is looked for when no environment variable names one: `elevenlabs.key` in the
/// data folder.
fn key_file() -> std::path::PathBuf {
    crate::platform::data_dir().join("elevenlabs.key")
}

/// The key from a file that is either the bare key or a .env file with ELEVENLABS_API_KEY=...
fn key_from_file(content: &str) -> Option<String> {
    let line = content
        .lines()
        .find_map(|l| l.trim().strip_prefix("ELEVENLABS_API_KEY").map(|rest| rest.trim_start()))
        .and_then(|rest| rest.strip_prefix('='));
    let key = line.unwrap_or(content).trim().trim_matches(['"', '\'']).trim();
    (!key.is_empty() && !key.contains(char::is_whitespace)).then(|| key.to_string())
}

/// Put a WAV header in front of 16-bit mono samples.
fn wav(pcm: &[u8]) -> Vec<u8> {
    let len = pcm.len() as u32;
    let mut out = Vec::with_capacity(44 + pcm.len());
    out.extend(b"RIFF");
    out.extend((36 + len).to_le_bytes());
    out.extend(b"WAVEfmt ");
    out.extend(16u32.to_le_bytes());
    out.extend(1u16.to_le_bytes());
    out.extend(1u16.to_le_bytes());
    out.extend(PCM_RATE.to_le_bytes());
    out.extend((PCM_RATE * 2).to_le_bytes());
    out.extend(2u16.to_le_bytes());
    out.extend(16u16.to_le_bytes());
    out.extend(b"data");
    out.extend(len.to_le_bytes());
    out.extend(pcm);
    out
}

/// Belongs to the thread that made it.
pub struct Voice {
    native: Native,
    eleven: Option<Eleven>,
}

impl Voice {
    pub fn new() -> Result<Self> {
        Ok(Self { native: Native::new()?, eleven: Eleven::from_env() })
    }

    /// Speak and wait until it is finished, or until `stop` turns true.
    pub fn say(&self, text: &str, stop: &AtomicBool) -> Result<()> {
        let text = speakable(text);
        if text.is_empty() {
            return Ok(());
        }
        if let Some(eleven) = &self.eleven {
            let started = std::time::Instant::now();
            match eleven.fetch(&text) {
                Ok(wav) => {
                    crate::log::line(format!(
                        "kissdive: voice ready in {} ms (ElevenLabs)",
                        started.elapsed().as_millis()
                    ));
                    play(&wav, stop);
                    return Ok(());
                }
                // Say it anyway, with the system's own voice.
                Err(e) => crate::log::line(format!("kissdive: {e:#}; using the built-in voice")),
            }
        }
        self.native.say(&text, stop)
    }
}

/// Drop what reads badly aloud: markdown marks, bracketed asides, repeated spaces.
pub fn speakable(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut depth = 0u32;
    for c in text.chars() {
        match c {
            '(' | '（' => depth += 1,
            ')' | '）' => depth = depth.saturating_sub(1),
            _ if depth > 0 => {}
            '*' | '`' | '#' | '_' | '~' | '|' | '>' => {}
            '\n' | '\r' | '\t' => out.push(' '),
            _ => out.push(c),
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speakable_strips_markdown_and_asides() {
        assert_eq!(speakable("**계산기**를 열었어요 (창 제목: `계산기`)."), "계산기를 열었어요 .");
        assert_eq!(speakable("첫째 줄\n- 둘째 줄"), "첫째 줄 - 둘째 줄");
    }

    #[test]
    fn key_is_read_from_a_bare_file_or_a_dotenv_file() {
        assert_eq!(key_from_file("sk_abc123\n").as_deref(), Some("sk_abc123"));
        assert_eq!(
            key_from_file("OTHER=1\nELEVENLABS_API_KEY = \"sk_abc123\"\nMORE=2\n").as_deref(),
            Some("sk_abc123")
        );
        assert_eq!(key_from_file("OTHER=1\nMORE=2\n"), None);
        assert_eq!(key_from_file(""), None);
    }

    #[test]
    fn wav_header_describes_the_samples() {
        let out = wav(&[0u8; 48_000]);
        assert_eq!(out.len(), 44 + 48_000);
        assert_eq!(&out[0..4], b"RIFF");
        assert_eq!(u32::from_le_bytes(out[24..28].try_into().unwrap()), PCM_RATE);
        assert_eq!(u32::from_le_bytes(out[40..44].try_into().unwrap()), 48_000);
    }
}
