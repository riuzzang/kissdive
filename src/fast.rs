//! The fast path: simple spoken commands done at once by rule, without asking Claude.
//!
//! A rule fires only when the whole utterance is that command. Anything longer, compound or
//! unclear returns `None` and goes to Claude.

use anyhow::Result;

use crate::{input, win};

#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    /// A key combination, pressed `times` times.
    Key { combo: &'static str, times: u32 },
    /// Something for the Run box: an app name or a URL.
    Launch(&'static str),
    Type(String),
}

/// Spoken phrase (spaces removed, endings stripped) -> key combination, as pressed on Windows.
/// On a Mac `native_keys` turns it into the Mac's own combination just before it is pressed.
const KEYS: &[(&[&str], &str, u32)] = &[
    (&["엔터", "엔터키", "입력", "확인"], "enter", 1),
    (&["탭", "탭키"], "tab", 1),
    (&["이에스씨", "이스케이프", "esc"], "esc", 1),
    (&["스페이스", "스페이스바"], "space", 1),
    (&["백스페이스", "한글자지워"], "backspace", 1),
    (&["복사", "복사하기"], "ctrl+c", 1),
    (&["붙여넣기", "붙여넣어", "붙여"], "ctrl+v", 1),
    (&["잘라내기", "잘라내"], "ctrl+x", 1),
    (&["실행취소", "되돌려", "되돌리기", "방금거취소"], "ctrl+z", 1),
    (&["다시실행"], "ctrl+y", 1),
    (&["전체선택", "모두선택", "다선택"], "ctrl+a", 1),
    (&["저장", "저장하기"], "ctrl+s", 1),
    (&["새탭", "새탭열어", "탭새로열어"], "ctrl+t", 1),
    (&["탭닫아", "탭닫기", "이탭닫아"], "ctrl+w", 1),
    (&["다음탭"], "ctrl+tab", 1),
    (&["이전탭"], "ctrl+shift+tab", 1),
    (&["창닫아", "창닫기", "이창닫아", "닫아", "프로그램닫아", "종료"], "alt+f4", 1),
    (&["창최대화", "최대화", "창크게", "창키워"], "win+up", 1),
    (&["창최소화", "최소화", "창내려"], "win+down", 2),
    (&["바탕화면", "바탕화면보여", "바탕화면으로"], "win+d", 1),
    (&["창전환", "다음창", "창바꿔", "이전창"], "alt+tab", 1),
    (&["새로고침", "새로고쳐"], "f5", 1),
    (&["뒤로", "뒤로가기", "뒤로가"], "alt+left", 1),
    (&["앞으로", "앞으로가기", "앞으로가"], "alt+right", 1),
    (&["아래로", "내려", "스크롤내려", "아래로내려", "페이지다운", "밑으로"], "pagedown", 1),
    (&["위로", "올려", "스크롤올려", "위로올려", "페이지업"], "pageup", 1),
    (&["맨위로", "맨위", "처음으로"], "ctrl+home", 1),
    (&["맨아래로", "맨아래", "맨밑으로", "끝으로"], "ctrl+end", 1),
    (&["화면캡처", "캡처", "스크린샷", "화면찍어"], "win+shift+s", 1),
    (&["시작메뉴", "시작메뉴열어"], "win", 1),
    (&["볼륨올려", "소리키워", "소리올려", "볼륨키워", "소리크게"], "volumeup", 3),
    (&["볼륨내려", "소리줄여", "소리내려", "볼륨줄여", "소리작게"], "volumedown", 3),
    (&["음소거", "소리꺼", "조용히"], "volumemute", 1),
    (&["재생", "일시정지", "멈춰", "재생멈춰", "정지"], "playpause", 1),
    (&["다음곡", "다음노래"], "nexttrack", 1),
    (&["이전곡", "이전노래"], "prevtrack", 1),
];

/// Spoken app name -> what to hand to the Run box on Windows. On a Mac `native_target` turns it
/// into the name of the app that does the same job.
const APPS: &[(&[&str], &str)] = &[
    (&["계산기"], "calc"),
    (&["메모장"], "notepad"),
    (&["크롬", "구글크롬"], "chrome"),
    (&["엣지"], "msedge"),
    (&["탐색기", "파일탐색기", "내컴퓨터", "내pc"], "explorer"),
    (&["그림판"], "mspaint"),
    (&["설정", "윈도우설정"], "ms-settings:"),
    (&["작업관리자"], "taskmgr"),
    (&["터미널"], "wt"),
    (&["유튜브"], "https://www.youtube.com"),
    (&["구글"], "https://www.google.com"),
    (&["네이버"], "https://www.naver.com"),
];

/// The same commands as they are said in English: lowercase, spaces removed.
const EN_KEYS: &[(&[&str], &str, u32)] = &[
    (&["enter", "pressenter", "hitenter", "return"], "enter", 1),
    (&["tab", "presstab"], "tab", 1),
    (&["escape", "pressescape"], "esc", 1),
    (&["space", "spacebar"], "space", 1),
    (&["backspace"], "backspace", 1),
    (&["copy", "copyit", "copythat", "copythis"], "ctrl+c", 1),
    (&["paste", "pasteit", "pastethat"], "ctrl+v", 1),
    (&["cut", "cutit", "cutthat"], "ctrl+x", 1),
    (&["undo", "undothat", "undoit"], "ctrl+z", 1),
    (&["redo", "redothat"], "ctrl+y", 1),
    (&["selectall", "selecteverything"], "ctrl+a", 1),
    (&["save", "saveit", "savethis", "savethat"], "ctrl+s", 1),
    (&["newtab", "opennewtab", "openanewtab"], "ctrl+t", 1),
    (&["closetab", "closethetab", "closethistab"], "ctrl+w", 1),
    (&["nexttab"], "ctrl+tab", 1),
    (&["previoustab", "lasttab"], "ctrl+shift+tab", 1),
    (&["closewindow", "closethewindow", "closethiswindow", "closethis", "closeit"], "alt+f4", 1),
    (&["maximize", "maximizewindow", "maximizethewindow", "maximizethis"], "win+up", 1),
    (&["minimize", "minimizewindow", "minimizethewindow", "minimizethis"], "win+down", 2),
    (&["showdesktop", "showthedesktop", "desktop", "gotodesktop", "gotothedesktop"], "win+d", 1),
    (&["switchwindow", "switchwindows", "nextwindow"], "alt+tab", 1),
    (&["refresh", "reload", "refreshpage", "reloadpage", "refreshthepage", "reloadthepage"], "f5", 1),
    (&["back", "goback"], "alt+left", 1),
    (&["forward", "goforward"], "alt+right", 1),
    (&["scrolldown", "pagedown", "godown"], "pagedown", 1),
    (&["scrollup", "pageup", "goup"], "pageup", 1),
    (&["top", "gototop", "gotothetop", "scrolltotop", "scrolltothetop"], "ctrl+home", 1),
    (&["bottom", "gotobottom", "gotothebottom", "scrolltobottom", "scrolltothebottom"], "ctrl+end", 1),
    (&["screenshot", "takescreenshot", "takeascreenshot", "capturescreen", "capturethescreen"], "win+shift+s", 1),
    (&["startmenu", "openstartmenu", "openthestartmenu"], "win", 1),
    (&["volumeup", "louder", "turnitup", "turnupthevolume", "turnthevolumeup"], "volumeup", 3),
    (&["volumedown", "quieter", "turnitdown", "turndownthevolume", "turnthevolumedown"], "volumedown", 3),
    (&["mute", "muteit", "unmute"], "volumemute", 1),
    (&["play", "pause", "playpause", "resume"], "playpause", 1),
    (&["nextsong", "nexttrack", "skipsong"], "nexttrack", 1),
    (&["previoussong", "previoustrack", "lastsong"], "prevtrack", 1),
];

const EN_APPS: &[(&[&str], &str)] = &[
    (&["calculator", "calc"], "calc"),
    (&["notepad"], "notepad"),
    (&["chrome", "googlechrome"], "chrome"),
    (&["edge", "microsoftedge"], "msedge"),
    (&["explorer", "fileexplorer", "files", "mypc", "mycomputer"], "explorer"),
    (&["paint"], "mspaint"),
    (&["settings", "windowssettings"], "ms-settings:"),
    (&["taskmanager"], "taskmgr"),
    (&["terminal"], "wt"),
    (&["youtube"], "https://www.youtube.com"),
    (&["google"], "https://www.google.com"),
    (&["naver"], "https://www.naver.com"),
];

#[cfg(target_os = "macos")]
const EN_MORE_APPS: &[(&[&str], &str)] = &[
    (&["safari"], "Safari"),
    (&["finder"], "Finder"),
    (&["textedit"], "TextEdit"),
    (&["preview"], "Preview"),
    (&["systemsettings", "systempreferences"], "System Settings"),
    (&["activitymonitor"], "Activity Monitor"),
    (&["notes"], "Notes"),
    (&["kakaotalk"], "KakaoTalk"),
];
#[cfg(not(target_os = "macos"))]
const EN_MORE_APPS: &[(&[&str], &str)] = &[];

/// Words that are only hesitation or politeness in front of an English command.
const EN_FILLERS: &[&str] = &["um", "uh", "ok", "okay", "so", "and", "then", "now", "well", "hey", "please", "just", "alright"];
/// "Can you ..." in front, as pairs of words.
const EN_ASKING: &[(&str, &str)] = &[("can", "you"), ("could", "you"), ("would", "you"), ("will", "you")];
const EN_LAUNCH_VERBS: &[&str] = &["open", "launch", "start", "run"];

/// An English command with the hesitation and politeness round it taken off, as lowercase words.
fn english_words(text: &str) -> Vec<String> {
    let mut words: Vec<String> = text.split_whitespace().map(squash).filter(|w| !w.is_empty()).collect();
    loop {
        if words.len() > 1 && EN_FILLERS.contains(&words[0].as_str()) {
            words.remove(0);
        } else if words.len() > 2 && EN_ASKING.contains(&(words[0].as_str(), words[1].as_str())) {
            words.drain(..2);
        } else {
            break;
        }
    }
    loop {
        let n = words.len();
        if n > 1 && ["please", "now", "thanks"].contains(&words[n - 1].as_str()) {
            words.pop();
        } else if n > 2 && [("for", "me"), ("thank", "you")].contains(&(words[n - 2].as_str(), words[n - 1].as_str())) {
            words.truncate(n - 2);
        } else {
            return words;
        }
    }
}

/// "Type hello world." -> the text to type. Only a sentence that starts with the word "type".
fn english_dictation(text: &str) -> Option<String> {
    let text = text.trim();
    // "Type of file?" is a question about something, not dictation.
    if text.ends_with('?') {
        return None;
    }
    let mut rest = text.trim_end_matches(['.', '!', ',']);
    loop {
        let (word, after) = rest.split_once(char::is_whitespace)?;
        let word = squash(word);
        if word == "type" {
            let after = after.trim_start();
            let body = after.strip_prefix("in ").unwrap_or(after).trim_matches(['"', '\'', '“', '”', '‘', '’', ' ']);
            return (!body.is_empty()).then(|| body.to_string());
        }
        if !EN_FILLERS.contains(&word.as_str()) {
            return None;
        }
        rest = after.trim_start();
    }
}

fn match_english(text: &str) -> Option<Action> {
    if let Some(typed) = english_dictation(text) {
        return Some(Action::Type(typed));
    }
    let words = english_words(text);
    let core = words.concat();
    if core.is_empty() || core.chars().count() > 26 {
        return None;
    }
    for (phrases, combo, times) in EN_KEYS {
        if phrases.contains(&core.as_str()) {
            return Some(Action::Key { combo, times: *times });
        }
    }
    let (verb, name) = words.split_first()?;
    if !EN_LAUNCH_VERBS.contains(&verb.as_str()) {
        return None;
    }
    // "open up the calculator app" -> "calculator"
    let name: Vec<&str> = name.iter().map(String::as_str).filter(|w| !["up", "the", "my", "a"].contains(w)).collect();
    let name = name.strip_suffix(&["app"]).unwrap_or(&name).concat();
    EN_APPS.iter().chain(EN_MORE_APPS).find(|(names, _)| names.contains(&name.as_str())).map(|(_, target)| Action::Launch(target))
}

/// Names people only use on a Mac.
#[cfg(target_os = "macos")]
const MORE_APPS: &[(&[&str], &str)] = &[
    (&["사파리"], "Safari"),
    (&["파인더"], "Finder"),
    (&["텍스트편집기"], "TextEdit"),
    (&["미리보기"], "Preview"),
    (&["시스템설정", "환경설정", "맥설정"], "System Settings"),
    (&["활동상태보기"], "Activity Monitor"),
    (&["메모", "메모앱"], "Notes"),
    (&["카카오톡", "카톡"], "KakaoTalk"),
];
#[cfg(not(target_os = "macos"))]
const MORE_APPS: &[(&[&str], &str)] = &[];

/// Windows combination -> the Mac's, and how many times to press it there.
#[cfg(target_os = "macos")]
const MAC_KEYS: &[(&str, &str, u32)] = &[
    ("ctrl+c", "cmd+c", 1),
    ("ctrl+v", "cmd+v", 1),
    ("ctrl+x", "cmd+x", 1),
    ("ctrl+z", "cmd+z", 1),
    ("ctrl+y", "cmd+shift+z", 1),
    ("ctrl+a", "cmd+a", 1),
    ("ctrl+s", "cmd+s", 1),
    ("ctrl+t", "cmd+t", 1),
    ("ctrl+w", "cmd+w", 1),
    // Closes the window, as Alt+F4 does for most Windows apps; the app itself stays open.
    ("alt+f4", "cmd+w", 1),
    ("win+up", "ctrl+cmd+f", 1),
    // Windows needs two presses to get from maximized to minimized; a second one here would
    // minimize the next window as well.
    ("win+down", "cmd+m", 1),
    ("win+d", "f11", 1),
    ("alt+tab", "cmd+tab", 1),
    ("f5", "cmd+r", 1),
    ("alt+left", "cmd+[", 1),
    ("alt+right", "cmd+]", 1),
    ("ctrl+home", "cmd+up", 1),
    ("ctrl+end", "cmd+down", 1),
    ("win+shift+s", "cmd+shift+5", 1),
    // Spotlight is where a Mac starts things from.
    ("win", "cmd+space", 1),
];

/// Windows Run box name -> Mac app name.
#[cfg(target_os = "macos")]
const MAC_APPS: &[(&str, &str)] = &[
    ("calc", "Calculator"),
    ("notepad", "TextEdit"),
    ("chrome", "Google Chrome"),
    ("msedge", "Microsoft Edge"),
    ("explorer", "Finder"),
    ("mspaint", "Preview"),
    ("ms-settings:", "System Settings"),
    ("taskmgr", "Activity Monitor"),
    ("wt", "Terminal"),
];

/// The combination to press on this computer for a rule's combination, and how many times.
#[cfg(target_os = "macos")]
fn native_keys(combo: &'static str, times: u32) -> (&'static str, u32) {
    MAC_KEYS
        .iter()
        .find(|(windows, _, _)| *windows == combo)
        .map_or((combo, times), |(_, mac, mac_times)| (*mac, *mac_times))
}

#[cfg(not(target_os = "macos"))]
fn native_keys(combo: &'static str, times: u32) -> (&'static str, u32) {
    (combo, times)
}

/// What to launch on this computer for a rule's target.
#[cfg(target_os = "macos")]
fn native_target(target: &'static str) -> &'static str {
    MAC_APPS.iter().find(|(windows, _)| *windows == target).map_or(target, |(_, mac)| *mac)
}

#[cfg(not(target_os = "macos"))]
fn native_target(target: &'static str) -> &'static str {
    target
}

const FILLERS: &[&str] = &["음", "어", "아", "자", "그리고", "이제", "그럼", "그다음", "다음", "여기서", "지금"];
/// Polite and trailing bits that do not change the command. Longest first.
const ENDINGS: &[&str] = &[
    "해주세요", "해줄래", "해줘요", "주세요", "눌러줘", "쳐줘", "해줘", "해봐", "줄래", "줘요", "눌러", "하자",
    "해라", "줘", "봐", "쳐", "해", "요", "좀", "를", "을", "키",
];
const LAUNCH_VERBS: &[&str] = &["열어", "실행", "켜", "띄워", "틀어", "열기", "시작"];
const TYPE_VERBS: &[&str] = &["입력", "써", "적어", "쳐", "타이핑"];

/// Lowercase, no spaces, no punctuation.
fn squash(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// Drop leading whole words that are only hesitation: "음, 그리고 엔터" -> "엔터".
fn strip_fillers<'a>(words: &[&'a str]) -> Vec<&'a str> {
    let mut rest = words;
    while rest.len() > 1 && FILLERS.contains(&squash(rest[0]).as_str()) {
        rest = &rest[1..];
    }
    rest.to_vec()
}

/// Every form of `s` with zero or more endings taken off, shortest change first.
fn without_endings(s: &str) -> Vec<&str> {
    let mut forms = vec![s];
    let mut cur = s;
    'again: loop {
        for e in ENDINGS {
            if let Some(rest) = cur.strip_suffix(e) {
                if !rest.is_empty() {
                    cur = rest;
                    forms.push(cur);
                    continue 'again;
                }
            }
        }
        return forms;
    }
}

