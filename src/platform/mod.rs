//! The parts that differ between Windows and macOS. Both sides offer the same modules:
//! `win` (windows, apps, the UI element tree), `bar` (the bar, pointer ring and menu),
//! `overlay` (drawing on the screen) and `tts` (the built-in voice), plus `data_dir`.

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use self::windows::*;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub use self::macos::*;

#[cfg(not(any(windows, target_os = "macos")))]
compile_error!("KissDive runs on Windows and macOS only");
