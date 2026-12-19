//! Windows: the always-on-top start bar at the top centre of the screen, and the kiss mark that follows
//! the mouse pointer so it is easy to see where kissdive is pointing.

use anyhow::{anyhow, Result};
use std::cell::Cell;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::OnceLock;

use super::{overlay, tray, win};
use crate::ui::Choice;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateFontIndirectW, CreatePen, CreateRoundRectRgn, CreateSolidBrush, DeleteObject,
    DrawTextW, EndPaint, FillRect, InvalidateRect, Polygon, SelectObject,
    SetBkMode, SetTextColor, SetWindowRgn, DT_CENTER, DT_END_ELLIPSIS, DT_NOPREFIX, DT_SINGLELINE,
    DT_VCENTER, LOGFONTW, PAINTSTRUCT, PS_SOLID, TRANSPARENT,
    GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    GetDC, GetStockObject, GetTextExtentPoint32W, ReleaseDC, RoundRect, HFONT, NULL_PEN,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForSystem;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, GetWindowRect, SWP_NOZORDER, WM_CAPTURECHANGED, WM_LBUTTONDOWN, WM_MOUSEMOVE, DestroyWindow, IsWindowVisible, ShowWindow, SW_HIDE, SW_SHOWNOACTIVATE, DispatchMessageW, GetClientRect, GetCursorPos, GetMessageW,
    GetSystemMetrics, LoadCursorW, PostMessageW, PostQuitMessage, RegisterClassW,
    SetLayeredWindowAttributes, SetTimer, SetWindowPos, TranslateMessage, HWND_TOPMOST, IDC_HAND,
    LWA_ALPHA, LWA_COLORKEY, MA_NOACTIVATE, MSG, SM_CXSCREEN, SWP_NOACTIVATE, SWP_NOSIZE,
    SWP_SHOWWINDOW, WM_APP, WM_DESTROY, WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_PAINT, WM_RBUTTONUP,
    WM_TIMER, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT, WS_POPUP, WS_VISIBLE,
};

static BAR: AtomicIsize = AtomicIsize::new(0);
static RING: AtomicIsize = AtomicIsize::new(0);
static ON_CLICK: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();

/// The transparent colour of the ring window.
const KEY: COLORREF = COLORREF(0x00FF_00FF);
const RING_TIMER: usize = 1;
/// The side of the square the kiss mark is drawn in.
const RING_SIZE: i32 = 58;

/// The bar is as wide as its words need, between these two widths, and this tall.
const BAR_MIN_WIDTH: i32 = 92;
const BAR_MAX_WIDTH: i32 = 460;
const BAR_HEIGHT: i32 = 32;
/// Room left and right of the words.
const BAR_PAD: i32 = 16;
/// The pale edge round the bar, so it shows on a dark screen as well as a light one.
const BAR_EDGE: i32 = 2;
const BAR_EDGE_COLOR: (u8, u8, u8) = (238, 240, 246);

/// The pointer has to travel this far with the button held before a click turns into a drag.
const DRAG_START: i32 = 4;

/// A press on the bar that may turn into dragging it somewhere else.
#[derive(Clone, Copy)]
struct Press {
    mouse: POINT,
    origin: POINT,
    dragging: bool,
}

thread_local! {
    static PRESS: Cell<Option<Press>> = const { Cell::new(None) };
    /// The middle of the bar, left to right: the bar grows and shrinks about this point.
    static CENTRE: Cell<i32> = const { Cell::new(0) };
}

/// How wide the bar is for words of this width.
fn fitted_width(words: i32, pad: i32, min: i32, max: i32) -> i32 {
    (words + 2 * pad).clamp(min, max)
}

unsafe fn bar_font() -> HFONT {
    let mut lf = LOGFONTW { lfHeight: -px(13), lfWeight: 600, ..Default::default() };
    for (slot, ch) in lf.lfFaceName.iter_mut().zip("Malgun Gothic".encode_utf16()) {
        *slot = ch;
    }
    unsafe { CreateFontIndirectW(&lf) }
}

