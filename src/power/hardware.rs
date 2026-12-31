use super::*;
use anyhow::{Result, bail, ensure};
use std::ptr::{null, null_mut};
use windows_sys::{
    Win32::{
        Devices::Display::*,
        Foundation::{HANDLE, LocalFree, RECT},
        Graphics::Gdi::*,
        System::{
            LibraryLoader::{GetModuleHandleW, GetProcAddress},
            Power::*,
            SystemServices::*,
        },
    },
    core::GUID,
};
mod wmi_worker;
pub(crate) use wmi_worker::run as wmi_worker;
pub(super) enum Port {
    Screen(Physical),
    Internal(wmi_worker::Panel),
    Time(GUID),
    Profile,
    Mock,
}
pub(super) struct Physical(HANDLE);
impl Drop for Physical {
    fn drop(&mut self) {
        unsafe {
            DestroyPhysicalMonitor(self.0);
        }
    }
}

fn as_u128(x: GUID) -> u128 {
    (x.data1 as u128) << 96
        | (x.data2 as u128) << 80
        | (x.data3 as u128) << 64
        | u64::from_be_bytes(x.data4) as u128
}
fn scheme() -> Result<GUID> {
    let mut raw = null_mut();
    // SAFETY: raw is a writable output slot. Only success transfers a GUID.
    let status = unsafe { PowerGetActiveScheme(null_mut(), &mut raw) };
    ensure!(status == 0, "PowerGetActiveScheme failed: {status}");
    let ptr = std::ptr::NonNull::new(raw)
        .ok_or_else(|| anyhow::anyhow!("PowerGetActiveScheme returned no GUID"))?;
    // SAFETY: the API owns the allocation until success. Copy the GUID
    // before releasing that allocation exactly once with LocalFree.
    let id = unsafe { *ptr.as_ref() };
    unsafe { LocalFree(ptr.as_ptr().cast()) };
    Ok(id)
}
pub(super) fn activate(id: GUID) -> Result<()> {
    if crate::sandbox() {
        ensure!(as_u128(id) == 0 && mock_value("activation-fail", 0) == 0);
        return Ok(());
    }
    let before = [true, false].map(|ac| timeout(id, 2, ac).ok());
    ensure!(as_u128(scheme()?) == as_u128(id));
    ensure!(unsafe { PowerSetActiveScheme(null_mut(), &id) } == 0);
    for (ac, old) in [true, false].into_iter().zip(before) {
        if let (Some(old), Ok(new)) = (old, timeout(id, 2, ac))
            && old != new
        {
            let supply = if ac { "插电" } else { "电池" };
            crate::background::log(&format!(
                "待机 · {supply} · 电源方案生效前后休眠值变化 {old} → {new} 秒"
            ));
        }
    }
    Ok(())
}
fn timeout_keys(i: usize) -> (GUID, GUID) {
    match i {
        0 => (GUID_VIDEO_SUBGROUP, GUID_VIDEO_POWERDOWN_TIMEOUT),
        1 => (GUID_SLEEP_SUBGROUP, GUID_STANDBY_TIMEOUT),
        _ => (GUID_SLEEP_SUBGROUP, GUID_HIBERNATE_TIMEOUT),
    }
}
fn timeout(id: GUID, i: usize, ac: bool) -> Result<u32> {
    let (group, key) = timeout_keys(i);
    unsafe {
        let read = if ac {
            PowerReadACValueIndex
        } else {
            PowerReadDCValueIndex
        };
        let mut v = 0;
        ensure!(read(null_mut(), &id, &group, &key, &mut v) == 0);
        Ok(v)
    }
}
// These Windows 11 exports are not available on every build. Resolve both
// before offering a writable mode, and read user preference, not effective mode.
fn mode(ac: bool, value: Option<u32>) -> Result<u32> {
    const IDS: [u128; 3] = [
        0x961cc777_2547_4f9d_8174_7d86181b8a7a,
        0,
        0xded574b5_45a0_4f42_8737_46345c09c238,
    ];
    unsafe {
        let dll = GetModuleHandleW(windows_sys::w!("powrprof.dll"));
        ensure!(!dll.is_null());
        let (get, set) = if ac {
            (
                c"PowerGetUserConfiguredACPowerMode",
                c"PowerSetUserConfiguredACPowerMode",
            )
        } else {
            (
                c"PowerGetUserConfiguredDCPowerMode",
                c"PowerSetUserConfiguredDCPowerMode",
            )
        };
        let get = GetProcAddress(dll, get.as_ptr().cast())
            .ok_or_else(|| anyhow::anyhow!("不支持读取电源模式"))?;
        let set = GetProcAddress(dll, set.as_ptr().cast())
            .ok_or_else(|| anyhow::anyhow!("不支持更改电源模式"))?;
        let get: unsafe extern "system" fn(*mut GUID) -> u32 = std::mem::transmute(get);
        let set: unsafe extern "system" fn(*const GUID) -> u32 = std::mem::transmute(set);
        if let Some(i) = value {
            ensure!(i < 3 && set(&GUID::from_u128(IDS[i as usize])) == 0)
        }
        let mut id = GUID::from_u128(0);
        ensure!(get(&mut id) == 0);
        IDS.iter()
            .position(|v| *v == as_u128(id))
            .map(|x| x as u32)
            .ok_or_else(|| anyhow::anyhow!("未知电源模式"))
    }
}
fn wide_text(s: &[u16]) -> String {
    String::from_utf16_lossy(&s[..s.iter().position(|&v| v == 0).unwrap_or(s.len())])
}
// Stable local key for a Windows monitor interface, never its enumeration index.
pub(crate) fn screen_id(path: &str) -> String {
    let hash = path
        .to_ascii_uppercase()
        .bytes()
        .fold(0xcbf29ce484222325u64, |h, b| {
            (h ^ u64::from(b)).wrapping_mul(0x100000001b3)
        });
    format!("screen-{hash:016x}")
}
unsafe extern "system" fn collect(h: HMONITOR, _: HDC, _: *mut RECT, p: isize) -> i32 {
    if p == 0 {
        return 0;
    }
    let monitors = &mut *(p as *mut Vec<HMONITOR>);
    monitors.push(h);
    i32::from(monitors.len() <= 16)
}
fn screens(out: &mut Vec<Device>, r: &mut Report) {
    let mut panels = match wmi_worker::panels() {
        Ok(panels) => panels,
        Err(_) => {
            r.incomplete = true;
            r.warn(0, "内屏亮度进程未完成，本轮跳过屏幕调节");
            return;
        }
    };
    let mut monitors: Vec<HMONITOR> = Vec::new();
    let mut seen_ids = BTreeSet::new();
    unsafe {
        r.incomplete = EnumDisplayMonitors(
            null_mut(),
            null(),
            Some(collect),
            &mut monitors as *mut _ as isize,
        ) == 0
            || monitors.len() > 16
            || monitors.is_empty();
    }
    for h in monitors.into_iter().take(16) {
        // A cloned logical display cannot be paired with a physical handle by
        // array position. Skip ambiguous paths even in unified mode.
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = size_of_val(&info) as u32;
        let mut paths = Vec::new();
        unsafe {
            if GetMonitorInfoW(h, (&raw mut info).cast::<MONITORINFO>()) == 0 {
                r.incomplete = true;
                continue;
            }
            for i in 0..32 {
                let mut dev = DISPLAY_DEVICEW::default();
                dev.cb = size_of_val(&dev) as u32;
                if EnumDisplayDevicesW(info.szDevice.as_ptr(), i, &mut dev, 1) == 0 {
                    break;
                }
                if dev.StateFlags & DISPLAY_DEVICE_ACTIVE != 0 {
                    paths.push((wide_text(&dev.DeviceID), wide_text(&dev.DeviceString)));
                }
            }
        }
        if paths.len() != 1 || paths[0].0.is_empty() {
            r.incomplete = true;
            r.warn(0, "无法唯一识别显示器，已跳过");
            continue;
        }
        let (path, model) = &paths[0];
        let id = screen_id(path);
        if !seen_ids.insert(id.clone()) {
            r.incomplete = true;
            r.warn(0, "检测到重复显示器标识，已跳过");
            continue;
        }
        let suffix = &id[id.len() - 4..];
        let instance = path
            .split('#')
            .skip(1)
            .take(2)
            .collect::<Vec<_>>()
            .join("\\")
            .to_ascii_uppercase();
        let key = format!("DISPLAY\\{instance}");
        if let Some(panel) = panels.remove(&key) {
            let label = format!("内置屏幕 · {suffix}");
            if panel.value > 100 {
                r.unreadable.insert(id);
                r.warn(0, format!("{label} · 亮度读数超出范围"));
                continue;
            }
            out.push(Device {
                id: id.clone(),
                label,
                kind: Kind::Screen,
                min: 0,
                max: 100,
                raw: panel.value,
                levels: panel.levels.clone(),
                port: Port::Internal(panel),
            });
            continue;
        }
        let label = format!("{} · {suffix}", model.chars().take(20).collect::<String>());
        let mut n = 0;
        let mut physical = PHYSICAL_MONITOR::default();
        unsafe {
            if GetNumberOfPhysicalMonitorsFromHMONITOR(h, &mut n) == 0
                || n != 1
                || GetPhysicalMonitorsFromHMONITOR(h, 1, &mut physical) == 0
            {
                r.unreadable.insert(id);
                r.warn(0, format!("{label} · 无法获取独立显示器句柄"));
                continue;
            }
            let monitor = Physical(physical.hPhysicalMonitor);
            let (mut min, mut raw, mut max) = (0, 0, 0);
            if GetMonitorBrightness(monitor.0, &mut min, &mut raw, &mut max) == 0
                || min >= max
                || !(min..=max).contains(&raw)
            {
                r.unreadable.insert(id);
                r.warn(0, format!("{label} · 无法读取亮度，请检查 DDC/CI"));
                continue;
            }
            out.push(Device {
                id,
                label,
                kind: Kind::Screen,
                min,
                max,
                raw,
                levels: vec![],
                port: Port::Screen(monitor),
            });
        }
    }
    if out.is_empty() {
        r.warn(0, "未找到可调节亮度的显示器")
    }
}
fn mock_value(id: &str, default: u32) -> u32 {
    std::fs::read_to_string(crate::dir().join(format!("mock-{id}")))
        .ok()
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(default)
}
pub(crate) fn supply() -> Option<bool> {
    if crate::sandbox() {
        Some(mock_value("ac", 1) != 0)
    } else {
        let mut supply = SYSTEM_POWER_STATUS::default();
        (unsafe { GetSystemPowerStatus(&mut supply) } != 0 && supply.ACLineStatus <= 1)
            .then_some(supply.ACLineStatus == 1)
    }
}
pub(super) fn read(r: &mut Report, rules: &Rules, action: Action) -> Vec<Device> {
    let mock = crate::sandbox();
    let mut out = vec![];
    let needed = |g: usize| {
        if matches!(action, Action::VerifyRemoval) {
            g == 0
        } else {
            rules.enabled[g] || action.reads(g)
        }
    };
    if needed(0) {
        r.screens_scanned = true;
        if mock {
            r.incomplete = mock_value("enumeration-fail", 0) != 0;
            for (id, name) in [("screen-in", "内置屏幕"), ("screen-out", "外接显示器")] {
                if id == "screen-out" && mock_value("offline", 0) != 0 {
                    continue;
                }
                if id == "screen-out" && mock_value("read-fail", 0) != 0 {
                    r.unreadable.insert(id.into());
                    r.warn(0, "外接显示器 · 无法读取亮度");
                    continue;
                }
                out.push(Device {
                    id: id.into(),
                    label: name.into(),
                    kind: Kind::Screen,
                    raw: mock_value(id, 70),
                    min: 0,
                    max: 100,
                    levels: vec![],
                    port: Port::Mock,
                })
            }
        } else {
            screens(&mut out, r)
        }
        for d in &out {
            r.screens.push((d.id.clone(), d.label.clone()))
        }
        if mock && matches!(action, Action::VerifyRemoval) {
            let delay = mock_value("verify-delay-ms", 0).min(10000);
            if delay > 0 {
                let _ = std::fs::write(crate::dir().join("mock-verifying"), b"1");
                std::thread::sleep(std::time::Duration::from_millis(delay.into()));
            }
        }
    }
    let plan = if needed(1) && !mock {
        scheme().ok()
    } else {
        None
    };
    for ac in [true, false] {
        let name = if ac { "插电" } else { "电池" };
        if needed(1) {
            for (i, title) in TIMEOUTS.iter().enumerate() {
                let label = format!("{name} · {title}");
                let id = format!("timeout-{:032x}-{i}-{ac}", plan.map(as_u128).unwrap_or(0));
                let (raw, port) = if mock {
                    (mock_value(&id, 900), Port::Mock)
                } else if let Some(guid) = plan
                    && (i != 2 || unsafe { IsPwrHibernateAllowed() })
                    && let Ok(x) = timeout(guid, i, ac)
                {
                    (x, Port::Time(guid))
                } else {
                    r.unavailable[usize::from(!ac)][i] = true;
                    r.warn(1, format!("{label} · 系统不支持或未启用"));
                    continue;
                };
                out.push(Device {
                    id,
                    label,
                    kind: Kind::Timeout(i, ac),
                    raw,
                    min: 0,
                    max: u32::MAX,
                    levels: vec![],
                    port,
                })
            }
        }
        if needed(2) {
            let id = format!("mode-{ac}");
            let (raw, port) = if mock {
                (mock_value(&id, 1), Port::Mock)
            } else if let Ok(x) = mode(ac, None) {
                (x, Port::Profile)
            } else {
                r.warn(2, format!("{name} · 当前系统或电源计划不支持模式切换"));
                continue;
            };
            out.push(Device {
                id,
                label: name.into(),
                kind: Kind::Mode(ac),
                raw,
                min: 0,
                max: 2,
                levels: vec![],
                port,
            })
        }
    }
    out
}
// Use the same physical handle, WMI instance or scheme as the initial read.
pub(super) fn reread(d: &Device) -> Result<u32> {
    let value = match (&d.port, d.kind) {
        (Port::Profile, Kind::Mode(ac)) => mode(ac, None),
        (Port::Internal(panel), Kind::Screen) => panel.read(),
        (Port::Screen(m), Kind::Screen) => unsafe {
            let (mut min, mut raw, mut max) = (0, 0, 0);
            ensure!(GetMonitorBrightness(m.0, &mut min, &mut raw, &mut max) != 0);
            ensure!((min, max) == (d.min, d.max));
            Ok(raw)
        },
        (Port::Time(id), Kind::Timeout(i, ac)) => {
            ensure!(as_u128(scheme()?) == as_u128(*id));
            timeout(*id, i, ac)
        }
        (Port::Mock, kind) if crate::sandbox() => {
            if d.id == "screen-out" {
                ensure!(mock_value("offline", 0) == 0 && mock_value("read-fail", 0) == 0);
            }
            let path = crate::dir().join(format!("mock-{}", d.id));
            match std::fs::read_to_string(path) {
                Ok(value) => Ok(value.trim().parse()?),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(match kind {
                    Kind::Timeout(..) => 900,
                    Kind::Screen => 70,
                    Kind::Mode(_) => 1,
                }),
                Err(e) => Err(e.into()),
            }
        }
        #[cfg(test)]
        (Port::Mock, _) => Ok(d.raw),
        _ => bail!("无法核对设备设置"),
    }?;
    ensure!((d.min..=d.max).contains(&value));
    Ok(value)
}
pub(super) fn timeout_scheme(d: &Device) -> Option<GUID> {
    match (&d.port, d.kind) {
        (Port::Time(id), _) => Some(*id),
        (Port::Mock, Kind::Timeout(..)) if crate::sandbox() => Some(GUID::from_u128(0)),
        _ => None,
    }
}
pub(super) enum WriteOutcome {
    Readback(u32),
    External(u32),
}

