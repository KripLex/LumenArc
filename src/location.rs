//! Each fix uses a short-lived process. WinRT factories and RPC/TLS state
//! disappear with the worker, even if Windows keeps them after uninitializing.
use crate::{
    dir,
    ipc::{Cmd, Tx},
    sandbox,
};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    io::{Read, Write},
    os::windows::{io::AsRawHandle, process::CommandExt},
    process::{Command, Stdio},
    thread,
};
use windows_sys::Win32::{
    Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT},
    System::Threading::{CREATE_NO_WINDOW, WaitForSingleObject},
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Outcome {
    Fix([f64; 2]),
    Denied,
    Unavailable,
    Timeout,
    WorkerError,
}

const REQUEST: &[u8; 8] = b"FIX-V1\r\n";
const MAX_REPLY: u64 = 512;

fn read_position(denied: &mut bool) -> Result<[f64; 2]> {
    use windows::{Devices::Geolocation::*, Win32::System::WinRT::*};
    if sandbox() {
        if dir().join("mock-stall").exists() {
            thread::sleep(std::time::Duration::from_secs(5))
        }
        if dir().join("mock-worker-error").exists() {
            std::process::exit(3)
        }
        *denied = dir().join("denied").exists();
        ensure!(!*denied);
        return Ok(serde_json::from_slice(&std::fs::read(
            dir().join("mock-position"),
        )?)?);
    }
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            unsafe { RoUninitialize() }
        }
    }
    unsafe { RoInitialize(RO_INIT_MULTITHREADED)? }
    let _apartment = Apartment;
    let g = Geolocator::new()?;
    *denied = g.LocationStatus()? == PositionStatus::Disabled;
    ensure!(!*denied);
    let v = g
        .GetGeopositionAsyncWithAgeAndTimeout(
            windows::Foundation::TimeSpan {
                Duration: 3_000_000_000,
            },
            windows::Foundation::TimeSpan {
                Duration: 200_000_000,
            },
        )?
        .join()?
        .Coordinate()?;
    Ok([v.Latitude()?, v.Longitude()?].map(|n| (n * 100.).round() / 100.))
}

pub fn worker() -> Result<()> {
    // Never send coordinates in arguments, log files or temporary files.
    let mut request = [0; 8];
    std::io::stdin().read_exact(&mut request)?;
    ensure!(&request == REQUEST);
    let mut denied = false;
    let result = read_position(&mut denied);
    let outcome = match result {
        Ok(p) if crate::core::valid(p) => Outcome::Fix(p),
        Err(e)
            if denied
                || e.downcast_ref::<windows::core::Error>()
                    .is_some_and(|w| w.code().0 == 0x80070005u32 as i32) =>
        {
            Outcome::Denied
        }
        _ => Outcome::Unavailable,
    };
    let bytes = serde_json::to_vec(&outcome)?;
    ensure!((bytes.len() as u64) < MAX_REPLY);
    std::io::stdout().write_all(&bytes)?;
    Ok(())
}

// Keep the child in the scheduler so cancellation, shutdown and spawn
// failures all close the pipes and reap the process. Only the duplicate
// wait handle travels to the waiter.
pub struct Job {
    child: std::process::Child,
    pub id: u64,
    pub start: std::time::Instant,
}
impl Drop for Job {
    fn drop(&mut self) {
        if !matches!(self.child.try_wait(), Ok(Some(_))) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}
impl Job {
    pub fn begin(tx: &Tx, id: u64) -> Result<Self> {
        use std::os::windows::io::AsHandle;
        let start = std::time::Instant::now();
        let child = Command::new(std::env::current_exe()?)
            .arg("--location-worker")
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let mut job = Self { child, id, start };
        job.child
            .stdin
            .take()
            .ok_or_else(|| anyhow::anyhow!("stdin"))?
            .write_all(REQUEST)?;
        let wait = job.child.as_handle().try_clone_to_owned()?;
        let limit = if sandbox() && dir().join("mock-stall").exists() {
            500
        } else {
            30_000
        };
        let done = tx.clone();
        thread::Builder::new()
            .name("location-wait".into())
            .spawn(move || {
                // SAFETY: this thread owns the duplicate until the wait completes.
                let status = unsafe { WaitForSingleObject(wait.as_raw_handle(), limit) };
                drop(wait);
                let _ = done.send((Cmd::Found(id, status), None));
            })?;
        Ok(job)
    }
    fn reply(&mut self) -> Result<Outcome> {
        ensure!(self.child.try_wait()?.is_some_and(|s| s.success()));
        let mut bytes = Vec::new();
        self.child
            .stdout
            .take()
            .ok_or_else(|| anyhow::anyhow!("stdout"))?
            .take(MAX_REPLY)
            .read_to_end(&mut bytes)?;
        ensure!((bytes.len() as u64) < MAX_REPLY);
        let value: Outcome = serde_json::from_slice(&bytes)?;
        if let Outcome::Fix(p) = value {
            ensure!(crate::core::valid(p))
        }
        Ok(value)
    }
    pub fn finish(mut self, status: u32) -> Outcome {
        match status {
            WAIT_OBJECT_0 => self.reply().unwrap_or(Outcome::WorkerError),
            WAIT_TIMEOUT => Outcome::Timeout,
            _ => Outcome::WorkerError,
        }
    }
}
