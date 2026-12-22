use crate::{ipc::*, *};
use anyhow::{Result, ensure};
use std::{ptr::null_mut, thread};
use windows_sys::Win32::{
    System::Registry::*,
    UI::{Accessibility::*, WindowsAndMessaging::*},
};
use winreg::RegKey;
const KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";
const NAMES: [&str; 2] = ["AppsUseLightTheme", "SystemUsesLightTheme"];
fn hk() -> RegKey {
    RegKey::predef(winreg::enums::HKEY_CURRENT_USER)
}
pub fn get(i: usize) -> Result<bool> {
    if sandbox() {
        return match std::fs::read_to_string(dir().join(NAMES[i])) {
            Ok(v) => match v.trim() {
                "1" => Ok(true),
                "0" => Ok(false),
                _ => anyhow::bail!("模拟颜色无效"),
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(true),
            Err(e) => Err(e.into()),
        };
    }
    let k = match hk().open_subkey(KEY) {
        Ok(k) => k,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(true),
        Err(e) => return Err(e.into()),
    };
    match k.get_value::<u32, _>(NAMES[i]) {
        Ok(v) => {
            ensure!(v <= 1);
            Ok(v == 1)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(true),
        Err(e) => Err(e.into()),
    }
}
pub fn paint(i: usize, b: bool) -> Result<()> {
    if sandbox() {
        ensure!(!dir().join(format!("fail-{i}")).exists());
        std::fs::write(dir().join(NAMES[i]), if b { "1" } else { "0" })?
    } else {
        hk().create_subkey_with_flags(KEY, winreg::enums::KEY_SET_VALUE)?
            .0
            .set_value(NAMES[i], &(b as u32))?
    }
    ensure!(get(i)? == b);
    Ok(())
}
pub fn broadcast() {
    if sandbox() {
        return;
    }
    // Collapse bursts while slow windows process the previous notification.
    static NOTIFY: OnceLock<mpsc::SyncSender<()>> = OnceLock::new();
    let tx = NOTIFY.get_or_init(|| {
        let (tx, rx) = mpsc::sync_channel(1);
        thread::spawn(move || {
            while rx.recv().is_ok() {
                unsafe {
                    SendMessageTimeoutW(
                        HWND_BROADCAST,
                        WM_SETTINGCHANGE,
                        0,
                        windows_sys::w!("ImmersiveColorSet") as _,
                        SMTO_ABORTIFHUNG | SMTO_NORMAL,
                        300,
                        std::ptr::null_mut(),
                    );
                }
            }
        });
        tx
    });
    let _ = tx.try_send(());
}
use std::sync::atomic::{AtomicBool, Ordering};
static WATCHING: AtomicBool = AtomicBool::new(false);
pub fn watching() -> bool {
    if sandbox() {
        return !dir().join("watch-offline").exists();
    }
    WATCHING.load(Ordering::Relaxed)
}
pub fn watch(tx: Tx) {
    if !sandbox() {
        thread::spawn(move || {
            loop {
                let notified = hk().open_subkey(KEY).is_ok_and(|k| {
                    if !WATCHING.swap(true, Ordering::Relaxed) {
                        background::log("颜色监听已连接");
                        let _ = tx.send((Cmd::Recheck, None));
                    }
                    unsafe {
                        RegNotifyChangeKeyValue(
                            k.raw_handle() as _,
                            0,
                            REG_NOTIFY_CHANGE_LAST_SET,
                            null_mut(),
                            0,
                        ) == 0
                    }
                });
                if !notified {
                    if WATCHING.swap(false, Ordering::Relaxed) {
                        background::log("颜色监听中断，切换到定期检查");
                    }
                    if tx.send((Cmd::Recheck, None)).is_err() {
                        break;
                    }
                    thread::sleep(std::time::Duration::from_secs(60));
                    continue;
                }
                if tx.send((Cmd::Recheck, None)).is_err() {
                    break;
                }
            }
        });
    }
}
pub fn high() -> bool {
    if sandbox() {
        return dir().join("high-contrast").exists();
    }
    unsafe {
        let mut h = HIGHCONTRASTW {
            cbSize: size_of::<HIGHCONTRASTW>() as _,
            ..Default::default()
        };
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            h.cbSize,
            (&mut h as *mut HIGHCONTRASTW).cast(),
            0,
        ) == 0
            || h.dwFlags & HCF_HIGHCONTRASTON != 0
    }
}
pub fn zone_name() -> String {
    RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE)
        .open_subkey(r"SYSTEM\CurrentControlSet\Control\TimeZoneInformation")
        .and_then(|k| k.get_value("TimeZoneKeyName"))
        .unwrap_or_else(|_| jiff::ZonedDateTime::now().offset().to_string())
}
