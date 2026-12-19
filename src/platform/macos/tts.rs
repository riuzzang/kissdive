//! macOS: the voice that comes with the Mac (`say`), and playing a sound held in memory (`afplay`).
//! Both are small programs that ship with every Mac; they are started, watched and stopped here.

use anyhow::{Context, Result};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// Words per minute; a little quicker than the default reading pace.
const RATE: &str = "200";
/// The Korean voice installed with macOS.
const KOREAN_VOICE: &str = "Yuna";

/// Wait until the program ends, or stop it when `stop` turns true.
fn wait(mut child: Child, stop: &AtomicBool) {
    loop {
        match child.try_wait() {
            Ok(None) if stop.load(Ordering::Relaxed) => {
                let _ = child.kill();
                let _ = child.wait();
                return;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(40)),
            Ok(Some(_)) | Err(_) => return,
        }
    }
}

fn quiet(command: &mut Command) -> &mut Command {
    command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null())
}

/// Play a WAV held in memory and wait until it ends, or until `stop` turns true.
pub fn play(wav: &[u8], stop: &AtomicBool) {
    let path = std::env::temp_dir().join("kissdive").join("voice.wav");
    let written = std::fs::create_dir_all(path.parent().unwrap_or(&path))
        .and_then(|_| std::fs::write(&path, wav));
    if let Err(e) = written {
        crate::log::line(format!("kissdive: could not save the voice sound: {e}"));
        return;
    }
    match quiet(Command::new("/usr/bin/afplay").arg(&path)).spawn() {
        Ok(child) => wait(child, stop),
        Err(e) => crate::log::line(format!("kissdive: could not play the voice sound: {e}")),
    }
}

/// The Mac's own voice.
pub struct Native {
    /// False when no Korean voice is installed; the system default voice is used then.
    korean: bool,
}

impl Native {
    pub fn new() -> Result<Self> {
        let listed = Command::new("/usr/bin/say")
            .args(["-v", "?"])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .context("starting the Mac voice")?;
        let korean = String::from_utf8_lossy(&listed.stdout)
            .lines()
            .any(|line| line.starts_with(KOREAN_VOICE));
        Ok(Self { korean })
    }

    /// Speak and wait until it is finished, or until `stop` turns true.
    pub fn say(&self, text: &str, stop: &AtomicBool) -> Result<()> {
        let mut command = Command::new("/usr/bin/say");
        // In English the Mac's own default voice does the reading.
        if self.korean && crate::lang::lang() == crate::lang::Lang::Ko {
            command.args(["-v", KOREAN_VOICE]);
        }
        // "--" so that text starting with a dash is not read as an option.
        let child = quiet(command.args(["-r", RATE, "--", text])).spawn().context("speaking")?;
        wait(child, stop);
        Ok(())
    }
}
