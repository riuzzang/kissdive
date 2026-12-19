//! Mouse and keyboard. Coordinates here are real screen pixels.

use anyhow::{anyhow, bail, Result};
use enigo::{Axis, Button, Coordinate, Direction, Enigo, Key, Keyboard, Mouse, Settings};
use std::thread::sleep;
use std::time::Duration;

fn enigo() -> Result<Enigo> {
    Enigo::new(&Settings::default()).map_err(|e| anyhow!("input device: {e}"))
}

/// How long the pointer takes to travel `distance` pixels: long enough to follow by eye, short
/// enough not to hold a command up.
fn glide_ms(distance: f64) -> u64 {
    (120.0 + distance * 0.25).min(450.0) as u64
}

/// The places the pointer passes through on its way from `from` to `to`, ending exactly on `to`.
/// It starts and ends slowly, so the eye can pick it up and see where it lands.
fn glide_points(from: (i32, i32), to: (i32, i32), steps: u32) -> Vec<(i32, i32)> {
    let steps = steps.max(1);
    (1..=steps)
        .map(|i| {
            let t = i as f64 / steps as f64;
            let eased = t * t * (3.0 - 2.0 * t);
            let at = |a: i32, b: i32| (a as f64 + (b - a) as f64 * eased).round() as i32;
            if i == steps { to } else { (at(from.0, to.0), at(from.1, to.1)) }
        })
        .collect()
}

/// Move the pointer to a place so that it is seen travelling there, instead of jumping.
fn glide_to(e: &mut Enigo, x: i32, y: i32) -> Result<()> {
    const STEP_MS: u64 = 8;
    let from = e.location().unwrap_or((x, y));
    let distance = (((x - from.0) as f64).powi(2) + ((y - from.1) as f64).powi(2)).sqrt();
    if distance >= 2.0 {
        let steps = (glide_ms(distance) / STEP_MS) as u32;
        for (px, py) in glide_points(from, (x, y), steps) {
            place(e, px, py)?;
            sleep(Duration::from_millis(STEP_MS));
        }
    }
    // Always finish with one exact move: it also covers the case where the start was unknown.
    place(e, x, y)
}

/// Put the pointer at a place on the desktop, on whichever screen that is.
fn place(e: &mut Enigo, x: i32, y: i32) -> Result<()> {
    if !crate::win::move_pointer(x, y)? {
        e.move_mouse(x, y, Coordinate::Abs)?;
    }
    Ok(())
}

/// Where the mouse pointer is on the desktop.
pub fn pointer() -> Option<(i32, i32)> {
    enigo().ok()?.location().ok()
}

pub fn click(x: i32, y: i32, button: &str, double: bool) -> Result<()> {
    let button = match button {
        "" | "left" => Button::Left,
        "right" => Button::Right,
        "middle" => Button::Middle,
        other => bail!("unknown button: {other}"),
    };
    let mut e = enigo()?;
    glide_to(&mut e, x, y)?;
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
    glide_to(&mut e, x, y)?;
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
    fn glide_ends_on_the_target_and_never_goes_back() {
        let points = glide_points((100, 500), (900, 100), 40);
        assert_eq!(points.len(), 40);
        assert_eq!(*points.last().unwrap(), (900, 100));
        assert!(points.windows(2).all(|w| w[1].0 >= w[0].0 && w[1].1 <= w[0].1));
        // Slow at the ends, quick in the middle.
        let step = |i: usize| points[i + 1].0 - points[i].0;
        assert!(step(0) < step(19) && step(38) < step(19));
    }

    #[test]
    fn glide_takes_longer_for_a_longer_way_up_to_a_limit() {
        assert!(glide_ms(50.0) < glide_ms(800.0));
        assert_eq!(glide_ms(800.0), 320);
        assert_eq!(glide_ms(5000.0), 450);
    }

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
