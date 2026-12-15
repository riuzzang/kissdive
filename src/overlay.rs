//! Drawing on top of the screen: boxes, circles, arrows and labels that point things out, and a
//! panel with the answer to what the user asked. Clicks pass straight through it.
//!
//! Claude's tools run in another process (the MCP server), so a drawing travels as a small file
//! that the bar's process watches.

use anyhow::{anyhow, bail, Context, Result};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateFontIndirectW, CreatePen, CreateSolidBrush, DeleteObject, DrawTextW, Ellipse,
    EndPaint, FillRect, GetStockObject, InvalidateRect, LineTo, MoveToEx, Polygon, Rectangle,
    RoundRect, SelectObject, SetBkMode, SetTextColor, DT_CALCRECT, DT_NOPREFIX, DT_SINGLELINE,
    DT_WORDBREAK, HDC, LOGFONTW, NONANTIALIASED_QUALITY, NULL_BRUSH, PAINTSTRUCT, PS_SOLID,
    TRANSPARENT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, GetSystemMetrics, PostMessageW, RegisterClassW,
    SetLayeredWindowAttributes, SetWindowPos, ShowWindow, HWND_TOPMOST, LWA_ALPHA, LWA_COLORKEY,
    SM_CXSCREEN, SM_CYSCREEN, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SW_HIDE, SW_SHOWNOACTIVATE,
    WM_APP, WM_PAINT, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT, WS_POPUP,
};

use crate::coords::Scale;
use crate::ui::{px, rgb};

const DEFAULT_SECONDS: f64 = 20.0;
const MAX_SECONDS: f64 = 120.0;
const MAX_SHAPES: usize = 40;
/// The colour that is see-through in the overlay window.
const KEY: COLORREF = COLORREF(0x00FF_00FF);

#[derive(Debug, Clone, PartialEq)]
pub enum Shape {
    Box { x: i32, y: i32, w: i32, h: i32, label: String, color: u32 },
    Circle { x: i32, y: i32, r: i32, label: String, color: u32 },
    /// From (x, y) to the tip at (x2, y2).
    Arrow { x: i32, y: i32, x2: i32, y2: i32, label: String, color: u32 },
    Text { x: i32, y: i32, label: String, color: u32 },
}

fn color(name: &str) -> u32 {
    let (r, g, b) = match name {
        "yellow" => (255, 210, 0),
        "green" => (40, 200, 90),
        "blue" => (60, 140, 255),
        "orange" => (255, 140, 0),
        "white" => (250, 250, 250),
        _ => (255, 50, 50),
    };
    r | g << 8 | b << 16
}

