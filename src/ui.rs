//! What the bar shows and what its menu offers. The windows themselves are drawn per platform,
//! in `platform::bar`.

use anyhow::Result;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Mutex, OnceLock};

use crate::lang::pick;

#[derive(Clone, Copy, PartialEq, Debug)]
#[repr(u8)]
pub enum State {
    Idle = 0,
    Loading = 1,
    Listening = 2,
    Hearing = 3,
    Transcribing = 4,
    Working = 5,
    Error = 6,
    Speaking = 7,
}

static STATE: AtomicU8 = AtomicU8::new(0);
static CAPTION: Mutex<String> = Mutex::new(String::new());

/// Show a new state on the bar. Safe to call from any thread.
pub fn set_state(state: State, caption: &str) {
    STATE.store(state as u8, Ordering::Relaxed);
    *CAPTION.lock().unwrap_or_else(|e| e.into_inner()) = caption.to_string();
    crate::platform::bar::refresh();
}

pub fn state() -> State {
    match STATE.load(Ordering::Relaxed) {
        1 => State::Loading,
        2 => State::Listening,
        3 => State::Hearing,
        4 => State::Transcribing,
        5 => State::Working,
        6 => State::Error,
        7 => State::Speaking,
        _ => State::Idle,
    }
}

/// The words on the bar and its colour as (red, green, blue).
pub fn face() -> (String, (u8, u8, u8)) {
    let (label, color) = match state() {
        State::Idle => (pick("▶ 시작", "▶ Start"), (40, 44, 52)),
        State::Loading => (pick("준비 중…", "Getting ready…"), (90, 90, 100)),
        State::Listening => (pick("● 듣는 중 (클릭하면 멈춤)", "● Listening (click to stop)"), (22, 120, 70)),
        State::Hearing => (pick("● 말씀하세요…", "● Go ahead…"), (200, 60, 50)),
        State::Transcribing => (pick("받아쓰는 중…", "Writing it down…"), (160, 110, 20)),
        State::Working => (pick("실행 중 (클릭하면 중단)", "Working (click to cancel)"), (30, 90, 190)),
        State::Error => (pick("오류", "Error"), (150, 30, 30)),
        State::Speaking => (pick("말하는 중 (클릭하면 멈춤)", "Speaking (click to stop)"), (120, 70, 190)),
    };
    let caption = CAPTION.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let text = if caption.is_empty() { label.to_string() } else { format!("{label}  ·  {caption}") };
    (text, color)
}

/// Whether Claude answers at all. Off means it only acts: nothing is said, shown in the answer panel
/// or asked back. Switched from the menu; starts off with KISSDIVE_ANSWERS=off.
pub static ANSWERS_ON: AtomicBool = AtomicBool::new(true);

pub fn init_setting() {
    if std::env::var("KISSDIVE_ANSWERS").is_ok_and(|v| v.eq_ignore_ascii_case("off")) {
        ANSWERS_ON.store(false, Ordering::Relaxed);
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Choice {
    ToggleListening,
    ToggleBar,
    /// Switch answers off (act only) or back on.
    ToggleAnswers,
    ToggleVoice,
    /// Learn the owner's voice (again).
    EnrollVoice,
    /// Switch ignoring voices other than the owner's on or off.
    ToggleOwnerOnly,
    /// Switch between Korean and English.
    ToggleLanguage,
    OpenLog,
    Quit,
}

/// The menu shared by the bar's right click and the tray icon. `None` is a separator line.
pub fn menu_items(bar_shown: bool) -> Vec<(Option<Choice>, &'static str)> {
    let listening = state() != State::Idle;
    let voice_on = crate::tts::VOICE_ON.load(Ordering::Relaxed);
    let answers_on = ANSWERS_ON.load(Ordering::Relaxed);
    vec![
        (Some(Choice::ToggleListening), if listening { pick("듣기 멈춤", "Stop listening") } else { pick("듣기 시작", "Start listening") }),
        (None, ""),
        (Some(Choice::ToggleBar), if bar_shown { pick("막대 숨기기", "Hide the bar") } else { pick("막대 보이기", "Show the bar") }),
        (Some(Choice::ToggleAnswers), if answers_on { pick("답변 끄기 (행동만)", "Turn answers off (act only)") } else { pick("답변 켜기", "Turn answers on") }),
        (Some(Choice::ToggleVoice), if voice_on { pick("음성 답변 끄기", "Turn spoken answers off") } else { pick("음성 답변 켜기", "Turn spoken answers on") }),
        (None, ""),
        (
            Some(Choice::EnrollVoice),
            if crate::speaker::enrolled() { pick("내 목소리 다시 등록", "Learn my voice again") } else { pick("내 목소리 등록", "Learn my voice") },
        ),
        (
            Some(Choice::ToggleOwnerOnly),
            if crate::speaker::owner_only() {
                pick("내 목소리만 듣기 끄기", "Listen to every voice")
            } else {
                pick("내 목소리만 듣기 켜기", "Listen to my voice only")
            },
        ),
        (None, ""),
        // Named in the other language, so it can be found by someone who cannot read this one.
        (Some(Choice::ToggleLanguage), pick("English로 바꾸기", "한국어로 바꾸기 (Korean)")),
        (None, ""),
        (Some(Choice::OpenLog), pick("기록 파일 열기", "Open the log file")),
        (None, ""),
        (Some(Choice::Quit), pick("KissDive 종료", "Quit KissDive")),
    ]
}

static ON_CHOICE: OnceLock<Box<dyn Fn(Choice) + Send + Sync>> = OnceLock::new();

/// Say who takes the menu choices that are not about the windows themselves (the voice ones).
pub fn on_choice(handle: impl Fn(Choice) + Send + Sync + 'static) {
    let _ = ON_CHOICE.set(Box::new(handle));
}

/// Called by the platform's menu for a choice it does not carry out itself.
pub fn forward(choice: Choice) {
    if let Some(handle) = ON_CHOICE.get() {
        handle(choice);
    }
}

/// Create the windows and run until Quit is picked from the menu. Must be called on the main thread.
pub fn run(on_click: impl Fn() + Send + Sync + 'static) -> Result<()> {
    crate::platform::bar::run(on_click)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_has_every_choice_once() {
        let items = menu_items(true);
        for choice in [
            Choice::ToggleListening,
            Choice::ToggleBar,
            Choice::ToggleAnswers,
            Choice::ToggleVoice,
            Choice::EnrollVoice,
            Choice::ToggleOwnerOnly,
            Choice::ToggleLanguage,
            Choice::OpenLog,
            Choice::Quit,
        ] {
            assert_eq!(items.iter().filter(|(c, _)| *c == Some(choice)).count(), 1, "{choice:?}");
        }
        assert!(items.iter().any(|(c, label)| *c == Some(Choice::ToggleBar) && *label == "막대 숨기기"));
        assert!(menu_items(false).iter().any(|(_, label)| *label == "막대 보이기"));
    }
}
