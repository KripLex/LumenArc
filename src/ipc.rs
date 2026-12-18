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
    Get,
    Check,
    Paint(usize, bool),
    Save(Config),
    Import(Config),
    Retry(usize),
    ClearSamples,
    Pause,
    Restore(usize),
    Resume,
    Locate,
    Clear,
    Quit,
    Tick,
    #[serde(skip)]
    Found(u64, u32),
}
#[derive(Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct View {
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
pub type Tx = Sender<(Cmd, Option<Sender<View>>)>;
fn session() -> u32 {
    let mut s = 0;
    unsafe { assert_ne!(ProcessIdToSessionId(std::process::id(), &mut s), 0) }
    s
}
fn name() -> String {
    format!(r"\\.\pipe\LumenArc.{}.{}", session(), crate::instance())
}
fn send(f: &mut File, v: &impl Serialize) -> Result<()> {
    let mut frame = Vec::with_capacity(512);
    frame.extend([0; 4]);
    serde_json::to_writer(&mut frame, v)?;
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
    use std::os::windows::fs::OpenOptionsExt;
    for _ in 0..100 {
        if let Ok(mut f) = OpenOptions::new()
            .read(true)
            .write(true)
            .security_qos_flags(SECURITY_IDENTIFICATION)
            .open(name())
        {
            send(&mut f, &c)?;
            return read(&mut f);
        }
        thread::sleep(Duration::from_millis(20))
    }
    anyhow::bail!("后台未连接")
}
fn handle(f: &mut File, tx: &Tx) -> Result<()> {
    let mut id = 0;
    ensure!(
        unsafe { GetNamedPipeClientSessionId(f.as_raw_handle(), &mut id) } != 0 && id == session()
    );
    let c: Cmd = read(f)?;
    ensure!(!matches!(
        c,
        Cmd::Found(..) | Cmd::Tick | Cmd::Paint(3.., _) | Cmd::Restore(2..) | Cmd::Retry(2..)
    ));
    let quit = matches!(c, Cmd::Quit);
    let (s, r) = channel();
    tx.send((c, Some(s)))?;
    let result = send(f, &r.recv_timeout(Duration::from_secs(2))?);
    if quit {
        tx.send((Cmd::Quit, None))?;
    }
    result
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
        assert_ne!(
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                windows_sys::w!("D:P(A;;GA;;;OW)"),
                1,
                &mut sd,
                null_mut()
            ),
            0
        );
        let sa = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as _,
            lpSecurityDescriptor: sd,
            bInheritHandle: 0,
        };
        loop {
            let h = CreateNamedPipeW(
                crate::wide(&name()).as_ptr(),
                PIPE_ACCESS_DUPLEX,
                PIPE_REJECT_REMOTE_CLIENTS,
                8,
                65536,
                65536,
                0,
                &sa,
            );
            if h == INVALID_HANDLE_VALUE {
                thread::sleep(Duration::from_millis(100));
                continue;
            }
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