/// Read shapes as Claude sends them, in picture coordinates.
pub fn parse_shapes(value: &Value) -> Result<Vec<Shape>> {
    let list = value.as_array().context("\"shapes\" must be a list")?;
    if list.len() > MAX_SHAPES {
        bail!("too many shapes ({}); at most {MAX_SHAPES}", list.len());
    }
    list.iter()
        .enumerate()
        .map(|(i, s)| {
            let int = |key: &str| {
                s.get(key)
                    .and_then(Value::as_f64)
                    .map(|v| v.round() as i32)
                    .ok_or_else(|| anyhow!("shape {i}: missing number \"{key}\""))
            };
            let label = s
                .get("label")
                .or_else(|| s.get("text"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let color = color(s.get("color").and_then(Value::as_str).unwrap_or("red"));
            let kind = s.get("type").and_then(Value::as_str).unwrap_or("");
            Ok(match kind {
                "box" => Shape::Box { x: int("x")?, y: int("y")?, w: int("w")?, h: int("h")?, label, color },
                "circle" => Shape::Circle { x: int("x")?, y: int("y")?, r: int("r")?, label, color },
                "arrow" => Shape::Arrow { x: int("x")?, y: int("y")?, x2: int("x2")?, y2: int("y2")?, label, color },
                "text" => {
                    if label.is_empty() {
                        bail!("shape {i}: text needs a \"label\"");
                    }
                    Shape::Text { x: int("x")?, y: int("y")?, label, color }
                }
                other => bail!("shape {i}: unknown type \"{other}\" (box, circle, arrow, text)"),
            })
        })
        .collect()
}

fn to_screen(shape: Shape, s: &Scale) -> Shape {
    let size = |v: i32| (v as f64 * s.screen_w as f64 / s.image_w as f64).round() as i32;
    match shape {
        Shape::Box { x, y, w, h, label, color } => {
            let (x, y) = s.to_screen(x, y);
            Shape::Box { x, y, w: size(w), h: size(h), label, color }
        }
        Shape::Circle { x, y, r, label, color } => {
            let (x, y) = s.to_screen(x, y);
            Shape::Circle { x, y, r: size(r), label, color }
        }
        Shape::Arrow { x, y, x2, y2, label, color } => {
            let (x, y) = s.to_screen(x, y);
            let (x2, y2) = s.to_screen(x2, y2);
            Shape::Arrow { x, y, x2, y2, label, color }
        }
        Shape::Text { x, y, label, color } => {
            let (x, y) = s.to_screen(x, y);
            Shape::Text { x, y, label, color }
        }
    }
}

fn file_path() -> PathBuf {
    std::env::temp_dir().join("kissdive").join("draw.json")
}

fn answer_path() -> PathBuf {
    std::env::temp_dir().join("kissdive").join("answer.txt")
}

/// Hand an answer to the bar's process from another process (the typed-command mode).
pub fn publish_answer(text: &str) -> Result<()> {
    let path = answer_path();
    std::fs::create_dir_all(path.parent().unwrap()).context("creating work folder")?;
    std::fs::write(path, text).context("handing over the answer")
}

/// Called in the MCP server: check the drawing and hand it to the bar's process.
pub fn publish(shapes: &Value, seconds: Option<f64>) -> Result<usize> {
    let count = parse_shapes(shapes)?.len();
    let path = file_path();
    std::fs::create_dir_all(path.parent().unwrap()).context("creating work folder")?;
    let seconds = seconds.unwrap_or(DEFAULT_SECONDS).clamp(1.0, MAX_SECONDS);
    std::fs::write(&path, json!({"shapes": shapes, "seconds": seconds}).to_string())
        .context("handing over the drawing")?;
    Ok(count)
}

#[derive(Default)]
struct Scene {
    shapes: Vec<Shape>,
    shapes_until: Option<Instant>,
    answer: String,
    answer_until: Option<Instant>,
}

static SCENE: Mutex<Scene> = Mutex::new(Scene {
    shapes: Vec::new(),
    shapes_until: None,
    answer: String::new(),
    answer_until: None,
});
static OVERLAY: AtomicIsize = AtomicIsize::new(0);
static LAST_FILE: Mutex<Option<SystemTime>> = Mutex::new(None);
static TICKS: AtomicU32 = AtomicU32::new(0);

fn refresh() {
    let hwnd = HWND(OVERLAY.load(Ordering::Relaxed) as *mut _);
    if !hwnd.0.is_null() {
        unsafe {
            let _ = PostMessageW(Some(hwnd), WM_APP, WPARAM(0), LPARAM(0));
        }
    }
}

/// Wipe everything drawn. Safe from any thread.
pub fn clear() {
    *SCENE.lock().unwrap() = Scene::default();
    let _ = std::fs::remove_file(file_path());
    *LAST_FILE.lock().unwrap() = None;
    refresh();
}

/// Show the answer panel for a time that fits its length. Safe from any thread.
pub fn show_answer(text: &str) {
    let text = text.trim();
    if text.is_empty() {
        return;
    }
    let seconds = (4.0 + text.chars().count() as f64 / 9.0).clamp(6.0, 40.0);
    let mut scene = SCENE.lock().unwrap();
    scene.answer = text.to_string();
    scene.answer_until = Some(Instant::now() + Duration::from_secs_f64(seconds));
    drop(scene);
    refresh();
}

pub unsafe fn create(instance: HINSTANCE) -> Result<()> {
    unsafe {
        let class = w!("KissdiveOverlay");
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(proc),
            hInstance: instance,
            lpszClassName: class,
            ..Default::default()
        });
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TRANSPARENT,
            class,
            PCWSTR::null(),
            WS_POPUP,
            0,
            0,
            GetSystemMetrics(SM_CXSCREEN),
            GetSystemMetrics(SM_CYSCREEN),
            None,
            None,
            Some(instance),
            None,
        )
        .map_err(|e| anyhow!("creating overlay: {e}"))?;
        let _ = SetLayeredWindowAttributes(hwnd, KEY, 235, LWA_COLORKEY | LWA_ALPHA);
        OVERLAY.store(hwnd.0 as isize, Ordering::Relaxed);
        // A drawing left over from an earlier run is stale.
        let _ = std::fs::remove_file(file_path());
        let _ = std::fs::remove_file(answer_path());
    }
    Ok(())
}

