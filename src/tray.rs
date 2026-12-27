use crate::locale::t;
use std::ptr;
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM},
    UI::{Shell::*, WindowsAndMessaging::*},
};

const CALLBACK: u32 = WM_APP + 0x327;
const ICON: u32 = 1;
const OPEN: u32 = 1;
const EXIT: u32 = 2;
const KEY_SELECT: u32 = NIN_SELECT | NINF_KEY;

fn icon(hwnd: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: ICON,
        ..Default::default()
    }
}

fn add(hwnd: HWND) -> bool {
    let mut data = icon(hwnd);
    data.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP | NIF_SHOWTIP;
    data.uCallbackMessage = CALLBACK;
    for (out, unit) in data.szTip.iter_mut().zip("RustInspector".encode_utf16()) {
        *out = unit;
    }
    unsafe {
        // build.rs embeds the shared application icon at resource ID 1.
        let module = GetWindowLongPtrW(hwnd, GWLP_HINSTANCE);
        data.hIcon = LoadIconW(module as _, ptr::without_provenance(1));
        if data.hIcon.is_null()
            || (Shell_NotifyIconW(NIM_ADD, &data) == 0 && Shell_NotifyIconW(NIM_MODIFY, &data) == 0)
        {
            return false;
        }
        data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        Shell_NotifyIconW(NIM_SETVERSION, &data) != 0
    }
}

fn detach(hwnd: HWND) {
    unsafe {
        RemoveWindowSubclass(hwnd, Some(callback), CALLBACK as usize);
        Shell_NotifyIconW(NIM_DELETE, &icon(hwnd));
    }
}

pub(super) fn attached(hwnd: HWND) -> bool {
    let mut data = 0;
    unsafe { GetWindowSubclass(hwnd, Some(callback), CALLBACK as usize, &mut data) != 0 }
}

pub(super) fn hide(hwnd: HWND) -> bool {
    unsafe {
        // A close request for an already hidden window is a real exit.
        if IsWindowVisible(hwnd) == 0 {
            return false;
        }
        let created = RegisterWindowMessageW(windows_sys::w!("TaskbarCreated"));
        if created == 0
            || SetWindowSubclass(hwnd, Some(callback), CALLBACK as usize, created as usize) == 0
        {
            return false;
        }
        // Explorer runs at normal integrity even when the monitor is elevated.
        for msg in [created, CALLBACK] {
            ChangeWindowMessageFilterEx(hwnd, msg, MSGFLT_ALLOW, ptr::null_mut());
        }
        if !add(hwnd) {
            detach(hwnd);
            return false;
        }
        ShowWindow(hwnd, SW_HIDE);
        true
    }
}

fn restore(hwnd: HWND) {
    unsafe {
        #[cfg(feature = "preview")]
        if std::env::args().any(|a| a == "--tray-smoke") {
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            return;
        }
        let mode = if IsIconic(hwnd) != 0 {
            SW_RESTORE
        } else {
            SW_SHOW
        };
        ShowWindow(hwnd, mode);
        SetForegroundWindow(hwnd);
    }
}

fn menu(hwnd: HWND) -> u32 {
    let mut point = POINT::default();
    unsafe {
        if GetCursorPos(&mut point) == 0 {
            return OPEN;
        }
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return OPEN;
        }
        for (command, label) in [(OPEN, "Open RustInspector"), (EXIT, "Exit")] {
            let text: Vec<u16> = t(label).encode_utf16().chain([0]).collect();
            if AppendMenuW(menu, MF_STRING, command as usize, text.as_ptr()) == 0 {
                DestroyMenu(menu);
                return OPEN;
            }
        }
        SetMenuDefaultItem(menu, OPEN, 0);
        SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
            point.x,
            point.y,
            0,
            hwnd,
            ptr::null(),
        ) as u32;
        DestroyMenu(menu);
        PostMessageW(hwnd, WM_NULL, 0, 0);
        cmd
    }
}

fn act(hwnd: HWND, command: u32) {
    match command {
        OPEN => restore(hwnd),
        EXIT => unsafe {
            PostMessageW(hwnd, WM_CLOSE, 0, 0);
        },
        _ => unsafe {
            Shell_NotifyIconW(NIM_SETFOCUS, &icon(hwnd));
        },
    }
}

// The subclass is installed only while the window lives in the notification area.
// No GPUI object or borrowed pointer crosses the Shell's nested message loop.
unsafe extern "system" fn callback(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    created: usize,
) -> LRESULT {
    match msg {
        CALLBACK if (lparam as u32 >> 16) == ICON => {
            match lparam as u32 & 0xffff {
                NIN_SELECT | KEY_SELECT | WM_LBUTTONUP => restore(hwnd),
                WM_CONTEXTMENU => act(hwnd, menu(hwnd)),
                _ => {}
            }
            return 0;
        }
        WM_SHOWWINDOW if wparam != 0 => detach(hwnd),
        WM_DESTROY | WM_NCDESTROY => detach(hwnd),
        _ if msg == created as u32 => {
            if !add(hwnd) {
                restore(hwnd)
            }
            return 0;
        }
        _ => {}
    }
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

#[cfg(feature = "preview")]
pub(super) fn smoke(
    window: &mut super::Window,
    cx: &mut super::App,
    view: super::Entity<super::Inspector>,
) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use std::time::Duration;
    let RawWindowHandle::Win32(handle) = HasWindowHandle::window_handle(window).unwrap().as_raw()
    else {
        unreachable!()
    };
    let id = handle.hwnd.get();
    cx.spawn(async move |cx| {
        let delay = |ms| cx.background_executor().timer(Duration::from_millis(ms));
        let hwnd = || id as HWND;
        delay(700).await;
        unsafe {
            ShowWindow(hwnd(), SW_SHOWNOACTIVATE);
        }
        delay(200).await;
        unsafe {
            PostMessageW(hwnd(), WM_CLOSE, 0, 0);
        }
        delay(400).await;
        assert!(attached(hwnd()) && unsafe { IsWindowVisible(hwnd()) } == 0);
        let before = cx.update(|cx| {
            let s = view.read(cx);
            assert!(s.view.background);
            s.frame.at.unwrap()
        });
        unsafe {
            assert_ne!(Shell_NotifyIconW(NIM_DELETE, &icon(hwnd())), 0);
            PostMessageW(
                hwnd(),
                RegisterWindowMessageW(windows_sys::w!("TaskbarCreated")),
                0,
                0,
            );
        }
        delay(2300).await;
        assert_eq!(cx.update(|cx| view.read(cx).frame.at), Some(before));
        unsafe {
            assert_ne!(Shell_NotifyIconW(NIM_MODIFY, &icon(hwnd())), 0);
            PostMessageW(hwnd(), CALLBACK, 0, ((ICON << 16) | NIN_SELECT) as isize);
        }
        delay(400).await;
        assert!(!attached(hwnd()) && unsafe { IsWindowVisible(hwnd()) } != 0);
        cx.update(|cx| {
            let s = view.read(cx);
            assert!(!s.view.background && s.frame.at.unwrap() > before && s.frame.error.is_empty());
        });
        unsafe {
            PostMessageW(hwnd(), WM_CLOSE, 0, 0);
        }
        delay(300).await;
        assert!(attached(hwnd()));
        std::fs::write(".check.tray", "hide, recreate, sample, restore, hide, exit").unwrap();
        act(hwnd(), EXIT);
    })
    .detach();
}
