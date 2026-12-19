//! Windows, apps and the UI Automation tree.

use anyhow::{anyhow, bail, Context, Result};
use uiautomation::types::Handle;
use uiautomation::{UIAutomation, UIElement, UITreeWalker};
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_MOVE, MOUSEEVENTF_VIRTUALDESK,
    MOUSEINPUT,
};
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetSystemMetrics, GetWindowRect, IsIconic, SetForegroundWindow, ShowWindow,
    SM_CXSCREEN, SM_CXVIRTUALSCREEN, SM_CYSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
    SW_RESTORE, SW_SHOWNORMAL,
};

use crate::coords::Scale;

const MAX_TREE_LINES: usize = 300;
const MAX_TREE_DEPTH: usize = 30;

/// Without this, a scaled display reports made-up coordinates and clicks land off target.
pub fn init_dpi() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

/// Let println reach the terminal this was started from (the program itself has no console).
pub fn attach_parent_console() {
    unsafe {
        let _ = windows::Win32::System::Console::AttachConsole(windows::Win32::System::Console::ATTACH_PARENT_PROCESS);
    }
}

/// True when another KissDive bar is already running. The handle is kept for the life of the process.
pub fn already_running() -> bool {
    use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
    unsafe {
        let made = windows::Win32::System::Threading::CreateMutexW(None, false, w!("KissDive.SingleInstance"));
        let exists = GetLastError() == ERROR_ALREADY_EXISTS;
        std::mem::forget(made);
        exists
    }
}

pub fn primary_scale() -> Scale {
    let (w, h) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
    Scale::for_screen(w.max(1) as u32, h.max(1) as u32)
}

/// The whole desktop, every screen together: left, top, width, height. The left and top are
/// negative when a screen sits to the left of or above the main one.
pub fn desktop() -> (i32, i32, i32, i32) {
    unsafe {
        (
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN).max(2),
            GetSystemMetrics(SM_CYVIRTUALSCREEN).max(2),
        )
    }
}

/// The middle of the window in front, on the desktop: it says which screen is being worked on.
pub fn front_window_centre() -> Option<(i32, i32)> {
    unsafe {
        let hwnd = GetForegroundWindow();
        let mut frame = RECT::default();
        if hwnd.0.is_null() || IsIconic(hwnd).as_bool() || GetWindowRect(hwnd, &mut frame).is_err() {
            return None;
        }
        Some(((frame.left + frame.right) / 2, (frame.top + frame.bottom) / 2))
    }
}

/// A place along one side of the desktop in the 0..=65535 units mouse input is given in.
fn desk_units(v: i32, origin: i32, span: i32) -> i32 {
    let last = (span as i64 - 1).max(1);
    (((v - origin) as i64 * 65535 + last / 2) / last) as i32
}

/// Put the pointer at a place on the desktop, on any screen. True: it was done here.
pub fn move_pointer(x: i32, y: i32) -> Result<bool> {
    let (left, top, w, h) = desktop();
    let input = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: desk_units(x, left, w),
                dy: desk_units(y, top, h),
                mouseData: 0,
                dwFlags: MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    if unsafe { SendInput(&[input], std::mem::size_of::<INPUT>() as i32) } != 1 {
        bail!("could not move the mouse pointer");
    }
    Ok(true)
}

fn automation() -> Result<UIAutomation> {
    UIAutomation::new().map_err(|e| anyhow!("ui automation: {e}"))
}

fn top_windows(auto: &UIAutomation) -> Result<Vec<UIElement>> {
    let walker = auto.get_control_view_walker().map_err(|e| anyhow!("{e}"))?;
    let root = auto.get_root_element().map_err(|e| anyhow!("{e}"))?;
    let mut out = Vec::new();
    let mut next = walker.get_first_child(&root).ok();
    while let Some(el) = next {
        next = walker.get_next_sibling(&el).ok();
        out.push(el);
    }
    Ok(out)
}

pub fn list_windows() -> Result<String> {
    let auto = automation()?;
    let mut lines = Vec::new();
    for el in top_windows(&auto)? {
        let name = el.get_name().unwrap_or_default();
        if name.trim().is_empty() {
            continue;
        }
        let class = el.get_classname().unwrap_or_default();
        lines.push(format!("\"{name}\" ({class})"));
    }
    Ok(lines.join("\n"))
}

