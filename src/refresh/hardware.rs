use super::*;
use anyhow::{Context, Result, ensure};
use windows::Win32::Graphics::Dxgi::{Common::*, *};
use windows_sys::Win32::Devices::Display::*;

const BOOST: u32 = 0x10; // DISPLAYCONFIG_PATH_BOOST_REFRESH_RATE
const QUERY: u32 = QDC_ONLY_ACTIVE_PATHS | QDC_VIRTUAL_REFRESH_RATE_AWARE;
const FLAGS: u32 = SDC_USE_SUPPLIED_DISPLAY_CONFIG | SDC_VIRTUAL_REFRESH_RATE_AWARE;

fn wide(v: &[u16]) -> String {
    String::from_utf16_lossy(&v[..v.iter().position(|c| *c == 0).unwrap_or(v.len())])
}
fn rate(n: u32, d: u32) -> Option<u32> {
    if d == 0 {
        return None;
    }
    let mhz = (1000 * u64::from(n) + u64::from(d) / 2) / u64::from(d);
    (1000..=2_000_000).contains(&mhz).then_some(mhz as u32)
}
type Choices = BTreeMap<u32, (u32, u32)>;
fn outputs() -> Result<BTreeMap<String, Vec<DXGI_MODE_DESC>>> {
    let mut result = BTreeMap::new();
    unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1()?;
        for a in 0..32 {
            let Ok(adapter) = factory.EnumAdapters1(a) else {
                break;
            };
            for o in 0..32 {
                let Ok(out) = adapter.EnumOutputs(o) else {
                    break;
                };
                let Ok(info) = out.GetDesc() else { continue };
                let mut count = 0;
                let fmt = DXGI_FORMAT_R8G8B8A8_UNORM;
                if out
                    .GetDisplayModeList(fmt, DXGI_ENUM_MODES(0), &mut count, None)
                    .is_err()
                    || !(1..=16384).contains(&count)
                {
                    continue;
                }
                let mut modes = vec![DXGI_MODE_DESC::default(); count as usize];
                if out
                    .GetDisplayModeList(
                        fmt,
                        DXGI_ENUM_MODES(0),
                        &mut count,
                        Some(modes.as_mut_ptr()),
                    )
                    .is_ok()
                {
                    modes.truncate(count as usize);
                    result.insert(wide(&info.DeviceName), modes);
                }
            }
        }
    }
    Ok(result)
}
struct Config {
    paths: Vec<DISPLAYCONFIG_PATH_INFO>,
    modes: Vec<DISPLAYCONFIG_MODE_INFO>,
}
impl Config {
    fn read() -> Result<Self> {
        const ERROR_INSUFFICIENT_BUFFER: u32 = 122;
        unsafe {
            for _ in 0..4 {
                let (mut p, mut m) = (0, 0);
                ensure!(
                    GetDisplayConfigBufferSizes(QUERY, &mut p, &mut m) == 0
                        && (1..=256).contains(&p)
                        && (1..=1024).contains(&m)
                );
                let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); p as usize];
                let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); m as usize];
                let code = QueryDisplayConfig(
                    QUERY,
                    &mut p,
                    paths.as_mut_ptr(),
                    &mut m,
                    modes.as_mut_ptr(),
                    std::ptr::null_mut(),
                );
                if code == ERROR_INSUFFICIENT_BUFFER {
                    continue;
                }
                ensure!(code == 0);
                paths.truncate(p as usize);
                modes.truncate(m as usize);
                ensure!(!paths.is_empty() && paths.len() <= 16);
                return Ok(Self { paths, modes });
            }
            anyhow::bail!("display config buffer changed repeatedly");
        }
    }
    fn set(&self, flags: u32) -> Result<()> {
        let code = unsafe {
            SetDisplayConfig(
                self.paths.len() as _,
                self.paths.as_ptr(),
                self.modes.len() as _,
                self.modes.as_ptr(),
                FLAGS | flags,
            )
        };
        ensure!(code == 0, "Windows {code}");
        Ok(())
    }
    fn screen(
        &self,
        i: usize,
        outputs: &BTreeMap<String, Vec<DXGI_MODE_DESC>>,
    ) -> Result<(Monitor, Choices)> {
        let path = self.paths[i];
        let (s, t) = (path.sourceInfo, path.targetInfo);
        let mut name = DISPLAYCONFIG_TARGET_DEVICE_NAME::default();
        name.header = DISPLAYCONFIG_DEVICE_INFO_HEADER {
            r#type: DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
            size: std::mem::size_of_val(&name) as _,
            adapterId: t.adapterId,
            id: t.id,
        };
        let mut gdi = DISPLAYCONFIG_SOURCE_DEVICE_NAME::default();
        gdi.header = DISPLAYCONFIG_DEVICE_INFO_HEADER {
            r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
            size: std::mem::size_of_val(&gdi) as _,
            adapterId: s.adapterId,
            id: s.id,
        };
        unsafe {
            ensure!(
                DisplayConfigGetDeviceInfo(
                    (&raw mut name).cast::<DISPLAYCONFIG_DEVICE_INFO_HEADER>(),
                ) == 0
                    && DisplayConfigGetDeviceInfo(
                        (&raw mut gdi).cast::<DISPLAYCONFIG_DEVICE_INFO_HEADER>(),
                    ) == 0
            )
        }
        let device = wide(&name.monitorDevicePath);
        ensure!(!device.is_empty());
        let id = crate::power::screen_id(&device);
        let mode = self
            .modes
            .get(unsafe { s.Anonymous.modeInfoIdx } as usize)
            .context("source")?;
        ensure!(mode.infoType == DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE);
        let src = unsafe { mode.Anonymous.sourceMode };
        let (w, h) = (src.width, src.height);
        let key = format!("{id}-{w}x{h}-{}", t.rotation);
        let mhz = rate(t.refreshRate.Numerator, t.refreshRate.Denominator).context("rate")?;
        let mut label = wide(&name.monitorFriendlyDeviceName);
        if label.is_empty() {
            label = "显示器".into()
        }
        let label = format!("{} · {}", label, &id[id.len() - 4..]);
        let cloned = self
            .paths
            .iter()
            .filter(|p| {
                let other = p.sourceInfo;
                other.id == s.id
                    && other.adapterId.LowPart == s.adapterId.LowPart
                    && other.adapterId.HighPart == s.adapterId.HighPart
            })
            .count()
            != 1;
        let mut choices = Choices::new();
        let size = if matches!(t.rotation, 2 | 4) {
            (h, w)
        } else {
            (w, h)
        };
        if let Some(modes) = outputs.get(&wide(&gdi.viewGdiDeviceName)) {
            for m in modes {
                let r = m.RefreshRate;
                if (m.Width, m.Height) == size
                    && m.ScanlineOrdering.0 <= 1
                    && let Some(v) = rate(r.Numerator, r.Denominator)
                {
                    choices.insert(v, (r.Numerator, r.Denominator));
                }
            }
        }
        let reason = if cloned {
            "镜像显示，无法独立调整"
        } else if path.flags & BOOST != 0 {
            "Windows 动态刷新率已开启，请先在高级显示设置中关闭"
        } else if t.scanLineOrdering > 1 || !choices.contains_key(&mhz) {
            "无法核对当前显示模式"
        } else if choices.len() < 2 {
            "当前分辨率只有一个可用档位"
        } else {
            ""
        };
        let display = Monitor {
            key,
            label,
            mhz,
            options: choices.keys().copied().collect(),
            reason: reason.into(),
            ..Default::default()
        };
        Ok((display, choices))
    }
}
pub(super) fn scan() -> Result<Vec<Monitor>> {
    // A trial can outlive a restarted host. Never enroll its temporary mode.
    use windows_sys::Win32::{
        Foundation::{CloseHandle, ERROR_FILE_NOT_FOUND, GetLastError},
        System::Threading::{OpenMutexW, SYNCHRONIZATION_SYNCHRONIZE},
    };
    unsafe {
        let name = crate::wide(&format!(
            "Local\\Solume.RefreshWorker.{}",
            crate::instance()
        ));
        let worker = OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, 0, name.as_ptr());
        if !worker.is_null() {
            CloseHandle(worker);
            anyhow::bail!("refresh trial in progress")
        }
        ensure!(GetLastError() == ERROR_FILE_NOT_FOUND);
    }
    let cfg = Config::read()?;
    let outputs = outputs()?;
    let mut monitors = Vec::new();
    for i in 0..cfg.paths.len() {
        let (m, _) = cfg.screen(i, &outputs)?;
        ensure!(!monitors.iter().any(|x: &Monitor| x.key == m.key));
        monitors.push(m);
    }
    Ok(monitors)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "physical 120 to 60 Hz trial, requires explicit local authorization"]
    fn timed_revert() {
        assert_eq!(
            std::env::var("LUMENARC_TEST_REFRESH_REVERT").as_deref(),
            Ok("120-60-120")
        );
        let cfg = Config::read().unwrap();
        let before = cfg.layout().unwrap();
        cfg.set(SDC_VALIDATE).unwrap();
        let screens = scan().unwrap();
        assert_eq!(screens.len(), 2);
        for (i, m) in screens.iter().enumerate() {
            assert_eq!(m.mhz, 120000);
            assert!(m.reason.is_empty() && m.options.contains(&60000));
            let req = Request {
                key: m.key.clone(),
                from: m.mhz,
                to: 60000,
                trial: true,
                permit: None,
            };
            cfg.candidate(&req).unwrap();
            assert!(Config::read().unwrap().layout().unwrap() == before);
            let mut child = std::process::Command::new(
                std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/debug/lumenarc.exe"),
            )
            .arg("--refresh-worker")
            .stdin(std::process::Stdio::piped())
            .spawn()
            .unwrap();
            let start = std::time::Instant::now();
            serde_json::to_writer(child.stdin.take().unwrap(), &req).unwrap();
            std::thread::sleep(std::time::Duration::from_secs(3));
            let mut expected = before.clone();
            expected[i].rate = 60000;
            let during = Config::read()
                .and_then(|c| c.layout())
                .is_ok_and(|l| l == expected);
            let status = child.wait().unwrap();
            let after = Config::read().unwrap().layout().unwrap();
            let kept = after == expected;
            if kept {
                cfg.set(SDC_APPLY).unwrap();
            }
            let restored = Config::read().unwrap().layout().unwrap() == before;
            println!(
                "screen {i}: 60Hz verified {during}, exit {status}, restored {restored}, elapsed {:?}",
                start.elapsed()
            );
            assert!(
                restored
                    && during
                    && !kept
                    && status.code() == Some(1)
                    && start.elapsed().as_secs() >= 15
            );
        }
    }
    #[test]
    fn rollback_rejects_concurrent_layout_changes() {
        let expected = vec![Layout {
            key: "screen".into(),
            position: (0, 0),
            source: (1, 0, 1),
            target: (1, 0, 1),
            format: 0,
            color: Some((0, 8, false)),
            scaling: 0,
            rate: 60000,
        }];
        let mut actual = expected.clone();
        assert!(can_revert(&actual, &expected));
        actual[0].rate = 144000;
        assert!(!can_revert(&actual, &expected));
        actual[0].rate = 60000;
        actual[0].color = Some((0, 10, true));
        assert!(!can_revert(&actual, &expected));
        assert!(!can_revert(&[], &expected));
    }
    #[test]
    fn fractions() {
        assert_eq!(rate(60000, 1001), Some(59940));
        assert_eq!(rate(120000, 1001), Some(119880));
        assert_eq!(rate(60, 1), Some(60000));
        assert_eq!(rate(60, 0), None);
    }
    #[test]
    #[ignore = "explicit read-only display scan"]
    fn probe() {
        let cfg = Config::read().unwrap();
        let layout = cfg.layout().unwrap();
        cfg.set(SDC_VALIDATE).unwrap();
        for m in scan().unwrap() {
            for &to in &m.options {
                if to != m.mhz && m.reason.is_empty() {
                    let result = cfg.candidate(&Request {
                        key: m.key.clone(),
                        from: m.mhz,
                        to,
                        trial: true,
                        permit: None,
                    });
                    println!("validate {to} {:?}", result.err());
                }
            }
            println!("{} mHz {:?} {}", m.mhz, m.options, m.reason);
        }
        assert!(Config::read().unwrap().layout().unwrap() == layout);
    }
}

