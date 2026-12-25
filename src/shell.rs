//! Shell integration for the real GPUI window. The resident process only
//! owns a hidden notification window and a tray icon.
use crate::*;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

const QUIT_PROPERTY: windows_sys::core::PCWSTR = windows_sys::w!("LumenArc.RequestExit");

fn ui_owner_prop() -> &'static [u16] {
    static PROP: OnceLock<Vec<u16>> = OnceLock::new();
    PROP.get_or_init(|| wide(&format!("LumenArc.SettingsOwner.{}", instance())))
}

// A marker on the actual window follows its lifetime, even if the host
// restarts. Scope it to `instance()` and enumerate all top-level windows so
// neither an unrelated same-title window nor another sandbox/production copy
// can mask or be confused with this instance's settings window.
pub(crate) unsafe fn settings_window() -> Option<HWND> {
    unsafe extern "system" fn find(hwnd: HWND, param: isize) -> i32 {
        unsafe {
            let mut pid = 0;
            GetWindowThreadProcessId(hwnd, &mut pid);
            if pid != 0 && GetPropW(hwnd, ui_owner_prop().as_ptr()) as usize == pid as usize {
                *(param as *mut HWND) = hwnd;
                return 0;
            }
            1
        }
    }
    let mut found: HWND = null_mut();
    unsafe {
        EnumWindows(Some(find), (&raw mut found) as isize);
    }
    (!found.is_null()).then_some(found)
}

// Installed and portable copies share the same mutexes and pipe. Only ask
// windows owned by this installation to close, even if their titles match.
fn same_program(window: HWND) -> anyhow::Result<()> {
    use std::os::windows::{
        ffi::OsStringExt,
        io::{FromRawHandle, OwnedHandle},
    };
    let mut pid = 0;
    let mut path = vec![0u16; 32768];
    let mut len = path.len() as u32;
    unsafe {
        GetWindowThreadProcessId(window, &mut pid);
        anyhow::ensure!(pid != 0);
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        anyhow::ensure!(!process.is_null());
        let _process = OwnedHandle::from_raw_handle(process);
        anyhow::ensure!(QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &mut len) != 0);
    }
    let owner = std::ffi::OsString::from_wide(&path[..len as usize]);
    anyhow::ensure!(
        std::fs::canonicalize(owner)? == std::fs::canonicalize(std::env::current_exe()?)?
    );
    Ok(())
}

pub fn request_uninstall_exit() -> anyhow::Result<()> {
    use crate::updates::install::active;
    anyhow::ensure!(!active("Updater"));
    let host = unsafe { FindWindowW(host_class().as_ptr(), null()) };
    if !host.is_null() {
        same_program(host)?;
    } else {
        anyhow::ensure!(!active("Host"));
    }
    if let Some(ui) = unsafe { settings_window() } {
        same_program(ui)?;
        // The panel owns draft confirmation. Never bypass a refusal by
        // sending a second Quit to the host.
        if host.is_null() {
            anyhow::ensure!(unsafe { PostMessageW(ui, WM_CLOSE, 0, 0) } != 0);
        } else {
            anyhow::ensure!(unsafe { request_window_exit(ui) });
        }
    } else if !host.is_null() {
        anyhow::ensure!(!active("UI"));
        call(Cmd::Quit)?;
    }
    Ok(())
}

pub unsafe fn ask_ui_to_quit() -> bool {
    let Some(ui) = settings_window() else {
        return false;
    };
    request_window_exit(ui)
}

