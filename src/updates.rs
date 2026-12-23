//! Release discovery and user-confirmed Windows updates.
mod download;
pub mod install;
use crate::ipc::{Cmd, Tx};
use semver::Version;
use serde::{Deserialize, Serialize};
use std::{
    ffi::c_void,
    ptr::{null, null_mut},
};
use windows_sys::{Win32::Networking::WinHttp::*, core::w};

pub const REPO: &str = env!("CARGO_PKG_REPOSITORY");
pub const RELEASES: &str = concat!(env!("CARGO_PKG_REPOSITORY"), "/releases/latest");
const DAY: i64 = 86400;
const FILE: &str = "updates.json";

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Updates {
    pub automatic: bool,
    pub checked: Option<i64>,
    latest: Option<String>,
    pub checking: bool,
    pub failed: bool,
    #[serde(default)]
    pub storage_error: bool,
    #[serde(skip)]
    unreadable: bool,
    #[serde(skip)]
    retry_at: i64,
}

// Offline fixtures remain the default for isolated regression tests.
pub(super) fn online_test() -> bool {
    cfg!(debug_assertions) && crate::sandbox() && crate::dir().join("test-online-update").is_file()
}
fn stable(tag: &str) -> Option<Version> {
    if tag.len() > 64 {
        return None;
    }
    Version::parse(tag.strip_prefix('v').unwrap_or(tag))
        .ok()
        .filter(|v| v.pre.is_empty() && v.build.is_empty())
}

impl Updates {
    pub fn load() -> Self {
        let bytes = match std::fs::read(crate::dir().join(FILE)) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Self::default(),
            other => other.ok(),
        };
        let Some(mut state) = bytes.and_then(|b| serde_json::from_slice::<Self>(&b).ok()) else {
            return Self {
                unreadable: true,
                storage_error: true,
                ..Default::default()
            };
        };
        state.checking = false;
        state.latest = state.latest.filter(|tag| stable(tag).is_some());
        state
    }
    pub fn available(&self) -> Option<&str> {
        let tag = self.latest.as_deref()?;
        stable(tag)?
            .cmp_precedence(&Version::parse(env!("CARGO_PKG_VERSION")).ok()?)
            .is_gt()
            .then_some(tag)
    }
    fn save(&self) -> bool {
        if self.unreadable {
            return false;
        }
        let mut saved = self.clone();
        saved.storage_error = false;
        saved.checking = false;
        crate::background::save(FILE, &serde_json::to_vec(&saved).unwrap()).is_ok()
    }
    pub fn toggle(&mut self, enabled: bool) -> bool {
        let old = self.automatic;
        self.automatic = enabled;
        if self.save() {
            self.storage_error = false;
            true
        } else {
            self.automatic = old;
            false
        }
    }
    pub fn start(&mut self, tx: &Tx) {
        if self.checking {
            return;
        }
        let tx = tx.clone();
        self.checking = true;
        if std::thread::Builder::new()
            .name("release-check".into())
            .spawn(move || {
                let result = if crate::sandbox() && !online_test() {
                    None
                } else {
                    fetch()
                };
                let _ = tx.send((Cmd::UpdateResult(result), None));
            })
            .is_err()
        {
            self.checking = false;
            self.failed = true;
            self.checked = Some(jiff::Timestamp::now().as_second());
        }
    }
    pub fn finish(&mut self, tag: Option<String>, now: i64, read_only: bool) {
        self.checking = false;
        self.failed = tag.is_none();
        if tag.is_some() {
            self.latest = tag
        }
        self.checked = Some(now);
        self.storage_error = read_only || !self.save();
        self.retry_at = now + 60;
    }
    pub fn retry_save(&mut self, now: i64, next: &mut i64) {
        if !self.storage_error || self.unreadable {
            return;
        }
        if now >= self.retry_at {
            self.storage_error = !self.save();
            self.retry_at = now + 60;
        }
        if self.storage_error {
            *next = (*next).min(self.retry_at)
        }
    }
    pub fn due(&self, now: i64) -> Option<i64> {
        if !self.automatic || self.checking {
            return None;
        }
        Some(
            self.checked
                .filter(|t| *t <= now)
                .map_or(now, |t| t.saturating_add(DAY)),
        )
    }
}

