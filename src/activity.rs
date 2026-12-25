//! Bounded local history. Only typed values cross the persistence boundary.
//! Device paths, friendly names and raw diagnostic messages stay out of it.
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

const FILE: &str = "activity.json";
const LIMIT: usize = 500;
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum Target {
    App,
    Windows,
    Screen(u32),
    Refresh(u32),
    Timeout(usize, bool),
    Mode(bool),
}
impl Target {
    pub fn category(self) -> u8 {
        match self {
            Self::App | Self::Windows => 1,
            Self::Screen(_) => 2,
            Self::Refresh(_) => 5,
            Self::Timeout(..) => 3,
            Self::Mode(_) => 4,
        }
    }
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum Source {
    Manual,
    External,
    Fixed,
    Sunrise,
    Sunset,
    Supply,
    Resume,
    Restore,
    Schedule,
}
impl Source {
    pub fn plan(mode: u8, day: Option<bool>, boundary: bool) -> Self {
        match (mode, day, boundary) {
            (1, _, true) => Self::Fixed,
            (2, Some(true), true) => Self::Sunrise,
            (2, Some(false), true) => Self::Sunset,
            _ => Self::Schedule,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Manual => "手动调整",
            Self::External => "系统外部变更",
            Self::Fixed => "定时",
            Self::Sunrise => "日出",
            Self::Sunset => "日落",
            Self::Supply => "供电切换",
            Self::Resume => "恢复计划",
            Self::Restore => "恢复原值",
            Self::Schedule => "自动计划",
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Change {
    pub at: i64,
    pub target: Target,
    pub before: u32,
    pub after: u32,
    pub source: Source,
    pub failed: bool,
}
impl Change {
    pub fn parts(&self) -> (String, String, String) {
        use crate::power::{MODES, TIMEOUTS};
        let supply = |ac| if ac { "插电" } else { "电池" };
        let label = match self.target {
            Target::App => "应用颜色".into(),
            Target::Windows => "Windows 颜色".into(),
            Target::Refresh(n) => format!("屏幕 {n} 刷新率"),
            Target::Screen(n) => format!("屏幕 {n} 亮度"),
            Target::Timeout(i, ac) => {
                format!("{} · {}", supply(ac), TIMEOUTS.get(i).unwrap_or(&"待机"))
            }
            Target::Mode(ac) => format!("{} · 电源模式", supply(ac)),
        };
        let value = |n: u32| match self.target {
            Target::App | Target::Windows => if n == 1 { "浅色" } else { "深色" }.to_owned(),
            Target::Refresh(_) => crate::refresh::hz(n),
            Target::Screen(_) => format!("{n}%"),
            Target::Timeout(i, _) => crate::power::duration_label(i, n),
            Target::Mode(_) => MODES.get(n as usize).unwrap_or(&"未知").to_string(),
        };
        (label, value(self.before), value(self.after))
    }
}
#[derive(Default)]
pub struct Journal {
    pub rows: VecDeque<Change>,
    pub revision: u64,
    pub error: bool,
    dirty: bool,
    unread: bool,
}
impl Journal {
    pub fn load() -> Self {
        let path = crate::dir().join(FILE);
        let read = || -> anyhow::Result<VecDeque<Change>> {
            anyhow::ensure!(path.metadata()?.len() <= 256 * 1024);
            Ok(serde_json::from_slice(&std::fs::read(&path)?)?)
        };
        match read() {
            Ok(mut rows) => {
                rows.truncate(LIMIT);
                Self {
                    rows,
                    ..Default::default()
                }
            }
            Err(e)
                if e.downcast_ref::<std::io::Error>()
                    .is_some_and(|e| e.kind() == std::io::ErrorKind::NotFound) =>
            {
                Self::default()
            }
            Err(_) => Self {
                error: true,
                unread: true,
                ..Default::default()
            },
        }
    }
    pub fn push(&mut self, change: Change) {
        if change.before == change.after {
            return;
        }
        let index = self
            .rows
            .iter()
            .position(|r| r.target == change.target && r.at <= change.at);
        if let Some(i) = index {
            let old = &self.rows[i];
            if change.failed
                && old.failed
                && old.before == change.before
                && old.after == change.after
                && old.source == change.source
                && change.at.abs_diff(old.at) < 60
            {
                return;
            }
            if matches!(change.target, Target::Screen(_))
                && !change.failed
                && !old.failed
                && matches!(change.source, Source::Manual | Source::External)
                && old.source == change.source
                && old.after == change.before
                && change.at.abs_diff(old.at) <= 2
            {
                let before = old.before;
                self.rows.remove(i);
                self.dirty = true;
                self.push(Change { before, ..change });
                return;
            }
        }
        let pos = self.rows.partition_point(|r| r.at > change.at);
        self.rows.insert(pos, change);
        self.rows.truncate(LIMIT);
        self.dirty = true;
    }
    pub fn pending(&self) -> bool {
        self.dirty
    }
    pub fn flush(&mut self) {
        if !self.dirty {
            if self.unread {
                let recovered = Self::load();
                if !recovered.error {
                    self.rows = recovered.rows;
                    self.error = false;
                    self.unread = false;
                    self.revision = self.revision.wrapping_add(1);
                }
            }
            return;
        }
        if self.unread {
            let mut prior = Self::load();
            if prior.unread {
                // Only quarantine a readable, invalid file. Never replace a locked journal.
                let path = crate::dir().join(FILE);
                let Ok(mut file) = std::fs::File::open(&path) else {
                    return;
                };
                use std::io::Read;
                let mut bytes = Vec::new();
                if (&mut file)
                    .take(256 * 1024 + 1)
                    .read_to_end(&mut bytes)
                    .is_err()
                    || serde_json::from_slice::<VecDeque<Change>>(&bytes).is_ok()
                {
                    return;
                }
                drop(file);
                if std::fs::rename(
                    &path,
                    path.with_extension(format!(
                        "broken-{}",
                        jiff::Timestamp::now().as_nanosecond()
                    )),
                )
                .is_err()
                {
                    return;
                }
                prior = Self::default();
            }
            for event in self.rows.drain(..).rev() {
                prior.push(event)
            }
            self.rows = prior.rows;
            self.unread = false;
        }
        self.error = serde_json::to_vec(&self.rows)
            .ok()
            .is_none_or(|bytes| crate::background::save(FILE, &bytes).is_err());
        if !self.error {
            self.revision = self.revision.wrapping_add(1);
            self.dirty = false;
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_typed_history_and_coalescing() {
        let mut log = Journal::default();
        let mut e = Change {
            at: 1,
            target: Target::Screen(1),
            before: 55,
            after: 55,
            source: Source::Manual,
            failed: false,
        };
        log.push(e.clone());
        assert!(log.rows.is_empty());
        e.after = 60;
        log.push(e.clone());
        e.before = 60;
        e.after = 70;
        e.at = 3;
        log.push(e.clone());
        assert_eq!(log.rows.len(), 1);
        assert_eq!(log.rows[0].before, 55);
        e.failed = true;
        log.push(e.clone());
        log.push(e.clone());
        assert_eq!(log.rows.len(), 2);
        for i in 4..510 {
            e.at = i;
            e.failed = false;
            e.source = Source::Fixed;
            log.push(e.clone())
        }
        assert_eq!(log.rows.len(), 500);
        assert_eq!(log.rows[0].at, 509);
        let bytes = serde_json::to_vec(&log.rows).unwrap();
        assert_eq!(
            serde_json::from_slice::<VecDeque<Change>>(&bytes).unwrap(),
            log.rows
        );
        assert_eq!(Target::App.category(), 1);
        assert_eq!(Target::Windows.category(), 1);
        assert_eq!(Target::Screen(1).category(), 2);
        assert_eq!(Target::Timeout(0, true).category(), 3);
        assert_eq!(Target::Mode(false).category(), 4);
        let sample = Change {
            at: 10,
            target: Target::Screen(2),
            before: 70,
            after: 40,
            source: Source::Sunset,
            failed: false,
        };
        assert_eq!(
            sample.parts(),
            ("屏幕 2 亮度".into(), "70%".into(), "40%".into())
        );
    }
}