/// Make the bar as wide as its words need, keeping its middle where it is.
unsafe fn fit_bar(hwnd: HWND) {
    unsafe {
        let (text, _) = crate::ui::face();
        let wide: Vec<u16> = text.encode_utf16().collect();
        let hdc = GetDC(Some(hwnd));
        let font = bar_font();
        let old = SelectObject(hdc, font.into());
        let mut words = SIZE::default();
        let _ = GetTextExtentPoint32W(hdc, &wide, &mut words);
        SelectObject(hdc, old);
        let _ = DeleteObject(font.into());
        ReleaseDC(Some(hwnd), hdc);

        let (w, h) = (fitted_width(words.cx, px(BAR_PAD), px(BAR_MIN_WIDTH), px(BAR_MAX_WIDTH)), px(BAR_HEIGHT));
        let mut frame = RECT::default();
        if GetWindowRect(hwnd, &mut frame).is_err() || frame.right - frame.left == w {
            return;
        }
        let centre = CENTRE.get();
        let (x, y) = (centre - w / 2, frame.top);
        let (x, y) = work_area_near(POINT { x: centre, y }).map_or((x, y), |area| keep_inside(x, y, (w, h), &area));
        let _ = SetWindowPos(hwnd, None, x, y, w, h, SWP_NOACTIVATE | SWP_NOZORDER);
        let _ = SetWindowRgn(hwnd, Some(CreateRoundRectRgn(0, 0, w + 1, h + 1, h, h)), true);
    }
}

/// Where the bar was last dragged to; the same file the macOS version keeps.
fn position_file() -> std::path::PathBuf {
    crate::platform::data_dir().join("bar-position.txt")
}

fn parse_position(text: &str) -> Option<(i32, i32)> {
    let mut numbers = text.split_whitespace().map(|n| n.parse::<f64>());
    match (numbers.next(), numbers.next()) {
        (Some(Ok(x)), Some(Ok(y))) if x.is_finite() && y.is_finite() => Some((x.round() as i32, y.round() as i32)),
        _ => None,
    }
}

/// The nearest place to (x, y) where a bar of this size is wholly inside the area.
fn keep_inside(x: i32, y: i32, size: (i32, i32), area: &RECT) -> (i32, i32) {
    (
        x.clamp(area.left, (area.right - size.0).max(area.left)),
        y.clamp(area.top, (area.bottom - size.1).max(area.top)),
    )
}

/// The usable part (without the taskbar) of the monitor nearest to a point.
unsafe fn work_area_near(point: POINT) -> Option<RECT> {
    unsafe {
        let monitor = MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        GetMonitorInfoW(monitor, &mut info).as_bool().then_some(info.rcWork)
    }
}

pub(crate) fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    COLORREF(r as u32 | (g as u32) << 8 | (b as u32) << 16)
}

fn hwnd(slot: &AtomicIsize) -> HWND {
    HWND(slot.load(Ordering::Relaxed) as *mut _)
}

/// Redraw the bar after its state changed. Safe to call from any thread.
pub fn refresh() {
    let bar = hwnd(&BAR);
    if !bar.0.is_null() {
        unsafe {
            let _ = PostMessageW(Some(bar), WM_APP, WPARAM(0), LPARAM(0));
        }
    }
}

pub(crate) fn px(v: i32) -> i32 {
    v * unsafe { GetDpiForSystem() } as i32 / 96
}