// The worker owns the original CCD configuration until the user confirms.
// Never replay a snapshot across a hotplug or a competing layout change.
#[derive(PartialEq, Clone)]
struct Layout {
    key: String,
    position: (i32, i32),
    source: (u32, i32, u32),
    target: (u32, i32, u32),
    format: i32,
    color: Option<(i32, u32, bool)>,
    scaling: i32,
    rate: u32,
}
impl Config {
    fn layout(&self) -> Result<Vec<Layout>> {
        self.paths
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let (s, t) = (p.sourceInfo, p.targetInfo);
                let (m, _) = self.screen(i, &BTreeMap::new())?;
                let src = unsafe {
                    self.modes[s.Anonymous.modeInfoIdx as usize]
                        .Anonymous
                        .sourceMode
                };
                let mut color = DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO::default();
                color.header = DISPLAYCONFIG_DEVICE_INFO_HEADER {
                    r#type: DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO,
                    size: std::mem::size_of_val(&color) as u32,
                    adapterId: t.adapterId,
                    id: t.id,
                };
                let color = if unsafe {
                    DisplayConfigGetDeviceInfo(
                        (&raw mut color).cast::<DISPLAYCONFIG_DEVICE_INFO_HEADER>(),
                    )
                } == 0
                {
                    Some((
                        color.colorEncoding,
                        color.bitsPerColorChannel,
                        unsafe { color.Anonymous.value } & 2 != 0,
                    ))
                } else {
                    None
                };
                Ok(Layout {
                    color,
                    key: m.key,
                    position: (src.position.x, src.position.y),
                    source: (s.adapterId.LowPart, s.adapterId.HighPart, s.id),
                    target: (t.adapterId.LowPart, t.adapterId.HighPart, t.id),
                    format: src.pixelFormat,
                    scaling: t.scaling,
                    rate: m.mhz,
                })
            })
            .collect()
    }
    fn candidate(&self, req: &Request) -> Result<Self> {
        let outputs = outputs()?;
        let mut index = None;
        let mut fraction = None;
        for i in 0..self.paths.len() {
            let (m, choices) = self.screen(i, &outputs)?;
            if m.key == req.key {
                ensure!(index.is_none() && m.mhz == req.from && m.reason.is_empty());
                index = Some(i);
                fraction = choices.get(&req.to).copied();
            }
        }
        let i = index.context("screen")?;
        let (n, d) = fraction.context("mode")?;
        let mut paths = self.paths.clone();
        let target = &mut paths[i].targetInfo;
        // An explicit target timing takes precedence over refreshRate. Leave
        // only this output's timing to Windows; retain every source mode.
        target.Anonymous.modeInfoIdx = u32::MAX;
        target.refreshRate = DISPLAYCONFIG_RATIONAL {
            Numerator: n,
            Denominator: d,
        };
        let cfg = Self {
            paths,
            modes: self.modes.clone(),
        };
        cfg.set(SDC_VALIDATE)?;
        Ok(cfg)
    }
}

