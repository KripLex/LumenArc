use crate::core::*;
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    fs::{File, OpenOptions},
    io::{Read, Write},
    os::windows::io::{AsRawHandle, FromRawHandle},
    ptr::*,
    sync::mpsc::*,
    thread,
    time::Duration,
};
use windows_sys::Win32::{
    Foundation::*,
    Security::{Authorization::*, *},
    Storage::FileSystem::*,
    System::{Pipes::*, RemoteDesktop::*},
};
#[derive(Clone, Serialize, Deserialize, Debug)]
pub enum Cmd {
    Show,
    ShowPower,
    RefreshPeripherals,
    Adapter(String, crate::peripherals::adapters::Action),
    #[serde(skip)]
    AdapterEvent(crate::peripherals::adapters::Event),
    AutoUpdate(bool),
    CheckUpdate,
    #[serde(skip)]
    UpdateResult(Option<String>),
    Display(crate::refresh::Action),
    #[serde(skip)]
    RefreshEvent(crate::refresh::Event),
    Peripheral(usize, crate::peripherals::Change),

    ShowSection(usize),
    StepBrightness(String, u64, bool),
    TestLow(String, u64, u32),
    ForgetLow(String, u64),
    Safety(crate::safety::Settings),
    ReviewSafety,
    ScanPower,
    OpenDashboard,
    EnsurePowerScan,
    RestorePower(usize),
    RestoreChecked(usize, u64),
    #[serde(skip)]
    HardwareChange(crate::diagnostics::ScanSource),
    #[serde(skip)]
    PowerChange(bool, Option<bool>),
    #[serde(skip)]
    UiClosed,
    #[serde(skip)]
    PowerResult(
        Box<(crate::power::Report, crate::power::History)>,
        std::sync::Arc<()>,
    ),
    #[serde(skip)]
    VerifiedScreens(Box<crate::power::Report>),
    Get,
    Check,
    RepairStartup,
    Paint(usize, bool),
    Save(Config),
    SaveChecked(Config, Option<u64>, u64),
    SaveScreens(Config, u64),
    Import(Config),
    Retry(usize),
    ClearSamples,
    Pause,
    Restore(usize),
    Resume,
    Locate,
    Clear,
    Quit,
    #[serde(skip)]
    ForceQuit,
    UpdateExit(std::path::PathBuf),
    Tick,
    #[serde(skip)]
    Recheck,
    #[serde(skip)]
    ClockChanged,
    #[serde(skip)]
    Found(u64, u32),
}
pub const STATE_PENDING: &str = "配置已保存，运行状态写入失败，正在重试";
pub const BACKUP_FALLBACK: &str = "已导入，原备份无法替换，新备份另存为 ";
// Plain commands remain readable by old test clients. Track mutations
// individually so a lost reply can be checked without repeating the write.
#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum Request {
    Tracked { id: OperationId, command: Cmd },
    Plain(Cmd),
}
pub type OperationId = [u64; 2];
#[derive(Clone, Serialize, Deserialize, PartialEq)]
pub struct Receipt {
    pub id: OperationId,
    pub message: String,
}
#[derive(Debug)]
pub struct Unconfirmed(pub OperationId);
impl std::fmt::Display for Unconfirmed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("命令已发送，尚未确认执行结果")
    }
}
impl std::error::Error for Unconfirmed {}

