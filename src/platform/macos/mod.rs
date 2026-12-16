//! Everything that talks to macOS directly.

mod ax;
pub mod bar;
mod draw;
pub mod overlay;
mod shell;
pub mod tts;
pub mod win;

pub use shell::search_path;

/// Where the log, the speech models and the kept recordings live:
/// ~/Library/Application Support/kissdive
pub fn data_dir() -> std::path::PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
    std::path::PathBuf::from(home).join("Library").join("Application Support").join("kissdive")
}