fn same_topology(a: &[Layout], b: &[Layout], target_key: &str) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(x, y)| {
            if y.key == target_key {
                x.key == y.key
                    && x.position == y.position
                    && x.source == y.source
                    && x.target == y.target
            } else {
                x == y
            }
        })
}

fn can_revert(actual: &[Layout], expected: &[Layout]) -> bool {
    actual == expected
}

fn can_revert_trial(
    actual: &[Layout],
    expected: &[Layout],
    target_key: &str,
    applied: bool,
) -> bool {
    if can_revert(actual, expected) {
        return true;
    }
    // If the trial never reached `expected` (before any confirmation dialog was
    // shown, e.g. driver altered color depth, HDR, or fractional mHz during
    // mode set), still undo our own switch as long as display topology matches.
    !applied && same_topology(actual, expected, target_key)
}

pub(super) fn run(req: &Request) -> Result<bool> {
    ensure!(!crate::sandbox() && crate::single("RefreshWorker"));
    let old = Config::read()?;
    let before = old.layout()?;
    let mut expected = before.clone();
    expected
        .iter_mut()
        .find(|m| m.key == req.key)
        .context("target")?
        .rate = req.to;
    if req.from == req.to {
        ensure!(before == expected && Config::read()?.layout()? == expected);
        return Ok(true);
    }
    let candidate = old.candidate(req)?;
    ensure!(Config::read()?.layout()? == before);
    if !req.authorized() {
        return Ok(false);
    }
    candidate.set(SDC_APPLY)?;
    let check_read = || {
        for _ in 0..4 {
            if let Ok(v) = Config::read().and_then(|c| c.layout()) {
                return Ok(v);
            }
            std::thread::sleep(std::time::Duration::from_millis(120));
        }
        Config::read().and_then(|c| c.layout())
    };
    // Allow up to ~2.4 s for DSC/OLED/G-Sync monitors to finish link retraining,
    // returning immediately once the target layout is observed. Never return a
    // stale earlier reading if subsequent queries fail.
    let wait_match = |target: &[Layout]| -> Result<Vec<Layout>> {
        for _ in 0..20 {
            if let Ok(v) = Config::read().and_then(|c| c.layout())
                && v == target
            {
                return Ok(v);
            }
            std::thread::sleep(std::time::Duration::from_millis(120));
        }
        check_read()
    };
    let applied = wait_match(&expected).is_ok_and(|v| v == expected);
    if applied
        && (!req.trial || crate::safety::confirm("刷新率", hz(req.from), hz(req.to)))
        && check_read().is_ok_and(|v| v == expected)
    {
        return Ok(true);
    }
    let actual = check_read()?;
    if actual != before {
        ensure!(
            can_revert_trial(&actual, &expected, &req.key, applied),
            "layout changed"
        );
        old.set(SDC_VALIDATE)?;
        ensure!(
            can_revert_trial(&check_read()?, &expected, &req.key, applied),
            "layout changed before rollback"
        );
        old.set(SDC_APPLY)?;
        ensure!(wait_match(&before)? == before);
    }
    ensure!(applied);
    Ok(false)
}