#[derive(Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct View {
    #[serde(default)]
    pub config_revision: u64,
    #[serde(default)]
    pub updates: crate::updates::Updates,
    #[serde(default)]
    pub safety: crate::safety::Settings,
    #[serde(default)]
    pub display: crate::refresh::View,
    #[serde(default)]
    pub peripherals: Vec<crate::peripherals::Device>,
    #[serde(default)]
    pub adapters: crate::peripherals::adapters::CardList,
    #[serde(default)]
    pub host_revision: Option<isize>,
    #[serde(default)]
    pub power: crate::power::Report,
    #[serde(default)]
    pub power_page: u64,
    #[serde(default)]
    pub section: usize,
    #[serde(default)]
    pub activity_revision: u64,
    #[serde(default)]
    pub activity_error: bool,
    #[serde(default)]
    pub power_scan_requested: bool,
    #[serde(default)]
    pub verifying_removal: Option<OperationId>,
    #[serde(default)]
    pub verifying_rate: Option<OperationId>,
    #[serde(default)]
    pub receipt: Option<Receipt>,
    pub started: i64,
    pub next: [Option<(i64, bool)>; 2],
    pub conflict: [bool; 2],
    pub retry: [Option<bool>; 2],
    pub watching: bool,
    pub tray: bool,
    pub storage_error: bool,
    pub sample_error: bool,
    pub last_sample: Option<i64>,
    #[serde(default)]
    pub sample: Option<crate::diagnostics::Summary>,
    pub cfg: Config,
    pub state: State,
    pub actual: [bool; 2],
    pub msg: String,
    pub errors: [Option<String>; 2],
    pub high: bool,
    pub startup: bool,
}
impl View {
    pub fn color_reading(&self, i: usize) -> Option<bool> {
        (self.started != 0
            && !self.errors[i]
                .as_ref()
                .is_some_and(|s| s.contains("读取失败")))
        .then_some(self.actual[i])
    }
    pub fn verifying_save(&self) -> bool {
        self.verifying_removal.is_some() || self.verifying_rate.is_some()
    }
}

