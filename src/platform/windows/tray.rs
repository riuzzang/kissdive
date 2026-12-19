//! The icon in the notification area and the menu it shares with the bar's right click.

use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, GetCursorPos, GetSystemMetrics, LoadIconW, LoadImageW,
    SetForegroundWindow, TrackPopupMenu, HICON, IDI_APPLICATION, IMAGE_ICON, LR_DEFAULTCOLOR,
    MF_SEPARATOR, MF_STRING, SM_CXSMICON, SM_CYSMICON, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON,
    WM_APP,
};

use crate::ui::Choice;

/// Sent to the bar's window when the tray icon is clicked.
pub const WM_TRAY: u32 = WM_APP + 1;
const TRAY_ID: u32 = 1;
/// The number build.rs gives the kiss mark inside the program.
const ICON_RESOURCE: usize = 1;

/// The kiss mark, the program's own icon, at the size the notification area draws.
unsafe fn make_icon() -> HICON {
    unsafe {
        let own = GetModuleHandleW(None).ok().and_then(|module| {
            LoadImageW(
                Some(module.into()),
                PCWSTR(ICON_RESOURCE as *const u16),
                IMAGE_ICON,
                GetSystemMetrics(SM_CXSMICON),
                GetSystemMetrics(SM_CYSMICON),
                LR_DEFAULTCOLOR,
            )
            .ok()
        });
        match own {
            Some(icon) => HICON(icon.0),
            // Built without its icon: the plain Windows one.
            None => LoadIconW(None, IDI_APPLICATION).unwrap_or_default(),
        }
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
        for (slot, ch) in nid.szTip.iter_mut().zip(crate::lang::pick("KissDive — 클릭: 듣기 시작/멈춤", "KissDive — click: start/stop listening").encode_utf16()) {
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
