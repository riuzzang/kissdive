//! macOS: windows, apps and the accessibility tree.

use anyhow::{bail, Context, Result};
use std::process::{Command, Stdio};
use std::time::Duration;

use super::ax::{self, Element};
use crate::coords::Scale;

const MAX_TREE_LINES: usize = 300;
const MAX_TREE_DEPTH: usize = 30;

/// macOS reports real coordinates without being asked.
pub fn init_dpi() {}

/// A program started from a terminal already writes to it.
pub fn attach_parent_console() {}

/// True when another KissDive bar is already running. The lock is kept for the life of the process.
pub fn already_running() -> bool {
    let path = std::env::temp_dir().join("kissdive").join("running.lock");
    let _ = std::fs::create_dir_all(path.parent().unwrap_or(&path));
    let Ok(file) = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(&path) else {
        return false;
    };
    let taken = matches!(file.try_lock(), Err(std::fs::TryLockError::WouldBlock));
    // Closing the file would give the lock up.
    std::mem::forget(file);
    taken
}

/// The main screen in the units the mouse and the accessibility tree use (points).
pub fn primary_scale() -> Scale {
    let (w, h) = ax::main_screen_size();
    Scale::for_screen(w, h)
}

/// Which screen the window in front is on is not worked out on a Mac yet: the screen with the
/// mouse pointer is used instead.
pub fn front_window_centre() -> Option<(i32, i32)> {
    None
}

/// False: the pointer is moved the usual way, which reaches every screen on a Mac.
pub fn move_pointer(_x: i32, _y: i32) -> Result<bool> {
    Ok(false)
}

/// The screen picture has more pixels than the screen has mouse positions on a Retina display;
/// the picture is shrunk to the size worked out from the mouse's coordinates.
pub fn capture_scale(_width: u32, _height: u32) -> Scale {
    primary_scale()
}

struct Window {
    app: Element,
    app_name: String,
    window: Element,
    title: String,
}

fn windows() -> Vec<Window> {
    ax::apps_with_windows(false)
        .into_iter()
        .flat_map(|(pid, app_name)| {
            let app = Element::app(pid);
            app.elements("AXWindows").into_iter().map(move |window| Window {
                app: app.clone(),
                app_name: app_name.clone(),
                title: window.text("AXTitle"),
                window,
            })
        })
        .collect()
}

fn label(app_name: &str, title: &str) -> String {
    if title.trim().is_empty() { app_name.to_string() } else { format!("{title} - {app_name}") }
}

pub fn list_windows() -> Result<String> {
    ax::require_trust()?;
    let lines: Vec<String> = windows()
        .iter()
        .filter(|w| !w.title.trim().is_empty() || !w.app_name.is_empty())
        .map(|w| format!("\"{}\" ({})", w.title, w.app_name))
        .collect();
    Ok(lines.join("\n"))
}

pub fn focus_window(title: &str) -> Result<String> {
    ax::require_trust()?;
    let needle = title.to_lowercase();
    let all = windows();
    // A window title is the better match; the app's name is tried when no title fits.
    let found = all
        .iter()
        .find(|w| w.title.to_lowercase().contains(&needle))
        .or_else(|| all.iter().find(|w| w.app_name.to_lowercase().contains(&needle)))
        .with_context(|| format!("no window with \"{title}\" in its title or app name"))?;
    if found.window.flag("AXMinimized") == Some(true) {
        found.window.set_flag("AXMinimized", false);
    }
    let fronted = found.app.set_flag("AXFrontmost", true);
    let raised = found.window.perform("AXRaise");
    found.window.set_flag("AXMain", true);
    if !fronted && !raised {
        bail!("could not bring \"{}\" to the front", label(&found.app_name, &found.title));
    }
    // The switch takes a moment; typing sooner would go to the old window.
    std::thread::sleep(Duration::from_millis(250));
    Ok(label(&found.app_name, &found.title))
}

fn front_pid() -> Option<i32> {
    Element::front_app().and_then(|app| app.pid())
}

