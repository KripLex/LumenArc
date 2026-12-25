//! Read only the Windows battery cache for *connected* Bluetooth endpoints.
//! Paired BTHLE nodes can remain present indefinitely after disconnect.
use super::Reading;
use windows::{
    Devices::{
        Bluetooth::{BluetoothConnectionStatus, BluetoothLEDevice},
        Enumeration::DeviceInformation,
    },
    Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
};
use windows_sys::{
    Win32::{
        Devices::{DeviceAndDriverInstallation::*, Properties::*},
        Foundation::DEVPROPKEY,
    },
    core::{GUID, w},
};

fn matches_model(model: usize, name: &str) -> bool {
    let name: String = name
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect();
    let base = name
        .strip_suffix("bt1")
        .or_else(|| name.strip_suffix("bt2"))
        .or_else(|| name.strip_suffix("bt3"))
        .unwrap_or(&name);
    match model {
        0 => matches!(base, "mx83" | "cherrymx83" | "mx83tkl" | "cherrymx83tkl"),
        1 => matches!(
            base,
            "keychronm6"
                | "keychronm61k"
                | "keychronm6mouse"
                | "keychronm6b1"
                | "keychronm6b2"
                | "keychronm6b3"
        ),
        _ => false,
    }
}

fn property(node: u32, pid: u32, expected: u32) -> Option<u8> {
    let key = DEVPROPKEY {
        fmtid: GUID::from_u128(0x104ea319_6ee2_4701_bd47_8ddbf425bbe5),
        pid,
    };
    let (mut kind, mut byte, mut size) = (0, 0, 1);
    let result =
        unsafe { CM_Get_DevNode_PropertyW(node, &key, &mut kind, &mut byte, &mut size, 0) };
    (result == CR_SUCCESS && kind == expected && size == 1).then_some(byte)
}

fn node_for(address: u64) -> Option<u32> {
    const CR_BUFFER_SMALL: u32 = 0x1A;
    let target = format!("DEV_{address:012X}");
    let flags = CM_GETIDLIST_FILTER_ENUMERATOR | CM_GETIDLIST_FILTER_PRESENT;
    for bus in [w!("BTHLE"), w!("BTHENUM")] {
        let mut ids = None;
        for _ in 0..4 {
            let mut size = 0;
            if unsafe { CM_Get_Device_ID_List_SizeW(&mut size, bus, flags) } != CR_SUCCESS {
                break;
            }
            let mut buf = vec![0u16; size as usize];
            let cr = unsafe { CM_Get_Device_ID_ListW(bus, buf.as_mut_ptr(), size, flags) };
            if cr == CR_BUFFER_SMALL {
                continue;
            }
            if cr == CR_SUCCESS {
                ids = Some(buf);
            }
            break;
        }
        let Some(ids) = ids else { continue };
        for id in ids.split_inclusive(|c| *c == 0) {
            if String::from_utf16_lossy(id)
                .split('\\')
                .nth(1)
                .is_some_and(|part| part.eq_ignore_ascii_case(&target))
            {
                let mut node = 0;
                if unsafe { CM_Locate_DevNodeW(&mut node, id.as_ptr(), 0) } == CR_SUCCESS {
                    return Some(node);
                }
            }
        }
    }
    None
}

pub(super) fn connected(model: usize) -> Option<Reading> {
    use std::sync::{
        OnceLock,
        mpsc::{self, SyncSender},
    };
    type Query = (usize, SyncSender<Option<Reading>>);
    // Keep WinRT and its cached activation factories on one long-lived
    // apartment, even when individual HID workers stop and restart.
    static SCANNER: OnceLock<Option<SyncSender<Query>>> = OnceLock::new();
    let scanner = SCANNER
        .get_or_init(|| {
            let (tx, rx) = mpsc::sync_channel::<Query>(2);
            std::thread::Builder::new()
                .name("bluetooth-status".into())
                .spawn(move || {
                    if unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.is_err() {
                        return;
                    }
                    for (model, response) in rx {
                        let _ = response.send(scan(model));
                    }
                    unsafe { RoUninitialize() }
                })
                .ok()?;
            Some(tx)
        })
        .as_ref()?;
    let (tx, rx) = mpsc::sync_channel(1);
    scanner.try_send((model, tx)).ok()?;
    rx.recv_timeout(std::time::Duration::from_millis(4500))
        .ok()
        .flatten()
}

fn scan(model: usize) -> Option<Reading> {
    // WinRT Windows.Foundation.AsyncStatus ABI values.
    const ASYNC_STARTED: i32 = 0;
    const ASYNC_COMPLETED: i32 = 1;
    // Enumerate local paired BLE interfaces without starting a discovery scan.
    let op = DeviceInformation::FindAllAsyncAqsFilter(
        &BluetoothLEDevice::GetDeviceSelectorFromConnectionStatus(
            BluetoothConnectionStatus::Connected,
        )
        .ok()?,
    )
    .ok()?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(3800);
    while op.Status().ok()?.0 == ASYNC_STARTED {
        if std::time::Instant::now() >= deadline {
            let _ = op.Cancel();
            return None;
        }
        std::thread::sleep(std::time::Duration::from_millis(40));
    }
    if op.Status().ok()?.0 != ASYNC_COMPLETED {
        return None;
    }
    let devices = op.GetResults().ok()?;
    let mut found = None;
    for device in devices {
        let Ok(name) = device.Name() else { continue };
        if !matches_model(model, &name.to_string()) {
            continue;
        }
        let Ok(id) = device.Id() else { continue };
        let address = id
            .to_string()
            .rsplit_once('-')
            .and_then(|(_, mac)| u64::from_str_radix(&mac.replace(':', ""), 16).ok());
        if found.is_some() {
            return Some(Reading {
                bluetooth: true,
                ambiguous: true,
                ..Default::default()
            });
        }
        let node = address.and_then(node_for);
        found = Some(Reading {
            bluetooth: true,
            present: true,
            percent: node
                .and_then(|n| property(n, 2, DEVPROP_TYPE_BYTE))
                .filter(|v| *v <= 100),
            flag: node
                .and_then(|n| property(n, 3, DEVPROP_TYPE_BOOLEAN))
                .map(|v| v != 0),
            at: jiff::Timestamp::now().as_second(),
            ..Default::default()
        });
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn model_names() {
        assert!(matches_model(0, "MX 8.3 - BT1"));
        assert!(matches_model(1, "Keychron M6-1K"));
        assert!(!matches_model(1, "Keychron M6 4K"));
        assert!(!matches_model(0, "MX 8.30"));
    }
    #[test]
    #[ignore = "reads connected Bluetooth endpoints"]
    fn probe_battery() {
        for i in (0..2).cycle().take(6) {
            println!("{i}: {:?}", connected(i));
        }
    }
}
