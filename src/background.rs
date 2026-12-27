use crate::activity::{Change, Journal, Source, Target};
use crate::diagnostics::{Event, ScanInfo, ScanSource};
use crate::location::{Job, Outcome};
use crate::startup::startup;
use crate::{core::*, ipc::*, native::*, *};
use anyhow::{Result, ensure};
use jiff::{Timestamp, ZonedDateTime};
use std::{
    fs,
    io::Write,
    sync::mpsc::*,
    time::{Duration, Instant},
};
const LOG_LIMIT: u64 = 512 * 1024;
const CURRENT_LOG: &str = "lumenarc.log";
const PREVIOUS_LOG: &str = "previous.log";

pub(crate) fn runtime_logs(folder: &std::path::Path) -> Result<Vec<u8>> {
    use std::io::{ErrorKind, Read};

    let mut bytes = Vec::new();
    for name in [PREVIOUS_LOG, CURRENT_LOG] {
        let file = match fs::File::open(folder.join(name)) {
            Ok(file) => file,
            Err(e) if e.kind() == ErrorKind::NotFound => continue,
            Err(e) => return Err(e.into()),
        };
        // Allow a final line beyond the rotation threshold, but bound memory
        // if rotation failed or the file was replaced.
        let limit = LOG_LIMIT * 2;
        ensure!(file.metadata()?.is_file());
        let count = file.take(limit + 1).read_to_end(&mut bytes)?;
        ensure!(count as u64 <= limit);
        if !bytes.is_empty() && !bytes.ends_with(b"\n") {
            bytes.push(b'\n');
        }
    }
    ensure!(!bytes.is_empty());
    Ok(bytes)
}

#[test]
fn log_export_handles_missing_rotated_and_oversized_files() {
    let folder = std::env::temp_dir().join(format!(
        "lumenarc-logs-{}-{}",
        std::process::id(),
        Timestamp::now().as_nanosecond()
    ));
    fs::create_dir(&folder).unwrap();
    let current = folder.join(CURRENT_LOG);
    let previous = folder.join(PREVIOUS_LOG);
    assert!(runtime_logs(&folder).is_err());
    fs::write(&current, b"new\n").unwrap();
    assert_eq!(runtime_logs(&folder).unwrap(), b"new\n");
    fs::write(&previous, b"old").unwrap();
    assert_eq!(runtime_logs(&folder).unwrap(), b"old\nnew\n");
    assert!(crate::diagnostics::export(&current, b"overwrite").is_err());
    assert_eq!(fs::read(&current).unwrap(), b"new\n");
    fs::remove_file(&current).unwrap();
    assert_eq!(runtime_logs(&folder).unwrap(), b"old\n");
    fs::File::create(&previous)
        .unwrap()
        .set_len(LOG_LIMIT * 2 + 1)
        .unwrap();
    assert!(runtime_logs(&folder).is_err());
    fs::remove_file(previous).unwrap();
    fs::remove_dir(folder).unwrap();
}

#[test]
fn locked_log_rotation_preserves_recent_complete_lines() {
    use std::os::windows::fs::OpenOptionsExt;
    let folder = std::env::temp_dir().join(format!(
        "lumenarc-rotation-{}-{}",
        std::process::id(),
        Timestamp::now().as_nanosecond()
    ));
    fs::create_dir(&folder).unwrap();
    let current = folder.join(CURRENT_LOG);
    let previous = folder.join(PREVIOUS_LOG);
    let lock = |p: &std::path::Path| {
        fs::OpenOptions::new()
            .read(true)
            .share_mode(3)
            .open(p)
            .unwrap()
    };
    fs::write(&previous, b"previous\n").unwrap();
    let old = "近期记录\n".repeat((LOG_LIMIT * 2 / 13) as usize);
    fs::write(&current, &old).unwrap();
    let previous_guard = lock(&previous);
    let current_guard = lock(&current);
    let line = b"new log message\n";
    assert!(append_log(&folder, line).is_err());
    assert_eq!(fs::read(&current).unwrap(), old.as_bytes());
    drop(current_guard);
    append_log(&folder, line).unwrap();
    let data = fs::read_to_string(&current).unwrap();
    let retained = data.strip_suffix("new log message\n").unwrap();
    assert!(retained.len() > LOG_LIMIT as usize - 14);
    assert!(retained.lines().all(|s| s == "近期记录"));
    assert!(runtime_logs(&folder).unwrap().starts_with(b"previous\n"));
    drop(previous_guard);
    fs::remove_file(previous).unwrap();
    fs::remove_file(current).unwrap();
    fs::remove_dir(folder).unwrap();
}