unsafe fn request_window_exit(ui: HWND) -> bool {
    if IsIconic(ui) != 0 {
        ShowWindowAsync(ui, SW_RESTORE);
    }
    SetForegroundWindow(ui);
    if SetPropW(ui, QUIT_PROPERTY, 1usize as HANDLE) == 0 {
        return false;
    }
    if PostMessageW(ui, WM_CLOSE, 0, 0) == 0 {
        RemovePropW(ui, QUIT_PROPERTY);
        return false;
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
#[repr(C)]
struct Margins {
    left: i32,
    right: i32,
    top: i32,
    bottom: i32,
}

#[link(name = "dwmapi")]
unsafe extern "system" {
    fn DwmSetWindowAttribute(
        hwnd: HWND,
        attribute: u32,
        value: *const std::ffi::c_void,
        size: u32,
    ) -> i32;
    fn DwmExtendFrameIntoClientArea(hwnd: HWND, inset: *const Margins) -> i32;
}

const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;
const DWMWA_SYSTEMBACKDROP_TYPE: u32 = 38;
const DWMSBT_NONE: u32 = 1;
const DWMSBT_MAINWINDOW: u32 = 2;
const MICA_MIN_BUILD: u32 = 22621;

fn windows_build() -> u32 {
    static BUILD: OnceLock<u32> = OnceLock::new();
    *BUILD.get_or_init(|| {
        winreg::RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE)
            .open_subkey(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion")
            .and_then(|k| k.get_value::<String, _>("CurrentBuildNumber"))
            .ok()
            .and_then(|s| s.trim().parse::<u32>().ok())
            .unwrap_or(0)
    })
}

fn system_transparency_enabled() -> bool {
    winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER)
        .open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize")
        .and_then(|k| k.get_value::<u32, _>("EnableTransparency"))
        .map(|v| v != 0)
        .unwrap_or(true)
}

pub(crate) fn transparency_enabled() -> bool {
    if crate::sandbox()
        && let Ok(v) = std::fs::read_to_string(crate::dir().join("mock-transparency"))
    {
        return v.trim() != "0";
    }
    system_transparency_enabled()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BackdropState {
    pub high_contrast: bool,
    pub mica: bool,
    pub blocked_by_transparency: bool,
}

fn direct_composition_disabled() -> bool {
    std::env::var("GPUI_DISABLE_DIRECT_COMPOSITION")
        .ok()
        .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"))
}

fn backdrop_policy(
    build: u32,
    transparency: bool,
    high_contrast: bool,
    dcomp_disabled: bool,
) -> BackdropState {
    let supported = build >= MICA_MIN_BUILD && !high_contrast && !dcomp_disabled;
    BackdropState {
        high_contrast,
        mica: supported && transparency,
        blocked_by_transparency: supported && !transparency,
    }
}

pub fn backdrop_state() -> BackdropState {
    backdrop_policy(
        windows_build(),
        transparency_enabled(),
        crate::native::high(),
        direct_composition_disabled(),
    )
}

fn hwnd_of(window: &gpui::Window) -> Option<HWND> {
    let handle = HasWindowHandle::window_handle(window).ok()?;
    let RawWindowHandle::Win32(raw) = handle.as_raw() else {
        return None;
    };
    Some(raw.hwnd.get() as HWND)
}

// GPUI's Windows appearance callback only runs for changes of light/dark
// appearance. Queue a separate wakeup for transparency-only changes. The
// settings process owns one window and exits when that window closes.
static SETTINGS_CHANGED: OnceLock<async_channel::Sender<()>> = OnceLock::new();

unsafe extern "system" fn settings_proc(
    hwnd: HWND,
    msg: u32,
    w: usize,
    l: isize,
    id: usize,
    _: usize,
) -> isize {
    if let Some(sender) = SETTINGS_CHANGED.get() {
        match msg {
            WM_TIMECHANGE | WM_SETTINGCHANGE | WM_THEMECHANGED => {
                if msg != WM_THEMECHANGED {
                    jiff::tz::reset_system_time_zone_cache();
                }
                // A queued wakeup already covers the latest registry value.
                let _ = sender.try_send(());
            }
            WM_NCDESTROY => {
                RemovePropW(hwnd, ui_owner_prop().as_ptr());
                RemovePropW(hwnd, QUIT_PROPERTY);
                RemoveWindowSubclass(hwnd, Some(settings_proc), id);
                sender.close();
            }
            _ => {}
        }
    }
    DefSubclassProc(hwnd, msg, w, l)
}

pub fn watch_settings(window: &gpui::Window) -> Option<async_channel::Receiver<()>> {
    let hwnd = hwnd_of(window)?;
    let (sender, receiver) = async_channel::bounded(1);
    SETTINGS_CHANGED.set(sender).ok()?;
    if unsafe { SetWindowSubclass(hwnd, Some(settings_proc), 1, 0) } == 0 {
        background::log("无法监听窗口设置变化，将通过后台版本刷新外观");
        return None;
    }
    Some(receiver)
}

pub fn sync_titlebar(window: &gpui::Window, dark: bool) {
    let Some(hwnd) = hwnd_of(window) else {
        return;
    };
    let enabled: i32 = i32::from(dark);
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&raw const enabled).cast(),
            size_of::<i32>() as u32,
        );
    }
}

pub fn apply_mica(window: &gpui::Window, enabled: bool) {
    let Some(hwnd) = hwnd_of(window) else {
        return;
    };
    let margins = if enabled {
        Margins {
            left: -1,
            right: -1,
            top: -1,
            bottom: -1,
        }
    } else {
        Margins {
            left: 0,
            right: 0,
            top: 0,
            bottom: 0,
        }
    };
    let backdrop = if enabled {
        DWMSBT_MAINWINDOW
    } else {
        DWMSBT_NONE
    };
    unsafe {
        let _ = DwmExtendFrameIntoClientArea(hwnd, &raw const margins);
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_SYSTEMBACKDROP_TYPE,
            (&raw const backdrop).cast(),
            size_of::<u32>() as u32,
        );
    }
}

pub fn attach(window: &gpui::Window, dark: bool, mica: bool) {
    let Some(hwnd) = hwnd_of(window) else {
        return;
    };
    unsafe {
        for (kind, small) in [(ICON_SMALL, true), (ICON_BIG, false)] {
            SendMessageW(hwnd, WM_SETICON, kind as usize, app_icon(small) as isize);
        }
        SetPropW(
            hwnd,
            ui_owner_prop().as_ptr(),
            std::process::id() as usize as HANDLE,
        );
    }
    sync_titlebar(window, dark);
    apply_mica(window, mica);
}

#[cfg(test)]
mod tests {
    use super::backdrop_policy;

    #[test]
    fn mica_requires_win11_22h2_transparency_and_normal_contrast() {
        assert!(backdrop_policy(22621, true, false, false).mica);
        assert!(backdrop_policy(26100, true, false, false).mica);
        assert!(!backdrop_policy(22000, true, false, false).mica);
        let no_transparency = backdrop_policy(22621, false, false, false);
        assert!(!no_transparency.mica && no_transparency.blocked_by_transparency);
        let contrast_without_transparency = backdrop_policy(22621, false, true, false);
        assert!(
            !contrast_without_transparency.mica
                && !contrast_without_transparency.blocked_by_transparency
        );
        assert_ne!(no_transparency, contrast_without_transparency);
        assert!(!backdrop_policy(22621, true, true, false).mica);
        assert!(!backdrop_policy(22621, true, false, true).mica);
    }
}
