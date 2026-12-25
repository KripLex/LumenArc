//! Local confirmation policy. Only a successful readback and explicit consent
//! can promote a trial. The independent process owns rollback until then.
mod dialog;
use serde::{Deserialize, Serialize};

pub const LOW: u32 = 10;
pub const DELAYS: [u8; 3] = [10, 15, 30];
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub struct Settings {
    pub seconds: u8,
    pub confirm_low: bool,
    pub verified_only: bool,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            seconds: 15,
            confirm_low: true,
            verified_only: true,
        }
    }
}
impl Settings {
    pub fn load() -> Self {
        std::fs::read(crate::dir().join("safety.json"))
            .ok()
            .and_then(|data| serde_json::from_slice::<Self>(&data).ok())
            .filter(|s| DELAYS.contains(&s.seconds))
            .unwrap_or_default()
    }
    pub fn save(self) -> bool {
        DELAYS.contains(&self.seconds)
            && crate::background::save("safety.json", &serde_json::to_vec(&self).unwrap()).is_ok()
    }
    pub fn brightness(self, percent: u32, verified: bool, manual: bool) -> Decision {
        if percent > LOW || verified {
            Decision::Direct
        } else if !manual && self.verified_only {
            Decision::Skip
        } else if !manual || self.confirm_low {
            Decision::Trial
        } else {
            Decision::Direct
        }
    }
}
#[derive(Debug, PartialEq, Eq)]
pub enum Decision {
    Direct,
    Trial,
    Skip,
}
pub fn refresh(verified: bool, manual: bool) -> Decision {
    if verified {
        Decision::Direct
    } else if manual {
        Decision::Trial
    } else {
        Decision::Skip
    }
}
pub fn short_timeout(seconds: u32) -> bool {
    (1..=60).contains(&seconds)
}

pub use crate::peripherals::protocol::{M6, MX, verified_rates};
// The scheduler holds the only handle until cancellation or completion.
// Opening the named event is the final authorization point in the child.
pub(crate) fn permit(ac: bool) -> Option<(std::os::windows::io::OwnedHandle, (String, bool))> {
    use std::os::windows::io::FromRawHandle;
    use windows_sys::Win32::{
        Foundation::{ERROR_ALREADY_EXISTS, GetLastError},
        System::Threading::CreateEventW,
    };
    static ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let name = format!(
        "Local\\LumenArc.Display.{}.{}",
        std::process::id(),
        ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    );
    let wide = crate::wide(&name);
    unsafe {
        let h = CreateEventW(std::ptr::null(), 1, 0, wide.as_ptr());
        if h.is_null() {
            return None;
        }
        let existing = GetLastError() == ERROR_ALREADY_EXISTS;
        let handle = std::os::windows::io::OwnedHandle::from_raw_handle(h);
        (!existing).then_some((handle, (name, ac)))
    }
}
pub(crate) fn authorized(
    token: Option<&(String, bool)>,
    supply: impl FnOnce() -> Option<bool>,
) -> bool {
    use windows_sys::Win32::{
        Foundation::CloseHandle,
        System::Threading::{OpenEventW, SYNCHRONIZATION_SYNCHRONIZE},
    };
    let Some((name, ac)) = token else {
        return true;
    };
    if supply() != Some(*ac) {
        return false;
    }
    unsafe {
        let h = OpenEventW(SYNCHRONIZATION_SYNCHRONIZE, 0, crate::wide(name).as_ptr());
        if h.is_null() {
            return false;
        }
        CloseHandle(h);
        true
    }
}
pub fn launch(worker: &str, req: &impl Serialize) -> anyhow::Result<bool> {
    Ok(launch_tracked(worker, req, &mut false)?.unwrap_or(false))
}
pub fn launch_tracked(
    worker: &str,
    req: &impl Serialize,
    started: &mut bool,
) -> anyhow::Result<Option<bool>> {
    use anyhow::Context;
    use std::process::{Command, Stdio};
    let mut child = Command::new(std::env::current_exe()?)
        .arg(worker)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    *started = true;
    let stdin = child.stdin.take().context("stdin")?;
    serde_json::to_writer(stdin, req)?;
    // Never kill the worker on a wall-clock timeout: it is the sole owner of
    // hardware rollback state and may legitimately wake from sleep to revert.
    match child.wait()?.code() {
        Some(0) => Ok(Some(true)),
        Some(1) => Ok(Some(false)),
        Some(3) if worker == "--brightness-worker" => Ok(None),
        _ => anyhow::bail!("参数试用进程未确认结果"),
    }
}

