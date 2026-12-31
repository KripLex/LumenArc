//! One child per screen discovery. Only that child owns WMI proxies. The
//! last device in this batch closes stdin, including on early return.
#[path = "wmi.rs"]
mod wmi;

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    cell::RefCell,
    collections::BTreeMap,
    io::{BufRead, BufReader, Read, Write},
    os::windows::{
        io::{AsRawHandle, OwnedHandle},
        process::CommandExt,
    },
    process::{Child, Command, Stdio},
    rc::Rc,
    sync::mpsc,
    time::Duration,
};
use windows_sys::Win32::{
    Foundation::WAIT_OBJECT_0,
    System::Threading::{CREATE_NO_WINDOW, WaitForSingleObject},
};

const MAX_REPLY: usize = 64 * 1024;
const MAX_REQUEST: usize = 128;
const TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Serialize, Deserialize)]
enum Request {
    Scan,
    Read(usize),
    Set(usize, u32),
    CheckParameters(usize),
}

#[derive(Serialize, Deserialize)]
struct Snapshot {
    key: String,
    value: u32,
    levels: Vec<u32>,
}

#[derive(Serialize, Deserialize)]
enum Reply {
    Panels(Vec<Snapshot>),
    Value(u32),
    Failed,
}

fn send(out: &mut impl Write, value: &impl Serialize, limit: usize) -> Result<()> {
    let mut bytes = serde_json::to_vec(value)?;
    ensure!(bytes.len() < limit);
    bytes.push(b'\n');
    out.write_all(&bytes)?;
    out.flush()?;
    Ok(())
}

fn receive<T: DeserializeOwned>(input: &mut impl BufRead, limit: usize) -> Result<Option<T>> {
    let mut bytes = Vec::new();
    if input.take(limit as u64).read_until(b'\n', &mut bytes)? == 0 {
        return Ok(None);
    }
    ensure!(bytes.last() == Some(&b'\n'));
    Ok(Some(serde_json::from_slice(&bytes)?))
}

// The caller can only address a panel in this child's immutable discovery
// order. It cannot supply a WMI object path, query or method name.
pub(crate) fn run() -> Result<()> {
    ensure!(!crate::sandbox());
    let mut input = std::io::stdin().lock();
    let mut out = std::io::stdout().lock();
    ensure!(matches!(
        receive(&mut input, MAX_REQUEST)?,
        Some(Request::Scan)
    ));
    // Some desktop systems have no WMI brightness provider. Preserve the
    // existing physical monitor (DDC/CI) fallback there.
    let panels = wmi::panels()?;
    let snapshots = panels
        .iter()
        .map(|(key, p)| Snapshot {
            key: key.clone(),
            value: p.value,
            levels: p.levels.clone(),
        })
        .collect();
    send(&mut out, &Reply::Panels(snapshots), MAX_REPLY)?;
    let panels: Vec<_> = panels.into_values().collect();
    while let Some(request) = receive(&mut input, MAX_REQUEST)? {
        let value = match request {
            Request::Scan => anyhow::bail!("重复扫描"),
            Request::Read(i) => panels.get(i).context("未知屏幕")?.read(),
            Request::Set(i, value) => {
                let p = panels.get(i).context("未知屏幕")?;
                ensure!(writable_pair(p.value, value, &p.levels));
                p.set(value)
            }
            Request::CheckParameters(i) => {
                let p = panels.get(i).context("未知屏幕")?;
                p.parameters(p.value).map(|_| p.value)
            }
        };
        // A recoverable device error must not prevent a later rollback read.
        send(
            &mut out,
            &value.map_or(Reply::Failed, Reply::Value),
            MAX_REPLY,
        )?;
    }
    Ok(())
}

fn writable_pair(original: u32, value: u32, levels: &[u32]) -> bool {
    [original, value]
        .iter()
        .all(|v| *v <= 100 && levels.contains(v))
}

struct Session {
    child: Child,
    job: Option<OwnedHandle>,
    replies: mpsc::Receiver<Reply>,
    reader: Option<std::thread::JoinHandle<()>>,
}