fn front_title() -> String {
    let Some(app) = Element::front_app() else {
        return String::new();
    };
    let app_name = app.text("AXTitle");
    let title = app.element("AXFocusedWindow").map(|w| w.text("AXTitle")).unwrap_or_default();
    label(&app_name, &title)
}

/// How to hand `target` to `open`: as it is for a URL or a file, by name for an app.
fn open_arguments(target: &str, exists: impl Fn(&str) -> bool) -> Vec<String> {
    let is_url = target.split_once(':').is_some_and(|(scheme, _)| {
        scheme.len() > 1 && scheme.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
    });
    if is_url || target.starts_with(['/', '~']) || exists(target) {
        vec![target.to_string()]
    } else {
        vec!["-a".to_string(), target.to_string()]
    }
}

/// Open an app, file or URL the way double-clicking it would. No arguments on purpose.
/// Waits a moment for the app to come to the front and says which window is in front.
pub fn launch_app(target: &str) -> Result<String> {
    let target = target.trim();
    if target.is_empty() {
        bail!("nothing to launch");
    }
    // `open` would read it as one of its own options.
    if target.starts_with('-') {
        bail!("\"{target}\" is not an app, file or URL");
    }
    let before = (front_pid(), front_title());
    let output = Command::new("/usr/bin/open")
        .args(open_arguments(target, |p| std::path::Path::new(p).exists()))
        .stdin(Stdio::null())
        .output()
        .context("starting `open`")?;
    if !output.status.success() {
        let why = String::from_utf8_lossy(&output.stderr);
        bail!("could not launch \"{target}\": {}", why.trim());
    }
    let mut changed = false;
    for _ in 0..40 {
        std::thread::sleep(Duration::from_millis(100));
        if (front_pid(), front_title()) != before {
            changed = true;
            break;
        }
    }
    // A window that has only just appeared drops clicks for a moment while it finishes opening.
    std::thread::sleep(Duration::from_millis(if changed { 600 } else { 0 }));
    let front = front_title();
    Ok(if changed {
        format!("launched; window in front is now \"{front}\"")
    } else {
        format!(
            "launched, but no new window came to the front (still \"{front}\"). \
             Check list_windows and use focus_window."
        )
    })
}

/// Named, on-screen elements of the front window and the app's menu bar, with their centres in
/// picture coordinates.
pub fn ui_tree() -> Result<String> {
    ax::require_trust()?;
    let app = Element::front_app().context("no app is in front")?;
    let scale = crate::screen::front_scale();
    let mut lines = Vec::new();
    match app.element("AXFocusedWindow").or_else(|| app.element("AXMainWindow")) {
        Some(window) => walk(&window, 0, &scale, &mut lines),
        None => lines.push(format!("(\"{}\" has no window open)", app.text("AXTitle"))),
    }
    // On a Mac the app's menus are at the top of the screen, outside its window.
    if let Some(menu_bar) = app.element("AXMenuBar") {
        for item in menu_bar.elements("AXChildren") {
            if lines.len() >= MAX_TREE_LINES {
                break;
            }
            let details = item.describe();
            if let Some(line) = line_for(&details, 0, &scale) {
                lines.push(line);
            }
        }
    }
    if lines.len() >= MAX_TREE_LINES {
        lines.push(format!("... cut at {MAX_TREE_LINES} elements; use screenshot for the rest"));
    }
    Ok(lines.join("\n"))
}

/// What an element is called: its title, else its description, else the text it holds.
fn name_of(details: &ax::Details) -> &str {
    [&details.title, &details.description, &details.value]
        .into_iter()
        .map(|s| s.trim())
        .find(|s| !s.is_empty())
        .unwrap_or("")
}

/// The centre of the element when any of it is on the screen.
fn centre_on_screen(details: &ax::Details, scale: &Scale) -> Option<(i32, i32)> {
    let (position, size) = (details.position?, details.size?);
    if size.w <= 0.0 || size.h <= 0.0 {
        return None;
    }
    let (right, bottom) = (position.x + size.w, position.y + size.h);
    if right <= 0.0 || bottom <= 0.0 || position.x >= scale.screen_w as f64 || position.y >= scale.screen_h as f64 {
        return None;
    }
    Some(((position.x + size.w / 2.0) as i32, (position.y + size.h / 2.0) as i32))
}

