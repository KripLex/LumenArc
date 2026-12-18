//! Shell integration for the real GPUI window. The resident process only
//! owns a hidden notification window and a tray icon.
use crate::*;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

const UI_OWNER: windows_sys::core::PCWSTR = windows_sys::w!("LumenArc.SettingsOwner");
const QUIT_PROPERTY: windows_sys::core::PCWSTR = windows_sys::w!("LumenArc.RequestExit");

// A marker on the actual window follows its lifetime, even if the host
// restarts. Avoid sending close requests to an unrelated matching title.
unsafe fn settings_window() -> Option<HWND> {
    let ui = FindWindowW(null(), wide(ui::title()).as_ptr());
    if ui.is_null() {
        return None;
    }
    let mut pid = 0;
    GetWindowThreadProcessId(ui, &mut pid);
    (pid != 0 && GetPropW(ui, UI_OWNER) as usize == pid as usize).then_some(ui)
}

pub unsafe fn ask_ui_to_quit() -> bool {
    let Some(ui) = settings_window() else {
        return false;
    };
    if IsIconic(ui) != 0 {
        ShowWindowAsync(ui, SW_RESTORE);
    }
    SetForegroundWindow(ui);
    if SetPropW(ui, QUIT_PROPERTY, 1usize as HANDLE) != 0 && PostMessageW(ui, WM_CLOSE, 0, 0) == 0 {
        RemovePropW(ui, QUIT_PROPERTY);
    }
    // Leave the host running until the UI has checked for unsaved drafts.
    true
}

pub unsafe fn shutdown() {
    if let Some(ui) = settings_window() {
        PostMessageW(ui, WM_CLOSE, 0, 0);
    }
}

pub fn take_quit(window: &gpui::Window) -> bool {
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return false;
    };
    let RawWindowHandle::Win32(raw) = handle.as_raw() else {
        return false;
    };
    unsafe { !RemovePropW(raw.hwnd.get() as HWND, QUIT_PROPERTY).is_null() }
}

pub unsafe fn app_icon(small: bool) -> HICON {
    let side = GetSystemMetrics(if small { SM_CXSMICON } else { SM_CXICON });
    LoadImageW(
        GetModuleHandleW(null()),
        1 as _,
        IMAGE_ICON,
        side,
        side,
        LR_SHARED,
    )
}
pub fn attach(window: &gpui::Window) {
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::Win32(raw) = handle.as_raw() else {
        return;
    };
    let hwnd = raw.hwnd.get() as HWND;
    unsafe {
        for (kind, small) in [(ICON_SMALL, true), (ICON_BIG, false)] {
            SendMessageW(hwnd, WM_SETICON, kind as usize, app_icon(small) as isize);
        }
        SetPropW(hwnd, UI_OWNER, std::process::id() as usize as HANDLE);
    }
}