pub fn log(m: &str) {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let line = format!(
        "{} [{} pid={}] {m}\n",
        ZonedDateTime::now().strftime("%Y-%m-%d %H:%M:%S%.f %:z"),
        env!("CARGO_PKG_VERSION"),
        std::process::id()
    );
    // The host and UI share the log. Serialize the entire read/replace/append
    // operation across processes, including the fallback when rotation fails.
    for _ in 0..20 {
        if let Some(_writer) = crate::instance_lock("RuntimeLog") {
            let _ = append_log(&dir(), line.as_bytes());
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn append_log(folder: &std::path::Path, line: &[u8]) -> Result<()> {
    use std::io::{Read, Seek, SeekFrom};
    ensure!(line.len() as u64 <= LOG_LIMIT);
    let path = folder.join(CURRENT_LOG);
    if let Ok(meta) = path.metadata()
        && meta.len() > LOG_LIMIT
        && fs::rename(&path, folder.join(PREVIOUS_LOG)).is_err()
        && meta.len().saturating_add(line.len() as u64) > LOG_LIMIT * 2
    {
        // Read one extra byte to distinguish a complete first line from a suffix.
        let mut file = fs::File::open(&path)?;
        file.seek(SeekFrom::End(-(LOG_LIMIT as i64) - 1))?;
        let mut tail = Vec::new();
        file.take(LOG_LIMIT + 1).read_to_end(&mut tail)?;
        let start = tail
            .iter()
            .position(|&b| b == b'\n')
            .filter(|&i| i + 1 < tail.len())
            .ok_or_else(|| anyhow::anyhow!("no complete log line"))?;
        tail.extend_from_slice(line);
        // If the replacement is blocked, leave the current log untouched.
        return save_path(&path, &tail[start + 1..]);
    }
    fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?
        .write_all(line)?;
    Ok(())
}

pub(crate) fn save(n: &str, b: &[u8]) -> Result<()> {
    if sandbox() {
        let stem = std::path::Path::new(n)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or(n);
        ensure!(
            !dir().join(format!("mock-fail-save-{stem}")).is_dir(),
            "模拟保存失败"
        );
    }
    if n == "state.json" {
        ensure!(b.len() <= 65536);
    }
    save_path(&dir().join(n), b)
}

fn save_path(p: &std::path::Path, b: &[u8]) -> Result<()> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let parent = p.parent().unwrap_or_else(|| std::path::Path::new("."));
    let base = p.file_name().and_then(|s| s.to_str()).unwrap_or("file");
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let stamp = Timestamp::now().as_nanosecond();
    let tmp = parent.join(format!(".{base}.{}.{stamp}.{seq}.tmp", std::process::id()));
    let result = (|| -> Result<()> {
        let mut f = fs::File::create_new(&tmp)?;
        f.write_all(b)?;
        f.sync_all()?;
        drop(f);
        let mut renamed = fs::rename(&tmp, p);
        for _ in 0..5 {
            let Err(err) = &renamed else {
                break;
            };
            let transient = err.kind() == std::io::ErrorKind::PermissionDenied
                || matches!(err.raw_os_error(), Some(5 | 32 | 33));
            if !transient {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
            renamed = fs::rename(&tmp, p);
        }
        renamed?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}
// Local metadata stays out of portable backups and incoming Save commands.
// Files from before versioning agree at revision zero.
#[derive(Default, serde::Serialize, serde::Deserialize)]
struct StoredConfig {
    #[serde(default)]
    plan_revisions: [u32; 2],
    #[serde(default)]
    screen_versions: power::ScreenVersions,
    #[serde(flatten)]
    cfg: Config,
}
fn config(c: &Config, plan_revisions: [u32; 2], versions: &power::ScreenVersions) -> Result<()> {
    let stored = StoredConfig {
        cfg: c.clone(),
        plan_revisions,
        screen_versions: versions.clone(),
    };
    save("config.toml", toml::to_string_pretty(&stored)?.as_bytes())
}

// A restore can itself be importing before-import.toml. Never replace that
// file until the new configuration is durable. Keep the staged copy if the
// final rename fails, including when the destination is locked by a reader.
fn import_config(
    old: &Config,
    new: &Config,
    revisions: [u32; 2],
    versions: &power::ScreenVersions,
) -> Result<Option<String>> {
    let name = format!(
        "before-import-{}-{}.toml",
        std::process::id(),
        jiff::Timestamp::now().as_microsecond()
    );
    let path = dir().join(&name);
    let bytes = toml::to_string_pretty(old)?;
    let mut staged = fs::File::create_new(&path)?;
    let written = staged
        .write_all(bytes.as_bytes())
        .and_then(|_| staged.sync_all());
    drop(staged);
    if let Err(err) = written
        .map_err(anyhow::Error::from)
        .and_then(|_| config(new, revisions, versions))
    {
        let _ = fs::remove_file(path);
        return Err(err);
    }
    if fs::rename(path, dir().join("before-import.toml")).is_err() {
        log("配置已导入，未能替换正式备份，已保留独立备份");
        return Ok(Some(name));
    }
    Ok(None)
}
fn load<T: Default>(
    name: &str,
    bad: &mut bool,
    read_only: &mut bool,
    parse: impl FnOnce(&str) -> Option<T>,
) -> T {
    let p = dir().join(name);
    // Older releases repeated startup IDs in every timeout observation.
    // Allow a bounded migration read, without widening the config limit.
    let limit = if name == "state.json" { 131072 } else { 65536 };
    let data = match fs::File::open(&p).and_then(|f| {
        use std::io::Read;
        let mut data = Vec::new();
        f.take(limit + 1).read_to_end(&mut data)?;
        Ok(data)
    }) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return T::default(),
        Err(_) => {
            *bad = true;
            *read_only = true;
            return T::default();
        }
    };
    if data.len() <= limit as usize
        && let Some(v) = std::str::from_utf8(&data).ok().and_then(parse)
    {
        return v;
    }
    *bad = true;
    // Preserve the pause across a crash between quarantine and saving state.
    if save("recovery.pause", b"1").is_err() {
        *read_only = true;
        return T::default();
    }
    if fs::rename(
        &p,
        p.with_extension(format!(
            "broken-{}",
            jiff::Timestamp::now().as_millisecond()
        )),
    )
    .is_err()
    {
        *read_only = true;
    }
    T::default()
}
// Only topology notifications wait. An uninterrupted stream still gets
// a fresh snapshot every three seconds, even with a busy command queue.
struct HardwareBurst {
    first: Instant,
    last: Instant,
    scan: ScanInfo,
}
impl HardwareBurst {
    fn push(pending: &mut Option<Self>, source: ScanSource, now: Instant) {
        let burst = pending.get_or_insert_with(|| Self {
            first: now,
            last: now,
            scan: ScanInfo::new(source),
        });
        burst.last = now;
        if source != burst.scan.source {
            burst.scan.source = ScanSource::Topology;
        }
        let count = if source == ScanSource::DisplayChange {
            &mut burst.scan.display_changes
        } else {
            &mut burst.scan.device_changes
        };
        *count = count.saturating_add(1);
    }

    fn remaining(&self, now: Instant) -> Duration {
        let due = (self.last + Duration::from_millis(750)).min(self.first + Duration::from_secs(3));
        due.saturating_duration_since(now)
    }
}

#[test]
fn hardware_burst_waits_for_quiet_but_never_beyond_three_seconds() {
    let start = Instant::now();
    let mut pending = None;
    HardwareBurst::push(&mut pending, ScanSource::DeviceChange, start);
    let later = start + Duration::from_millis(700);
    HardwareBurst::push(&mut pending, ScanSource::DisplayChange, later);
    let burst = pending.as_ref().unwrap();
    assert_eq!(burst.remaining(later), Duration::from_millis(750));
    assert_eq!(burst.scan.source, ScanSource::Topology);
    for ms in [1400, 2100, 2800] {
        HardwareBurst::push(
            &mut pending,
            ScanSource::DeviceChange,
            start + Duration::from_millis(ms),
        );
    }
    let burst = pending.unwrap();
    assert_eq!(
        burst.remaining(start + Duration::from_millis(2800)),
        Duration::from_millis(200)
    );
    assert!(burst.remaining(start + Duration::from_secs(3)).is_zero());
    assert_eq!(
        (burst.scan.device_changes, burst.scan.display_changes),
        (4, 1)
    );
}

const UI_STAGES: [(u64, Event); 3] = [
    (120, Event::UiSettled120s),
    (180, Event::UiSettled180s),
    (300, Event::UiSettled300s),
];

pub fn run(rx: Receiver<Message>, tx: Tx, hwnd: usize) {
    let mut bad = false;
    let mut read_only = false;
    let StoredConfig {
        mut cfg,
        mut plan_revisions,
        mut screen_versions,
    } = load("config.toml", &mut bad, &mut read_only, |s| {
        toml::from_str::<StoredConfig>(s)
            .ok()
            .filter(|c| c.cfg.valid() && c.screen_versions.valid(&c.cfg.power))
    });
    let config_bad = bad;
    let mut state = load("state.json", &mut bad, &mut read_only, |s| {
        serde_json::from_str::<State>(s).ok().filter(|s| {
            s.status.len() <= 1024
                && s.switched
                    .iter()
                    .flatten()
                    .all(|v| Timestamp::from_second(v.1).is_ok())
                && s.cache
                    .is_none_or(|v| valid(v.0) && Timestamp::from_second(v.1).is_ok())
                && s.holds
                    .iter()
                    .flatten()
                    .all(|v| Timestamp::from_second(v.1).is_ok())
                && s.hold_since
                    .iter()
                    .flatten()
                    .all(|&v| Timestamp::from_second(v).is_ok())
                && Timestamp::from_second(s.attempt).is_ok()
        })
    });
    if bad {
        // A corrupt state file must not silently destroy the user's valid plan.
        if !config_bad && dir().join("config.toml").exists() {
            let backup = dir().join(format!(
                "config.backup-{}",
                jiff::Timestamp::now().as_millisecond()
            ));
            if fs::copy(dir().join("config.toml"), backup).is_err() {
                log("无法备份计划，已停止自动执行");
                read_only = true;
            }
        }
        // A damaged runtime snapshot must not silently opt a user back in
        // to sampling or change their launch and display preferences.
        cfg.plans = Config::default().plans;
        cfg.power.enabled = [false; 3];
        if config_bad {
            cfg.sampling = false;
        }
        state = State::default()
    }
    let recovery = dir().join("recovery.pause");
    let mut recovering = bad || recovery.try_exists().unwrap_or(true);
    if recovering {
        state.paused = true;
    }
    let mut msg = if recovering {
        "配置或状态异常，已暂停全部自动计划，请核对后恢复".to_string()
    } else {
        String::new()
    };
    let mut config_pending = false;
    if read_only {
        msg = "文件无法读取或备份，已回退手动。请检查权限后重启".into()
    } else if (bad || !dir().join("config.toml").exists())
        && config(&cfg, plan_revisions, &screen_versions).is_err()
    {
        config_pending = true;
        msg = "配置保存失败".into()
    }
    let started = jiff::Timestamp::now().as_second();
    let mut retry = [None; 2];
    let mut state_failed = false;
    let mut samples = diagnostics::Recorder::default();
    let mut startup_ok = startup(None, cfg.auto && !read_only).unwrap_or_else(|_| {
        log("登录启动项核对失败，请在设置中检查自启路径");
        if msg.is_empty() {
            msg = "请在设置中检查登录启动项".into();
        }
        false
    });
    let mut generation = 0u64;
    let mut job: Option<Job> = None;
    let mut settle = None;
    let mut theme_sequence = 0u64;
    // Both deadlines are relative to dispatch, not to the previous sample.
    let mut theme_settle = None;
    let mut ui_settle = None;
    let mut ui_request = 0_u64;
    let mut dashboard_scan = None;
    let mut hardware: Option<HardwareBurst> = None;
    const DASHBOARD_TTL: Duration = Duration::from_secs(60);
    let mut errors: [Option<String>; 2] = [None, None];
    let mut journal = Journal::load();
    let mut observed = [None; 2];
    TRAY_PAUSED.store(state.paused, std::sync::atomic::Ordering::Relaxed);
    let mut section = 1;
    let mut actual = [true; 2];
    let mut prev = (!recovering && dir().join("state.json").is_file()).then(|| state.clone());
    state.power.compact();
    // Reconcile older snapshots left with a stale manual-source label.
    if cfg.manual.is_some() || state.status == "已使用手动位置" {
        state.stop_location(cfg.manual.is_some());
    }
    if state.plan_revisions != plan_revisions {
        log("计划版本已变化，已重置对应项的运行状态");
        state.bind_plans(plan_revisions);
    }
    // Distinguish a restarted host even when both have only published one view.
    let mut revision = (i64::from(std::process::id()) << 32) as isize;
    let mut config_revision = revision as u64;
    let mut last_signals = None;
    let mut transparency = shell::transparency_enabled();
    let mut zone = None;
    let mut wait = Duration::ZERO;
    let mut initial = true;
    let mut receipt = None;
    let mut power_worker = power::Worker::new(tx.clone(), state.power.clone());
    power_worker.set_sampling(cfg.sampling);
    let mut power = power::Report::default();
    let mut power_page = 0u64;
    let mut power_due = 0;
    let mut power_event: Option<i64> = None;
    let mut scanned = false;
    // A removal is committed only after the worker has rechecked the devices.
    // Keep the original reply so the caller receives just one save receipt.
    struct Removal {
        request: u64,
        invalidated: bool,
        generation: u64,
        base: Config,
        proposed: Config,
        reply: Option<Reply>,
    }
    let mut removal: Option<Removal> = None;
    let mut rate_save: Option<(crate::refresh::Action, Option<Reply>)> = None;
    let mut updates = crate::updates::Updates::load();
    let mut safety = crate::safety::Settings::load();
    let mut adapters = peripherals::adapters::Manager::new(tx.clone());
    let mut display = crate::refresh::Manager::new(tx.clone(), read_only);
    log("后台启动");
    if cfg.sampling {
        samples.start("host", started, Event::HostStart)
    }
    loop {
        let due = hardware
            .as_ref()
            .is_some_and(|burst| burst.remaining(Instant::now()).is_zero());
        let (cmd, mut reply) = if due {
            (Cmd::PowerChange(true, None), None)
        } else {
            match rx.recv_timeout(wait) {
                Ok(x) => x,
                Err(RecvTimeoutError::Timeout) => (Cmd::Recheck, None),
                _ => break,
            }
        };
        let cmd = if let Cmd::HardwareChange(source) = cmd {
            HardwareBurst::push(&mut hardware, source, Instant::now());
            display.topology_changed();
            dashboard_scan = None;
            if let Some(pending) = &mut removal {
                pending.invalidated = true;
            }
            Cmd::Get
        } else {
            cmd
        };
        if sandbox()
            && matches!(
                cmd,
                Cmd::Save(_) | Cmd::SaveChecked(..) | Cmd::Import(_) | Cmd::Quit
            )
            && dir().join("mock-slow-command").exists()
        {
            std::thread::sleep(Duration::from_millis(2400));
        }
        let now = ZonedDateTime::now();
        let t = now.timestamp().as_second();
        let mut manual = [None; 2];
        // An unrelated theme or diagnostics timer must not probe the monitors.
        if matches!(
            cmd,
            Cmd::PowerChange(true, _) | Cmd::RefreshPeripherals | Cmd::ShowSection(4)
        ) {
            adapters.refresh()
        }
        if !due && matches!(cmd, Cmd::PowerChange(true, _)) {
            display.wake()
        }
        if matches!(cmd, Cmd::PowerChange(..) | Cmd::ClockChanged) {
            dashboard_scan = None;
        }
        if matches!(cmd, Cmd::OpenDashboard) {
            ui_settle = None;
        }
        let refresh_power = matches!(cmd, Cmd::Tick | Cmd::ClockChanged | Cmd::PowerChange(..));
        if matches!(cmd, Cmd::Tick | Cmd::PowerChange(..))
            && let Some(pending) = &mut removal
        {
            pending.invalidated = true;
        }
        if matches!(cmd, Cmd::Tick | Cmd::Recheck) {
            transparency = shell::transparency_enabled();
        }
        let mut power_action = power::Action::Update;
        let mut refresh = false;
        if !matches!(
            cmd,
            Cmd::Get
                | Cmd::UiClosed
                | Cmd::OpenDashboard
                | Cmd::EnsurePowerScan
                | Cmd::Show
                | Cmd::Tick
                | Cmd::ClockChanged
                | Cmd::Recheck
                | Cmd::PowerChange(..)
                | Cmd::RefreshEvent(..)
                | Cmd::UpdateResult(_)
                | Cmd::AdapterEvent(_)
                | Cmd::PowerResult(..)
                | Cmd::VerifiedScreens(_)
                | Cmd::Found(..)
        ) {
            msg.clear()
        }
        let cmd = match cmd {
            Cmd::SaveChecked(_, _, base) if base != config_revision => {
                msg = "配置已变化，请核对草稿后重新保存".into();
                Cmd::Get
            }
            Cmd::SaveChecked(c, Some(generation), _) => Cmd::SaveScreens(c, generation),
            Cmd::SaveChecked(c, None, _) => Cmd::Save(c),
            other => other,
        };
        let update_request = matches!(cmd, Cmd::UpdateExit(_));
        let cmd = if let Cmd::UpdateExit(ref path) = cmd {
            use crate::updates::install;
            if journal.pending() && !read_only {
                journal.flush();
            }
            let same_exe = std::env::current_exe().ok().is_some_and(|me| {
                me == *path
                    || fs::canonicalize(&me)
                        .ok()
                        .zip(fs::canonicalize(path).ok())
                        .is_some_and(|(a, b)| a == b)
            });
            if journal.pending() {
                msg = "自动化记录尚未保存，无法更新".into();
                Cmd::Get
            } else if !install::active("Updater")
                || !same_exe
                || read_only
                || config_pending
                || state_failed
                || display.view.storage_error
                || adapters.storage_error()
            {
                msg = "无法安全退出更新".into();
                Cmd::Get
            } else if removal.is_some()
                || job.is_some()
                || display.view.busy
                || adapters.busy()
                || !power_worker.idle()
            {
                msg = install::BUSY.into();
                Cmd::Get
            } else {
                Cmd::Quit
            }
        } else {
            cmd
        };
        let cmd = if matches!(cmd, Cmd::Quit) && rate_save.is_some() {
            msg = crate::ipc::RATE_SAVE_BUSY.into();
            Cmd::Get
        } else if matches!(cmd, Cmd::Quit) && adapters.writing() {
            msg = "外部设备写入中，请稍后退出".into();
            Cmd::Get
        } else if matches!(cmd, Cmd::Quit) && !adapters.allow_exit() {
            msg = crate::ipc::RESTRICTION_BUSY.into();
            Cmd::Get
        } else {
            cmd
        };
        let quit = matches!(cmd, Cmd::Quit | Cmd::ForceQuit);
        let invalidate = !matches!(
            cmd,
            Cmd::Get
                | Cmd::UiClosed
                | Cmd::Show
                | Cmd::Quit
                | Cmd::ForceQuit
                | Cmd::Tick
                | Cmd::Recheck
                | Cmd::PowerChange(..)
        );
        let request_geo = matches!(cmd, Cmd::Locate);
        let importing = matches!(cmd, Cmd::Import(_));
        let mut scan = ScanInfo::new(match cmd {
            Cmd::OpenDashboard => ScanSource::Dashboard,
            Cmd::ScanPower => ScanSource::ScanPower,
            Cmd::EnsurePowerScan => ScanSource::Reconnect,
            Cmd::ShowPower | Cmd::ShowSection(_) => ScanSource::Section,
            Cmd::ReviewSafety | Cmd::Safety(_) => ScanSource::Safety,
            Cmd::SaveScreens(..) | Cmd::VerifiedScreens(_) => ScanSource::ScreenValidation,
            Cmd::RestorePower(_) | Cmd::RestoreChecked(..) => ScanSource::Restore,
            Cmd::PowerChange(true, _) => ScanSource::Resume,
            Cmd::PowerChange(false, _) => ScanSource::SupplyChange,
            _ => ScanSource::SupplyDetected,
        });
        let stale_message = "显示器列表已变化，请重新检测并核对屏幕配置后保存";
        let cmd = match cmd {
            Cmd::UiClosed => {
                if cfg.sampling {
                    ui_request = ui_request.wrapping_add(1);
                    samples.event("host", 0, Event::UiClosed, Some(ui_request));
                    ui_settle = Some((Instant::now(), ui_request, 0usize));
                }
                Cmd::Get
            }
            Cmd::PowerResult(result, _activity) => {
                power = result.0;
                for change in power.changes.drain(..) {
                    journal.push(change)
                }
                state.power = result.1;
                power_event = power.next.iter().flatten().copied().min();
                Cmd::Get
            }
            Cmd::VerifiedScreens(check) => {
                if let Some(pending) = removal.take_if(|p| p.request == check.scan_request) {
                    reply = pending.reply;
                    let source = power::supply();
                    if !pending.invalidated
                        && pending.base == cfg
                        && pending.request == power_worker.scan_request
                        && pending.generation == power.discovery
                        && check.same_devices(&power)
                        && source == power.ac
                        && source == check.ac
                        && cfg.power.screens.keys().all(|id| {
                            pending.proposed.power.screens.contains_key(id) || check.offline(id)
                        })
                    {
                        Cmd::Save(pending.proposed)
                    } else {
                        msg = stale_message.into();
                        power_action = power::Action::refresh(
                            true,
                            if check.ac != power.ac {
                                check.ac
                            } else {
                                source
                            },
                        );
                        Cmd::Get
                    }
                } else {
                    Cmd::Get
                }
            }
            Cmd::SaveScreens(c, generation) => {
                let mut removed = cfg
                    .power
                    .screens
                    .keys()
                    .filter(|id| !c.power.screens.contains_key(*id))
                    .peekable();
                let deleting = removed.peek().is_some();
                let source = if deleting { power::supply() } else { power.ac };
                if hardware.is_some()
                    || !power.screens_scanned
                    || removal.is_some()
                    || power.scan_request != power_worker.scan_request
                    || generation != power.discovery
                    || source != power.ac
                    || removed.any(|id| !power.offline(id))
                {
                    msg = stale_message.into();
                    power_action = if source != power.ac {
                        scanned = true;
                        power::Action::refresh(true, source)
                    } else {
                        power::Action::Scan
                    };
                    Cmd::Get
                } else if deleting {
                    removal = Some(Removal {
                        request: power_worker.scan_request,
                        invalidated: false,
                        generation,
                        base: cfg.clone(),
                        proposed: c,
                        reply: reply.take(),
                    });
                    power_action = power::Action::VerifyRemoval;
                    Cmd::Get
                } else {
                    Cmd::Save(c)
                }
            }
            other => other,
        };
        let cmd = if request_geo {
            let mut automatic = cfg.clone();
            automatic.manual = None;
            Cmd::Save(automatic)
        } else {
            cmd
        };
        let expected = match &cmd {
            Cmd::RestoreChecked(_, revision) => Some(*revision),
            _ => None,
        };
        match cmd {
            Cmd::Display(a) if display.begin_save(&a) => {
                rate_save = Some((a, reply.take()));
            }
            Cmd::Display(a) => msg = display.action(a, &now, cfg.pos(&state)).into(),
            Cmd::RefreshEvent(e) => {
                let saving = rate_save.take().map(|(a, pending)| {
                    reply = pending;
                    (display.save_matches(&a, &e), a)
                });
                display.event(e, &mut journal, t);
                if let Some((valid, action)) = saving {
                    msg = if valid {
                        display.action(action, &now, cfg.pos(&state))
                    } else {
                        "显示模式已变化或无法核对，请重新检测"
                    }
                    .into();
                }
            }
            Cmd::AutoUpdate(enabled) => {
                if read_only || !updates.toggle(enabled) {
                    msg = "自动检查更新设置保存失败".into();
                }
            }
            Cmd::CheckUpdate => updates.start(&tx),
            Cmd::UpdateResult(tag) => updates.finish(tag, t, read_only),
            Cmd::AdapterEvent(event) => adapters.event(event, t),
            Cmd::Adapter(hash, action) => {
                if read_only {
                    msg = "配置只读".into()
                } else {
                    msg = adapters
                        .change(&hash, action)
                        .map(str::to_owned)
                        .unwrap_or_else(|e| e.to_string())
                }
            }
            Cmd::Peripheral(i, c) => {
                msg = if read_only {
                    "配置只读".into()
                } else {
                    adapters.engine.change(i, c).into()
                }
            }
            Cmd::RefreshPeripherals => msg = "已请求刷新设备".into(),
            Cmd::Check => match startup(None, false) {
                Ok(active) => startup_ok = active,
                Err(_) => msg = "无法读取登录启动项".into(),
            },
            Cmd::RepairStartup if read_only => msg = "请先检查配置文件权限后重启".into(),
            Cmd::RepairStartup => match startup(Some(cfg.auto), false) {
                Ok(active) => {
                    startup_ok = active;
                    msg = "已修复登录启动项".into();
                }
                Err(_) => msg = "修复失败，请检查自启路径和权限".into(),
            },
            Cmd::Show => show(),
            Cmd::ReviewSafety => {
                display.action(crate::refresh::Action::Scan, &now, cfg.pos(&state));
                power_action = power::Action::Scan;
            }
            Cmd::Safety(settings) => {
                if !read_only && settings.save() {
                    safety = settings;
                    power_action = power::Action::Scan;
                    msg = "调节安全设置已保存".into()
                } else {
                    msg = "安全设置无效或无法保存".into()
                }
            }
            Cmd::TestLow(ref id, discovery, _) | Cmd::ForgetLow(ref id, discovery) => {
                if let Some(rank) = power.screen_rank(id)
                    && !read_only
                    && !power.pending[0]
                    && hardware.is_none()
                    && power.discovery == discovery
                    && !power.incomplete
                {
                    match cmd {
                        Cmd::TestLow(_, _, pct) if pct <= crate::safety::LOW => {
                            power_action = power::Action::TestLow(rank, discovery, pct)
                        }
                        Cmd::ForgetLow(..) => {
                            power_action = power::Action::ForgetLow(rank, discovery)
                        }
                        _ => msg = "亮度超出试用范围".into(),
                    }
                } else {
                    msg = "请重新检测并核对屏幕".into()
                }
            }
            Cmd::StepBrightness(id, discovery, increase) => {
                if let Some(rank) = power.screen_rank(&id)
                    && !read_only
                    && !power.pending[0]
                    && hardware.is_none()
                    && power.discovery == discovery
                    && !power.incomplete
                {
                    power_action = power::Action::StepBrightness(rank, discovery, increase)
                } else {
                    msg = "无法调整亮度，请重新检测并核对屏幕".into()
                }
            }
            Cmd::ShowPower | Cmd::ShowSection(0..=UPDATE_SECTION) => {
                section = if let Cmd::ShowSection(n) = cmd { n } else { 1 };
                power_page = power_page
                    .saturating_add(1)
                    .max(now.timestamp().as_millisecond().max(1) as u64);
                if section == UPDATE_SECTION {
                    updates.start(&tx);
                } else if section != 4 {
                    power_action = power::Action::Scan;
                }
                show()
            }
            // Count from dispatch, so repeated opens also share in-flight scans.
            Cmd::OpenDashboard
                if dashboard_scan
                    .is_some_and(|at: std::time::Instant| at.elapsed() < DASHBOARD_TTL) => {}
            Cmd::OpenDashboard | Cmd::ScanPower => {
                dashboard_scan = Some(std::time::Instant::now());
                power_action = power::Action::Scan;
                display.action(crate::refresh::Action::Scan, &now, cfg.pos(&state));
                adapters.refresh();
            }
            Cmd::EnsurePowerScan if !scanned => power_action = power::Action::Scan,
            Cmd::PowerChange(discover, source) => {
                if let Some(ac) = source {
                    display.observe_supply(ac);
                }
                let supply_change = source.is_some() && source != power.ac;
                power_action =
                    power::Action::refresh(scanned && (discover || supply_change), source)
            }
            Cmd::RestorePower(g) | Cmd::RestoreChecked(g, _) if g < 3 => {
                if expected.is_some_and(|rev| rev != power.revision[g]) {
                    msg = "恢复清单已变化，请重新检测并确认".into();
                    power_action = power::Action::Scan;
                } else if expected.is_some_and(|rev| !power_worker.can_restore(g, rev)) {
                    msg = "暂时无法核实恢复清单，计划未更改，请等待检测完成后重新确认".into();
                    power_action = power::Action::Scan;
                } else {
                    let mut updated = cfg.clone();
                    updated.power.enabled[g] = false;
                    let versions = screen_versions
                        .updated(&cfg.power, &updated.power)
                        .unwrap_or_else(|_| screen_versions.clone());
                    if read_only || config(&updated, plan_revisions, &versions).is_err() {
                        msg = "停用失败，未执行恢复".into();
                    } else {
                        config_revision = config_revision.wrapping_add(1);
                        cfg = updated;
                        screen_versions = versions;
                        if power::begin_restore(g, expected.is_some()).is_ok() {
                            power.status[g] = vec!["正在恢复原始设置…".into()];
                            power_action = power::Action::Restore(g, expected);
                            msg = "已停用计划，请查看分区恢复结果".into();
                        } else {
                            msg = "已停用计划，但无法记录恢复任务，未执行恢复".into();
                        }
                    }
                }
            }
            Cmd::Paint(idx, v) => {
                for (i, a) in manual.iter_mut().enumerate() {
                    if idx == 2 || idx == i {
                        *a = Some(v)
                    }
                }
            }
            Cmd::Retry(i) if i < 2 => {
                manual[i] = retry[i];
                errors[i] = None;
            }
            Cmd::Save(mut c) | Cmd::Import(mut c) => {
                let mut alternate_backup = None;
                let result = (|| -> Result<()> {
                    if importing {
                        c.auto = cfg.auto;
                        c.sampling = cfg.sampling;
                    }
                    ensure!(!read_only && c.valid());
                    ensure!(!c.solar_conflict(&cfg, &state, &now, request_geo));
                    let revisions = cfg.next_revisions(&c, plan_revisions);
                    let versions = screen_versions.updated(&cfg.power, &c.power)?;
                    if c != cfg || config_pending {
                        if importing && c != cfg {
                            alternate_backup = import_config(&cfg, &c, revisions, &versions)?;
                        } else {
                            config(&c, revisions, &versions)?;
                        }
                        config_pending = false;
                    }
                    // Import keeps cfg.auto and Locate clones it. Only an explicit
                    // preference change or RepairStartup may update Run here.
                    if c.auto != cfg.auto {
                        match startup(Some(c.auto), false) {
                            Ok(active) => startup_ok = active,
                            Err(err) => {
                                config_pending =
                                    config(&cfg, plan_revisions, &screen_versions).is_err();
                                return Err(err);
                            }
                        }
                    }
                    for i in 0..2 {
                        if revisions[i] != plan_revisions[i] {
                            retry[i] = None;
                            errors[i] = None;
                        }
                    }
                    plan_revisions = revisions;
                    screen_versions = versions;
                    state.bind_plans(plan_revisions);
                    if c.manual != cfg.manual {
                        generation += 1;
                        state.stop_location(c.manual.is_some());
                    }
                    if request_geo {
                        state.geo = true;
                        refresh = true;
                    }
                    if c.sampling != cfg.sampling {
                        theme_settle = None;
                        ui_settle = None;
                        power_worker.set_sampling(c.sampling);
                        settle = None;
                        log(if c.sampling {
                            "性能采样已开启"
                        } else {
                            "性能采样已暂停"
                        });
                    }
                    if cfg != c {
                        config_revision = config_revision.wrapping_add(1);
                    }
                    cfg = c;
                    Ok(())
                })();
                if result.is_err() {
                    log("保存失败，请检查计划、文件和自启权限")
                } else if importing {
                    log("已导入配置")
                }
                msg = if let Some(name) = alternate_backup {
                    format!("{BACKUP_FALLBACK}{name}")
                } else if result.is_ok() {
                    "已保存".into()
                } else {
                    "保存失败，请检查时间、坐标或自启权限".into()
                };
            }
            Cmd::Restore(i) if i < 2 => {
                state.clear_hold(i);
                retry[i] = None;
                errors[i] = None;
                state.last[i] = None
            }
            Cmd::Pause => {
                adapters.engine.cancel_automatic();
                state.paused = true;
            }
            Cmd::Quit | Cmd::ForceQuit => {
                if matches!(cmd, Cmd::ForceQuit) && !adapters.allow_exit() {
                    log(crate::ipc::RESTRICTION_BUSY);
                }
                adapters.engine.cancel_automatic();
                display.cancel_automatic();
            }
            Cmd::ClearSamples => {
                msg = if cfg.sampling {
                    "请先关闭采样，再清除记录"
                } else if diagnostics::clear().is_ok() {
                    samples = diagnostics::Recorder::default();
                    "采样记录已清除"
                } else {
                    "未能清除所有采样，请检查文件权限后重试"
                }
                .into()
            }
            Cmd::Resume if recovering || read_only => {
                msg = "恢复状态尚未保存，请检查数据目录".into()
            }
            Cmd::Resume => {
                power_action = power::Action::Resume;
                retry = [None; 2];
                errors = [None, None];
                state.paused = false;
                if !read_only {
                    adapters.resume();
                    display.resume();
                }
                for i in 0..2 {
                    state.clear_hold(i);
                }
                state.last = [None; 2]
            }
            Cmd::Clear => {
                generation += 1;
                state.cache = None;
                state.geo = false;
                state.status = "缓存已清除".into()
            }
            Cmd::Found(id, status) if state.geo && generation == id && job.is_some() => {
                let Some(active) = job.take() else { continue };
                let elapsed = active.start.elapsed().as_millis();
                let result = active.finish(status);
                let (event, label) = match result {
                    Outcome::Fix(_) => (Event::LocationOk, "成功"),
                    Outcome::Denied => (Event::LocationDenied, "未授权"),
                    Outcome::Timeout => (Event::LocationTimeout, "超时"),
                    Outcome::WorkerError => (Event::LocationError, "子进程失败"),
                    Outcome::Unavailable => (Event::LocationFailed, "不可用"),
                };
                log(&format!("定位 #{id} {label}，用时 {elapsed} ms"));
                if cfg.sampling {
                    samples.event("host", 0, event, Some(id));
                    settle = Some((t + 10, id));
                }
                if let Outcome::Fix(p) = result {
                    if state.cache.map(|v| v.0) != Some(p) {
                        for (i, plan) in cfg.plans.iter().enumerate() {
                            if plan.mode == 2 {
                                state.refresh_solar_hold(i, &now, *plan, p);
                                state.last[i] = None;
                            }
                        }
                    }
                    state.cache = Some((p, t));
                    state.status = "已授权 · 定位成功".into()
                } else {
                    let denied = matches!(result, Outcome::Denied);
                    if denied {
                        state.geo = false
                    }
                    state.status = format!(
                        "{} · {}",
                        match result {
                            Outcome::Denied => "已撤权",
                            Outcome::Timeout => "定位超时",
                            Outcome::WorkerError => "定位进程异常",
                            _ => "定位失败",
                        },
                        if state.cache.is_some() {
                            "使用缓存"
                        } else {
                            "请手填坐标"
                        }
                    );
                }
            }
            _ => (),
        }
        if job
            .as_ref()
            .is_some_and(|j| quit || j.id != generation || !state.geo)
        {
            let id = job.as_ref().map(|j| j.id);
            drop(job.take());
            log("已取消定位");
            if cfg.sampling {
                samples.event("host", 0, Event::LocationCancelled, id)
            }
        }
        let offset = (state.geo && cfg.manual.is_none()).then(zone_name);
        if state.geo
            && !quit
            && job.is_none()
            && cfg.manual.is_none()
            && (refresh
                || initial && state.status == "正在定位…"
                || (zone.is_some() && offset != zone
                    || t.saturating_sub(state.attempt) >= 86400
                    || state.attempt > t))
        {
            state.attempt = t;
            state.status = "正在定位…".into();
            generation += 1;
            settle = None;
            if cfg.sampling {
                samples.event("host", 0, Event::LocationBegin, Some(generation))
            }
            log(&format!("定位 #{generation} 开始"));
            match Job::begin(&tx, generation) {
                Ok(j) => job = Some(j),
                Err(_) => {
                    state.status = if state.cache.is_some() {
                        "定位启动失败 · 使用缓存"
                    } else {
                        "定位启动失败 · 请手填坐标"
                    }
                    .into();
                    log("定位进程启动失败");
                    if cfg.sampling {
                        samples.event("host", 0, Event::LocationError, Some(generation));
                        settle = Some((t + 10, generation));
                    }
                }
            }
        }
        zone = offset;
        initial = false;
        let hc = high();
        state.observe_contrast(hc);
        let mut next = now
            .date()
            .tomorrow()
            .ok()
            .and_then(|day| fixed(now.time_zone(), day, 0))
            .unwrap_or(t + 86400);
        let cache_error = updates.storage_error;
        if !read_only {
            updates.retry_save(t, &mut next);
        }
        let mut started_check = false;
        if !quit
            && !read_only
            && !sandbox()
            && let Some(due) = updates.due(t)
        {
            if due <= t {
                updates.start(&tx);
                started_check = true;
            } else {
                next = next.min(due);
            }
        }
        if !quit && let Some(due) = samples.record(cfg.sampling, t, "host", 0) {
            next = next.min(due)
        }
        if !quit
            && cfg.sampling
            && let Some((due, id)) = settle
        {
            if t >= due {
                samples.event("host", 0, Event::LocationSettled, Some(id));
                settle = None;
            } else {
                next = next.min(due)
            }
        }
        if config_pending && !read_only && config(&cfg, plan_revisions, &screen_versions).is_ok() {
            config_pending = false;
            if msg == "配置保存失败" {
                msg.clear()
            }
        }
        let watching = watching();
        if !watching || config_pending {
            next = next.min(t + 60)
        }
        let mut events = [None; 2];
        let mut conflict = [false; 2];
        if state.geo && cfg.manual.is_none() && job.is_none() {
            next = next.min(state.attempt.saturating_add(86400).max(t + 1))
        }
        let mut changed = false;
        let mut theme_request = None;
        let mut theme_failed = false;
        for i in 0..2 {
            let sc = schedule(&now, cfg.plans[i], cfg.pos(&state));
            events[i] = sc.next;
            conflict[i] = sc.clash;
            state.reconcile_hold(i, t, &sc);
            if let Some((n, _)) = sc.next {
                next = next.min(n)
            }
            if let Some((_, h)) = state.holds[i]
                && h > t
            {
                next = next.min(h)
            }
            let label = ["应用", "系统"][i];
            let Ok(a) = get(i) else {
                if manual[i].is_some() {
                    retry[i] = manual[i]
                }
                if errors[i].is_none() {
                    log(&format!("{label}颜色读取失败"))
                }
                errors[i] = Some(format!("{label}颜色读取失败"));
                next = next.min(t + 60);
                continue;
            };
            if manual[i].is_some() {
                retry[i] = None
            }
            if hc && manual[i].is_none() {
                state.last[i] = Some(a)
            }
            let target = if i == 0 { Target::App } else { Target::Windows };
            if let Some(old) = observed[i].replace(a)
                && old != a
            {
                journal.push(Change {
                    at: t,
                    target,
                    before: old.into(),
                    after: a.into(),
                    source: Source::External,
                    failed: false,
                });
            }
            let old_hold = state.holds[i];
            let old_since = state.hold_since[i];
            let b = decide(&mut state, i, t, &sc, a, manual[i], hc || quit);
            let mut error = None;
            actual[i] = a;
            if b != a {
                let source = if manual[i].is_some() {
                    Source::Manual
                } else if matches!(power_action, power::Action::Resume) {
                    Source::Resume
                } else {
                    Source::plan(
                        cfg.plans[i].mode,
                        sc.current,
                        sc.previous.is_some_and(|n| t.abs_diff(n) < 60),
                    )
                };
                // Both targets share one notification and one measurement baseline.
                if cfg.sampling && theme_request.is_none() {
                    theme_sequence += 1;
                    theme_request = Some(theme_sequence);
                    samples.event("host", 0, Event::ThemeBefore, theme_request);
                }
                let failed = paint(i, b).is_err();
                theme_failed |= failed;
                journal.push(Change {
                    at: t,
                    target,
                    before: a.into(),
                    after: b.into(),
                    source,
                    failed,
                });
                if !failed {
                    observed[i] = Some(b);
                    state.switched[i] = Some((b, t, manual[i].is_some()));
                    retry[i] = None;
                    changed = true;
                    actual[i] = b;
                    log(&format!(
                        "{label}已切换为{}（{}）",
                        if b { "浅色" } else { "深色" },
                        if manual[i].is_some() {
                            "手动"
                        } else {
                            "计划"
                        }
                    ))
                } else {
                    // Failed manual paint must never install a new override.
                    if manual[i].is_some() {
                        state.holds[i] = old_hold;
                        state.hold_since[i] = old_since;
                        retry[i] = manual[i];
                    }
                    let failure = format!("{label}写入失败");
                    if errors[i].as_ref() != Some(&failure) {
                        log(&failure)
                    }
                    error = Some(failure);
                    next = next.min(t + 60)
                }
            }
            if error.is_some()
                || manual[i].is_some()
                || b != a
                || retry[i].is_none() && errors[i].is_some()
            {
                errors[i] = error;
            }
            state.last[i] = Some(actual[i]);
        }
        if !quit {
            let tick = refresh_power || t >= power_due || power_event.is_some_and(|due| due <= t);
            if tick {
                power_due = t + 30;
                // Consume an expired boundary once even if another IPC request
                // arrives before the hardware worker has calculated its successor.
                power_event = power_event.filter(|due| *due > t);
            }
            // A user scan, supply transition or resume can satisfy a pending
            // burst early. Never replace the action or lose its supply edges.
            if (power_action.full_scan() || scan.source == ScanSource::Resume)
                && let Some(burst) = hardware.take()
            {
                display.finish_burst();
                if due {
                    scan = burst.scan;
                } else {
                    scan.merge_counts(burst.scan);
                    if !matches!(
                        scan.source,
                        ScanSource::Resume | ScanSource::ScanPower | ScanSource::Dashboard
                    ) {
                        adapters.refresh();
                    }
                }
            }
            scanned |= matches!(power_action, power::Action::Scan);
            let power_paused = state.paused || read_only;
            power_worker.update(
                &cfg.power,
                &screen_versions,
                cfg.pos(&state),
                power_paused,
                power::Request {
                    action: power_action,
                    tick,
                    scan,
                },
            );
            if !power_paused && cfg.power.enabled.contains(&true) {
                next = next.min(power_due);
                if let Some(event) = power_event {
                    next = next.min(event)
                }
            }
        }
        if changed {
            broadcast()
        }
        if let Some(id) = theme_request {
            // The broadcast is asynchronous. Measure dispatch separately from settling.
            let event = if theme_failed {
                Event::ThemeFailed
            } else {
                Event::ThemeAfter
            };
            samples.event("host", 0, event, Some(id));
            theme_settle = Some((std::time::Instant::now(), id, Event::ThemeSettled));
        } else if let Some((start, id, stage)) = theme_settle
            && !quit
        {
            let elapsed = start.elapsed();
            if elapsed >= Duration::from_secs(60) {
                // After a long sleep do not invent an earlier 10-second observation.
                samples.event("host", 0, Event::ThemeSettled60s, Some(id));
                theme_settle = None;
            } else if stage == Event::ThemeSettled && elapsed >= Duration::from_secs(10) {
                samples.event("host", 0, stage, Some(id));
                theme_settle = Some((start, id, Event::ThemeSettled60s));
            }
        }
        if let Some((start, id, next_stage)) = ui_settle {
            let elapsed = start.elapsed().as_secs();
            // After sleep record only the most recent elapsed stage.
            if let Some(stage) = (next_stage..UI_STAGES.len())
                .rev()
                .find(|&i| elapsed >= UI_STAGES[i].0)
            {
                ui_settle = None;
                if !quit && unsafe { crate::shell::settings_window() }.is_none() {
                    samples.event("host", 0, UI_STAGES[stage].1, Some(id));
                    if stage + 1 < UI_STAGES.len() {
                        ui_settle = Some((start, id, stage + 1));
                    }
                }
            }
        }
        // UpdateExit already required an idle worker, including its reports.
        // Keep it alive until persistence has committed the handoff.
        if quit && !update_request {
            power_worker.shutdown();
            while let Ok((command, _)) = rx.recv_timeout(Duration::ZERO) {
                if let Cmd::PowerResult(result, _activity) = command {
                    (power, state.power) = *result;
                    for change in power.changes.drain(..) {
                        journal.push(change)
                    }
                }
            }
        }
        let previous_display = display.view.clone();
        if !quit {
            display.update(&now, cfg.pos(&state), state.paused || read_only, &mut next);
        }
        if !read_only {
            journal.flush();
            if journal.error {
                next = next.min(t + 60)
            }
        }
        let state_changed = prev.as_ref() != Some(&state);
        if !read_only && state_changed {
            if serde_json::to_vec(&state)
                .ok()
                .is_some_and(|bytes| save("state.json", &bytes).is_ok())
                && (!recovering
                    || fs::remove_file(&recovery).is_ok()
                    || matches!(recovery.try_exists(), Ok(false)))
            {
                recovering = false;
                if state_failed {
                    log("状态文件写入已恢复");
                    state_failed = false;
                }
                prev = Some(state.clone())
            } else {
                if !state_failed {
                    log("状态文件写入失败，稍后重试");
                    state_failed = true;
                }
                next = next.min(t + 60);
            }
        } else if !read_only {
            state_failed = false;
        }
        let quit = if quit && update_request {
            if journal.pending() || state_failed {
                msg = if journal.pending() {
                    "自动化记录尚未保存，无法更新"
                } else {
                    "运行状态尚未保存，无法更新"
                }
                .into();
                false
            } else {
                if cfg!(debug_assertions) && sandbox() && dir().join("mock-delay-exit").exists() {
                    std::thread::sleep(Duration::from_millis(2500));
                }
                msg = crate::updates::install::ready_message().into();
                true
            }
        } else {
            quit
        };
        // These visible fields are outside the persisted State. A passive
        // notification only needs to wake the UI if its result changed.
        TRAY_PAUSED.store(state.paused, std::sync::atomic::Ordering::Relaxed);
        let tray = tray_ready();
        let before_peripherals = adapters.engine.devices.clone();
        if !quit {
            adapters.tick(&now, cfg.pos(&state), state.paused || read_only, &mut next);
        }
        let storage_error = state_failed
            || config_pending
            || read_only
            || display.view.storage_error
            || adapters.storage_error()
            || updates.storage_error;
        let signals = (
            actual,
            transparency,
            events,
            conflict,
            retry,
            errors.clone(),
            watching,
            tray,
            storage_error,
            samples.failed,
            samples.last,
            (samples.latest, journal.revision, journal.error),
        );
        // If storage is unavailable, never infer that a changed in-memory
        // setting is invisible just because it could not be persisted.
        if invalidate
            || cache_error != updates.storage_error
            || started_check
            || previous_display != display.view
            || before_peripherals != adapters.engine.devices
            || state_changed
            || last_signals.as_ref() != Some(&signals)
        {
            last_signals = Some(signals);
            revision = revision.wrapping_add(1);
            unsafe {
                SetWindowLongPtrW(hwnd as _, GWLP_USERDATA, revision);
            }
        }
        let mut committed = false;
        if let Some(r) = reply {
            let message = if state_failed && msg == "已保存" {
                STATE_PENDING.to_owned()
            } else {
                msg.clone()
            };
            if let Some(id) = r.id {
                receipt = Some(Receipt {
                    id,
                    message: message.clone(),
                });
            }
            let _ = r.result.send(View {
                config_revision,
                updates: updates.clone(),
                safety,
                display: display.view.clone(),
                peripherals: adapters.engine.devices.clone(),
                adapters: adapters.view(),
                host_revision: Some(revision),
                power: power.clone(),
                power_page,
                section,
                activity_revision: journal.revision,
                activity_error: journal.error,
                power_scan_requested: scanned,
                verifying_rate: rate_save.as_ref().and_then(|(_, r)| r.as_ref()?.id),
                verifying_removal: removal.as_ref().and_then(|p| p.reply.as_ref()?.id),
                receipt: receipt.clone(),
                started,
                next: events,
                conflict,
                retry,
                watching,
                tray,
                storage_error,
                sample_error: samples.failed,
                last_sample: samples.last,
                sample: samples.latest,
                cfg: cfg.clone(),
                state: state.clone(),
                actual,
                msg: message,
                high: hc,
                errors: errors.clone(),
                startup: startup_ok,
            });
            // Finish Quit even if its caller has gone away. Give a live
            // pipe worker a bounded chance to flush the final reply.
            if let Some(written) = r.written {
                let limit = if update_request && quit { 3000 } else { 500 };
                committed = written.recv_timeout(Duration::from_millis(limit)).is_ok();
            }
        }
        if quit && update_request {
            if !committed {
                log("更新交接未确认，后台继续运行");
                wait = Duration::ZERO;
                continue;
            }
            power_worker.shutdown();
        }
        if quit {
            if cfg.sampling {
                samples.event("host", 0, Event::HostExit, None)
            }
            log("后台正常退出");
            crate::mark_host_exiting();
            unsafe {
                windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(
                    hwnd as _,
                    windows_sys::Win32::UI::WindowsAndMessaging::WM_CLOSE,
                    0,
                    0,
                )
            };
            break;
        }
        // Measure from the end of work and preserve subsecond precision.
        wait = Duration::from_millis(
            next.saturating_mul(1000)
                .saturating_sub(jiff::Timestamp::now().as_millisecond())
                .max(1) as u64,
        );
        if let Some(burst) = &hardware {
            wait = wait.min(burst.remaining(Instant::now()));
        }
        if let Some((start, _, stage)) = ui_settle {
            wait =
                wait.min(Duration::from_secs(UI_STAGES[stage].0).saturating_sub(start.elapsed()));
        }
        if let Some((start, _, stage)) = theme_settle {
            let seconds = if stage == Event::ThemeSettled { 10 } else { 60 };
            wait = wait.min(Duration::from_secs(seconds).saturating_sub(start.elapsed()));
        }
    }
}