impl Drop for Session {
    fn drop(&mut self) {
        drop(self.child.stdin.take());
        // Let COM uninitialize on the worker thread. The trial and its
        // rollback state live in a separate process outside this job.
        if unsafe { WaitForSingleObject(self.child.as_raw_handle(), 1000) } != WAIT_OBJECT_0 {
            let _ = self.child.kill();
        }
        let _ = self.child.wait();
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
    }
}

impl Session {
    fn start() -> Result<Self> {
        #[cfg(not(test))]
        let exe = std::env::current_exe()?;
        // A cargo test binary has a libtest entry point, not the app CLI.
        #[cfg(test)]
        let exe = std::env::var_os("LUMENARC_WMI_TEST_EXE").context("请指定测试用 LumenArc.exe")?;
        let child = Command::new(exe)
            .arg("--wmi-worker")
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let (tx, replies) = mpsc::channel();
        let mut session = Self {
            child,
            job: None,
            replies,
            reader: None,
        };
        session.job = Some(crate::process_job::attach(&mut session.child)?);
        let mut input = BufReader::new(session.child.stdout.take().context("stdout")?);
        // Drain while the child is writing, even when many screens exceed
        // the pipe buffer. Only one request can be outstanding.
        session.reader = Some(std::thread::Builder::new().name("wmi-reply".into()).spawn(
            move || {
                while let Ok(Some(reply)) = receive(&mut input, MAX_REPLY) {
                    if tx.send(reply).is_err() {
                        break;
                    }
                }
            },
        )?);
        Ok(session)
    }

    fn exchange(&mut self, request: Request) -> Result<Reply> {
        let mut stdin = self.child.stdin.take().context("亮度进程已停止")?;
        send(&mut stdin, &request, MAX_REQUEST)?;
        let Ok(reply) = self.replies.recv_timeout(TIMEOUT) else {
            // Never reuse a channel with a missing or late response.
            let _ = self.child.kill();
            anyhow::bail!("亮度进程未响应");
        };
        self.child.stdin = Some(stdin);
        Ok(reply)
    }
}

pub(in crate::power) struct Panel {
    pub value: u32,
    pub levels: Vec<u32>,
    index: usize,
    session: Rc<RefCell<Session>>,
}

pub(super) fn panels() -> Result<BTreeMap<String, Panel>> {
    let mut session = Session::start()?;
    let Reply::Panels(rows) = session.exchange(Request::Scan)? else {
        anyhow::bail!("亮度读取失败");
    };
    ensure!(rows.len() <= 32);
    let session = Rc::new(RefCell::new(session));
    let mut result = BTreeMap::new();
    for (index, row) in rows.into_iter().enumerate() {
        ensure!(!row.key.is_empty() && !result.contains_key(&row.key));
        ensure!((1..=256).contains(&row.levels.len()) && row.levels.iter().all(|v| *v <= 100));
        result.insert(
            row.key,
            Panel {
                value: row.value,
                levels: row.levels,
                index,
                session: session.clone(),
            },
        );
    }
    Ok(result)
}

