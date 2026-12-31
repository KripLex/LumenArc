#![windows_subsystem = "windows"]
#![allow(unsafe_op_in_unsafe_fn)]
mod activity;
mod background;
mod core;
mod diagnostics;
mod fields;
mod fluent;
mod ipc;
mod location;
mod migration;
mod native;
mod peripherals;
mod power;
mod process_job;
mod refresh;
mod safety;
mod shell;
mod startup;
mod ui;
mod updates;
use ipc::*;
use std::{
    path::PathBuf,
    ptr::*,
    sync::{OnceLock, mpsc},
    thread,
};
use windows_sys::Win32::{
    Foundation::*,
    System::{LibraryLoader::*, Threading::*},
    UI::{Shell::*, WindowsAndMessaging::*},
};
static TX: OnceLock<Tx> = OnceLock::new();
static TASK: OnceLock<u32> = OnceLock::new();
static TRAY_READY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
fn tray_ready() -> bool {
    TRAY_READY.load(std::sync::atomic::Ordering::Relaxed)
}
fn test_dir() -> Option<std::ffi::OsString> {
    std::env::var_os("LUMENARC_TEST_DIR").or_else(|| std::env::var_os("SOLUME_TEST_DIR"))
}
fn sandbox() -> bool {
    test_dir().is_some()
}
fn dir() -> PathBuf {
    if let Some(d) = test_dir() {
        d.into()
    } else if let Some(base) = std::env::var_os("LOCALAPPDATA") {
        PathBuf::from(base).join("LumenArc")
    } else if let Some(home) = std::env::var_os("USERPROFILE") {
        PathBuf::from(home)
            .join("AppData")
            .join("Local")
            .join("LumenArc")
    } else {
        std::env::temp_dir().join("LumenArc")
    }
}
fn host_class() -> &'static [u16] {
    static CLASS: OnceLock<Vec<u16>> = OnceLock::new();
    CLASS.get_or_init(|| wide(&format!("LumenArc.Host.{}", instance())))
}
// The hidden host window carries only a change counter. No settings or
// pointers are shared. A missing host falls back to the normal pipe check.
fn host_revision() -> Option<isize> {
    unsafe {
        let h = FindWindowW(host_class().as_ptr(), null());
        (!h.is_null()).then(|| GetWindowLongPtrW(h, GWLP_USERDATA))
    }
}
fn notify_ui_closed() {
    unsafe {
        let host = FindWindowW(host_class().as_ptr(), null());
        if !host.is_null() {
            PostMessageW(host, WM_APP + 2, 0, 0);
        }
    }
}
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}
fn instance() -> &'static str {
    static NAME: OnceLock<String> = OnceLock::new();
    NAME.get_or_init(|| {
        if !sandbox() {
            return "false".into();
        }
        use std::hash::{DefaultHasher, Hash, Hasher};
        let mut hasher = DefaultHasher::new();
        dir().hash(&mut hasher);
        format!("test-{:016x}", hasher.finish())
    })
}
fn single(s: &str) -> bool {
    instance_lock(s).is_some_and(|lock| {
        std::mem::forget(lock);
        true
    })
}
fn instance_lock(s: &str) -> Option<std::os::windows::io::OwnedHandle> {
    use std::os::windows::io::{FromRawHandle, OwnedHandle};
    // Keep the 0.7 mutex as a cross-version exclusion lock: an old login
    // command racing the new host must not start a second scheduler.
    unsafe {
        let h = CreateMutexW(
            null(),
            0,
            wide(&format!("Local\\Solume.{s}.{}", instance())).as_ptr(),
        );
        if h.is_null() {
            return None;
        }
        let handle = OwnedHandle::from_raw_handle(h);
        (GetLastError() != ERROR_ALREADY_EXISTS).then_some(handle)
    }
}
fn spawn(arg: &str) {
    let Ok(exe) = std::env::current_exe() else {
        background::log("无法获取程序路径，跳过启动子进程");
        return;
    };
    let _ = std::process::Command::new(exe).arg(arg).spawn();
}
fn show() {
    unsafe {
        if let Some(w) = shell::settings_window() {
            if IsIconic(w) != 0 {
                ShowWindowAsync(w, SW_RESTORE);
            }
            SetForegroundWindow(w);
        } else {
            spawn("--settings")
        }
    }
}
unsafe fn icon(h: HWND, op: u32) {
    let mut n = NOTIFYICONDATAW::default();
    n.cbSize = size_of_val(&n) as _;
    n.hWnd = h;
    n.uID = 1;
    n.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
    n.uCallbackMessage = WM_APP + 1;
    n.hIcon = shell::app_icon(true);
    if n.hIcon.is_null() {
        n.hIcon = LoadIconW(null_mut(), IDI_APPLICATION)
    }
    let tip = wide(ui::title());
    let len = tip.len().min(n.szTip.len().saturating_sub(1));
    n.szTip[..len].copy_from_slice(&tip[..len]);
    n.szTip[len] = 0;
    let ok = Shell_NotifyIconW(op, &n) != 0;
    if op == NIM_DELETE {
        return;
    }
    // Explorer can broadcast TaskbarCreated before its notification area
    // accepts new icons. Retry independently of the management window.
    let ready = ok || Shell_NotifyIconW(NIM_MODIFY, &n) != 0;
    let was = TRAY_READY.swap(ready, std::sync::atomic::Ordering::Relaxed);
    if ready {
        KillTimer(h, 1);
    } else {
        SetTimer(h, 1, 5000, None);
    }
    if was != ready || op == NIM_ADD {
        dispatch(Cmd::Recheck);
    }
}
static TRAY_PAUSED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
// Internal tray destination. External ShowSection commands remain limited to 0..=4.
const UPDATE_SECTION: usize = 5;

