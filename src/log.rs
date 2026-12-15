//! The running program has no console window, so what it does is written to a file:
//! %LOCALAPPDATA%\kissdive\kissdive.log

use std::io::Write;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::Instant;

const MAX_BYTES: u64 = 1_000_000;

pub fn path() -> PathBuf {
    let base = std::env::var("LOCALAPPDATA").unwrap_or_else(|_| ".".into());
    PathBuf::from(base).join("kissdive").join("kissdive.log")
}

/// Write one line, stamped with the seconds since the program started.
pub fn line(text: String) {
    static START: OnceLock<Instant> = OnceLock::new();
    let first = START.get().is_none();
    let since = START.get_or_init(Instant::now).elapsed().as_secs_f32();
    // Still printed, for when it is run from a terminal that captures output.
    println!("{text}");

    let path = path();
    if first {
        let _ = std::fs::create_dir_all(path.parent().unwrap());
        // Start over when the file has grown large.
        if std::fs::metadata(&path).is_ok_and(|m| m.len() > MAX_BYTES) {
            let _ = std::fs::remove_file(&path);
        }
    }
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        if first {
            let _ = writeln!(file, "---- started ----");
        }
        let _ = writeln!(file, "[{since:8.1}s] {text}");
    }
}