impl Panel {
    fn request(&self, request: Request) -> Result<u32> {
        match self.session.borrow_mut().exchange(request)? {
            Reply::Value(v) if v <= 100 => Ok(v),
            _ => anyhow::bail!("内屏亮度操作失败"),
        }
    }
    pub(super) fn read(&self) -> Result<u32> {
        self.request(Request::Read(self.index))
    }
    pub(super) fn set(&self, value: u32) -> Result<u32> {
        ensure!(writable_pair(self.value, value, &self.levels));
        self.request(Request::Set(self.index, value))
    }
    #[cfg(test)]
    pub(in crate::power) fn check_parameters(&self) -> Result<u32> {
        self.request(Request::CheckParameters(self.index))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_require_a_complete_bounded_line() {
        let mut buf = Vec::new();
        send(&mut buf, &Request::Scan, MAX_REQUEST).unwrap();
        send(&mut buf, &Request::Set(2, 55), MAX_REQUEST).unwrap();
        let mut input = buf.as_slice();
        assert!(matches!(
            receive(&mut input, MAX_REQUEST),
            Ok(Some(Request::Scan))
        ));
        assert!(matches!(
            receive(&mut input, MAX_REQUEST),
            Ok(Some(Request::Set(2, 55)))
        ));
        assert!(
            receive::<Request>(&mut input, MAX_REQUEST)
                .unwrap()
                .is_none()
        );
        for bytes in [b"\"Scan\"".as_slice(), b"{}\n", b"\"Scan\"junk\n"] {
            assert!(receive::<Request>(&mut &bytes[..], MAX_REQUEST).is_err());
        }
        assert!(receive::<Request>(&mut buf.as_slice(), 6).is_err());
        assert!(send(&mut Vec::new(), &Request::Scan, 6).is_err());
    }

    #[test]
    fn only_advertised_brightness_is_writable() {
        assert!(writable_pair(10, 0, &[0, 10]));
        assert!(writable_pair(100, 100, &[100]));
        assert!(!writable_pair(100, 101, &[100, 101]));
        assert!(!writable_pair(0, 9, &[0, 10]));
        assert!(!writable_pair(9, 10, &[0, 10]));
        assert!(!writable_pair(50, 50, &[]));
    }

    #[test]
    fn snapshots_larger_than_a_pipe_buffer_round_trip() {
        let rows = (0..16)
            .map(|i| Snapshot {
                key: format!("panel{i}"),
                value: 50,
                levels: (0..=100).collect(),
            })
            .collect();
        let mut bytes = Vec::new();
        send(&mut bytes, &Reply::Panels(rows), MAX_REPLY).unwrap();
        assert!(bytes.len() > 4096);
        let mut input = BufReader::with_capacity(19, bytes.as_slice());
        let Some(Reply::Panels(rows)) = receive(&mut input, MAX_REPLY).unwrap() else {
            panic!()
        };
        assert_eq!(rows.len(), 16);
        assert_eq!(rows[15].key, "panel15");
        assert_eq!(rows[15].levels.len(), 101);
    }

    #[test]
    #[ignore = "Uses real WMI brightness reads; requires LUMENARC_WMI_TEST_EXE and an internal display"]
    fn windows_wmi_sessions() {
        use std::os::windows::io::AsHandle;
        use std::time::Instant;
        use windows_sys::Win32::System::Threading::{
            GetCurrentProcess, GetExitCodeProcess, GetProcessHandleCount,
        };
        assert!(!crate::sandbox());
        fn handles() -> u32 {
            let mut count = 0;
            unsafe {
                assert_ne!(GetProcessHandleCount(GetCurrentProcess(), &mut count), 0);
            }
            count
        }
        // The first spawn initializes process-wide pipe and Windows caches.
        // Report that delta separately and check growth after a full warm-up.
        let cold = handles();
        let mut baseline = cold;
        for i in 0..=50 {
            let start = Instant::now();
            let screens = panels().unwrap();
            let first = screens.values().next().expect("内屏不可用");
            let child = first
                .session
                .borrow()
                .child
                .as_handle()
                .try_clone_to_owned()
                .unwrap();
            // Verify the same worker stays alive for follow-up reads, then
            // exits by the time the caller finishes dropping the last panel.
            if i % 5 == 0 {
                for p in screens.values() {
                    assert!(Rc::ptr_eq(&first.session, &p.session));
                    assert!(p.read().unwrap() <= 100);
                    assert_eq!(p.check_parameters().unwrap(), p.value);
                }
            }
            drop(screens);
            let elapsed = start.elapsed().as_micros();
            assert_eq!(
                unsafe { WaitForSingleObject(child.as_raw_handle(), 0) },
                WAIT_OBJECT_0
            );
            let mut exit = 0;
            assert_ne!(
                unsafe { GetExitCodeProcess(child.as_raw_handle(), &mut exit) },
                0
            );
            assert_eq!(exit, 0, "WMI worker failed in round {i}");
            drop(child);
            if i == 0 {
                baseline = handles();
                println!("WMI cold={cold} baseline={baseline}");
            } else {
                println!("WMI sample {i},{elapsed},{}", handles());
            }
        }
        let final_count = handles();
        println!("WMI final={final_count}");
        assert!(final_count <= baseline, "WMI handles grew after warm-up");
    }
}