pub fn confirm(parameter: &str, from: String, to: String) -> bool {
    let seconds = Settings::load().seconds;
    dialog::show(parameter, from, to, seconds)
}

#[cfg(test)]
fn wait_for_choice(
    rx: std::sync::mpsc::Receiver<bool>,
    timeout: std::time::Duration,
    mut tick: impl FnMut(std::time::Duration),
) -> bool {
    use std::{
        sync::mpsc::RecvTimeoutError,
        time::{Duration, Instant},
    };
    let start = Instant::now();
    loop {
        let left = timeout.saturating_sub(start.elapsed());
        if !left.is_zero() {
            tick(left);
        }
        let wait = timeout
            .saturating_sub(start.elapsed())
            .min(Duration::from_secs(1));
        match rx.recv_timeout(wait) {
            Ok(keep) => return keep && start.elapsed() < timeout,
            Err(RecvTimeoutError::Disconnected) => return false,
            Err(RecvTimeoutError::Timeout) if start.elapsed() >= timeout => return false,
            Err(RecvTimeoutError::Timeout) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_explicit_confirmation_keeps_new_rate() {
        use std::{sync::mpsc::channel, time::Duration};
        let (tx, rx) = channel();
        assert!(!wait_for_choice(rx, Duration::from_millis(5), |_| {}));
        drop(tx);
        for keep in [true, false] {
            let (tx, rx) = channel();
            tx.send(keep).unwrap();
            assert_eq!(wait_for_choice(rx, Duration::from_secs(15), |_| {}), keep);
        }
        let (tx, rx) = channel();
        drop(tx);
        assert!(!wait_for_choice(rx, Duration::from_secs(15), |_| {}));
    }

    #[test]
    fn defaults_require_confirmation_only_for_new_risky_values() {
        use Decision::*;
        let mut s = Settings::default();
        assert_eq!(s.brightness(11, false, true), Direct);
        assert_eq!(s.brightness(10, false, true), Trial);
        assert_eq!(s.brightness(0, false, false), Skip);
        assert_eq!(s.brightness(0, true, false), Direct);
        s.confirm_low = false;
        assert_eq!(s.brightness(5, false, true), Direct);
        assert_eq!(s.brightness(5, false, false), Skip);
        s.verified_only = false;
        assert_eq!(s.brightness(5, false, false), Trial);
        assert_eq!(refresh(false, false), Skip);
        assert_eq!(refresh(false, true), Trial);
        assert_eq!(refresh(true, true), Direct);
        assert!(!short_timeout(0) && short_timeout(60) && !short_timeout(120));
        assert_eq!(verified_rates(0), &[125, 250, 500, 1000, 2000, 4000, 8000]);
        assert_eq!(verified_rates(1), &[125, 250, 500, 1000]);
        for i in [2, 3] {
            assert_eq!(verified_rates(i), &[125, 500, 1000])
        }
        assert!(verified_rates(4).is_empty());
    }

    #[test]
    fn dialog_colorref_and_countdown_ratio_behave_within_bounds() {
        assert_eq!(dialog::colorref(0x60cdff), 0xffcd60);
        assert_eq!(dialog::colorref(0x181b20), 0x201b18);
        assert_eq!(
            dialog::remaining_ratio(
                std::time::Duration::from_secs(15),
                std::time::Duration::from_secs(15)
            ),
            1.0
        );
        assert_eq!(
            dialog::remaining_ratio(
                std::time::Duration::from_secs(0),
                std::time::Duration::from_secs(15)
            ),
            0.0
        );
        assert_eq!(
            dialog::remaining_ratio(
                std::time::Duration::from_secs(20),
                std::time::Duration::from_secs(15)
            ),
            1.0
        );
        assert_eq!(
            dialog::remaining_ratio(std::time::Duration::from_secs(5), std::time::Duration::ZERO),
            0.0
        );
    }
}
