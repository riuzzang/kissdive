//! Windows: the voice that comes with Windows (SAPI), and playing a sound held in memory.

use anyhow::{anyhow, Result};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Media::Speech::{
    ISpVoice, SpVoice, SPF_ASYNC, SPF_IS_XML, SPF_PURGEBEFORESPEAK, SPRS_DONE, SPVOICESTATUS,
};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_MULTITHREADED};

use crate::tts::PCM_RATE;

/// Play a WAV held in memory and wait until it ends, or until `stop` turns true.
pub fn play(wav: &[u8], stop: &AtomicBool) {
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

/// The Windows voice. Belongs to the thread that made it.
pub struct Native {
    voice: ISpVoice,
}

impl Native {
    pub fn new() -> Result<Self> {
        unsafe {
            // Fine if COM is already set up on this thread.
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let voice: ISpVoice = CoCreateInstance(&SpVoice, None, CLSCTX_ALL)
                .map_err(|e| anyhow!("starting the Windows voice: {e}"))?;
            // A little quicker than the default reading pace.
            let _ = voice.SetRate(2);
            Ok(Self { voice })
        }
    }

    /// Speak and wait until it is finished, or until `stop` turns true.
    pub fn say(&self, text: &str, stop: &AtomicBool) -> Result<()> {
        // 412 is Korean, 409 English; without such a voice installed Windows falls back to its default one.
        let language = crate::lang::pick("412", "409");
        let xml = format!("<voice required=\"Language={language}\">{}</voice>", escape(text));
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

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escape_makes_text_safe_inside_xml() {
        assert_eq!(escape("3 < 5 & \"a\""), "3 &lt; 5 &amp; &quot;a&quot;");
    }
}
