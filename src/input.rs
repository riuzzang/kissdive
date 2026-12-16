//! Mouse and keyboard. Coordinates here are real screen pixels.

use anyhow::{anyhow, bail, Result};
use enigo::{Axis, Button, Coordinate, Direction, Enigo, Key, Keyboard, Mouse, Settings};
use std::thread::sleep;
use std::time::Duration;

fn enigo() -> Result<Enigo> {
    Enigo::new(&Settings::default()).map_err(|e| anyhow!("input device: {e}"))
}

pub fn click(x: i32, y: i32, button: &str, double: bool) -> Result<()> {
    let button = match button {
        "" | "left" => Button::Left,
        "right" => Button::Right,
        "middle" => Button::Middle,
        other => bail!("unknown button: {other}"),
    };
    let mut e = enigo()?;
    e.move_mouse(x, y, Coordinate::Abs)?;
    sleep(Duration::from_millis(40));
    e.button(button, Direction::Click)?;
    if double {
        sleep(Duration::from_millis(60));
        e.button(button, Direction::Click)?;
    }
    // Give the app a moment to take the click before the next action arrives.
    sleep(Duration::from_millis(80));
    Ok(())
}

pub fn scroll(x: i32, y: i32, amount: i32, horizontal: bool) -> Result<()> {
    let mut e = enigo()?;
    e.move_mouse(x, y, Coordinate::Abs)?;
    sleep(Duration::from_millis(40));
    e.scroll(amount, if horizontal { Axis::Horizontal } else { Axis::Vertical })?;
    Ok(())
}

pub fn type_text(text: &str) -> Result<()> {
    enigo()?.text(text)?;
    Ok(())
}

/// Press a combination such as "ctrl+shift+s", "alt+tab", "enter" or "a".
pub fn press_key(combo: &str) -> Result<()> {
    let (mods, key) = parse_combo(combo)?;
    let mut e = enigo()?;
    for m in &mods {
        e.key(*m, Direction::Press)?;
    }
    let pressed = e.key(key, Direction::Click);
    // Always let go of the modifiers, even if the key itself failed.
    for m in mods.iter().rev() {
        let _ = e.key(*m, Direction::Release);
    }
    pressed?;
    Ok(())
}

pub fn parse_combo(combo: &str) -> Result<(Vec<Key>, Key)> {
    let lower = combo.trim().to_lowercase();
    // "ctrl++" means ctrl and the plus key.
    let mut parts: Vec<&str> = lower.split('+').map(str::trim).collect();
    if lower.ends_with('+') {
        parts.retain(|p| !p.is_empty());
        parts.push("+");
    }
    let Some((last, mods)) = parts.split_last() else {
        bail!("empty key");
    };
    let mods = mods
        .iter()
        .map(|m| match *m {
            "ctrl" | "control" => Ok(Key::Control),
            "alt" | "option" | "opt" => Ok(Key::Alt),
            "shift" => Ok(Key::Shift),
            "win" | "meta" | "super" | "cmd" | "command" => Ok(Key::Meta),
            other => Err(anyhow!("unknown modifier: {other}")),
        })
        .collect::<Result<Vec<_>>>()?;
    Ok((mods, parse_key(last)?))
}

fn parse_key(name: &str) -> Result<Key> {
    Ok(match name {
        "enter" | "return" => Key::Return,
        "tab" => Key::Tab,
        "esc" | "escape" => Key::Escape,
        "backspace" => Key::Backspace,
        "delete" | "del" => Key::Delete,
        "space" => Key::Space,
        "up" => Key::UpArrow,
        "down" => Key::DownArrow,
        "left" => Key::LeftArrow,
        "right" => Key::RightArrow,
        "home" => Key::Home,
        "end" => Key::End,
        "pageup" | "pgup" => Key::PageUp,
        "pagedown" | "pgdn" => Key::PageDown,
        "win" | "meta" | "cmd" | "command" => Key::Meta,
        "ctrl" | "control" => Key::Control,
        "alt" => Key::Alt,
        "shift" => Key::Shift,
        "f1" => Key::F1,
        "f2" => Key::F2,
        "f3" => Key::F3,
        "f4" => Key::F4,
        "f5" => Key::F5,
        "f6" => Key::F6,
        "f7" => Key::F7,
        "f8" => Key::F8,
        "f9" => Key::F9,
        "f10" => Key::F10,
        "f11" => Key::F11,
        "f12" => Key::F12,
        "volumeup" => Key::VolumeUp,
        "volumedown" => Key::VolumeDown,
        "volumemute" => Key::VolumeMute,
        "playpause" => Key::MediaPlayPause,
        "nexttrack" => Key::MediaNextTrack,
        "prevtrack" => Key::MediaPrevTrack,
        other => {
            let mut chars = other.chars();
            match (chars.next(), chars.next()) {
                (Some(c), None) => Key::Unicode(c),
                _ => bail!("unknown key: {other}"),
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_modifiers_and_key() {
        let (mods, key) = parse_combo("Ctrl+Shift+S").unwrap();
        assert_eq!(mods, vec![Key::Control, Key::Shift]);
        assert_eq!(key, Key::Unicode('s'));
    }

    #[test]
    fn parses_named_key_alone() {
        assert_eq!(parse_combo("enter").unwrap(), (vec![], Key::Return));
        assert_eq!(parse_combo("win").unwrap(), (vec![], Key::Meta));
    }

    #[test]
    fn parses_plus_key() {
        assert_eq!(parse_combo("ctrl++").unwrap(), (vec![Key::Control], Key::Unicode('+')));
    }

    #[test]
    fn rejects_unknown() {
        assert!(parse_combo("ctrl+banana").is_err());
        assert!(parse_combo("hyper+a").is_err());
    }
}