/// Create the windows and run until Quit is picked from the menu.
pub fn run(on_click: impl Fn() + Send + Sync + 'static) -> Result<()> {
    let _ = ON_CLICK.set(Box::new(on_click));
    unsafe {
        let instance = GetModuleHandleW(None).map_err(|e| anyhow!("{e}"))?;
        let bar_class = w!("KissdiveBar");
        let ring_class = w!("KissdiveRing");
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(bar_proc),
            hInstance: instance.into(),
            lpszClassName: bar_class,
            hCursor: LoadCursorW(None, IDC_HAND).unwrap_or_default(),
            ..Default::default()
        });
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(ring_proc),
            hInstance: instance.into(),
            lpszClassName: ring_class,
            ..Default::default()
        });

        // The saved place is the corner of the bar at its widest; the bar sits in the middle of that.
        let (bw, bh) = (px(BAR_MIN_WIDTH), px(BAR_HEIGHT));
        let widest = px(BAR_MAX_WIDTH);
        // Top centre, unless the user dragged it somewhere else before.
        let (centre, y) = std::fs::read_to_string(position_file())
            .ok()
            .and_then(|text| parse_position(&text))
            .map(|(x, y)| (x + widest / 2, y))
            .unwrap_or((GetSystemMetrics(SM_CXSCREEN) / 2, px(6)));
        CENTRE.set(centre);
        let (x, y) = (centre - bw / 2, y);
        let (x, y) = work_area_near(POINT { x: centre, y }).map_or((x, y), |area| keep_inside(x, y, (bw, bh), &area));
        let bar = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            bar_class,
            w!("kissdive"),
            WS_POPUP | WS_VISIBLE,
            x,
            y,
            bw,
            bh,
            None,
            None,
            Some(instance.into()),
            None,
        )
        .map_err(|e| anyhow!("creating bar: {e}"))?;
        let _ = SetWindowRgn(bar, Some(CreateRoundRectRgn(0, 0, bw + 1, bh + 1, bh, bh)), true);
        fit_bar(bar);
        BAR.store(bar.0 as isize, Ordering::Relaxed);

        let size = px(RING_SIZE);
        let ring = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TRANSPARENT,
            ring_class,
            PCWSTR::null(),
            WS_POPUP,
            0,
            0,
            size,
            size,
            None,
            None,
            Some(instance.into()),
            None,
        )
        .map_err(|e| anyhow!("creating pointer ring: {e}"))?;
        let _ = SetLayeredWindowAttributes(ring, KEY, 235, LWA_COLORKEY | LWA_ALPHA);
        RING.store(ring.0 as isize, Ordering::Relaxed);
        overlay::create(instance.into())?;
        tray::add(bar);
        SetTimer(Some(bar), RING_TIMER, 15, None);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    Ok(())
}

