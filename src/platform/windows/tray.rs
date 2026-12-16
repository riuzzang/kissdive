//! The icon in the notification area and the menu it shares with the bar's right click.

use windows::core::HSTRING;
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::Graphics::Gdi::{
    CreateBitmap, CreateCompatibleBitmap, CreateCompatibleDC, CreatePen, CreateSolidBrush,
    DeleteDC, DeleteObject, Ellipse, GetDC, GetStockObject, PatBlt, ReleaseDC, SelectObject,
    BLACKNESS, BLACK_BRUSH, BLACK_PEN, PS_SOLID, WHITENESS,
};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconIndirect, CreatePopupMenu, DestroyMenu, GetCursorPos, LoadIconW,
    SetForegroundWindow, TrackPopupMenu, HICON, ICONINFO, IDI_APPLICATION, MF_SEPARATOR,
    MF_STRING, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_APP,
};

use super::bar::rgb;
use crate::ui::Choice;

/// Sent to the bar's window when the tray icon is clicked.
pub const WM_TRAY: u32 = WM_APP + 1;
const TRAY_ID: u32 = 1;

/// A yellow ring on a dark disc, the same mark as the ring round the pointer.
unsafe fn make_icon() -> HICON {
    unsafe {
        let size = 32;
        let screen = GetDC(None);
        let color = CreateCompatibleBitmap(screen, size, size);
        let mask = CreateBitmap(size, size, 1, 1, None);
        let dc = CreateCompatibleDC(Some(screen));

        let old = SelectObject(dc, color.into());
        let _ = PatBlt(dc, 0, 0, size, size, BLACKNESS);
        let disc = CreateSolidBrush(rgb(24, 24, 28));
        let ring = CreatePen(PS_SOLID, 5, rgb(255, 196, 0));
        let (old_brush, old_pen) = (SelectObject(dc, disc.into()), SelectObject(dc, ring.into()));
        let _ = Ellipse(dc, 3, 3, size - 3, size - 3);
        let dot = CreateSolidBrush(rgb(255, 196, 0));
        SelectObject(dc, dot.into());
        let _ = Ellipse(dc, 12, 12, size - 12, size - 12);

        // In the mask, black is the part that shows.
        SelectObject(dc, mask.into());
        let _ = PatBlt(dc, 0, 0, size, size, WHITENESS);
        SelectObject(dc, GetStockObject(BLACK_BRUSH));
        SelectObject(dc, GetStockObject(BLACK_PEN));
        let _ = Ellipse(dc, 1, 1, size - 1, size - 1);

        SelectObject(dc, old_brush);
        SelectObject(dc, old_pen);
        SelectObject(dc, old);
        let _ = DeleteDC(dc);
        ReleaseDC(None, screen);

        let icon = CreateIconIndirect(&ICONINFO {
            fIcon: true.into(),
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mask,
            hbmColor: color,
        });
        for object in [disc.into(), ring.into(), dot.into(), color.into(), mask.into()] {
            let _ = DeleteObject(object);
        }
        icon.or_else(|_| LoadIconW(None, IDI_APPLICATION)).unwrap_or_default()
    }
}

fn data(hwnd: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: TRAY_ID,
        ..Default::default()
    }
}

pub unsafe fn add(hwnd: HWND) {
    unsafe {
        let mut nid = data(hwnd);
        nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        nid.uCallbackMessage = WM_TRAY;
        nid.hIcon = make_icon();
        for (slot, ch) in nid.szTip.iter_mut().zip("KissDive — 클릭: 듣기 시작/멈춤".encode_utf16()) {
            *slot = ch;
        }
        let _ = Shell_NotifyIconW(NIM_ADD, &nid);
    }
}

pub unsafe fn remove(hwnd: HWND) {
    unsafe {
        let _ = Shell_NotifyIconW(NIM_DELETE, &data(hwnd));
    }
}

/// Pop the menu up at the mouse and return what was picked.
pub unsafe fn menu(hwnd: HWND, bar_shown: bool) -> Option<Choice> {
    unsafe {
        let menu = CreatePopupMenu().ok()?;
        let items = crate::ui::menu_items(bar_shown);
        // Item ids start at 1; TrackPopupMenu returns 0 when nothing was picked.
        for (index, (choice, label)) in items.iter().enumerate() {
            if choice.is_none() {
                let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
            } else {
                let _ = AppendMenuW(menu, MF_STRING, index + 1, &HSTRING::from(*label));
            }
        }
        let mut at = POINT::default();
        let _ = GetCursorPos(&mut at);
        // Without this the menu does not close when the user clicks elsewhere.
        let _ = SetForegroundWindow(hwnd);
        let picked = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON, at.x, at.y, None, hwnd, None);
        let _ = DestroyMenu(menu);
        let index = usize::try_from(picked.0).ok()?.checked_sub(1)?;
        items.get(index).and_then(|(choice, _)| *choice)
    }
}