fn tray_items(paused: bool) -> [(&'static str, Cmd); 4] {
    [
        ("打开面板", Cmd::Show),
        if paused {
            ("启用自动模式", Cmd::Resume)
        } else {
            ("暂停自动模式", Cmd::Pause)
        },
        ("检查更新", Cmd::ShowSection(UPDATE_SECTION)),
        ("退出程序", Cmd::Quit),
    ]
}
unsafe fn menu(h: HWND) {
    let m = CreatePopupMenu();
    if m.is_null() {
        return;
    }
    let items = tray_items(TRAY_PAUSED.load(std::sync::atomic::Ordering::Relaxed));
    for (i, (s, _)) in items.iter().enumerate() {
        if i == items.len() - 1 {
            AppendMenuW(m, MF_SEPARATOR, 0, null());
        }
        AppendMenuW(m, MF_STRING, i + 1, wide(s).as_ptr());
    }
    let mut p = POINT::default();
    GetCursorPos(&mut p);
    SetForegroundWindow(h);
    let id = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON, p.x, p.y, 0, h, null());
    DestroyMenu(m);
    PostMessageW(h, WM_NULL, 0, 0);
    if let Some((_, cmd)) = usize::try_from(id)
        .ok()
        .and_then(|n| n.checked_sub(1))
        .and_then(|i| items.get(i))
    {
        if matches!(cmd, Cmd::Quit) && shell::ask_ui_to_quit() {
            return;
        }
        dispatch(cmd.clone())
    }
}
fn dispatch(c: Cmd) {
    if let Some(tx) = TX.get() {
        let _ = tx.send((c, None));
    }
}
static HOST_EXITING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub(crate) fn mark_host_exiting() {
    HOST_EXITING.store(true, std::sync::atomic::Ordering::Release);
}