/// Called often from the bar's timer: pick up new drawings, drop expired ones.
pub fn tick() {
    if TICKS.fetch_add(1, Ordering::Relaxed) % 8 != 0 {
        return;
    }
    let mut changed = false;

    let modified = std::fs::metadata(file_path()).and_then(|m| m.modified()).ok();
    let mut last = LAST_FILE.lock().unwrap();
    if modified.is_some() && modified != *last {
        *last = modified;
        if let Some((shapes, seconds)) = read_file() {
            let scale = crate::win::primary_scale();
            let mut scene = SCENE.lock().unwrap();
            scene.shapes = shapes.into_iter().map(|s| to_screen(s, &scale)).collect();
            scene.shapes_until = Some(Instant::now() + Duration::from_secs_f64(seconds));
            changed = true;
        }
    }
    drop(last);

    if let Ok(text) = std::fs::read_to_string(answer_path()) {
        let _ = std::fs::remove_file(answer_path());
        show_answer(&text);
    }

    let now = Instant::now();
    let mut scene = SCENE.lock().unwrap();
    if scene.shapes_until.is_some_and(|t| now >= t) {
        scene.shapes.clear();
        scene.shapes_until = None;
        changed = true;
    }
    if scene.answer_until.is_some_and(|t| now >= t) {
        scene.answer.clear();
        scene.answer_until = None;
        changed = true;
    }
    drop(scene);
    if changed {
        refresh();
    }
}

