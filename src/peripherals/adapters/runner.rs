use super::*;
use std::sync::Arc;
use std::{
    io::Read,
    os::windows::{
        io::{AsRawHandle, OwnedHandle},
        process::CommandExt,
    },
    process::{Child, Command, Stdio},
    ptr::null_mut,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::ERROR_BROKEN_PIPE,
    System::{Pipes::PeekNamedPipe, Threading::CREATE_NO_WINDOW},
};

struct Process {
    child: Child,
    _job: OwnedHandle,
}
impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
impl Process {
    fn start(command: &mut Command, persistent: bool) -> Result<Self> {
        let mut child = command
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(if persistent {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stderr(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()?;
        let job = crate::process_job::attach(&mut child).inspect_err(|_| {
            let _ = child.kill();
            let _ = child.wait();
        })?;
        Ok(Self { child, _job: job })
    }
    fn output(
        &mut self,
        timeout: u64,
        mut cancel: Option<&std::sync::Weak<()>>,
    ) -> Result<Vec<u8>> {
        let start = Instant::now();
        let persistent = self.child.stdin.is_some();
        let mut out = Vec::new();
        loop {
            ensure!(start.elapsed() < Duration::from_secs(timeout), "适配器超时");
            if cancel.is_some_and(|t| t.strong_count() == 0) {
                if let Some(stdin) = self.child.stdin.as_mut() {
                    let _ = stdin.write_all(b"{\"op\":\"cancel\"}\n");
                }
                cancel = None;
            }
            let done = self.child.try_wait()?;
            let pipe = self.child.stdout.as_mut().context("stdout")?;
            let mut count = 0;
            let ok = unsafe {
                PeekNamedPipe(
                    pipe.as_raw_handle(),
                    null_mut(),
                    0,
                    null_mut(),
                    &mut count,
                    null_mut(),
                )
            };
            if ok == 0 {
                ensure!(
                    std::io::Error::last_os_error().raw_os_error()
                        == Some(ERROR_BROKEN_PIPE as i32)
                );
            }
            if count > 0 {
                ensure!(out.len() + count as usize <= 8192, "适配器输出过长");
                let mut buf = [0; 8192];
                let n = pipe.read(&mut buf[..count as usize])?;
                ensure!(n > 0);
                out.extend_from_slice(&buf[..n]);
                if persistent && out.contains(&b'\n') {
                    ensure!(out.last() == Some(&b'\n'));
                    return Ok(out);
                }
            } else if let Some(status) = done {
                ensure!(!persistent && status.success(), "适配器返回失败");
                return Ok(out);
            } else if ok == 0 && persistent {
                bail!("适配器管道已断开");
            } else {
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Ack {
    #[serde(default)]
    archive_warning: bool,
    #[serde(default)]
    deferred: bool,
    success: bool,
    polling_rate: Option<u16>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Status {
    pub connected: bool,
    pub connection: Option<String>,
    pub battery: Option<u8>,
    pub charging: Option<bool>,
    pub polling_rate: Option<u16>,
}
impl Status {
    pub fn parse(bytes: &[u8], m: &Manifest) -> Result<Self> {
        let mut s: Self = serde_json::from_slice(bytes).context("状态 JSON 无效")?;
        ensure!(
            s.battery.is_none_or(|v| v <= 100)
                && s.polling_rate.is_none_or(|v| (1..=32000).contains(&v)),
            "状态数值越界"
        );
        ensure!(
            s.connection
                .as_deref()
                .is_none_or(|v| matches!(v, "usb" | "2.4G" | "bluetooth" | "other")),
            "未知连接方式"
        );
        if !s.connected {
            s.connection = None;
        }
        if !s.connected || !m.capabilities.battery {
            s.battery = None
        }
        if !s.connected || !m.capabilities.charging {
            s.charging = None
        }
        if !s.connected || !m.capabilities.polling_rate_read {
            s.polling_rate = None
        }
        Ok(s)
    }
    pub fn writable(&self, m: &Manifest) -> bool {
        self.connected
            && matches!(self.connection.as_deref(), Some("usb" | "2.4G"))
            && self.polling_rate.is_some_and(|hz| {
                m.rates(usize::from(self.connection.as_deref() == Some("2.4G")))
                    .contains(&hz)
            })
            && m.capabilities.polling_rate_write
    }
}

use super::super::Reading;
use serde_json::json;
use std::io::Write;
#[derive(Clone, Default)]
pub struct Session(Arc<std::sync::Mutex<Option<Process>>>);
impl Session {
    pub fn reset(&self) {
        if let Ok(mut lock) = self.0.try_lock() {
            lock.take();
        }
    }
}
struct Call<'a> {
    spec: &'a Spec,
    process: &'a mut Option<Process>,
}
impl Call<'_> {
    fn run(
        &mut self,
        args: &[&str],
        request: serde_json::Value,
        ticket: Option<&std::sync::Weak<()>>,
    ) -> Result<Vec<u8>> {
        let spec = self.spec;
        let m = &spec.manifest;
        let a = &m.adapter;
        let dir = manifest::base(spec.official).join(&spec.folder);
        let path = dir.join(&a.path);
        if !m.program() {
            return manifest::file_status(&path, a.interval);
        }
        let start = || {
            let mut cmd = if let Some(python) = &a.interpreter {
                let mut cmd = Command::new(python);
                cmd.args(["-I", "-B"]).arg(path);
                cmd
            } else {
                Command::new(path)
            };
            cmd.current_dir(dir);
            if !m.persistent() {
                cmd.args(args);
                if m.schema_version == 2 && args != ["status"] {
                    for key in ["slot", "session", "from"] {
                        cmd.arg(request[key].to_string());
                    }
                }
            }
            Process::start(&mut cmd, m.persistent()).context("无法启动适配器")
        };
        if !m.persistent() {
            return start()?.output(a.timeout, None);
        }
        if args == ["status"]
            && self
                .process
                .as_mut()
                .is_some_and(|p| p.child.try_wait().ok().flatten().is_some())
        {
            *self.process = None;
        }
        if self.process.is_none() {
            ensure!(args == ["status"], "会话已断开");
            *self.process = Some(start()?);
        }
        let p = self.process.as_mut().context("process")?;
        let stdin = p.child.stdin.as_mut().context("stdin")?;
        serde_json::to_writer(&mut *stdin, &request)?;
        stdin.write_all(b"\n")?;
        stdin.flush()?;
        let timeout = if spec.official && args != ["status"] {
            super::super::protocol::WRITE_TIMEOUT.as_secs() + a.timeout
        } else {
            a.timeout
        };
        p.output(timeout, ticket)
    }
    fn read(&mut self, refresh: bool) -> Result<[Reading; 2]> {
        let bytes = self.run(&["status"], json!({"op":"status","refresh":refresh}), None)?;
        let m = &self.spec.manifest;
        let mut readings = if m.schema_version == 1 {
            let s = Status::parse(&bytes, m)?;
            let mut readings = [Reading::default(); 2];
            let slot = usize::from(matches!(
                s.connection.as_deref(),
                Some("2.4G" | "bluetooth")
            ));
            let mut r = Reading {
                session: 1,
                present: s.connected,
                percent: s.battery,
                flag: s.charging,
                bluetooth: s.connection.as_deref() == Some("bluetooth"),
                other: matches!(s.connection.as_deref(), Some("other") | None),
                supported: s.writable(m),
                ..Default::default()
            };
            r.rates[slot] = s.polling_rate;
            readings[slot] = r;
            readings
        } else {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Reply {
                readings: [Reading; 2],
            }
            serde_json::from_slice::<Reply>(&bytes)
                .context("状态 JSON 无效")?
                .readings
        };
        for (slot, r) in readings.iter_mut().enumerate() {
            ensure!(
                r.percent.is_none_or(|v| v <= 100)
                    && r.rates.iter().flatten().all(|v| (1..=32000).contains(v))
                    && (!r.bluetooth || slot == 1),
                "状态数值越界"
            );
            if !m.capabilities.battery {
                r.percent = None
            }
            if !m.capabilities.charging {
                r.flag = None
            }
            if !m.capabilities.polling_rate_read {
                r.rates = [None; 2]
            }
            r.supported &= r.present
                && !r.ambiguous
                && !r.bluetooth
                && !r.other
                && m.capabilities.polling_rate_write
                && r.session != 0
                && r.rates[slot].is_some_and(|h| m.rates(slot).contains(&h));
            if !r.present && !r.listening {
                r.percent = None;
                r.flag = None;
                r.rates = [None; 2];
            }
            if !self.spec.official || r.at == 0 {
                r.at = jiff::Timestamp::now().as_second()
            }
        }
        Ok(readings)
    }
    fn exchange(&mut self, op: &Operation) -> Result<Outcome> {
        let (slot, session, from, rate, ticket) = match op {
            Operation::Write {
                slot,
                session,
                from,
                rate,
                ticket,
            } => (slot, session, from, rate, ticket.as_ref()),
            Operation::Prepare {
                slot,
                session,
                from,
                rate,
            } => (slot, session, from, rate, None),
            _ => {
                return Ok(Outcome::Report(
                    self.read(matches!(op, Operation::Refresh))?,
                ));
            }
        };
        let before = self.read(true)?;
        let current = before[*slot];
        let obsolete = || ticket.as_ref().is_some_and(|v| v.strong_count() == 0);
        if obsolete()
            || !current.supported
            || current.waiting
            || (self.spec.manifest.schema_version == 2 && current.session != *session)
            || current.rates[*slot] != Some(*from)
            || (*slot == 1 && (before[0].present || before[0].ambiguous))
        {
            return Ok(Outcome::Deferred);
        }
        if matches!(op, Operation::Prepare { .. }) {
            return Ok(Outcome::Prepared);
        }
        let bytes = if let Some(hz) = rate {
            ensure!(self.spec.manifest.rates(*slot).contains(hz));
            self.run(
                &["set-polling-rate", &hz.to_string()],
                json!({"op":"set-polling-rate","slot":slot,"session":session,"from":from,"to":hz}),
                ticket,
            )?
        } else {
            ensure!(self.spec.manifest.capabilities.restore);
            self.run(
                &["restore"],
                json!({"op":"restore","slot":slot,"session":session,"from":from}),
                None,
            )?
        };
        let ack: Ack = serde_json::from_slice(&bytes).context("写入响应无效")?;
        if self.spec.official && ack.archive_warning {
            crate::background::log(
                "外设写入已核验，但备份归档异常，请检查 peripheral-backups 中的 recovery 或 pending 文件",
            );
        }
        if !ack.success && ack.deferred {
            return Ok(Outcome::Deferred);
        }
        ensure!(ack.success, "设备拒绝操作");
        let after = self.read(true)?;
        let r = after[*slot];
        ensure!(
            r.supported
                && (self.spec.manifest.schema_version == 1 || r.session == *session)
                && (!self.spec.manifest.capabilities.linked || r.rates[0] == r.rates[1])
                && rate
                    .or(ack.polling_rate)
                    .is_some_and(|hz| r.rates[*slot] == Some(hz))
                && ack.polling_rate.is_none_or(|h| r.rates[*slot] == Some(h)),
            "回读与目标不一致"
        );
        Ok(Outcome::Report(after))
    }
}
pub fn execute(spec: &Spec, op: Operation, session: &Session) -> Result<Outcome> {
    let mut p = session.0.lock().map_err(|_| anyhow::anyhow!("会话异常"))?;
    let result = (|| {
        if spec.official && p.is_none() {
            manifest::install(spec).context("无法释放官方适配器")?
        }
        let (checked, _locks) =
            manifest::load(&spec.folder, spec.official).context("配置或入口不可用，请刷新设备")?;
        ensure!(
            checked.hash == spec.hash,
            "适配器已变化，请刷新设备并重新授权"
        );
        Call {
            spec,
            process: &mut p,
        }
        .exchange(&op)
    })();
    if result.is_err() {
        p.take();
    }
    result
}