fn has_final_consonant(c: char) -> bool {
    let code = c as u32;
    (0xAC00..=0xD7A3).contains(&code) && (code - 0xAC00) % 28 != 0
}

/// "안녕하세요라고 입력해줘" -> the text to type.
fn dictation(text: &str) -> Option<String> {
    let text = text.trim().trim_end_matches(['.', '!', '?', ',']);
    let at = text.rfind("라고")?;
    let tail = squash(&text[at + "라고".len()..]);
    let is_type_verb = without_endings(&tail).iter().any(|t| TYPE_VERBS.contains(t));
    if !is_type_verb {
        return None;
    }
    let mut body = text[..at].trim_end();
    // "책이라고": the 이 is grammar after a final consonant, not part of the text.
    if let Some(before) = body.strip_suffix('이') {
        let last = before.trim_end().chars().last();
        if last.is_some_and(|c| has_final_consonant(c) || !('가'..='힣').contains(&c)) {
            body = before.trim_end();
        }
    }
    let body = body.trim_matches(['"', '\'', '“', '”', '‘', '’', ' ']);
    (!body.is_empty()).then(|| body.to_string())
}

pub fn match_command(text: &str) -> Option<Action> {
    if let Some(typed) = dictation(text) {
        return Some(Action::Type(typed));
    }
    // "좀" as its own word is only politeness: "소리 좀 키워줘".
    let words: Vec<&str> = text.split_whitespace().filter(|w| *w != "좀").collect();
    let squashed = squash(&strip_fillers(&words).join(" "));
    let core = squashed.as_str();
    if core.is_empty() || core.chars().count() > 14 {
        return match_english(text);
    }
    let forms = without_endings(core);

    for form in &forms {
        for (phrases, combo, times) in KEYS {
            if phrases.contains(form) {
                return Some(Action::Key { combo, times: *times });
            }
        }
    }
    for form in &forms {
        for verb in LAUNCH_VERBS {
            let Some(name) = form.strip_suffix(verb) else {
                continue;
            };
            for name in without_endings(name) {
                for (names, target) in APPS.iter().chain(MORE_APPS) {
                    if names.contains(&name) {
                        return Some(Action::Launch(target));
                    }
                }
            }
        }
    }
    // Either language is understood whichever one is switched on: the two do not overlap.
    match_english(text)
}