fn read_file() -> Option<(Vec<Shape>, f64)> {
    let text = std::fs::read_to_string(file_path()).ok()?;
    let value: Value = serde_json::from_str(&text).ok()?;
    let shapes = parse_shapes(value.get("shapes")?).ok()?;
    let seconds = value.get("seconds").and_then(Value::as_f64).unwrap_or(DEFAULT_SECONDS);
    Some((shapes, seconds.clamp(1.0, MAX_SECONDS)))
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_APP => {
                let scene = SCENE.lock().unwrap();
                let empty = scene.shapes.is_empty() && scene.answer.is_empty();
                drop(scene);
                if empty {
                    let _ = ShowWindow(hwnd, SW_HIDE);
                } else {
                    let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                    let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                    let _ = InvalidateRect(Some(hwnd), None, true);
                }
                LRESULT(0)
            }
            WM_PAINT => {
                paint(hwnd);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}

unsafe fn font(height: i32) -> windows::Win32::Graphics::Gdi::HFONT {
    // Not smoothed: smoothed edges would blend into the see-through colour and leave a pink rim.
    let mut lf = LOGFONTW {
        lfHeight: -height,
        lfWeight: 700,
        lfQuality: NONANTIALIASED_QUALITY,
        ..Default::default()
    };
    for (slot, ch) in lf.lfFaceName.iter_mut().zip("Malgun Gothic".encode_utf16()) {
        *slot = ch;
    }
    unsafe { CreateFontIndirectW(&lf) }
}

/// A dark tag with white text and a coloured edge, its top-left corner at (x, y), kept on screen.
unsafe fn tag(hdc: HDC, x: i32, y: i32, text: &str, edge: u32, screen: &RECT) -> RECT {
    unsafe {
        let mut wide: Vec<u16> = text.encode_utf16().collect();
        let mut size = RECT::default();
        DrawTextW(hdc, &mut wide, &mut size, DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX);
        let (pad_x, pad_y) = (px(8), px(4));
        let (w, h) = (size.right + pad_x * 2, size.bottom + pad_y * 2);
        let x = x.clamp(screen.left, (screen.right - w).max(screen.left));
        let y = y.clamp(screen.top, (screen.bottom - h).max(screen.top));
        let rect = RECT { left: x, top: y, right: x + w, bottom: y + h };

        let back = CreateSolidBrush(rgb(24, 24, 28));
        let pen = CreatePen(PS_SOLID, px(2), COLORREF(edge));
        let (old_brush, old_pen) = (SelectObject(hdc, back.into()), SelectObject(hdc, pen.into()));
        let _ = Rectangle(hdc, rect.left, rect.top, rect.right, rect.bottom);
        SelectObject(hdc, old_brush);
        SelectObject(hdc, old_pen);
        let _ = DeleteObject(back.into());
        let _ = DeleteObject(pen.into());

        let mut inner = RECT { left: x + pad_x, top: y + pad_y, right: x + w, bottom: y + h };
        DrawTextW(hdc, &mut wide, &mut inner, DT_SINGLELINE | DT_NOPREFIX);
        rect
    }
}

unsafe fn paint(hwnd: HWND) {
    unsafe {
        let scene = SCENE.lock().unwrap();
        let shapes = scene.shapes.clone();
        let answer = scene.answer.clone();
        drop(scene);

        let mut ps = PAINTSTRUCT::default();
        let hdc = BeginPaint(hwnd, &mut ps);
        let screen = RECT { left: 0, top: 0, right: GetSystemMetrics(SM_CXSCREEN), bottom: GetSystemMetrics(SM_CYSCREEN) };
        let key = CreateSolidBrush(KEY);
        FillRect(hdc, &screen, key);
        let _ = DeleteObject(key.into());

        SetBkMode(hdc, TRANSPARENT);
        SetTextColor(hdc, rgb(255, 255, 255));
        let label_font = font(px(17));
        let old_font = SelectObject(hdc, label_font.into());
        let gap = px(6);
        let tag_h = px(17) + px(4) * 2 + gap;

        for shape in &shapes {
            let c = match shape {
                Shape::Box { color, .. } | Shape::Circle { color, .. } | Shape::Arrow { color, .. } | Shape::Text { color, .. } => *color,
            };
            // A dark line under the coloured one, so it shows on any background.
            for (width, col) in [(px(8), rgb(20, 20, 20)), (px(4), COLORREF(c))] {
                let pen = CreatePen(PS_SOLID, width, col);
                let old_pen = SelectObject(hdc, pen.into());
                let old_brush = SelectObject(hdc, GetStockObject(NULL_BRUSH));
                match shape {
                    Shape::Box { x, y, w, h, .. } => {
                        let _ = Rectangle(hdc, *x, *y, x + w, y + h);
                    }
                    Shape::Circle { x, y, r, .. } => {
                        let _ = Ellipse(hdc, x - r, y - r, x + r, y + r);
                    }
                    Shape::Arrow { x, y, x2, y2, .. } => {
                        let _ = MoveToEx(hdc, *x, *y, None);
                        let _ = LineTo(hdc, *x2, *y2);
                        let angle = ((y2 - y) as f64).atan2((x2 - x) as f64);
                        let len = px(22) as f64;
                        let wing = |a: f64| POINT {
                            x: x2 - (len * (angle + a).cos()) as i32,
                            y: y2 - (len * (angle + a).sin()) as i32,
                        };
                        let fill = CreateSolidBrush(col);
                        let before = SelectObject(hdc, fill.into());
                        let _ = Polygon(hdc, &[POINT { x: *x2, y: *y2 }, wing(0.45), wing(-0.45)]);
                        SelectObject(hdc, before);
                        let _ = DeleteObject(fill.into());
                    }
                    Shape::Text { .. } => {}
                }
                SelectObject(hdc, old_brush);
                SelectObject(hdc, old_pen);
                let _ = DeleteObject(pen.into());
            }
            match shape {
                Shape::Box { x, y, label, .. } if !label.is_empty() => {
                    // Above the box, or inside its top when there is no room above.
                    let ty = if *y >= tag_h { y - tag_h } else { y + gap };
                    tag(hdc, *x, ty, label, c, &screen);
                }
                Shape::Circle { x, y, r, label, .. } if !label.is_empty() => {
                    let ty = if y - r >= tag_h { y - r - tag_h } else { y + r + gap };
                    tag(hdc, x - r, ty, label, c, &screen);
                }
                Shape::Arrow { x, y, y2, label, .. } if !label.is_empty() => {
                    // At the tail, on the side away from the tip.
                    let ty = if y2 >= y { y - tag_h } else { y + gap };
                    tag(hdc, x - px(20), ty, label, c, &screen);
                }
                Shape::Text { x, y, label, .. } => {
                    tag(hdc, *x, *y, label, c, &screen);
                }
                _ => {}
            }
        }
        SelectObject(hdc, old_font);
        let _ = DeleteObject(label_font.into());

        if !answer.is_empty() {
            let answer_font = font(px(20));
            let old = SelectObject(hdc, answer_font.into());
            let width = (screen.right * 6 / 10).min(px(1000));
            let mut wide: Vec<u16> = answer.encode_utf16().collect();
            let mut size = RECT { left: 0, top: 0, right: width, bottom: 0 };
            DrawTextW(hdc, &mut wide, &mut size, DT_CALCRECT | DT_WORDBREAK | DT_NOPREFIX);
            let pad = px(18);
            let (w, h) = (size.right + pad * 2, size.bottom + pad * 2);
            let left = (screen.right - w) / 2;
            let top = screen.bottom - h - px(110);

            let back = CreateSolidBrush(rgb(24, 24, 28));
            let pen = CreatePen(PS_SOLID, px(3), rgb(255, 196, 0));
            let (old_brush, old_pen) = (SelectObject(hdc, back.into()), SelectObject(hdc, pen.into()));
            let _ = RoundRect(hdc, left, top, left + w, top + h, px(20), px(20));
            SelectObject(hdc, old_brush);
            SelectObject(hdc, old_pen);
            let _ = DeleteObject(back.into());
            let _ = DeleteObject(pen.into());

            let mut inner = RECT { left: left + pad, top: top + pad, right: left + pad + size.right, bottom: top + pad + size.bottom };
            DrawTextW(hdc, &mut wide, &mut inner, DT_WORDBREAK | DT_NOPREFIX);
            SelectObject(hdc, old);
            let _ = DeleteObject(answer_font.into());
        }
        let _ = EndPaint(hwnd, &ps);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_every_shape_type() {
        let shapes = parse_shapes(&json!([
            {"type": "box", "x": 10, "y": 20, "w": 100, "h": 40, "label": "저장", "color": "green"},
            {"type": "circle", "x": 50, "y": 60, "r": 30},
            {"type": "arrow", "x": 0, "y": 0, "x2": 10.6, "y2": 20},
            {"type": "text", "x": 5, "y": 5, "text": "여기"},
        ]))
        .unwrap();
        assert_eq!(shapes.len(), 4);
        assert_eq!(shapes[0], Shape::Box { x: 10, y: 20, w: 100, h: 40, label: "저장".into(), color: color("green") });
        assert_eq!(shapes[2], Shape::Arrow { x: 0, y: 0, x2: 11, y2: 20, label: String::new(), color: color("red") });
        assert_eq!(shapes[3], Shape::Text { x: 5, y: 5, label: "여기".into(), color: color("red") });
    }

    #[test]
    fn rejects_bad_shapes() {
        assert!(parse_shapes(&json!({"type": "box"})).is_err());
        assert!(parse_shapes(&json!([{"type": "box", "x": 1, "y": 2, "w": 3}])).is_err());
        assert!(parse_shapes(&json!([{"type": "star", "x": 1, "y": 2}])).is_err());
        assert!(parse_shapes(&json!([{"type": "text", "x": 1, "y": 2}])).is_err());
    }

    #[test]
    fn picture_coordinates_become_screen_coordinates() {
        let scale = Scale::for_screen(2560, 1440);
        let shape = to_screen(Shape::Box { x: 784, y: 441, w: 98, h: 49, label: String::new(), color: 0 }, &scale);
        let Shape::Box { x, y, w, h, .. } = shape else { panic!() };
        assert!((x - 1280).abs() <= 2 && (y - 720).abs() <= 2, "{x},{y}");
        assert_eq!((w, h), (160, 80));
    }
}
