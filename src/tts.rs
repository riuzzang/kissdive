//! Speaking answers aloud with the voice that comes with Windows (SAPI). Nothing leaves the PC.

use anyhow::{anyhow, Result};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Media::Speech::{
    ISpVoice, SpVoice, SPF_ASYNC, SPF_IS_XML, SPF_PURGEBEFORESPEAK, SPRS_DONE, SPVOICESTATUS,
};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_MULTITHREADED};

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
const PCM_RATE: u32 = 24_000;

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
            })?;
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

/// Play a WAV held in memory and wait until it ends, or until `stop` turns true.
fn play(wav: &[u8], stop: &AtomicBool) {
    use windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT, SND_PURGE};
    let seconds = wav.len().saturating_sub(44) as f64 / (PCM_RATE as f64 * 2.0);
    let started = std::time::Instant::now();
    unsafe {
        // The buffer must stay alive while it plays; it does, we wait right here.
        let _ = PlaySoundW(PCWSTR(wav.as_ptr() as *const u16), None, SND_MEMORY | SND_ASYNC | SND_NODEFAULT);
        while started.elapsed().as_secs_f64() < seconds + 0.15 {
            if stop.load(Ordering::Relaxed) {
                break;
            }
            std::thread::sleep(Duration::from_millis(40));
        }
        let _ = PlaySoundW(PCWSTR::null(), None, SND_PURGE);
    }
}

/// Belongs to the thread that made it.
pub struct Voice {
    voice: ISpVoice,
    eleven: Option<Eleven>,
}

impl Voice {
    pub fn new() -> Result<Self> {
        unsafe {
            // Fine if COM is already set up on this thread.
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let voice: ISpVoice = CoCreateInstance(&SpVoice, None, CLSCTX_ALL)
                .map_err(|e| anyhow!("starting the Windows voice: {e}"))?;
            // A little quicker than the default reading pace.
            let _ = voice.SetRate(2);
            Ok(Self { voice, eleven: Eleven::from_env() })
        }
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
                // Say it anyway, with the Windows voice.
                Err(e) => crate::log::line(format!("kissdive: {e:#}; using the Windows voice")),
            }
        }
        // 412 is Korean; without a Korean voice installed Windows falls back to its default one.
        let xml = format!("<voice required=\"Language=412\">{}</voice>", escape(&text));
        let flags = (SPF_ASYNC.0 | SPF_IS_XML.0 | SPF_PURGEBEFORESPEAK.0) as u32;
        unsafe {
            self.voice
                .Speak(&HSTRING::from(xml), flags, None)
                .map_err(|e| anyhow!("speaking: {e}"))?;
            loop {
                std::thread::sleep(Duration::from_millis(60));
                if stop.load(Ordering::Relaxed) {
                    let _ = self.voice.Speak(PCWSTR::null(), SPF_PURGEBEFORESPEAK.0 as u32, None);
                    return Ok(());
                }
                let mut status = SPVOICESTATUS::default();
                if self.voice.GetStatus(&mut status, std::ptr::null_mut()).is_err()
                    || status.dwRunningState == SPRS_DONE.0 as u32
                {
                    return Ok(());
                }
            }
        }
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

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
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

    #[test]
    fn escape_makes_text_safe_inside_xml() {
        assert_eq!(escape("3 < 5 & \"a\""), "3 &lt; 5 &amp; &quot;a&quot;");
    }
}