fn release_version(location: &str) -> Option<String> {
    let tag = location.strip_prefix(concat!(env!("CARGO_PKG_REPOSITORY"), "/releases/tag/"))?;
    Some(stable(tag)?.to_string())
}
struct Handle(*mut c_void);
impl Handle {
    fn new(raw: *mut c_void) -> Option<Self> {
        (!raw.is_null()).then(|| Self(raw))
    }
}
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            WinHttpCloseHandle(self.0);
        }
    }
}

fn fetch() -> Option<String> {
    // Fixed HTTPS origin, system certificate checks, no redirects or credentials.
    unsafe {
        let session = Handle::new(WinHttpOpen(
            w!("LumenArc"),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            null(),
            null(),
            0,
        ))?;
        if WinHttpSetTimeouts(session.0, 5000, 5000, 5000, 8000) == 0 {
            return None;
        }
        let server = Handle::new(WinHttpConnect(session.0, w!("github.com"), 443, 0))?;
        let request = Handle::new(WinHttpOpenRequest(
            server.0,
            w!("HEAD"),
            w!("/KripLex/LumenArc/releases/latest"),
            null(),
            null(),
            null(),
            WINHTTP_FLAG_SECURE,
        ))?;
        let flags =
            WINHTTP_DISABLE_REDIRECTS | WINHTTP_DISABLE_COOKIES | WINHTTP_DISABLE_AUTHENTICATION;
        if WinHttpSetOption(
            request.0,
            WINHTTP_OPTION_DISABLE_FEATURE,
            (&raw const flags).cast(),
            4,
        ) == 0
            || WinHttpSendRequest(request.0, null(), 0, null(), 0, 0, 0) == 0
            || WinHttpReceiveResponse(request.0, null_mut()) == 0
        {
            return None;
        }
        let mut status = 0u32;
        let mut size = 4;
        if WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            null(),
            (&raw mut status).cast(),
            &mut size,
            null_mut(),
        ) == 0
            || !matches!(status, 301 | 302 | 303 | 307 | 308)
        {
            return None;
        }
        // Read only the Location header. Never follow or open the supplied URL.
        let mut location = [0u16; 512];
        size = std::mem::size_of_val(&location) as u32;
        if WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_LOCATION,
            null(),
            location.as_mut_ptr().cast(),
            &mut size,
            null_mut(),
        ) == 0
        {
            return None;
        }
        let end = location.iter().position(|c| *c == 0)?;
        release_version(&String::from_utf16(&location[..end]).ok()?)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stable_releases_only() {
        let prefix = format!("{REPO}/releases/tag/");
        assert_eq!(
            release_version(&format!("{prefix}v0.10.1")).as_deref(),
            Some("0.10.1")
        );
        for tag in [
            "1.0.0-beta",
            "v999.0.0+build.1",
            "invalid",
            "v1.2.3/other",
            "1.2.3?redirect=1",
        ] {
            assert!(release_version(&format!("{prefix}{tag}")).is_none());
        }
        assert!(release_version("https://github.com/other/project/releases/tag/v9.9.9").is_none());
        assert!(stable("v0.10.0").unwrap() > stable("v0.9.9").unwrap());
    }
    #[test]
    fn check_schedule_and_version() {
        let mut s = Updates::default();
        assert_eq!(s.due(100), None);
        s.automatic = true;
        assert_eq!(s.due(100), Some(100));
        s.checking = true;
        assert_eq!(s.due(100), None);
        s.finish(Some(env!("CARGO_PKG_VERSION").into()), 100, true);
        assert!(s.available().is_none());
        assert_eq!(s.due(101), Some(100 + DAY));
        s.finish(Some("999.0.0".into()), 200, true);
        assert!(s.available().is_some());
        s.finish(None, 300, true);
        assert!(s.failed && s.available().is_some());
    }
    #[test]
    #[ignore = "queries the public GitHub latest release"]
    fn live_release() {
        println!("latest {}", fetch().expect("GitHub release unavailable"));
    }
}
