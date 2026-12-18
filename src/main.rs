#![windows_subsystem = "windows"]
#![allow(unsafe_op_in_unsafe_fn)]
mod background;
mod core;
mod diagnostics;
mod fields;
mod fluent;
mod ipc;
mod location;
mod migration;
mod native;
mod shell;
mod startup;
mod ui;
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
    } else {
        PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap()).join("LumenArc")
    }
}
fn host_class() -> Vec<u16> {
    wide(&format!("LumenArc.Host.{}", instance()))
}
// The hidden host window carries only a change counter. No settings or
// pointers are shared. A missing host falls back to the normal pipe check.
fn host_revision() -> Option<isize> {
    unsafe {
        let h = FindWindowW(host_class().as_ptr(), null());
        (!h.is_null()).then(|| GetWindowLongPtrW(h, GWLP_USERDATA))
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
    // Keep the 0.7 mutex as a cross-version exclusion lock: an old login
    // command racing the new host must not start a second scheduler.
    unsafe {
        let h = CreateMutexW(
            null(),
            0,
            wide(&format!("Local\\Solume.{s}.{}", instance())).as_ptr(),
        );
        if h.is_null() {
            return false;
        }
        if GetLastError() == ERROR_ALREADY_EXISTS {
            CloseHandle(h);
            return false;
        }
        true
    }
}
fn spawn(arg: &str) {
    let _ = std::process::Command::new(std::env::current_exe().unwrap())
        .arg(arg)
        .spawn();
}
fn show() {
    unsafe {
        let w = FindWindowW(null(), wide(ui::title()).as_ptr());
        if !w.is_null() {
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
        dispatch(Cmd::Tick);
    }
}
unsafe fn menu(h: HWND) {
    let m = CreatePopupMenu();
    let items = [
        ("打开晨昏线", Cmd::Show),
        ("全部浅色", Cmd::Paint(2, true)),
        ("全部深色", Cmd::Paint(2, false)),
        ("应用浅色", Cmd::Paint(0, true)),
        ("应用深色", Cmd::Paint(0, false)),
        ("系统浅色", Cmd::Paint(1, true)),
        ("系统深色", Cmd::Paint(1, false)),
        ("暂停自动切换", Cmd::Pause),
        ("立即恢复计划", Cmd::Resume),
        ("退出晨昏线", Cmd::Quit),
    ];
    for (i, (s, _)) in items.iter().enumerate() {
        if matches!(i, 1 | 7 | 9) {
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
    if id > 0 {
        if matches!(items[id as usize - 1].1, Cmd::Quit) && shell::ask_ui_to_quit() {
            return;
        }
        dispatch(items[id as usize - 1].1.clone())
    }
}
fn dispatch(c: Cmd) {
    if let Some(tx) = TX.get() {
        let _ = tx.send((c, None));
    }
}
unsafe extern "system" fn proc(h: HWND, m: u32, w: usize, l: isize) -> isize {
    match m {
        v if v == WM_APP + 1 => match l as u32 {
            WM_LBUTTONUP => dispatch(Cmd::Show),
            WM_RBUTTONUP => menu(h),
            _ => (),
        },
        v if Some(&v) == TASK.get() => icon(h, NIM_ADD),
        WM_TIMER if w == 1 => icon(h, NIM_ADD),
        WM_TIMECHANGE | WM_POWERBROADCAST | WM_SETTINGCHANGE | WM_THEMECHANGED => {
            dispatch(Cmd::Tick);
            return 1;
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
    TASK.set(RegisterWindowMessageW(windows_sys::w!("TaskbarCreated")))
        .ok();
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
    icon(h, NIM_ADD);
    let (tx, rx) = mpsc::channel();
    TX.set(tx.clone()).ok();
    native::watch(tx.clone());
    ipc::server(tx.clone());
    let id = h as usize;
    thread::spawn(move || background::run(rx, tx, id));
    let mut msg = MSG::default();
    while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
        TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
}
fn main() {
    if std::env::args_os()
        .nth(1)
        .is_some_and(|a| a == "--location-worker")
    {
        if location::worker().is_err() {
            std::process::exit(2)
        }
        return;
    }
    let background = std::env::args_os()
        .nth(1)
        .is_some_and(|s| s == "--background");
    if background && !single("Host") {
        return;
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
    match std::env::args().nth(1).as_deref() {
        Some("--background") => unsafe { host() },
        Some("--probe") if sandbox() => {
            let c = serde_json::from_str(&std::env::args().nth(2).unwrap()).unwrap();
            let v = call(c).unwrap_or_else(|e| {
                background::log(&format!("Probe: {e}"));
                std::process::exit(2)
            });
            std::fs::write(dir().join("probe.json"), serde_json::to_vec(&v).unwrap()).unwrap()
        }
        _ => {
            // The launcher is the settings process. The resident host is still
            // independent and arbitrates simultaneous launches with its mutex.
            if single("UI") {
                if unsafe { FindWindowW(host_class().as_ptr(), null()).is_null() } {
                    spawn("--background");
                }
                ui::run()
            } else {
                unsafe {
                    let w = FindWindowW(null(), wide(ui::title()).as_ptr());
                    if !w.is_null() {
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