pub fn focus_window(title: &str) -> Result<String> {
    let needle = title.to_lowercase();
    let auto = automation()?;
    let found = top_windows(&auto)?
        .into_iter()
        .find(|el| el.get_name().unwrap_or_default().to_lowercase().contains(&needle))
        .with_context(|| format!("no window with \"{title}\" in its title"))?;
    let name = found.get_name().unwrap_or_default();
    let handle: isize = found.get_native_window_handle().map_err(|e| anyhow!("{e}"))?.into();
    let hwnd = HWND(handle as *mut _);
    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        // Windows refuses to hand over the foreground to a background process unless
        // there was recent input; a tap on Alt counts as input.
        let _ = crate::input::press_key("alt");
        if !SetForegroundWindow(hwnd).as_bool() {
            found.set_focus().map_err(|e| anyhow!("could not focus \"{name}\": {e}"))?;
        }
    }
    Ok(name)
}

fn foreground_title(auto: &UIAutomation) -> String {
    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.0.is_null() {
        return String::new();
    }
    auto.element_from_handle(Handle::from(hwnd.0 as isize))
        .and_then(|el| el.get_name())
        .unwrap_or_default()
}

/// Open an app, file or URL the way the Run box would. No arguments on purpose.
/// Waits a moment for a new window to come to the front and says which window is in front.
pub fn launch_app(target: &str) -> Result<String> {
    let target = target.trim();
    if target.is_empty() {
        bail!("nothing to launch");
    }
    let before = unsafe { GetForegroundWindow() };
    let file = HSTRING::from(target);
    let result = unsafe {
        ShellExecuteW(None, w!("open"), &file, PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL)
    };
    // ShellExecute reports success as a value above 32.
    if result.0 as isize <= 32 {
        bail!("could not launch \"{target}\" (code {})", result.0 as isize);
    }
    let mut changed = false;
    for _ in 0..40 {
        std::thread::sleep(std::time::Duration::from_millis(100));
        if unsafe { GetForegroundWindow() } != before {
            changed = true;
            break;
        }
    }
    // A window that has only just appeared drops clicks for a moment while it finishes opening.
    std::thread::sleep(std::time::Duration::from_millis(if changed { 600 } else { 0 }));
    let front = automation().map(|a| foreground_title(&a)).unwrap_or_default();
    Ok(if changed {
        format!("launched; window in front is now \"{front}\"")
    } else {
        format!(
            "launched, but no new window came to the front (still \"{front}\"). \
             Check list_windows and use focus_window."
        )
    })
}

/// Named, on-screen elements of the foreground window, with their centres in picture coordinates.
pub fn ui_tree() -> Result<String> {
    let auto = automation()?;
    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.0.is_null() {
        bail!("no foreground window");
    }
    let root = auto
        .element_from_handle(Handle::from(hwnd.0 as isize))
        .map_err(|e| anyhow!("foreground window: {e}"))?;
    let walker = auto.get_control_view_walker().map_err(|e| anyhow!("{e}"))?;
    // The window in front decides which screen the x,y are on.
    let scale = crate::screen::front_scale();
    let mut lines = Vec::new();
    walk(&walker, &root, 0, &scale, &mut lines);
    if lines.len() >= MAX_TREE_LINES {
        lines.push(format!("... cut at {MAX_TREE_LINES} elements; use screenshot for the rest"));
    }
    Ok(lines.join("\n"))
}

fn walk(walker: &UITreeWalker, el: &UIElement, depth: usize, scale: &Scale, out: &mut Vec<String>) {
    if out.len() >= MAX_TREE_LINES || depth > MAX_TREE_DEPTH {
        return;
    }
    if depth > 0 && el.is_offscreen().unwrap_or(false) {
        return;
    }
    let name = el.get_name().unwrap_or_default();
    let name = name.trim();
    let mut child_depth = depth;
    if !name.is_empty() {
        if let Ok(rect) = el.get_bounding_rectangle() {
            if rect.get_width() > 0 && rect.get_bottom() > rect.get_top() {
                let cx = (rect.get_left() + rect.get_right()) / 2;
                let cy = (rect.get_top() + rect.get_bottom()) / 2;
                let (ix, iy) = scale.to_image(cx, cy);
                let kind = el
                    .get_control_type()
                    .map(|t| format!("{t:?}"))
                    .unwrap_or_else(|_| "?".into());
                let short: String = name.chars().take(80).collect();
                let off = if el.is_enabled().unwrap_or(true) { "" } else { " (disabled)" };
                out.push(format!("{}[{kind}] \"{short}\" @({ix},{iy}){off}", "  ".repeat(depth.min(8))));
                child_depth += 1;
            }
        }
    }
    let mut next = walker.get_first_child(el).ok();
    while let Some(child) = next {
        walk(walker, &child, child_depth, scale, out);
        if out.len() >= MAX_TREE_LINES {
            return;
        }
        next = walker.get_next_sibling(&child).ok();
    }
}
