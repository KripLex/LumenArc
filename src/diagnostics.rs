//! Local, bounded measurements. Never record a window title, an input,
//! file names, the system user, application list or location.
use crate::{dir, ipc::View};
mod resources;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, Read, Write},
    path::Path,
};
use windows_sys::Win32::{
    Foundation::FILETIME,
    System::{ProcessStatus::*, Threading::*},
};

const INTERVAL: i64 = 300;
const LIMIT: u64 = 512 * 1024;
const FILES: [&str; 4] = [
    "host.previous.jsonl",
    "host.jsonl",
    "ui.previous.jsonl",
    "ui.jsonl",
];
#[derive(Default)]
pub struct Recorder {
    pub last: Option<i64>,
    pub latest: Option<Summary>,
    pub failed: bool,
    attempted: Option<i64>,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Event {
    #[default]
    Legacy,
    HostStart,
    HostExit,
    UiOpen,
    UiReady,
    UiClose,
    UiClosed,
    #[serde(rename = "ui_settled_120s")]
    UiSettled120s,
    #[serde(rename = "ui_settled_180s")]
    UiSettled180s,
    #[serde(rename = "ui_settled_300s")]
    UiSettled300s,
    PowerBefore,
    PowerAfter,
    Periodic,
    Enabled,
    ThemeBefore,
    ThemeAfter,
    ThemeFailed,
    ThemeSettled,
    #[serde(rename = "theme_settled_60s")]
    ThemeSettled60s,
    LocationBegin,
    LocationOk,
    LocationDenied,
    LocationFailed,
    LocationTimeout,
    LocationError,
    LocationCancelled,
    LocationSettled,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Summary {
    pub handles: u32,
    pub private_ws: Option<usize>,
    pub threads: Option<u32>,
    pub user: Option<u32>,
    pub gdi: Option<u32>,
}

#[derive(Serialize, Deserialize)]
pub struct Sample {
    #[serde(default)]
    event: Event,
    #[serde(default)]
    request: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    scan: Option<ScanInfo>,
    #[serde(default)]
    resources: Option<resources::Resources>,
    #[serde(default)]
    at_ms: Option<i64>,
    at: i64,
    pid: u32,
    created_100ns: u64,
    cpu_100ns: u64,
    handles: u32,
    private_ws: Option<usize>,
    commit: usize,
    total_ws: usize,
    page: u8,
    version: [u32; 3],
}
// Closed vocabulary keeps raw device names and window messages out of exports.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScanSource {
    Dashboard,
    ScanPower,
    Reconnect,
    Section,
    Safety,
    ScreenValidation,
    Restore,
    DeviceChange,
    DisplayChange,
    Topology,
    Resume,
    SupplyChange,
    SupplyDetected,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct ScanInfo {
    pub source: ScanSource,
    pub device_changes: u32,
    pub display_changes: u32,
}
impl ScanInfo {
    pub fn new(source: ScanSource) -> Self {
        Self {
            source,
            device_changes: 0,
            display_changes: 0,
        }
    }
    pub fn merge_counts(&mut self, other: Self) {
        self.device_changes = self.device_changes.saturating_add(other.device_changes);
        self.display_changes = self.display_changes.saturating_add(other.display_changes);
    }
}

fn ticks(t: FILETIME) -> u64 {
    (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime)
}
fn measure(page: u8, event: Event, request: Option<u64>) -> io::Result<Sample> {
    // SAFETY: Pseudo-handle for this process only. All buffers are owned
    // for the call and the extended memory structure carries its own size.
    unsafe {
        let h = GetCurrentProcess();
        let mut mem = PROCESS_MEMORY_COUNTERS_EX2 {
            cb: size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32,
            ..Default::default()
        };
        let mut start = FILETIME::default();
        let mut end = FILETIME::default();
        let mut kernel = FILETIME::default();
        let mut user = FILETIME::default();
        let mut handles = 0;
        if GetProcessTimes(h, &mut start, &mut end, &mut kernel, &mut user) == 0
            || GetProcessHandleCount(h, &mut handles) == 0
        {
            return Err(io::Error::last_os_error());
        }
        let (private_ws, commit, total_ws) =
            if K32GetProcessMemoryInfo(h, (&raw mut mem).cast(), mem.cb) != 0 {
                (
                    Some(mem.PrivateWorkingSetSize),
                    mem.PrivateUsage,
                    mem.WorkingSetSize,
                )
            } else {
                let mut legacy = PROCESS_MEMORY_COUNTERS_EX {
                    cb: size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
                    ..Default::default()
                };
                if K32GetProcessMemoryInfo(h, (&raw mut legacy).cast(), legacy.cb) == 0 {
                    return Err(io::Error::last_os_error());
                }
                (None, legacy.PrivateUsage, legacy.WorkingSetSize)
            };
        let at_ms = jiff::Timestamp::now().as_millisecond();
        Ok(Sample {
            at: at_ms.div_euclid(1000),
            at_ms: Some(at_ms),
            event,
            request,
            scan: None,
            pid: std::process::id(),
            created_100ns: ticks(start),
            cpu_100ns: ticks(kernel) + ticks(user),
            handles,
            private_ws,
            commit,
            total_ws,
            page,
            resources: Some(resources::inspect()),
            version: [
                env!("CARGO_PKG_VERSION_MAJOR"),
                env!("CARGO_PKG_VERSION_MINOR"),
                env!("CARGO_PKG_VERSION_PATCH"),
            ]
            .map(|s| s.parse().unwrap_or_default()),
        })
    }
}
static APPEND_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn append_locked(role: &str, data: &Sample) -> anyhow::Result<()> {
    let path = dir().join(format!("{role}.jsonl"));
    let mut bytes = serde_json::to_vec(data)?;
    bytes.push(b'\n');
    if path
        .metadata()
        .is_ok_and(|m| m.len().saturating_add(bytes.len() as u64) > LIMIT)
    {
        fs::rename(&path, dir().join(format!("{role}.previous.jsonl")))?;
    }
    fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(path)?
        .write_all(&bytes)?;
    Ok(())
}
fn append(role: &str, data: &Sample) -> anyhow::Result<()> {
    let _guard = APPEND_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    append_locked(role, data)
}
// The worker and the window destructor may race to record the first event.
// Keep the slot locked until the append completes so close cannot overtake it.
#[derive(Default)]
pub struct UiCapture {
    pub active: std::sync::atomic::AtomicBool,
    pending: std::sync::Mutex<Option<(u8, Event)>>,
}

impl UiCapture {
    pub fn new(page: u8, event: Event) -> Self {
        Self {
            active: true.into(),
            pending: std::sync::Mutex::new(Some((page, event))),
        }
    }

    fn take_initial<T>(&self, write: impl FnOnce(u8, Event) -> T) -> Option<T> {
        let mut pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        let (page, event) = pending.take()?;
        self.active
            .load(std::sync::atomic::Ordering::Acquire)
            .then(|| write(page, event))
    }

    pub fn initial(&self) -> Option<Sample> {
        self.take_initial(|page, event| capture_if_active("ui", page, event, &self.active))
            .flatten()
    }

    pub fn cancel(&self) {
        self.active
            .store(false, std::sync::atomic::Ordering::Release);
    }
}

pub fn capture_if_active(
    role: &str,
    page: u8,
    event: Event,
    active: &std::sync::atomic::AtomicBool,
) -> Option<Sample> {
    if !active.load(std::sync::atomic::Ordering::Acquire) {
        return None;
    }
    let sample = measure(page, event, None).ok()?;
    let _guard = APPEND_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if !active.load(std::sync::atomic::Ordering::Acquire) {
        return None;
    }
    append_locked(role, &sample).ok()?;
    Some(sample)
}

impl Recorder {
    pub fn mark_attempted(&mut self, now: i64) {
        self.attempted = Some(now);
    }
    pub fn apply_sample(&mut self, sample: Option<Sample>) {
        let ok = if let Some(s) = sample {
            self.last = Some(s.at);
            self.latest = Some(Summary {
                handles: s.handles,
                private_ws: s.private_ws,
                threads: s.resources.as_ref().and_then(|r| r.threads),
                user: s.resources.as_ref().map(|r| r.user),
                gdi: s.resources.as_ref().map(|r| r.gdi),
            });
            true
        } else {
            false
        };
        if !ok && !self.failed {
            crate::background::log("性能采样写入失败")
        }
        if ok && self.failed {
            crate::background::log("性能采样写入恢复")
        }
        self.failed = !ok;
    }
    pub fn event(&mut self, role: &str, page: u8, event: Event, request: Option<u64>) {
        self.record_event(role, page, event, request, None);
    }
    pub fn power_event(&mut self, event: Event, id: u64, info: ScanInfo) {
        self.record_event("host", 0, event, Some(id), Some(info));
    }
    fn record_event(
        &mut self,
        role: &str,
        page: u8,
        event: Event,
        request: Option<u64>,
        scan: Option<ScanInfo>,
    ) {
        let sample = measure(page, event, request).ok().and_then(|mut s| {
            s.scan = scan;
            append(role, &s).ok().map(|()| s)
        });
        self.apply_sample(sample);
    }
    pub fn start(&mut self, role: &str, now: i64, event: Event) {
        self.attempted = Some(now);
        self.event(role, 0, event, None)
    }
    pub fn record(&mut self, enabled: bool, now: i64, role: &str, page: u8) -> Option<i64> {
        if !enabled {
            self.attempted = None;
            self.failed = false;
            return None;
        }
        if let Some(t) = self.attempted
            && now >= t
            && now - t < INTERVAL
        {
            return Some(t + INTERVAL);
        }
        let event = if self.attempted.is_none() {
            Event::Enabled
        } else {
            Event::Periodic
        };
        self.attempted = Some(now);
        self.event(role, page, event, None);
        Some(now + INTERVAL)
    }
}
pub fn clear() -> io::Result<()> {
    for name in FILES {
        if let Err(e) = fs::remove_file(dir().join(name))
            && e.kind() != io::ErrorKind::NotFound
        {
            return Err(e);
        }
    }
    Ok(())
}
fn report_header(v: &View, connected: bool, ui_sample_error: bool) -> serde_json::Value {
    // Re-encode only typed fields. Never blindly include log text or configuration.
    serde_json::json!({
        "version":env!("CARGO_PKG_VERSION"),"at":jiff::Timestamp::now().as_second(),
        "connected":connected,"started":v.started,"modes":v.cfg.plans.map(|p|p.mode),
        "paused":v.state.paused,"high_contrast":v.high,"watching":v.watching,"tray":v.tray,
        "storage_error":v.storage_error,
        "sample_error":v.sample_error || ui_sample_error,
        "host_sample_error":v.sample_error,"ui_sample_error":ui_sample_error,
        "read_or_write_error":v.errors.each_ref().map(Option::is_some),
        "switched":v.state.switched,"conflict":v.conflict,"startup_matches":v.cfg.auto==v.startup,
        "time_unit":"Unix seconds UTC; created_100ns is FILETIME; cpu_100ns cumulative per process",
        "schema":2,"interval_seconds":INTERVAL,"sampling":v.cfg.sampling,
        "memory_unit":"bytes","pages":["overview","schedule","location","diagnostics","settings","power","brightness","standby","power_mode","peripherals"]
    })
}
pub fn report(v: &View, connected: bool, ui_sample_error: bool) -> anyhow::Result<Vec<u8>> {
    let mut data = report_header(v, connected, ui_sample_error);
    let mut omitted = 0;
    for name in FILES {
        let f = match fs::File::open(dir().join(name)) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            other => other?,
        };
        let mut bytes = Vec::new();
        f.take(LIMIT).read_to_end(&mut bytes)?;
        let mut rows = Vec::new();
        for line in bytes.split(|b| *b == b'\n').filter(|line| !line.is_empty()) {
            if let Ok(sample) = serde_json::from_slice::<Sample>(line) {
                rows.push(sample)
            } else {
                omitted += 1
            }
        }
        data[name] = serde_json::to_value(rows)?;
    }
    data["skipped_rows"] = omitted.into();
    Ok(serde_json::to_vec(&data)?)
}
pub fn read_config(path: &Path) -> anyhow::Result<crate::core::Config> {
    let file = fs::File::open(path)?;
    anyhow::ensure!(file.metadata()?.is_file());
    let mut text = String::new();
    file.take(65537).read_to_string(&mut text)?;
    anyhow::ensure!(text.len() <= 65536);
    let cfg = toml::from_str::<crate::core::Config>(text.trim_start_matches('\u{feff}'))?;
    anyhow::ensure!(cfg.valid());
    Ok(cfg)
}
pub fn export(path: &Path, bytes: &[u8]) -> io::Result<()> {
    // Avoid overwriting live files, links or previous exports.
    let mut f = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(path)?;
    f.write_all(bytes)?;
    f.sync_all()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ui_first_sample_runs_once_even_if_close_wins() {
        let capture = UiCapture::new(0, Event::UiOpen);
        assert_eq!(capture.take_initial(|_, e| e), Some(Event::UiOpen));
        assert_eq!(capture.take_initial(|_, e| e), None);
        let disabled = UiCapture::new(0, Event::UiOpen);
        disabled.cancel();
        assert_eq!(disabled.take_initial(|_, e| e), None);
    }

    #[test]
    fn ui_close_waits_for_in_flight_first_sample() {
        let capture = UiCapture::new(0, Event::UiOpen);
        let events = std::sync::Mutex::new(Vec::new());
        let (started, ready) = std::sync::mpsc::channel();
        std::thread::scope(|scope| {
            scope.spawn(|| {
                capture.take_initial(|_, event| {
                    started.send(()).unwrap();
                    assert!(capture.pending.try_lock().is_err());
                    events.lock().unwrap().push(event);
                });
            });
            ready.recv().unwrap();
            assert!(capture.take_initial(|_, _| unreachable!()).is_none());
            events.lock().unwrap().push(Event::UiClose);
        });
        assert_eq!(
            events.into_inner().unwrap(),
            [Event::UiOpen, Event::UiClose]
        );
    }

    #[test]
    fn report_preserves_both_sampling_errors_and_legacy_summary() {
        for host in [false, true] {
            for ui in [false, true] {
                let view = View {
                    sample_error: host,
                    ..View::default()
                };
                let header = report_header(&view, true, ui);
                assert_eq!(header["pages"][9], "peripherals");
                assert_eq!(header["pages"][5], "power");
                assert_eq!(header["host_sample_error"], host);
                assert_eq!(header["ui_sample_error"], ui);
                assert_eq!(header["sample_error"], host || ui);
            }
        }
    }
    #[test]
    fn old_samples_remain_readable_without_inventing_resource_counts() {
        let line = r#"{"at":11,"pid":22,"created_100ns":33,"cpu_100ns":44,"handles":55,"private_ws":66,"commit":77,"total_ws":88,"page":0,"version":[0,6,1],"extra":"not-for-export"}"#;
        let row: Sample = serde_json::from_str(line).unwrap();
        assert_eq!(row.event, Event::Legacy);
        assert!(row.resources.is_none());
        assert!(
            !serde_json::to_string(&row)
                .unwrap()
                .contains("not-for-export")
        );
    }
    #[test]
    fn resource_snapshot_contains_counts_only() {
        let row = measure(0, Event::LocationBegin, Some(3)).unwrap();
        assert!(row.handles > 0);
        let value = serde_json::to_value(row).unwrap();
        assert_eq!(value["event"], "location_begin");
        assert_eq!(value["request"], 3);
        let details = &value["resources"];
        assert!(details["threads"].as_u64().is_some_and(|n| n > 0));
        let kinds = details["kinds"].as_object().unwrap();
        assert_eq!(kinds.len(), 7);
        assert!(kinds.values().all(|n| n.is_u64()));
    }
    #[test]
    fn events_do_not_postpone_regular_measurements() {
        let mut recorder = Recorder {
            attempted: Some(100),
            last: Some(392),
            ..Default::default()
        };
        assert_eq!(recorder.record(true, 395, "host", 0), Some(400));
        assert_eq!(recorder.record(false, 399, "host", 0), None);
        assert_eq!(recorder.attempted, None);
    }
}