pub const RESTRICTION_BUSY: &str = "撤权未保存，重启可能恢复旧权限，请检查存储后重试退出";
pub const RATE_SAVE_BUSY: &str = "正在核对刷新率计划，请稍后退出";
pub fn config_saved(message: &str) -> bool {
    matches!(message, "已保存" | STATE_PENDING) || message.starts_with(BACKUP_FALLBACK)
}
pub struct Reply {
    pub id: Option<OperationId>,
    pub result: Sender<View>,
    pub written: Option<Receiver<()>>,
}
pub type Message = (Cmd, Option<Reply>);
pub type Tx = Sender<Message>;
fn session() -> u32 {
    let mut s = 0;
    unsafe { assert_ne!(ProcessIdToSessionId(std::process::id(), &mut s), 0) }
    s
}
fn name() -> String {
    format!(r"\\.\pipe\LumenArc.{}.{}", session(), crate::instance())
}
fn encode(v: &impl Serialize) -> Result<Vec<u8>> {
    let mut frame = Vec::with_capacity(512);
    frame.extend([0; 4]);
    serde_json::to_writer(&mut frame, v)?;
    Ok(frame)
}
fn send(f: &mut File, mut frame: Vec<u8>) -> Result<()> {
    let len = frame.len() - 4;
    ensure!(len <= 65532);
    frame[..4].copy_from_slice(&(len as u32).to_le_bytes());
    f.write_all(&frame)?;
    Ok(())
}
fn read<T: serde::de::DeserializeOwned>(f: &mut File) -> Result<T> {
    // Never park a worker indefinitely on an abandoned partial frame.
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    let wait_for = |file: &File, need: u32| -> Result<()> {
        let mut delay = 1;
        loop {
            let mut available = 0;
            if unsafe {
                PeekNamedPipe(
                    file.as_raw_handle(),
                    null_mut(),
                    0,
                    null_mut(),
                    &mut available,
                    null_mut(),
                )
            } == 0
            {
                let err = std::io::Error::last_os_error();
                // Windows may report a closed peer while a final response is buffered.
                if err.kind() == std::io::ErrorKind::BrokenPipe {
                    return Ok(());
                }
                return Err(err.into());
            }
            if available >= need {
                return Ok(());
            }
            ensure!(std::time::Instant::now() < deadline, "管道读取超时");
            thread::sleep(Duration::from_millis(delay));
            delay = (delay * 2).min(32);
        }
    };
    wait_for(f, 4)?;
    let mut b = [0; 4];
    f.read_exact(&mut b)?;
    let n = u32::from_le_bytes(b) as usize;
    ensure!(n <= 65532);
    wait_for(f, n as u32)?;
    let mut d = vec![0; n];
    f.read_exact(&mut d)?;
    Ok(serde_json::from_slice(&d)?)
}
pub fn call(c: Cmd) -> Result<View> {
    // Automatic discovery must not replace a pending user operation's receipt.
    if matches!(
        c,
        Cmd::Get
            | Cmd::OpenDashboard
            | Cmd::Check
            | Cmd::Show
            | Cmd::Quit
            | Cmd::UpdateExit(_)
            | Cmd::EnsurePowerScan
    ) {
        return exchange(Request::Plain(c));
    }
    let seq = {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT_OP: AtomicU64 = AtomicU64::new(1);
        NEXT_OP.fetch_add(1, Ordering::Relaxed)
    };
    let id = [
        (u64::from(std::process::id()) << 32) | (seq & 0xffff_ffff),
        jiff::Timestamp::now().as_nanosecond() as u64,
    ];
    let result = exchange(Request::Tracked { id, command: c });
    if result.as_ref().is_err_and(|e| e.is::<Unconfirmed>()) {
        // Only the single foreground client issues tracked changes. If
        // replaced by another receipt or a restart, never infer success.
        if let Ok(mut v) = exchange(Request::Plain(Cmd::Get))
            && let Some(receipt) = &v.receipt
            && receipt.id == id
        {
            v.msg.clone_from(&receipt.message);
            return Ok(v);
        }
    }
    result
}
fn exchange(request: Request) -> Result<View> {
    use std::os::windows::fs::OpenOptionsExt;
    for _ in 0..100 {
        if let Ok(mut f) = OpenOptions::new()
            .read(true)
            .write(true)
            .security_qos_flags(SECURITY_IDENTIFICATION)
            .open(name())
        {
            send(&mut f, encode(&request)?)?;
            let view: View = read(&mut f).map_err(|error| match &request {
                Request::Tracked { id, .. } => Unconfirmed(*id).into(),
                Request::Plain(_) => error,
            })?;
            // A prepared host is still serving until the updater commits on
            // this same connection. A late reply cannot stop it on its own.
            if matches!(request, Request::Plain(Cmd::UpdateExit(_)))
                && view.msg == crate::updates::install::ready_message()
            {
                send(&mut f, encode(&true)?)?;
            }
            return Ok(view);
        }
        thread::sleep(Duration::from_millis(20))
    }
    anyhow::bail!("后台未连接")
}
fn truncate_utf8(s: &mut String, max_bytes: usize) {
    if s.len() <= max_bytes {
        return;
    }
    let mut end = max_bytes.saturating_sub(3);
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    s.truncate(end);
    s.push('…');
}
fn pack_view(mut view: View) -> Result<Vec<u8>> {
    let mut frame = encode(&view)?;
    if frame.len() > 65536 {
        // The editor uses the public report, not the scheduler's private
        // history. Keep the configuration and receipt even for large views.
        view.state.power = Default::default();
        frame = encode(&view)?;
    }
    if frame.len() > 65536 {
        // Keep revision, cfg and receipt even if oversized labels push status
        // or original descriptions past the 64 KiB pipe frame.
        for group in 0..3 {
            for line in &mut view.power.originals[group] {
                truncate_utf8(line, 96);
            }
            for line in &mut view.power.status[group] {
                truncate_utf8(line, 96);
            }
        }
        frame = encode(&view)?;
    }
    while frame.len() > 65536 && view.adapters.cards.pop().is_some() {
        view.peripherals.pop();
        view.adapters.warning = "设备信息超出消息容量，已省略部分外部设备".into();
        frame = encode(&view)?;
    }
    while frame.len() > 65536 && view.peripherals.pop().is_some() {
        frame = encode(&view)?;
    }
    if frame.len() > 65536 {
        for group in 0..3 {
            view.power.originals[group].truncate(8);
            view.power.status[group].truncate(8);
        }
        frame = encode(&view)?;
    }
    if frame.len() > 65536 {
        for monitor in &mut view.display.monitors {
            monitor.options.clear();
            truncate_utf8(&mut monitor.label, 48);
            truncate_utf8(&mut monitor.reason, 64);
        }
        for screen in &mut view.power.screens {
            truncate_utf8(&mut screen.1, 48);
        }
        frame = encode(&view)?;
    }
    if frame.len() > 65536 {
        for group in 0..3 {
            view.power.originals[group].clear();
            view.power.status[group].clear();
        }
        view.power.screens.clear();
        view.power.incomplete = true;
        view.power.low_targets.clear();
        view.power.verified_low.clear();
        view.display.monitors.clear();
        view.display.status.clear();
        truncate_utf8(&mut view.msg, 128);
        for err in view.errors.iter_mut().flatten() {
            truncate_utf8(err, 96);
        }
        frame = encode(&view)?;
    }
    Ok(frame)
}
fn handle(f: &mut File, tx: &Tx) -> Result<()> {
    let mut id = 0;
    ensure!(
        unsafe { GetNamedPipeClientSessionId(f.as_raw_handle(), &mut id) } != 0 && id == session()
    );
    let (c, id) = match read::<Request>(f)? {
        Request::Tracked { id, command } => (command, Some(id)),
        Request::Plain(c) => (c, None),
    };
    ensure!(!matches!(
        c,
        Cmd::Found(..)
            | Cmd::UiClosed
            | Cmd::PowerResult(..)
            | Cmd::VerifiedScreens(_)
            | Cmd::ShowSection(5..)
            | Cmd::RefreshEvent(..)
            | Cmd::UpdateResult(_)
            | Cmd::Peripheral(2.., _)
            | Cmd::RestorePower(3..)
            | Cmd::RestoreChecked(3.., _)
            | Cmd::HardwareChange(_)
            | Cmd::PowerChange(..)
            | Cmd::Tick
            | Cmd::Recheck
            | Cmd::ClockChanged
            | Cmd::Paint(3.., _)
            | Cmd::Restore(2..)
            | Cmd::Retry(2..)
    ));
    // A grant or a device command must originate in the settings process.
    // Isolated tests use a separate probe when no settings window is open.
    ensure!(!matches!(c, Cmd::Peripheral(..)) || crate::sandbox());
    if matches!(c, Cmd::Adapter(..)) {
        let window = unsafe { crate::shell::settings_window() };
        if !crate::sandbox() || window.is_some() {
            let mut client = 0;
            let mut owner = 0;
            let window = window.ok_or_else(|| anyhow::anyhow!("设置窗口未打开"))?;
            unsafe {
                ensure!(GetNamedPipeClientProcessId(f.as_raw_handle(), &mut client) != 0);
                windows_sys::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId(
                    window, &mut owner,
                );
            }
            ensure!(owner != 0 && client == owner);
        }
    }
    let (s, r) = channel();
    let update = matches!(c, Cmd::UpdateExit(_));
    let (ack, written) = if matches!(c, Cmd::Quit | Cmd::UpdateExit(_)) {
        let (ack, written) = channel();
        (Some(ack), Some(written))
    } else {
        (None, None)
    };
    tx.send((
        c,
        Some(Reply {
            id,
            result: s,
            written,
        }),
    ))
    .map_err(|_| anyhow::anyhow!("后台已停止"))?;
    let view = r.recv_timeout(Duration::from_secs(2))?;
    let prepared = update && view.msg == crate::updates::install::ready_message();
    let frame = pack_view(view)?;
    send(f, frame)?;
    if prepared {
        ensure!(read::<bool>(f)?, "更新交接已取消");
    }
    if let Some(ack) = ack {
        let _ = ack.send(());
    }
    Ok(())
}
pub fn server(tx: Tx) {
    if crate::sandbox() {
        let _ = std::fs::write(
            crate::dir().join("pipe-name"),
            name().trim_start_matches(r"\\.\pipe\"),
        );
    }
    thread::spawn(move || unsafe {
        let mut sd = null_mut();
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(
            windows_sys::w!("D:P(A;;GA;;;OW)"),
            1,
            &mut sd,
            null_mut(),
        ) == 0
        {
            crate::background::log("无法构造命名管道安全描述符，IPC 服务未启动");
            return;
        }
        let sa = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as _,
            lpSecurityDescriptor: sd,
            bInheritHandle: 0,
        };
        let mut first = true;
        let mut first_attempts = 0u8;
        let mut conflict_logged = false;
        loop {
            let mode = if first {
                PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE
            } else {
                PIPE_ACCESS_DUPLEX
            };
            let h = CreateNamedPipeW(
                crate::wide(&name()).as_ptr(),
                mode,
                PIPE_REJECT_REMOTE_CLIENTS,
                8,
                65536,
                65536,
                0,
                &sa,
            );
            if h == INVALID_HANDLE_VALUE {
                let err = GetLastError();
                if first && err == ERROR_ACCESS_DENIED {
                    if !conflict_logged {
                        crate::background::log("命名管道首实例被占用，等待重试");
                        conflict_logged = true;
                    }
                    first_attempts = first_attempts.saturating_add(1);
                    if first_attempts >= 20 {
                        // A lingering client handle from a prior restart can keep the
                        // kernel pipe object alive briefly; stop requiring first-instance
                        // after 2s so IPC never wedges permanently.
                        crate::background::log("命名管道首实例等待超时，改以普通模式继续监听");
                        first = false;
                    }
                }
                thread::sleep(Duration::from_millis(100));
                continue;
            }
            first = false;
            let mut f = File::from_raw_handle(h);
            if ConnectNamedPipe(h, null_mut()) != 0 || GetLastError() == ERROR_PIPE_CONNECTED {
                let t = tx.clone();
                thread::spawn(move || {
                    if let Err(e) = handle(&mut f, &t)
                        && crate::sandbox()
                    {
                        crate::background::log(&format!("IPC: {e}"))
                    }
                });
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncate_utf8_keeps_char_boundaries_and_byte_budget() {
        let mut text = "外接显示器名称".repeat(20);
        truncate_utf8(&mut text, 96);
        assert!(text.len() <= 96);
        assert!(text.ends_with('…'));
    }

    #[test]
    fn pack_view_truncates_oversized_labels_to_fit_pipe_frame() {
        let mut view = View {
            receipt: Some(Receipt {
                id: [1, 2],
                message: "已保存".into(),
            }),
            ..Default::default()
        };
        view.power.revision = [11, 22, 33];
        for i in 0..crate::power::MAX_SAVED_SCREENS {
            view.cfg
                .power
                .screens
                .insert(format!("screen-{i:016x}"), [80, 40, 60, 25]);
        }
        let long_label = format!("\"{}\"", "超长显示器标签\"".repeat(12));
        for i in 0..128 {
            view.power.originals[i % 3].push(format!("{long_label}-{i} · 70%"));
        }
        for i in 0..128 {
            view.power.status[i % 3].push(format!("{long_label}-{i} · 70%"));
        }
        assert!(encode(&view).unwrap().len() > 65536);
        let frame = pack_view(view).unwrap();
        assert!(frame.len() <= 65536);
        let decoded: View = serde_json::from_slice(&frame[4..]).unwrap();
        assert_eq!(decoded.power.revision, [11, 22, 33]);
        assert_eq!(
            decoded.cfg.power.screens.len(),
            crate::power::MAX_SAVED_SCREENS
        );
        assert_eq!(
            decoded.receipt.as_ref().map(|r| r.message.as_str()),
            Some("已保存")
        );
    }

    #[test]
    fn pack_view_guarantees_pipe_budget_with_many_monitors_and_peripherals() {
        let mut view = View {
            config_revision: 42,
            receipt: Some(Receipt {
                id: [7, 8],
                message: "完成".into(),
            }),
            ..Default::default()
        };
        for i in 0..64 {
            view.display.monitors.push(crate::refresh::Monitor {
                key: format!("mon-{i:016x}-3840x2160-1"),
                label: format!("超长显示器型号名称-{i}-{}", "X".repeat(80)),
                mhz: 60_000,
                options: (0..64).map(|n| 60_000 + n * 1000).collect(),
                reason: "示例说明".repeat(20),
                ..Default::default()
            });
            view.peripherals.push(Default::default());
        }
        assert!(encode(&view).unwrap().len() > 65536);
        let frame = pack_view(view).unwrap();
        assert!(frame.len() <= 65536);
        let decoded: View = serde_json::from_slice(&frame[4..]).unwrap();
        assert_eq!(decoded.config_revision, 42);
        assert_eq!(
            decoded.receipt.as_ref().map(|r| r.message.as_str()),
            Some("完成")
        );
    }
}
