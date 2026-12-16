//! Windows: the always-on-top start bar at the top centre of the screen, and the ring that follows the
//! mouse pointer so it is easy to see where kissdive is pointing.

use anyhow::{anyhow, Result};
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::OnceLock;

use super::{overlay, tray, win};
use crate::ui::Choice;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateFontIndirectW, CreatePen, CreateRoundRectRgn, CreateSolidBrush, DeleteObject,
    DrawTextW, Ellipse, EndPaint, FillRect, GetStockObject, InvalidateRect, SelectObject,
    SetBkMode, SetTextColor, SetWindowRgn, DT_CENTER, DT_END_ELLIPSIS, DT_NOPREFIX, DT_SINGLELINE,
    DT_VCENTER, HGDIOBJ, LOGFONTW, NULL_BRUSH, PAINTSTRUCT, PS_SOLID, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForSystem;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, IsWindowVisible, ShowWindow, SW_HIDE, SW_SHOWNOACTIVATE, DispatchMessageW, GetClientRect, GetCursorPos, GetMessageW,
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
const RING_SIZE: i32 = 88;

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

        let (bw, bh) = (px(460), px(40));
        let bar = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            bar_class,
            w!("kissdive"),
            WS_POPUP | WS_VISIBLE,
            (GetSystemMetrics(SM_CXSCREEN) - bw) / 2,
            px(6),
            bw,
            bh,
            None,
            None,
            Some(instance.into()),
            None,
        )
        .map_err(|e| anyhow!("creating bar: {e}"))?;
        let _ = SetWindowRgn(bar, Some(CreateRoundRectRgn(0, 0, bw + 1, bh + 1, bh, bh)), true);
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
        let _ = SetLayeredWindowAttributes(ring, KEY, 215, LWA_COLORKEY | LWA_ALPHA);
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
            WM_LBUTTONUP => {
                if let Some(f) = ON_CLICK.get() {
                    f();
                }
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
                let _ = InvalidateRect(Some(hwnd), None, true);
                LRESULT(0)
            }
            WM_TIMER => {
                crate::overlay::tick();
                let mut p = POINT::default();
                if GetCursorPos(&mut p).is_ok() {
                    let half = px(RING_SIZE) / 2;
                    let _ = SetWindowPos(
                        self::hwnd(&RING),
                        Some(HWND_TOPMOST),
                        p.x - half,
                        p.y - half,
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
            Some(Choice::ToggleVoice) => {
                crate::tts::VOICE_ON.fetch_xor(true, Ordering::Relaxed);
            }
            Some(choice @ (Choice::EnrollVoice | Choice::ToggleOwnerOnly)) => crate::ui::forward(choice),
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
        let brush = CreateSolidBrush(color);
        FillRect(hdc, &rect, brush);
        let _ = DeleteObject(brush.into());

        let mut lf = LOGFONTW { lfHeight: -px(15), lfWeight: 600, ..Default::default() };
        for (slot, ch) in lf.lfFaceName.iter_mut().zip("Malgun Gothic".encode_utf16()) {
            *slot = ch;
        }
        let font = CreateFontIndirectW(&lf);
        let old = SelectObject(hdc, font.into());
        SetBkMode(hdc, TRANSPARENT);
        SetTextColor(hdc, rgb(255, 255, 255));
        rect.left += px(18);
        rect.right -= px(18);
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

        let hollow: HGDIOBJ = GetStockObject(NULL_BRUSH);
        let old_brush = SelectObject(hdc, hollow);
        // A dark ring under a bright one, so it shows on both light and dark screens.
        for (width, inset, color) in [(px(10), px(7), rgb(20, 20, 20)), (px(6), px(7), rgb(255, 196, 0))] {
            let pen = CreatePen(PS_SOLID, width, color);
            let old_pen = SelectObject(hdc, pen.into());
            let _ = Ellipse(hdc, rect.left + inset, rect.top + inset, rect.right - inset, rect.bottom - inset);
            SelectObject(hdc, old_pen);
            let _ = DeleteObject(pen.into());
        }
        SelectObject(hdc, old_brush);
        let _ = EndPaint(hwnd, &ps);
        LRESULT(0)
    }
}