unsafe extern "system" fn bar_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            // Clicking the bar must not take the keyboard away from the app being controlled.
            WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
            WM_LBUTTONDOWN => {
                let (mut mouse, mut frame) = (POINT::default(), RECT::default());
                if GetCursorPos(&mut mouse).is_ok() && GetWindowRect(hwnd, &mut frame).is_ok() {
                    PRESS.set(Some(Press { mouse, origin: POINT { x: frame.left, y: frame.top }, dragging: false }));
                    // Keep getting the mouse while the button is held, even off the bar.
                    SetCapture(hwnd);
                }
                LRESULT(0)
            }
            // Holding the button and moving drags the bar to a new place.
            WM_MOUSEMOVE => {
                let (mut now, mut frame) = (POINT::default(), RECT::default());
                if let Some(mut press) = PRESS.get() {
                    if GetCursorPos(&mut now).is_ok() && GetWindowRect(hwnd, &mut frame).is_ok() {
                        let (dx, dy) = (now.x - press.mouse.x, now.y - press.mouse.y);
                        if press.dragging || dx.abs().max(dy.abs()) >= px(DRAG_START) {
                            press.dragging = true;
                            PRESS.set(Some(press));
                            let size = (frame.right - frame.left, frame.bottom - frame.top);
                            let (x, y) = (press.origin.x + dx, press.origin.y + dy);
                            let (x, y) = work_area_near(now).map_or((x, y), |area| keep_inside(x, y, size, &area));
                            let _ = SetWindowPos(hwnd, None, x, y, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER);
                            CENTRE.set(x + size.0 / 2);
                        }
                    }
                }
                LRESULT(0)
            }
            // A press let go without moving is a click; after a drag the new place is remembered.
            WM_LBUTTONUP => {
                let press = PRESS.take();
                let _ = ReleaseCapture();
                match press {
                    Some(Press { dragging: true, .. }) => {
                        let mut frame = RECT::default();
                        if GetWindowRect(hwnd, &mut frame).is_ok() {
                            // Saved as the corner of the bar at its widest, the way it always was.
                            let left = (frame.left + frame.right) / 2 - px(BAR_MAX_WIDTH) / 2;
                            let saved = std::fs::write(position_file(), format!("{} {}\n", left, frame.top));
                            if let Err(e) = saved {
                                crate::log::line(format!("kissdive: could not remember the bar's place: {e}"));
                            }
                        }
                    }
                    Some(_) => {
                        if let Some(f) = ON_CLICK.get() {
                            f();
                        }
                    }
                    // The button went down somewhere else.
                    None => {}
                }
                LRESULT(0)
            }
            // Something else took the mouse away mid-press: forget the press.
            WM_CAPTURECHANGED => {
                PRESS.set(None);
                LRESULT(0)
            }
            WM_RBUTTONUP => {
                show_menu(hwnd);
                LRESULT(0)
            }
            tray::WM_TRAY => {
                // The mouse message that happened on the icon arrives in lparam.
                match lparam.0 as u32 & 0xFFFF {
                    WM_LBUTTONUP => {
                        if let Some(f) = ON_CLICK.get() {
                            f();
                        }
                    }
                    WM_RBUTTONUP => show_menu(hwnd),
                    _ => {}
                }
                LRESULT(0)
            }
            WM_DESTROY => {
                tray::remove(hwnd);
                PostQuitMessage(0);
                LRESULT(0)
            }
            WM_APP => {
                fit_bar(hwnd);
                let _ = InvalidateRect(Some(hwnd), None, true);
                LRESULT(0)
            }
            WM_TIMER => {
                crate::overlay::tick();
                let mut p = POINT::default();
                if GetCursorPos(&mut p).is_ok() {
                    // Beside the tip, not over it: what is being clicked stays in view.
                    let size = px(RING_SIZE) as f32;
                    let _ = SetWindowPos(
                        self::hwnd(&RING),
                        Some(HWND_TOPMOST),
                        p.x + (size * crate::kiss::OFFSET.0) as i32,
                        p.y + (size * crate::kiss::OFFSET.1) as i32,
                        0,
                        0,
                        SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                    );
                }
                LRESULT(0)
            }
            WM_PAINT => {
                paint_bar(hwnd);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}

unsafe fn show_menu(hwnd: HWND) {
    unsafe {
        let shown = IsWindowVisible(hwnd).as_bool();
        match tray::menu(hwnd, shown) {
            Some(Choice::ToggleListening) => {
                if let Some(f) = ON_CLICK.get() {
                    f();
                }
            }
            Some(Choice::ToggleBar) => {
                let _ = ShowWindow(hwnd, if shown { SW_HIDE } else { SW_SHOWNOACTIVATE });
            }
            Some(Choice::ToggleAnswers) => {
                crate::ui::ANSWERS_ON.fetch_xor(true, Ordering::Relaxed);
            }
            Some(Choice::ToggleVoice) => {
                crate::tts::VOICE_ON.fetch_xor(true, Ordering::Relaxed);
            }
            Some(choice @ (Choice::EnrollVoice | Choice::ToggleOwnerOnly | Choice::ToggleLanguage)) => {
                    crate::ui::forward(choice)
                }
            Some(Choice::OpenLog) => {
                let _ = win::launch_app(&crate::log::path().to_string_lossy());
            }
            Some(Choice::Quit) => {
                let _ = DestroyWindow(hwnd);
            }
            None => {}
        }
    }
}

