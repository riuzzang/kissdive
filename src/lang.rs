//! Which language KissDive listens in, answers in and shows on the bar: Korean or English.
//!
//! Taken, in this order, from KISSDIVE_LANG, from what was last picked in the menu, and from the
//! language the computer itself is set to.

use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Lang {
    Ko = 0,
    En = 1,
}

static LANG: AtomicU8 = AtomicU8::new(Lang::Ko as u8);

pub fn lang() -> Lang {
    if LANG.load(Ordering::Relaxed) == Lang::En as u8 { Lang::En } else { Lang::Ko }
}

/// The Korean or the English one of two, whichever the user is set to.
pub fn pick<T>(ko: T, en: T) -> T {
    match lang() {
        Lang::Ko => ko,
        Lang::En => en,
    }
}

/// The code speech recognition wants.
pub fn code() -> &'static str {
    pick("ko", "en")
}

fn parse(text: &str) -> Option<Lang> {
    let text = text.trim().trim_matches(['"', '\'', ',']).to_lowercase();
    if text.starts_with("ko") || text.starts_with("한국") {
        Some(Lang::Ko)
    } else if text.starts_with("en") || text.starts_with("영어") {
        Some(Lang::En)
    } else {
        None
    }
}

fn saved_file() -> std::path::PathBuf {
    crate::platform::data_dir().join("language.txt")
}

/// Work out the language once, at the start.
pub fn init() {
    let chosen = std::env::var("KISSDIVE_LANG")
        .ok()
        .and_then(|v| parse(&v))
        .or_else(|| std::fs::read_to_string(saved_file()).ok().and_then(|v| parse(&v)))
        .unwrap_or_else(of_the_computer);
    LANG.store(chosen as u8, Ordering::Relaxed);
}

/// Switch to the other language and remember it for next time.
pub fn toggle() -> Lang {
    let new = pick(Lang::En, Lang::Ko);
    LANG.store(new as u8, Ordering::Relaxed);
    let file = saved_file();
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Err(e) = std::fs::write(&file, pick("ko", "en")) {
        crate::log::line(format!("kissdive: could not save the language: {e}"));
    }
    new
}

/// Korean when the computer is set to Korean, English otherwise.
#[cfg(windows)]
fn of_the_computer() -> Lang {
    // The low ten bits name the language; 0x12 is Korean.
    let id = unsafe { windows::Win32::Globalization::GetUserDefaultUILanguage() };
    if id & 0x3ff == 0x12 { Lang::Ko } else { Lang::En }
}

/// Korean when the Mac's first language is Korean, English otherwise. Korean too when the Mac will
/// not say: that is what KissDive spoke before it had a choice.
#[cfg(not(windows))]
fn of_the_computer() -> Lang {
    let listed = std::process::Command::new("/usr/bin/defaults").args(["read", "-g", "AppleLanguages"]).output();
    match listed {
        Ok(out) if out.status.success() => first_of_list(&String::from_utf8_lossy(&out.stdout)).unwrap_or(Lang::En),
        _ => Lang::Ko,
    }
}

/// The first language in what `defaults read -g AppleLanguages` prints: `(\n "ko-KR",\n "en-KR"\n)`.
#[cfg_attr(windows, allow(dead_code))]
fn first_of_list(printed: &str) -> Option<Lang> {
    printed.lines().map(str::trim).find(|line| !line.is_empty() && *line != "(" && *line != ")").map(|line| {
        parse(line).filter(|l| *l == Lang::Ko).unwrap_or(Lang::En)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_ways_a_language_is_written() {
        assert_eq!(parse("ko"), Some(Lang::Ko));
        assert_eq!(parse(" Korean\n"), Some(Lang::Ko));
        assert_eq!(parse("ko-KR"), Some(Lang::Ko));
        assert_eq!(parse("한국어"), Some(Lang::Ko));
        assert_eq!(parse("en"), Some(Lang::En));
        assert_eq!(parse("English"), Some(Lang::En));
        assert_eq!(parse("en_US"), Some(Lang::En));
        assert_eq!(parse("fr"), None);
        assert_eq!(parse(""), None);
    }

    #[test]
    fn takes_the_first_language_a_mac_lists() {
        assert_eq!(first_of_list("(\n    \"ko-KR\",\n    \"en-KR\"\n)\n"), Some(Lang::Ko));
        assert_eq!(first_of_list("(\n    \"en-US\",\n    \"ko-KR\"\n)\n"), Some(Lang::En));
        assert_eq!(first_of_list("(\n    \"ja-JP\"\n)\n"), Some(Lang::En));
        assert_eq!(first_of_list(""), None);
    }
}
