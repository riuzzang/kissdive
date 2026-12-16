//! Everything that talks to Windows directly.

pub mod bar;
pub mod overlay;
pub mod tray;
pub mod tts;
pub mod win;

/// The PATH to start `claude` with when it differs from this program's own. On Windows it never does.
pub fn search_path() -> Option<std::ffi::OsString> {
    None
}

/// Where the log, the speech models and the kept recordings live: %LOCALAPPDATA%\kissdive
pub fn data_dir() -> std::path::PathBuf {
    let base = std::env::var("LOCALAPPDATA").unwrap_or_else(|_| ".".into());
    std::path::PathBuf::from(base).join("kissdive")
}