unsafe fn paint_bar(hwnd: HWND) {
    unsafe {
        let (text, (r, g, b)) = crate::ui::face();
        let color = rgb(r, g, b);

        let mut ps = PAINTSTRUCT::default();
        let hdc = BeginPaint(hwnd, &mut ps);
        let mut rect = RECT::default();
        let _ = GetClientRect(hwnd, &mut rect);
        // The pale edge first, then the colour inside it.
        let (er, eg, eb) = BAR_EDGE_COLOR;
        let edge = CreateSolidBrush(rgb(er, eg, eb));
        FillRect(hdc, &rect, edge);
        let _ = DeleteObject(edge.into());
        let brush = CreateSolidBrush(color);
        let old_brush = SelectObject(hdc, brush.into());
        let old_pen = SelectObject(hdc, GetStockObject(NULL_PEN));
        let (e, round) = (px(BAR_EDGE), rect.bottom - 2 * px(BAR_EDGE));
        let _ = RoundRect(hdc, e, e, rect.right - e + 1, rect.bottom - e + 1, round, round);
        SelectObject(hdc, old_pen);
        SelectObject(hdc, old_brush);
        let _ = DeleteObject(brush.into());

        let font = bar_font();
        let old = SelectObject(hdc, font.into());
        SetBkMode(hdc, TRANSPARENT);
        SetTextColor(hdc, rgb(255, 255, 255));
        rect.left += px(BAR_PAD) - px(2);
        rect.right -= px(BAR_PAD) - px(2);
        let mut wide: Vec<u16> = text.encode_utf16().collect();
        DrawTextW(
            hdc,
            &mut wide,
            &mut rect,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
        );
        SelectObject(hdc, old);
        let _ = DeleteObject(font.into());
        let _ = EndPaint(hwnd, &ps);
    }
}

unsafe extern "system" fn ring_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        if msg != WM_PAINT {
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        let mut ps = PAINTSTRUCT::default();
        let hdc = BeginPaint(hwnd, &mut ps);
        let mut rect = RECT::default();
        let _ = GetClientRect(hwnd, &mut rect);
        let key = CreateSolidBrush(KEY);
        FillRect(hdc, &rect, key);
        let _ = DeleteObject(key.into());

        // Red lips with a pale edge round them, so the mark shows on both light and dark screens.
        let red = CreateSolidBrush(rgb(226, 28, 72));
        let old_brush = SelectObject(hdc, red.into());
        for (width, color) in [(px(5), rgb(255, 236, 240)), (px(1), rgb(120, 0, 30))] {
            let pen = CreatePen(PS_SOLID, width, color);
            let old_pen = SelectObject(hdc, pen.into());
            for lip in crate::kiss::lips(rect.right as f32) {
                let points: Vec<POINT> = lip.iter().map(|(x, y)| POINT { x: x.round() as i32, y: y.round() as i32 }).collect();
                let _ = Polygon(hdc, &points);
            }
            SelectObject(hdc, old_pen);
            let _ = DeleteObject(pen.into());
        }
        SelectObject(hdc, old_brush);
        let _ = DeleteObject(red.into());
        let _ = EndPaint(hwnd, &ps);
        LRESULT(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_saved_place_is_two_numbers() {
        assert_eq!(parse_position("120 48\n"), Some((120, 48)));
        // The macOS version writes fractions; they are read too.
        assert_eq!(parse_position("120.6 -48.2"), Some((121, -48)));
        assert_eq!(parse_position("120"), None);
        assert_eq!(parse_position("left top"), None);
        assert_eq!(parse_position(""), None);
    }

    #[test]
    fn the_bar_stays_wholly_inside_the_screen() {
        let area = RECT { left: 0, top: 0, right: 2560, bottom: 1392 };
        let size = (460, 40);
        assert_eq!(fitted_width(60, 16, 92, 460), 92);
        assert_eq!(fitted_width(200, 16, 92, 460), 232);
        assert_eq!(fitted_width(900, 16, 92, 460), 460);
        assert_eq!(keep_inside(1000, 500, size, &area), (1000, 500));
        assert_eq!(keep_inside(-300, -20, size, &area), (0, 0));
        assert_eq!(keep_inside(5000, 5000, size, &area), (2100, 1352));
        // A second monitor to the left has negative coordinates.
        let left = RECT { left: -1920, top: 0, right: 0, bottom: 1040 };
        assert_eq!(keep_inside(-2500, 10, size, &left), (-1920, 10));
    }
}