/// Do it. Returns the short line to show the user.
pub fn run(action: &Action) -> Result<String> {
    match action {
        Action::Key { combo, times } => {
            let (combo, times) = native_keys(combo, *times);
            for _ in 0..times {
                input::press_key(combo)?;
            }
            Ok(format!("⚡ {combo}"))
        }
        Action::Launch(target) => {
            let target = native_target(target);
            win::launch_app(target)?;
            Ok(crate::lang::pick(format!("⚡ {target} 열었습니다"), format!("⚡ opened {target}")))
        }
        Action::Type(text) => {
            input::type_text(text)?;
            Ok(format!("⚡ {}: {text}", crate::lang::pick("입력", "typed")))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(combo: &'static str) -> Option<Action> {
        Some(Action::Key { combo, times: 1 })
    }

    #[test]
    fn keys_with_fillers_endings_and_punctuation() {
        assert_eq!(match_command("그리고 엔터."), key("enter"));
        assert_eq!(match_command("엔터를 쳐줘"), key("enter"));
        assert_eq!(match_command("엔터 키 눌러 줘."), key("enter"));
        assert_eq!(match_command("복사해줘"), key("ctrl+c"));
        assert_eq!(match_command("붙여넣기 해 줘."), key("ctrl+v"));
        assert_eq!(match_command("음, 창 닫아줘"), key("alt+f4"));
        assert_eq!(match_command("저장해"), key("ctrl+s"));
        assert_eq!(match_command("새로고침 해주세요"), key("f5"));
        assert_eq!(match_command("뒤로 가줘"), key("alt+left"));
        assert_eq!(match_command("아래로 좀 내려봐"), key("pagedown"));
    }

    #[test]
    fn repeated_keys() {
        assert_eq!(match_command("소리 좀 키워줘"), Some(Action::Key { combo: "volumeup", times: 3 }));
    }

    #[test]
    fn launches_known_apps() {
        assert_eq!(match_command("계산기 좀 열어봐."), Some(Action::Launch("calc")));
        assert_eq!(match_command("크롬 열어줘"), Some(Action::Launch("chrome")));
        assert_eq!(match_command("메모장을 실행해 줘"), Some(Action::Launch("notepad")));
        assert_eq!(match_command("파일 탐색기 켜줘"), Some(Action::Launch("explorer")));
        assert_eq!(match_command("유튜브 틀어줘"), Some(Action::Launch("https://www.youtube.com")));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn rules_are_carried_out_the_mac_way() {
        assert_eq!(native_keys("ctrl+c", 1), ("cmd+c", 1));
        assert_eq!(native_keys("win+down", 2), ("cmd+m", 1));
        assert_eq!(native_keys("enter", 1), ("enter", 1));
        assert_eq!(native_keys("volumeup", 3), ("volumeup", 3));
        assert_eq!(native_target("calc"), "Calculator");
        assert_eq!(native_target("https://www.naver.com"), "https://www.naver.com");
        assert_eq!(match_command("사파리 열어줘"), Some(Action::Launch("Safari")));
        // Every Mac combination must be one the keyboard code understands.
        for (_, mac, _) in MAC_KEYS {
            assert!(crate::input::parse_combo(mac).is_ok(), "{mac}");
        }
    }

    #[test]
    fn dictation_takes_the_text_before_rago() {
        assert_eq!(match_command("안녕하세요라고 입력해줘"), Some(Action::Type("안녕하세요".into())));
        assert_eq!(match_command("오늘 회의는 3시입니다 라고 써줘."), Some(Action::Type("오늘 회의는 3시입니다".into())));
        assert_eq!(match_command("책이라고 적어줘"), Some(Action::Type("책".into())));
        assert_eq!(match_command("아이라고 써 줘"), Some(Action::Type("아이".into())));
    }

    #[test]
    fn english_keys_with_politeness_round_them() {
        assert_eq!(match_command("Enter."), key("enter"));
        assert_eq!(match_command("Okay, press Enter please."), key("enter"));
        assert_eq!(match_command("Copy that."), key("ctrl+c"));
        assert_eq!(match_command("Can you paste it?"), key("ctrl+v"));
        assert_eq!(match_command("Close the window."), key("alt+f4"));
        assert_eq!(match_command("Um, go back."), key("alt+left"));
        assert_eq!(match_command("Scroll down for me."), key("pagedown"));
        assert_eq!(match_command("Take a screenshot."), key("win+shift+s"));
        assert_eq!(match_command("Turn it up."), Some(Action::Key { combo: "volumeup", times: 3 }));
    }

    #[test]
    fn english_launches_and_dictation() {
        assert_eq!(match_command("Open the calculator."), Some(Action::Launch("calc")));
        assert_eq!(match_command("Could you open up Chrome, please?"), Some(Action::Launch("chrome")));
        assert_eq!(match_command("Launch the File Explorer app."), Some(Action::Launch("explorer")));
        assert_eq!(match_command("Start YouTube."), Some(Action::Launch("https://www.youtube.com")));
        assert_eq!(match_command("Type hello world."), Some(Action::Type("hello world".into())));
        assert_eq!(match_command("Okay, type in See you at 3 pm!"), Some(Action::Type("See you at 3 pm".into())));
    }

    #[test]
    fn other_english_goes_to_claude() {
        for text in [
            "Open Photoshop.",
            "Open Chrome and search YouTube for cats.",
            "Close the calculator and focus the editor.",
            "What type of file is this?",
            "Type.",
            "Copy the second paragraph into a new document.",
            "Don't save this, just close it.",
            "Play some jazz on YouTube.",
            "Um.",
            "Can you help me?",
        ] {
            assert_eq!(match_command(text), None, "{text}");
        }
    }

    #[test]
    fn everything_else_goes_to_claude() {
        for text in [
            "천상기 좀 열어봐.",
            "포토샵 열어줘",
            "계산기 닫고 오르카 포커스 맞춰줘 봐.",
            "오르카에서 다음에 할 일이 뭔지를 물어보고 엔터를 쳐줘.",
            "10 곱하기 8.",
            "크롬 열고 유튜브에서 고양이 검색해줘",
            "그 사람이 뭐라고 했는지 찾아줘",
            "이 파일 저장하지 말고 닫아줘",
            "",
            "음.",
        ] {
            assert_eq!(match_command(text), None, "{text}");
        }
    }
}