fn line_for(details: &ax::Details, depth: usize, scale: &Scale) -> Option<String> {
    let name = name_of(details);
    if name.is_empty() {
        return None;
    }
    let (cx, cy) = centre_on_screen(details, scale)?;
    let (ix, iy) = scale.to_image(cx, cy);
    let kind = details.role.strip_prefix("AX").unwrap_or(&details.role);
    let short: String = name.chars().take(80).collect();
    let off = if details.enabled { "" } else { " (disabled)" };
    Some(format!("{}[{kind}] \"{short}\" @({ix},{iy}){off}", "  ".repeat(depth.min(8))))
}

fn walk(element: &Element, depth: usize, scale: &Scale, out: &mut Vec<String>) {
    if out.len() >= MAX_TREE_LINES || depth > MAX_TREE_DEPTH {
        return;
    }
    let details = element.describe();
    // Something with a place that is wholly off the screen is skipped with all that is inside it.
    if depth > 0 && details.position.is_some() && details.size.is_some_and(|s| s.w > 0.0 && s.h > 0.0)
        && centre_on_screen(&details, scale).is_none()
    {
        return;
    }
    let mut child_depth = depth;
    if let Some(line) = line_for(&details, depth, scale) {
        out.push(line);
        child_depth += 1;
    }
    for child in &details.children {
        walk(child, child_depth, scale, out);
        if out.len() >= MAX_TREE_LINES {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::macos::ax::{Details, Point, Size};

    #[test]
    fn urls_and_files_are_opened_as_they_are_and_apps_by_name() {
        let none = |_: &str| false;
        assert_eq!(open_arguments("https://www.youtube.com", none), ["https://www.youtube.com"]);
        assert_eq!(open_arguments("x-apple.systempreferences:", none), ["x-apple.systempreferences:"]);
        assert_eq!(open_arguments("/tmp/kissdive.log", none), ["/tmp/kissdive.log"]);
        assert_eq!(open_arguments("notes.txt", |_| true), ["notes.txt"]);
        assert_eq!(open_arguments("Calculator", none), ["-a", "Calculator"]);
        assert_eq!(open_arguments("Google Chrome", none), ["-a", "Google Chrome"]);
    }

    fn button(title: &str, x: f64, y: f64) -> Details {
        Details {
            role: "AXButton".into(),
            title: title.into(),
            position: Some(Point { x, y }),
            size: Some(Size { w: 100.0, h: 40.0 }),
            enabled: true,
            ..Default::default()
        }
    }

    #[test]
    fn a_line_names_the_element_and_its_centre_in_picture_coordinates() {
        let scale = Scale::for_screen(1512, 982);
        assert_eq!(line_for(&button("저장", 100.0, 200.0), 1, &scale).as_deref(), Some("  [Button] \"저장\" @(150,220)"));
        let off = Details { enabled: false, ..button("삭제", 0.0, 0.0) };
        assert_eq!(line_for(&off, 0, &scale).as_deref(), Some("[Button] \"삭제\" @(50,20) (disabled)"));
    }

    #[test]
    fn nameless_and_off_screen_elements_have_no_line() {
        let scale = Scale::for_screen(1512, 982);
        assert_eq!(line_for(&button("", 10.0, 10.0), 0, &scale), None);
        assert_eq!(line_for(&button("아래", 10.0, 5000.0), 0, &scale), None);
        assert_eq!(line_for(&button("왼쪽", -500.0, 10.0), 0, &scale), None);
    }

    #[test]
    fn the_name_falls_back_to_description_then_value() {
        let described = Details { description: "닫기".into(), ..Default::default() };
        assert_eq!(name_of(&described), "닫기");
        let valued = Details { value: "12".into(), ..Default::default() };
        assert_eq!(name_of(&valued), "12");
    }

    #[test]
    fn a_window_is_called_by_its_title_and_app() {
        assert_eq!(label("Safari", "Apple"), "Apple - Safari");
        assert_eq!(label("Finder", " "), "Finder");
    }
}