// Windows exposes separate read/write calls. Check the active scheme and
// index after any device latency and immediately before committing the write.
pub(super) fn write_timeout(
    d: &Device,
    value: u32,
    dirty: &mut Option<GUID>,
    current: &dyn Fn() -> bool,
    read: &dyn Fn(&Device) -> Result<u32>,
) -> Result<WriteOutcome> {
    ensure!(!suspect_timeout(value), "拒绝写入异常超时值");
    ensure!((d.min..=d.max).contains(&value));
    let Kind::Timeout(i, ac) = d.kind else {
        bail!("设备与规则不匹配")
    };
    if matches!(d.port, Port::Mock) && crate::sandbox() {
        let delay = mock_value("timeout-delay-ms", 0).min(2000);
        std::thread::sleep(std::time::Duration::from_millis(delay.into()));
    }
    // Sample the companion index before the final conflict check. Diagnostics
    // must never supply a write target or prevent a supported sleep change.
    let hibernate_before = match (&d.port, i) {
        (Port::Time(id), 1) => timeout(*id, 2, ac).ok(),
        _ => None,
    };
    let actual = read(d)?;
    if actual != d.raw {
        return Ok(WriteOutcome::External(actual));
    }
    ensure!(current());
    match &d.port {
        Port::Time(id) => {
            let (group, key) = timeout_keys(i);
            let write = if ac {
                PowerWriteACValueIndex
            } else {
                PowerWriteDCValueIndex
            };
            ensure!(unsafe { write(null_mut(), id, &group, &key, value) } == 0);
            *dirty = Some(*id);
            let readback = timeout(*id, i, ac)?;
            if let Some(old) = hibernate_before
                && let Ok(new) = timeout(*id, 2, ac)
                && old != new
            {
                crate::background::log(&format!(
                    "待机 · {} {actual} → {readback} 秒 · 写入前后休眠值变化 {old} → {new} 秒",
                    d.label
                ));
            }
            Ok(WriteOutcome::Readback(readback))
        }
        Port::Mock if crate::sandbox() => {
            std::fs::write(
                crate::dir().join(format!("mock-{}", d.id)),
                value.to_string(),
            )?;
            *dirty = Some(GUID::from_u128(0));
            Ok(WriteOutcome::Readback(reread(d)?))
        }
        #[cfg(test)]
        Port::Mock => Ok(WriteOutcome::Readback(value)),
        _ => bail!("设备与规则不匹配"),
    }
}

pub(super) fn write(d: &Device, value: u32) -> Result<u32> {
    ensure!((d.min..=d.max).contains(&value));
    match (&d.port, d.kind) {
        (Port::Mock, Kind::Screen | Kind::Mode(_)) => {
            #[cfg(test)]
            if !crate::sandbox() {
                return Ok(value);
            }
            ensure!(crate::sandbox());
            std::fs::write(
                crate::dir().join(format!("mock-{}", d.id)),
                value.to_string(),
            )?;
            Ok(mock_value(&d.id, d.raw))
        }
        (Port::Profile, Kind::Mode(ac)) => mode(ac, Some(value)),
        (Port::Internal(panel), _) => panel.set(value),
        (Port::Screen(m), _) => {
            ensure!(unsafe { SetMonitorBrightness(m.0, value) } != 0);
            let mut last = reread(d);
            for delay in [40, 80] {
                if matches!(last, Ok(actual) if actual == value) {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(delay));
                last = reread(d);
            }
            last
        }
        _ => bail!("设备与规则不匹配"),
    }
}
