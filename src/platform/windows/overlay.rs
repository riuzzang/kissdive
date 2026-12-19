//! Windows: the see-through window that the drawings and the answer panel are painted on.
//! Clicks pass straight through it.

use anyhow::{anyhow, Result};
use std::sync::atomic::{AtomicIsize, Ordering};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateFontIndirectW, CreatePen, CreateSolidBrush, DeleteObject, DrawTextW, Ellipse,
    EndPaint, FillRect, GetMonitorInfoW, GetStockObject, InvalidateRect, LineTo, MonitorFromPoint, MoveToEx,
    Polygon, Rectangle, RoundRect, SelectObject, SetBkMode, SetTextColor, SetViewportOrgEx, DT_CALCRECT,
    DT_NOPREFIX, DT_SINGLELINE, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    DT_WORDBREAK, HDC, LOGFONTW, NONANTIALIASED_QUALITY, NULL_BRUSH, PAINTSTRUCT, PS_SOLID,
    TRANSPARENT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, GetCursorPos, PostMessageW, RegisterClassW,
    SetLayeredWindowAttributes, SetWindowPos, ShowWindow, HWND_TOPMOST, LWA_ALPHA, LWA_COLORKEY,
    SWP_NOACTIVATE, SW_HIDE, SW_SHOWNOACTIVATE,
    WM_APP, WM_PAINT, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT, WS_POPUP,
};


use super::bar::{px, rgb};
use crate::overlay::Shape;

/// The colour that is see-through in the overlay window.
const KEY: COLORREF = COLORREF(0x00FF_00FF);

static OVERLAY: AtomicIsize = AtomicIsize::new(0);

/// Repaint after the scene changed. Safe from any thread.
pub fn refresh() {
    let hwnd = HWND(OVERLAY.load(Ordering::Relaxed) as *mut _);
    if !hwnd.0.is_null() {
        unsafe {
            let _ = PostMessageW(Some(hwnd), WM_APP, WPARAM(0), LPARAM(0));
        }
    }
}

pub unsafe fn create(instance: HINSTANCE) -> Result<()> {
    unsafe {
        // Over every screen at once, so a drawing can be on any of them.
        let desk = crate::win::desktop();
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
            desk.0,
            desk.1,
            desk.2,
            desk.3,
            None,
            None,
            Some(instance),
            None,
        )
        .map_err(|e| anyhow!("creating overlay: {e}"))?;
        let _ = SetLayeredWindowAttributes(hwnd, KEY, 235, LWA_COLORKEY | LWA_ALPHA);
        OVERLAY.store(hwnd.0 as isize, Ordering::Relaxed);
        crate::overlay::forget_leftovers();
    }
    Ok(())
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_APP => {
                let (shapes, answer) = crate::overlay::snapshot();
                let empty = shapes.is_empty() && answer.is_empty();
                if empty {
                    let _ = ShowWindow(hwnd, SW_HIDE);
                } else {
                    let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                    // Sized again each time: a screen may have been plugged in or moved since.
                    let (left, top, w, h) = crate::win::desktop();
                    let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), left, top, w, h, SWP_NOACTIVATE);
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
        let (shapes, answer) = crate::overlay::snapshot();

        let mut ps = PAINTSTRUCT::default();
        let hdc = BeginPaint(hwnd, &mut ps);
        // Everything below is drawn in desktop coordinates, wherever the window's own corner is.
        let (left, top, w, h) = crate::win::desktop();
        let _ = SetViewportOrgEx(hdc, -left, -top, None);
        let screen = RECT { left, top, right: left + w, bottom: top + h };
        // The answer panel goes on the screen the mouse pointer is on.
        let mut pointer = POINT::default();
        let _ = GetCursorPos(&mut pointer);
        let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let panel = if GetMonitorInfoW(MonitorFromPoint(pointer, MONITOR_DEFAULTTONEAREST), &mut info).as_bool() {
            info.rcMonitor
        } else {
            screen
        };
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
            let width = ((panel.right - panel.left) * 6 / 10).min(px(1000));
            let mut wide: Vec<u16> = answer.encode_utf16().collect();
            let mut size = RECT { left: 0, top: 0, right: width, bottom: 0 };
            DrawTextW(hdc, &mut wide, &mut size, DT_CALCRECT | DT_WORDBREAK | DT_NOPREFIX);
            let pad = px(18);
            let (w, h) = (size.right + pad * 2, size.bottom + pad * 2);
            let left = panel.left + (panel.right - panel.left - w) / 2;
            let top = panel.bottom - h - px(110);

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