unsafe extern "system" fn proc(h: HWND, m: u32, w: usize, l: isize) -> isize {
    match m {
        v if v == WM_APP + 1 => match l as u32 {
            WM_LBUTTONUP => dispatch(Cmd::Show),
            WM_RBUTTONUP => menu(h),
            _ => (),
        },
        v if v == WM_APP + 2 => dispatch(Cmd::UiClosed),
        v if Some(&v) == TASK.get() => icon(h, NIM_ADD),
        WM_TIMER if w == 1 => icon(h, NIM_ADD),
        WM_DISPLAYCHANGE | WM_DEVICECHANGE => {
            dispatch(Cmd::HardwareChange(if m == WM_DISPLAYCHANGE {
                diagnostics::ScanSource::DisplayChange
            } else {
                diagnostics::ScanSource::DeviceChange
            }));
            return 1;
        }
        WM_POWERBROADCAST => {
            // Resume need not be followed by a display topology notification.
            let resume = matches!(
                w as u32,
                PBT_APMRESUMEAUTOMATIC
                    | PBT_APMRESUMESUSPEND
                    | PBT_APMRESUMECRITICAL
                    | PBT_APMRESUMESTANDBY
            );
            dispatch(Cmd::PowerChange(resume, power::supply()));
            return 1;
        }
        WM_TIMECHANGE | WM_SETTINGCHANGE | WM_THEMECHANGED => {
            if m == WM_TIMECHANGE || m == WM_SETTINGCHANGE {
                jiff::tz::reset_system_time_zone_cache();
            }
            dispatch(match m {
                WM_TIMECHANGE => Cmd::ClockChanged,
                WM_SETTINGCHANGE => Cmd::Tick,
                _ => Cmd::Recheck,
            });
            return 1;
        }
        WM_CLOSE => {
            if HOST_EXITING.load(std::sync::atomic::Ordering::Acquire) {
                DestroyWindow(h);
            } else {
                dispatch(Cmd::Quit);
            }
        }
        WM_ENDSESSION => {
            if w != 0 {
                dispatch(Cmd::ForceQuit);
                let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
                while !HOST_EXITING.load(std::sync::atomic::Ordering::Acquire)
                    && std::time::Instant::now() < deadline
                {
                    thread::sleep(std::time::Duration::from_millis(20));
                }
                shell::shutdown();
                icon(h, NIM_DELETE);
            }
        }
        WM_DESTROY => {
            shell::shutdown();
            icon(h, NIM_DELETE);
            PostQuitMessage(0)
        }
        _ => return DefWindowProcW(h, m, w, l),
    }
    0
}
unsafe fn host() {
    let class = host_class();
    let name = class.as_ptr();
    let taskbar_msg = RegisterWindowMessageW(windows_sys::w!("TaskbarCreated"));
    if taskbar_msg != 0 {
        TASK.set(taskbar_msg).ok();
    }
    let wc = WNDCLASSW {
        hInstance: GetModuleHandleW(null()),
        lpfnWndProc: Some(proc),
        lpszClassName: name,
        ..Default::default()
    };
    RegisterClassW(&wc);
    let h = CreateWindowExW(
        WS_EX_TOOLWINDOW,
        name,
        name,
        0,
        0,
        0,
        0,
        0,
        null_mut(),
        null_mut(),
        wc.hInstance,
        null(),
    );
    assert!(!h.is_null());
    if std::env::args_os()
        .nth(1)
        .is_some_and(|s| s == "--update-host")
    {
        updates::install::gate();
        updates::install::cleanup();
    }
    icon(h, NIM_ADD);
    let (tx, rx) = mpsc::channel();
    TX.set(tx.clone()).ok();
    use windows_sys::Win32::System::{Power::*, SystemServices::GUID_ACDC_POWER_SOURCE};
    let source =
        RegisterPowerSettingNotification(h, &GUID_ACDC_POWER_SOURCE, DEVICE_NOTIFY_WINDOW_HANDLE);
    native::watch(tx.clone());
    ipc::server(tx.clone());
    let id = h as usize;
    let worker = thread::spawn(move || background::run(rx, tx, id));
    let mut msg = MSG::default();
    while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
        TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
    if !HOST_EXITING.load(std::sync::atomic::Ordering::Acquire) {
        dispatch(Cmd::ForceQuit);
    }
    let _ = worker.join();
    if source != 0 {
        UnregisterPowerSettingNotification(source);
    }
}
fn main() {
    if std::env::args_os()
        .nth(1)
        .is_some_and(|v| v == "--wmi-worker")
    {
        if power::wmi_worker().is_err() {
            std::process::exit(2);
        }
        return;
    }
    if std::env::args_os()
        .nth(1)
        .is_some_and(|v| v == "--brightness-worker")
    {
        std::process::exit(match power::brightness_worker() {
            Ok(Some(true)) => 0,
            Ok(Some(false)) => 1,
            Ok(None) => 3,
            Err(_) => 2,
        })
    }
    if std::env::args_os()
        .nth(1)
        .is_some_and(|v| v == "--refresh-worker")
    {
        std::process::exit(match refresh::worker() {
            Ok(true) => 0,
            Ok(false) => 1,
            Err(_) => 2,
        })
    }
    if std::env::args_os()
        .nth(1)
        .is_some_and(|a| a == "--location-worker")
    {
        if location::worker().is_err() {
            std::process::exit(2)
        }
        return;
    }
    let arg = std::env::args_os().nth(1);
    let mode = arg.as_deref().and_then(std::ffi::OsStr::to_str);
    if mode == Some("--quit-for-uninstall") {
        // Never initialize the profile or start a new host from the uninstaller.
        std::process::exit(i32::from(shell::request_uninstall_exit().is_err()));
    }
    if mode == Some("--update-worker") {
        std::process::exit(i32::from(updates::install::worker().is_err()))
    }
    if mode == Some("--test-update") && sandbox() {
        let v = std::env::args_os()
            .nth(2)
            .and_then(|s| s.into_string().ok())
            .unwrap_or_default();
        let result =
            updates::install::channel().and_then(|kind| updates::install::begin(&v, kind, |_| {}));
        let _ = std::fs::write(dir().join("test-update.txt"), format!("{result:?}"));
        std::process::exit(i32::from(result.is_err()))
    }
    let trial = matches!(mode, Some("--update-host" | "--update-ui"));
    if mode != Some("--probe") && trial != updates::install::active("Updater") {
        return;
    }
    let background = matches!(mode, Some("--background" | "--update-host"));
    if background && !single("Host") {
        return;
    }
    if !trial && mode != Some("--probe") {
        updates::install::cleanup();
    }
    let old = wide(&format!("Solume.Host.{}", instance()));
    let warning = if !unsafe { FindWindowW(old.as_ptr(), null()) }.is_null() {
        Some("请先从托盘退出旧版 Solume，再打开晨昏线。旧版配置和历史记录会自动迁移。")
    } else if migration::prepare().is_err() {
        Some("无法准备晨昏线数据目录。请检查磁盘空间和文件权限后重试，旧版文件已保留。")
    } else {
        None
    };
    if let Some(message) = warning {
        if !background && !sandbox() {
            unsafe {
                MessageBoxW(
                    null_mut(),
                    wide(message).as_ptr(),
                    wide(ui::title()).as_ptr(),
                    MB_OK | MB_ICONWARNING,
                );
            }
        }
        std::process::exit(3)
    }
    match mode {
        Some("--background" | "--update-host") => unsafe { host() },
        Some("--probe") if sandbox() => {
            let raw = std::env::args_os()
                .nth(2)
                .and_then(|s| s.into_string().ok())
                .unwrap_or_default();
            let c = serde_json::from_str(&raw).unwrap_or_else(|e| {
                background::log(&format!("Probe arg: {e}"));
                std::process::exit(2)
            });
            let v = call(c).unwrap_or_else(|e| {
                background::log(&format!("Probe: {e}"));
                std::process::exit(2)
            });
            let Ok(bytes) = serde_json::to_vec(&v) else {
                std::process::exit(2)
            };
            if std::fs::write(dir().join("probe.json"), bytes).is_err() {
                std::process::exit(2)
            }
        }
        _ => {
            // The launcher is the settings process. The resident host is still
            // independent and arbitrates simultaneous launches with its mutex.
            if single("UI") {
                if !trial && unsafe { FindWindowW(host_class().as_ptr(), null()).is_null() } {
                    spawn("--background");
                }
                ui::run()
            } else {
                unsafe {
                    if let Some(w) = shell::settings_window() {
                        if IsIconic(w) != 0 {
                            ShowWindowAsync(w, SW_RESTORE);
                        }
                        SetForegroundWindow(w);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
