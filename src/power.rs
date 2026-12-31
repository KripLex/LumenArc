//! Display and power schedules. Only the worker owns device handles and original values.
mod brightness;
mod hardware;
pub(crate) use brightness::worker as brightness_worker;
pub(crate) use hardware::wmi_worker;
pub(crate) use hardware::{screen_id, supply};
#[cfg(test)]
mod tests;
use crate::activity::{Change, Source, Target};
use crate::{
    core::{Plan, Stamp, schedule},
    ipc::{Cmd, Tx},
};
use jiff::ZonedDateTime;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
};

// Physical enumeration still caps each scan at 16. Profiles also include
// disconnected devices, for example monitors at another docking station.
pub const MAX_SAVED_SCREENS: usize = 64;
const MAX_ORIGINALS: usize = 128;
pub const GROUPS: [&str; 3] = ["显示参数", "待机设置", "电源模式"];
pub const MODES: [&str; 3] = ["最佳能效", "平衡", "最佳性能"];
pub const TIMEOUTS: [&str; 3] = ["关闭屏幕", "进入睡眠", "睡眠后休眠"];
// AC day/night, then DC day/night.
pub type Values = [u32; 4];
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum Mode {
    Efficiency,
    #[default]
    Balanced,
    Performance,
}
impl Mode {
    pub fn at(n: u32) -> Self {
        match n {
            0 => Self::Efficiency,
            2 => Self::Performance,
            _ => Self::Balanced,
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Rules {
    pub plans: [Plan; 3],
    pub enabled: [bool; 3],
    pub unified: bool,
    pub brightness: Values,
    pub screens: BTreeMap<String, Values>,
    pub seconds: [Values; 3],
    pub modes: [Mode; 4],
}
impl Default for Rules {
    fn default() -> Self {
        Self {
            enabled: [false; 3],
            plans: [Plan {
                mode: 1,
                times: [420, 1140],
                offsets: [0, 0],
            }; 3],
            unified: true,
            brightness: [80, 40, 60, 25],
            screens: BTreeMap::new(),
            seconds: [
                [600, 300, 300, 120],
                [1800, 1200, 600, 300],
                [7200, 3600, 1800, 900],
            ],
            modes: [
                Mode::Performance,
                Mode::Balanced,
                Mode::Balanced,
                Mode::Efficiency,
            ],
        }
    }
}
impl Rules {
    pub fn valid(&self) -> bool {
        self.plans.iter().all(|p| {
            matches!(p.mode, 1 | 2)
                && p.times[0] != p.times[1]
                && p.times.iter().all(|t| (0..1440).contains(t))
                && p.offsets.iter().all(|t| (-120..=120).contains(t))
        }) && self.screens.len() <= MAX_SAVED_SCREENS
            && self.screens.keys().all(|k| {
                k.len() <= 64
                    && !k.is_empty()
                    && k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            })
            && self
                .brightness
                .iter()
                .chain(self.screens.values().flatten())
                .all(|v| *v <= 100)
            && self
                .seconds
                .iter()
                .flatten()
                .all(|v| *v <= MAX_RULE_SECONDS && *v % 60 == 0)
    }
    pub fn include_connected(&mut self, screens: &[(String, String)]) -> Result<(), &'static str> {
        if self.unified || !self.enabled[0] {
            return Ok(());
        }
        let missing = screens
            .iter()
            .filter(|(id, _)| !self.screens.contains_key(id))
            .count();
        if self.screens.len() + missing > MAX_SAVED_SCREENS {
            return Err("已达到 64 台屏幕的配置上限，请先移除离线配置或停用计划");
        }
        for (id, _) in screens {
            self.screens.entry(id.clone()).or_insert(self.brightness);
        }
        if self.screens.is_empty() {
            return Err("请先检测可调节的显示器");
        }
        Ok(())
    }
    pub fn copy_group(&mut self, from: &Self, g: usize) {
        self.plans[g] = from.plans[g];
        self.enabled[g] = from.enabled[g];
        match g {
            0 => {
                self.unified = from.unified;
                self.brightness = from.brightness;
                self.screens.clone_from(&from.screens)
            }
            1 => self.seconds = from.seconds,
            _ => self.modes = from.modes,
        }
    }
    pub fn changed(&self, other: &Self, g: usize) -> bool {
        self.plans[g] != other.plans[g]
            || self.enabled[g] != other.enabled[g]
            || match g {
                0 => {
                    self.unified != other.unified
                        || self.brightness != other.brightness
                        || self.screens != other.screens
                }
                1 => self.seconds != other.seconds,
                _ => self.modes != other.modes,
            }
    }
}
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Report {
    #[serde(skip)]
    pub changes: Vec<Change>,
    #[serde(default)]
    pub readings: [Option<i64>; 3],
    #[serde(default)]
    pub brightness: Vec<u32>,
    #[serde(default)]
    pub verified_low: BTreeMap<String, Vec<u32>>,
    #[serde(default)]
    pub low_targets: BTreeMap<String, Vec<u32>>,
    #[serde(default)]
    pub held: [bool; 3],
    pub ac: Option<bool>,
    #[serde(default)]
    pub pending: [bool; 3],
    #[serde(default)]
    pub revision: [u64; 3],
    #[serde(default)]
    pub unreadable: BTreeSet<String>,
    #[serde(default)]
    pub incomplete: bool,
    #[serde(default)]
    pub screens_scanned: bool,
    #[serde(default)]
    pub discovery: u64,
    // Internal request fence is independent of the version shown to the editor.
    #[serde(skip)]
    pub scan_request: u64,
    pub screens: Vec<(String, String)>,
    pub next: [Option<Stamp>; 3],
    pub status: [Vec<String>; 3],
    pub originals: [Vec<String>; 3],
    #[serde(default)]
    pub faults: [bool; 3],
    pub unavailable: [[bool; 3]; 2],
}
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct History {
    seen: BTreeMap<String, Seen>,
    // Shared with timeout checkpoints so either file may lag after a failed save.
    #[serde(default)]
    supply_epoch: u64,
    // Keep the old keys as evidence of ownership while backups are unreadable.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    reset_pending: bool,
    // Before the first successful backup read, the disk AC bit may be stale.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    startup_sample: Option<bool>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    startup_reset: bool,
    // A checkpoint can outlive a failed state.json save. Link it to the
    // deferred startup observations that have already been consumed.
    #[serde(default, skip_serializing_if = "is_zero_epoch")]
    startup_id: u64,
    // Earlier boots may already have been consumed by a checkpoint that
    // cannot be read yet. Keep their boundaries until it is available.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    earlier_starts: Vec<Startup>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    resolved_prefix: Vec<u64>,
    #[serde(default, skip_serializing_if = "is_zero_epoch")]
    resolved_startup: u64,
    #[serde(default)]
    ac: Option<bool>,
    #[serde(default, skip_serializing_if = "is_zero_groups")]
    group_revisions: [u32; 3],
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
struct Startup {
    id: u64,
    sample: Option<bool>,
    reset: bool,
}
fn is_zero_groups(v: &[u32; 3]) -> bool {
    *v == [0; 3]
}
// Local metadata only. Retain IDs for current profiles, with a monotonic
// serial so deleting and recreating a profile cannot resurrect its old hold,
// and per-group revisions so disable/re-enable or plan edits survive failed
// state.json writes across restarts.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct ScreenVersions {
    #[serde(default)]
    serial: u32,
    #[serde(default)]
    active: BTreeMap<String, u32>,
    #[serde(default)]
    groups: [u32; 3],
}
impl ScreenVersions {
    pub fn valid(&self, rules: &Rules) -> bool {
        self.active.len() <= MAX_SAVED_SCREENS
            && self
                .active
                .iter()
                .all(|(id, &rev)| rev <= self.serial && rules.screens.contains_key(id))
    }
    pub fn updated(&self, old: &Rules, new: &Rules) -> anyhow::Result<Self> {
        let mut versions = self.clone();
        for (g, rev) in versions.groups.iter_mut().enumerate() {
            if old.plans[g] != new.plans[g] || old.enabled[g] != new.enabled[g] {
                *rev = rev.checked_add(1).unwrap_or(1);
            }
        }
        versions.active.retain(|id, _| new.screens.contains_key(id));
        for id in new
            .screens
            .keys()
            .filter(|id| !old.screens.contains_key(*id))
        {
            versions.serial = versions
                .serial
                .checked_add(1)
                .ok_or_else(|| anyhow::anyhow!("屏幕配置版本已耗尽"))?;
            versions.active.insert(id.clone(), versions.serial);
        }
        Ok(versions)
    }
    fn revision(&self, id: &str) -> u32 {
        self.active.get(id).copied().unwrap_or_default()
    }
    fn group_revision(&self, g: usize) -> u32 {
        self.groups[g]
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
struct Seen {
    ac: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    resolved_prefix: Vec<u64>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    needs_readback: bool,
    #[serde(default, skip_serializing_if = "is_zero_epoch")]
    resolved_startup: u64,
    #[serde(default, skip_serializing_if = "is_zero_epoch")]
    supply_epoch: u64,
    previous: Option<Stamp>,
    next: Option<Stamp>,
    target: u32,
    actual: u32,
    held: bool,
    #[serde(default)]
    since: Option<Stamp>,
    #[serde(default)]
    offline: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    replug_raw: Option<u32>,
    // A saved screen profile can disappear while state.json is still stale.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    profiled: bool,
    #[serde(default, skip_serializing_if = "is_zero")]
    profile_revision: u32,
    #[serde(default, skip_serializing_if = "is_zero")]
    group_revision: u32,
}
fn is_zero_epoch(n: &u64) -> bool {
    *n == 0
}
fn is_zero(n: &u32) -> bool {
    *n == 0
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
struct Original {
    group: usize,
    label: String,
    raw: u32,
    display: String,
    // Old snapshots lack this acknowledgement. Reapply their timeout scheme once.
    #[serde(default)]
    applied: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    intent: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    range: Option<[u32; 2]>,
    // Only serialized during the prepare phase, before any device write.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    provisional: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    checkpoint: Option<Seen>,
}
type Originals = BTreeMap<String, Original>;
const ORIGINAL_FILE: &str = "power-originals.json";
#[derive(Clone, Copy)]
enum Kind {
    Screen,
    Timeout(usize, bool),
    Mode(bool),
}
const MAX_RULE_SECONDS: u32 = 24 * 60 * 60;
// Conservative write policy for sentinel-like indices, not a Windows
// definition of "never". Ordinary custom values above our UI limit are valid.
fn suspect_timeout(seconds: u32) -> bool {
    seconds >= i32::MAX as u32
}
pub fn duration_label(i: usize, n: u32) -> String {
    if suspect_timeout(n) {
        return "超时值异常".into();
    }
    Kind::Timeout(i, false).format(n, 0, u32::MAX)
}
impl Kind {
    fn format(self, x: u32, min: u32, max: u32) -> String {
        match self {
            Kind::Screen => format!(
                "{}%",
                (u64::from(x.saturating_sub(min)) * 100 + u64::from((max - min) / 2))
                    / u64::from((max - min).max(1))
            ),
            Kind::Mode(_) => MODES.get(x as usize).unwrap_or(&"未知").to_string(),
            Kind::Timeout(2, _) if x == 0 => "系统自适应".into(),
            Kind::Timeout(..) if x == 0 => "永不".into(),
            Kind::Timeout(..) if x.is_multiple_of(60) => format!("{} 分钟", x / 60),
            Kind::Timeout(..) => format!("{x} 秒"),
        }
    }
}
impl Original {
    fn skip_timeout(&self) -> bool {
        self.group == 1 && suspect_timeout(self.raw)
    }
    fn valid(&self, id: &str) -> bool {
        match self.group {
            0 => self.range.is_none_or(|[min, max]| {
                min < max
                    && (min..=max).contains(&self.raw)
                    && self.display == Kind::Screen.format(self.raw, min, max)
            }),
            1 => {
                let Some((scheme, rest)) =
                    id.strip_prefix("timeout-").and_then(|s| s.split_once('-'))
                else {
                    return false;
                };
                let Some((field, source)) = rest.split_once('-') else {
                    return false;
                };
                scheme.len() == 32
                    && scheme.bytes().all(|b| b.is_ascii_hexdigit())
                    && matches!(source, "true" | "false")
                    && field.parse::<usize>().is_ok_and(|i| {
                        i < 3
                            && self.display
                                == Kind::Timeout(i, source == "true").format(self.raw, 0, u32::MAX)
                    })
            }
            2 => {
                matches!(id, "mode-true" | "mode-false")
                    && self.raw <= 2
                    && self.display == Kind::Mode(true).format(self.raw, 0, 2)
            }
            _ => false,
        }
    }
}

// Bind the confirmation to the records it displayed, excluding activation bookkeeping.
fn snapshot_revision(records: &Originals, g: usize) -> u64 {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut hasher = DefaultHasher::new();
    for (id, v) in records.iter().filter(|(_, v)| v.group == g) {
        (id, &v.label, v.raw, &v.display, v.range).hash(&mut hasher);
        if v.skip_timeout() {
            "skip-timeout".hash(&mut hasher);
        }
    }
    hasher.finish()
}

struct Device {
    id: String,
    label: String,
    kind: Kind,
    raw: u32,
    min: u32,
    max: u32,
    levels: Vec<u32>,
    port: hardware::Port,
}
struct Adjustment<'a> {
    dev: &'a mut Device,
    target: Option<u32>,
    observation: Option<Seen>,
    needs_backup: bool,
    manual: bool,
}
impl Device {
    // Called during planning only. Never perform device I/O before the
    // entire set of required originals and intents has been saved.
    fn prepare_backup(&self, original: Option<&Original>, target: u32) -> Option<Original> {
        let changing_timeout = matches!(self.kind, Kind::Timeout(..)) && target != self.raw;
        if let Some(old) = original
            && (!changing_timeout || (!old.applied && old.intent == Some(target)))
        {
            return None;
        }
        let mut item = original.cloned().unwrap_or_else(|| Original {
            group: self.group(),
            label: self.label.clone(),
            raw: self.raw,
            display: self.backup_display(self.raw),
            applied: true,
            provisional: false,
            checkpoint: None,
            intent: None,
            range: matches!(self.kind, Kind::Screen).then_some([self.min, self.max]),
        });
        if changing_timeout {
            item.checkpoint = None;
            item.intent = Some(target);
            item.applied = false;
        }
        Some(item)
    }
    fn step_brightness(&self, increase: bool) -> u32 {
        let level = self.display_value(self.raw);
        let percent = if increase {
            (level + 5).min(100)
        } else {
            level.saturating_sub(5)
        };
        if level == percent {
            return self.raw;
        }
        let next = self.raw_brightness(percent);
        // A 5% step may fall between two widely spaced firmware levels.
        if next != self.raw {
            return next;
        }
        self.levels
            .iter()
            .copied()
            .filter(|&n| if increase { n > self.raw } else { n < self.raw })
            .min_by_key(|n| n.abs_diff(self.raw))
            .unwrap_or(self.raw)
    }
    // Nearest hardware levels are monotone. Index this prefix by requested percentage.
    fn low_targets(&self) -> Vec<u32> {
        (0..=100)
            .map(|v| self.display_value(self.raw_brightness(v)))
            .take_while(|&v| v <= crate::safety::LOW)
            .collect()
    }
    fn raw_brightness(&self, percent: u32) -> u32 {
        let raw =
            self.min + ((u64::from(self.max - self.min) * u64::from(percent) + 50) / 100) as u32;
        self.levels
            .iter()
            .min_by_key(|x| x.abs_diff(raw))
            .copied()
            .unwrap_or(raw)
    }
    fn display_value(&self, x: u32) -> u32 {
        if matches!(self.kind, Kind::Screen) {
            ((u64::from(x.saturating_sub(self.min)) * 100 + u64::from((self.max - self.min) / 2))
                / u64::from((self.max - self.min).max(1))) as u32
        } else {
            x
        }
    }
    fn group(&self) -> usize {
        match self.kind {
            Kind::Screen => 0,
            Kind::Timeout(..) => 1,
            Kind::Mode(_) => 2,
        }
    }
    fn format(&self, x: u32) -> String {
        if let Kind::Timeout(i, _) = self.kind {
            return duration_label(i, x);
        }
        self.backup_display(x)
    }
    // Backup validation and revision checks depend on the exact legacy text.
    fn backup_display(&self, x: u32) -> String {
        self.kind.format(x, self.min, self.max)
    }
    fn compatible(&self, old: &Original) -> bool {
        (self.min..=self.max).contains(&old.raw)
            && old
                .range
                .is_none_or(|bounds| bounds == [self.min, self.max])
            && old.display == self.backup_display(old.raw)
    }
    fn target(&self, c: &Rules, ac: bool, day: bool) -> Option<u32> {
        let index = |plug: bool| usize::from(!plug) * 2 + usize::from(!day);
        Some(match self.kind {
            Kind::Screen => {
                let percent = if c.unified {
                    c.brightness
                } else {
                    *c.screens.get(&self.id)?
                }[index(ac)];
                self.raw_brightness(percent)
            }
            Kind::Timeout(i, plug) => c.seconds[i][index(plug)],
            Kind::Mode(plug) => c.modes[index(plug)] as u32,
        })
    }
}
#[derive(Clone, PartialEq)]
pub struct Input {
    pub rules: Rules,
    pub versions: ScreenVersions,
    pub pos: Option<[f64; 2]>,
    pub paused: bool,
}
#[derive(Clone, Copy, Default)]
pub enum Action {
    #[default]
    Update,
    Scan,
    VerifyRemoval,
    StepBrightness(usize, u64, bool),
    TestLow(usize, u64, u32),
    ForgetLow(usize, u64),
    Resume,
    Refresh {
        display: bool,
        ac: bool,
        battery: bool,
    },
    Restore(usize, Option<u64>),
}
impl Action {
    pub fn full_scan(self) -> bool {
        matches!(self, Self::Scan | Self::Refresh { display: true, .. })
    }
    pub fn refresh(display: bool, source: Option<bool>) -> Self {
        Self::Refresh {
            display,
            ac: source == Some(true),
            battery: source == Some(false),
        }
    }
    fn merge_refresh(&mut self, older: Self) {
        if let Self::Refresh {
            display,
            ac,
            battery,
        } = older
        {
            match self {
                Self::Refresh {
                    display: d,
                    ac: a,
                    battery: b,
                } => {
                    *d |= display;
                    *a |= ac;
                    *b |= battery;
                }
                Self::Update => *self = older,
                _ => {}
            }
        }
    }
    // The hardware read may see the original supply again after a short
    // round trip. Retain both samples when work is coalesced.
    fn crossed_supply(self, now: Option<bool>) -> bool {
        matches!(
            self,
            Self::Refresh {
                ac: true,
                battery: true,
                ..
            }
        ) || matches!(
            (self, now),
            (Self::Refresh { ac: true, .. }, Some(false))
                | (Self::Refresh { battery: true, .. }, Some(true))
        )
    }
    fn reads(self, g: usize) -> bool {
        matches!(self, Self::Scan)
            || g == 0
                && matches!(
                    self,
                    Self::StepBrightness(..) | Self::TestLow(..) | Self::ForgetLow(..)
                )
            || matches!(self, Self::Refresh { display: true, .. })
            || matches!(self, Self::Restore(i, _) if i == g)
    }
}
pub struct Request {
    pub action: Action,
    pub tick: bool,
    pub scan: crate::diagnostics::ScanInfo,
}
struct Work {
    scan: crate::diagnostics::ScanInfo,
    activity: Arc<()>,
    scan_request: u64,
    input: Arc<Input>,
    action: Action,
    epoch: u64,
}
type TrialGuard = Arc<std::sync::Mutex<Option<std::os::windows::io::OwnedHandle>>>;
// A new token per sampling session prevents a late driver response from
// completing a pair after sampling was disabled, cleared and re-enabled.
type SamplingSession = Arc<std::sync::Mutex<Option<Arc<()>>>>;
pub struct Worker {
    sampling: SamplingSession,
    trial_guard: TrialGuard,
    activity: Arc<()>,
    send: Option<mpsc::Sender<Work>>,
    pub scan_request: u64,
    done: mpsc::Receiver<()>,
    epoch: Arc<AtomicU64>,
    last: Option<Arc<Input>>,
}
impl Worker {
    pub fn set_sampling(&self, enabled: bool) {
        *self.sampling.lock().unwrap() = enabled.then(|| Arc::new(()));
    }
    pub fn new(tx: Tx, history: History) -> Self {
        let sampling = SamplingSession::default();
        let session = sampling.clone();
        let (send, rx) = mpsc::channel::<Work>();
        let epoch = Arc::new(AtomicU64::new(0));
        let clock = epoch.clone();
        let trial_guard = TrialGuard::default();
        let guard = trial_guard.clone();
        let (complete, done) = mpsc::channel();
        std::thread::spawn(move || {
            use crate::diagnostics::{Event, Recorder};
            let mut samples = Recorder::default();
            let mut scan_id = 0_u64;
            let mut engine = Engine {
                low: brightness::Registry::load(),
                trial_guard: guard,
                history,
                ..Default::default()
            };
            let mut last_report = Report::default();
            let mut published_history = History::default();
            // Bursts of WM_SETTINGCHANGE can arrive while a display is busy.
            // Coalesce only consecutive recomputations, never restoration requests.
            let mut pending = None;
            while let Some(mut work) = pending.take().or_else(|| rx.recv().ok()) {
                while matches!(work.action, Action::Update | Action::Refresh { .. }) {
                    let Ok(mut newer) = rx.try_recv() else { break };
                    if matches!(newer.action, Action::Update | Action::Refresh { .. }) {
                        // A later routine tick must not obscure the discovery that
                        // made this a full scan. Preserve counts across merged jobs.
                        if !newer.action.full_scan() {
                            newer.scan.source = work.scan.source;
                        }
                        newer.scan.merge_counts(work.scan);
                        newer.action.merge_refresh(work.action);
                        work = newer
                    } else {
                        pending = Some(newer);
                        break;
                    }
                }
                let Work {
                    mut scan,
                    activity,
                    scan_request,
                    input,
                    action,
                    epoch,
                } = work;
                if epoch != clock.load(Ordering::Acquire) && matches!(action, Action::Update) {
                    continue;
                }
                let mut report = Report {
                    ac: supply(),
                    scan_request,
                    ..Default::default()
                };
                // This check must never apply the configuration being replaced.
                // Send the reading immediately, without running other groups.
                if matches!(action, Action::VerifyRemoval) {
                    hardware::read(&mut report, &input.rules, action);
                    if tx
                        .send((Cmd::VerifiedScreens(Box::new(report)), None))
                        .is_err()
                    {
                        break;
                    }
                    continue;
                }
                // A poll can see the new supply before WM_POWERBROADCAST.
                // Never publish that supply alongside the old disabled tabs.
                let read =
                    if scan_request != 0 && report.ac.is_some() && report.ac != last_report.ac {
                        Action::Scan
                    } else {
                        action
                    };
                // Measure actual full scans after coalescing, including supply changes.
                if read.full_scan() && !action.full_scan() {
                    scan.source = crate::diagnostics::ScanSource::SupplyDetected;
                }
                let capture = if read.full_scan() {
                    let token = session.lock().unwrap();
                    if token.is_some() {
                        scan_id = scan_id.wrapping_add(1);
                        samples.power_event(Event::PowerBefore, scan_id, scan);
                    }
                    token.clone()
                } else {
                    None
                };
                let mut devices = hardware::read(&mut report, &input.rules, read);
                let now = ZonedDateTime::now();
                // Keep the most recent discovery for disabled tabs without polling
                // their hardware just because another section has a running rule.
                for g in 0..3 {
                    if !input.rules.enabled[g] && !read.reads(g) {
                        report.status[g].clone_from(&last_report.status[g]);
                        report.faults[g] = last_report.faults[g];
                        if g == 1 {
                            report.unavailable = last_report.unavailable;
                        }
                        if g == 0 {
                            report.screens.clone_from(&last_report.screens);
                            report.unreadable.clone_from(&last_report.unreadable);
                            report.incomplete = last_report.incomplete;
                            report.screens_scanned = last_report.screens_scanned;
                        }
                    }
                }
                report.update_discovery(&last_report);
                let action = if let Action::StepBrightness(rank, revision, _)
                | Action::TestLow(rank, revision, _)
                | Action::ForgetLow(rank, revision) = action
                {
                    if revision == last_report.discovery
                        && report.same_devices(&last_report)
                        && rank < report.screens.len()
                        && !report.incomplete
                    {
                        action
                    } else {
                        report.warn(0, "屏幕列表已变化，请重新检测");
                        Action::Update
                    }
                } else {
                    action
                };
                // A timestamp alone must not invalidate the view on every
                // WM_SETTINGCHANGE. Stamp only snapshots we actually publish.
                report.readings = last_report.readings;
                let sample_time = now.timestamp().as_second();
                if matches!(action, Action::Scan) {
                    engine.low.policy = crate::safety::Settings::load()
                }
                engine.run(&input, action, now, &mut devices, &mut report, || {
                    clock.load(Ordering::Acquire) == epoch
                });
                report.check_restores();
                if input.rules.enabled[0] || read.reads(0) {
                    report.low_targets = devices
                        .iter()
                        .filter(|d| d.group() == 0)
                        .map(|d| (d.id.clone(), d.low_targets()))
                        .collect();
                    report.verified_low = devices
                        .iter()
                        .filter(|d| d.group() == 0)
                        .map(|d| (d.id.clone(), engine.low.describe(d)))
                        .collect();
                    report.brightness = devices
                        .iter()
                        .filter(|d| d.group() == 0)
                        .map(|d| d.display_value(d.raw))
                        .collect();
                } else {
                    report.low_targets.clone_from(&last_report.low_targets);
                    report.verified_low.clone_from(&last_report.verified_low);
                    report.brightness.clone_from(&last_report.brightness)
                }
                drop(devices);
                if let Some(token) = capture {
                    let current = session.lock().unwrap();
                    if current.as_ref().is_some_and(|s| Arc::ptr_eq(s, &token)) {
                        samples.power_event(Event::PowerAfter, scan_id, scan);
                    }
                }
                // Keep the worker busy until the host consumes any queued
                // report. An update must not overtake its journal changes.
                // Unchanged routine reads need no round trip to the host.
                // Always acknowledge restores and explicit scans.
                if matches!(action, Action::Update | Action::Refresh { .. })
                    && report == last_report
                    && engine.history == published_history
                {
                    continue;
                }
                for g in 0..3 {
                    if input.rules.enabled[g] || read.reads(g) {
                        report.readings[g] = Some(sample_time);
                    }
                }
                last_report.clone_from(&report);
                last_report.changes.clear();
                published_history.clone_from(&engine.history);
                if tx
                    .send((
                        Cmd::PowerResult(Box::new((report, engine.history.clone())), activity),
                        None,
                    ))
                    .is_err()
                {
                    break;
                }
            }
            let _ = complete.send(());
        });
        Self {
            sampling,
            activity: Arc::new(()),
            done,
            scan_request: 0,
            send: Some(send),
            epoch,
            trial_guard,
            last: None,
        }
    }
    // The host is the only producer. Every queued or running job holds a
    // token until it finishes or is coalesced. Never wait on a driver.
    pub fn can_restore(&mut self, group: usize, revision: u64) -> bool {
        if Arc::get_mut(&mut self.activity).is_none() {
            return false;
        }
        // A finished job may still have its report queued behind this request.
        let Ok(Some(records)) = load_file::<Originals>(ORIGINAL_FILE) else {
            return false;
        };
        valid_originals(&records)
            && !records.values().any(|item| item.provisional)
            && records.values().any(|item| item.group == group)
            && snapshot_revision(&records, group) == revision
            && matches!(load_file::<Keys>(GUARD_FILE), Ok(Some(keys)) if keys.iter().eq(records.keys()))
    }
    pub fn update(
        &mut self,
        rules: &Rules,
        versions: &ScreenVersions,
        pos: Option<[f64; 2]>,
        paused: bool,
        request: Request,
    ) {
        let Request { action, tick, scan } = request;
        // IPC reads and idle ticks share the configuration already owned by
        // the worker. Clone the screen profiles only when inputs change.
        let unchanged = self.last.as_ref().is_some_and(|last| {
            last.paused == paused
                && last.pos == pos
                && &last.versions == versions
                && &last.rules == rules
        });
        if unchanged
            && matches!(action, Action::Update)
            && (!tick || paused || !rules.enabled.contains(&true))
        {
            return;
        }
        if !unchanged || matches!(action, Action::Resume | Action::Restore(..)) {
            self.epoch.fetch_add(1, Ordering::AcqRel);
            self.trial_guard.lock().unwrap().take();
        }
        if !unchanged {
            self.last = Some(Arc::new(Input {
                rules: rules.clone(),
                versions: versions.clone(),
                pos,
                paused,
            }));
        }
        let input = Arc::clone(self.last.as_ref().expect("initialized worker input"));
        if action.full_scan() {
            self.scan_request = self.scan_request.wrapping_add(1);
        }
        let Some(sender) = &self.send else { return };
        let _ = sender.send(Work {
            scan,
            activity: self.activity.clone(),
            scan_request: self.scan_request,
            input,
            action,
            epoch: self.epoch.load(Ordering::Acquire),
        });
    }
    // Stop ordinary recomputations but drain accepted restores. Slow drivers
    // cannot hold the host indefinitely. The pending file survives timeout.
    pub fn idle(&mut self) -> bool {
        Arc::get_mut(&mut self.activity).is_some()
    }
    pub fn shutdown(&mut self) {
        if self.send.take().is_none() {
            return;
        }
        self.epoch.fetch_add(1, Ordering::AcqRel);
        self.trial_guard
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        if self
            .done
            .recv_timeout(std::time::Duration::from_millis(1200))
            .is_err()
        {
            crate::background::log("电源工作线程未及时结束，未完成的恢复将在重启时提示");
        }
    }
}
#[derive(Default)]
struct Engine {
    trial_guard: TrialGuard,
    low: brightness::Registry,
    observed: BTreeMap<String, u32>,
    history: History,
    last: Option<Input>,
    collecting_startup: bool,
    waiting_supply: bool,
    blocked_unified: BTreeSet<String>,
}
// This manifest is independent of state.json, which can be lost or rolled
// back. A target may be captured only when it is genuinely new.
const GUARD_FILE: &str = "power-guard.json";
type Keys = BTreeSet<String>;

fn load_file<T: serde::de::DeserializeOwned>(name: &str) -> anyhow::Result<Option<T>> {
    use std::io::Read;
    let file = match std::fs::File::open(crate::dir().join(name)) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        file => file?,
    };
    let mut data = Vec::new();
    file.take(65537).read_to_end(&mut data)?;
    anyhow::ensure!(data.len() <= 65536);
    Ok(Some(serde_json::from_slice(&data)?))
}

fn valid_originals(records: &Originals) -> bool {
    records.len() <= MAX_ORIGINALS
        && records.iter().all(|(id, v)| {
            v.group == group_of(id)
                && v.valid(id)
                && v.label.len() <= 256
                && v.display.len() <= 64
                && id.len() <= 64
        })
}
fn read_originals(history: &History) -> anyhow::Result<Originals> {
    let mut records = load_file::<Originals>(ORIGINAL_FILE)?.unwrap_or_default();
    anyhow::ensure!(valid_originals(&records));
    let guard = load_file::<Keys>(GUARD_FILE)?;
    // Before the guard existed, the last observation is evidence of ownership.
    let missing = match &guard {
        Some(keys) => keys.iter().any(|key| !records.contains_key(key)),
        None => history.seen.keys().any(|key| !records.contains_key(key)),
    };
    if missing {
        anyhow::bail!(std::io::Error::from(std::io::ErrorKind::NotFound))
    }
    // A provisional entry cannot have reached the device. A crash can leave
    // it on either side of the guard update. Legacy committed entries lack
    // the flag and must never be discarded during migration.
    let staged = records.values().any(|item| item.provisional);
    // With no staged entries, matching sizes plus the subset check prove
    // equality. Avoid duplicating the entire manifest on every idle poll.
    if !staged && guard.as_ref().map_or(0, Keys::len) == records.len() {
        return Ok(records);
    }
    records.retain(|_, item| !item.provisional);
    let committed: Keys = records.keys().cloned().collect();
    // Repair the guard first. Never stage previously committed entries again,
    // even when recovering with a missing guard.
    if guard
        .as_ref()
        .map_or(!committed.is_empty(), |old| old != &committed)
    {
        crate::background::save(GUARD_FILE, &serde_json::to_vec(&committed)?)?;
    }
    if staged {
        crate::background::save(ORIGINAL_FILE, &serde_json::to_vec(&records)?)?;
    }
    Ok(records)
}

fn persist(originals: &Originals) -> anyhow::Result<()> {
    anyhow::ensure!(originals.len() <= MAX_ORIGINALS);
    let data = serde_json::to_vec(originals)?;
    anyhow::ensure!(data.len() <= 65536);
    let keys: Keys = originals.keys().cloned().collect();
    let previous = load_file::<Keys>(GUARD_FILE)?.unwrap_or_default();
    // Additions save the snapshot first, verified restorations shrink the
    // manifest first. At either crash boundary all required keys still exist.
    if !previous.is_subset(&keys) {
        anyhow::ensure!(keys.is_subset(&previous));
        // Archive skipped legacy records before shrinking the guard. If this
        // fails, the active backup stays intact and the restore can retry.
        if previous.difference(&keys).any(|id| group_of(id) == 1) {
            let old = load_file::<Originals>(ORIGINAL_FILE)?
                .ok_or_else(|| anyhow::anyhow!("缺少原始设置"))?;
            anyhow::ensure!(valid_originals(&old));
            for id in previous.difference(&keys) {
                let item = old.get(id).ok_or_else(|| anyhow::anyhow!("缺少原始记录"))?;
                if item.skip_timeout() {
                    crate::background::save(
                        &format!("power-skipped-{id}-{}.json", item.raw),
                        &serde_json::to_vec(item)?,
                    )?;
                }
            }
        }
        crate::background::save(GUARD_FILE, &serde_json::to_vec(&keys)?)?;
    }
    if !keys.is_subset(&previous) {
        let mut staged = originals.clone();
        for id in keys.difference(&previous) {
            staged.get_mut(id).unwrap().provisional = true;
        }
        let prepared = serde_json::to_vec(&staged)?;
        anyhow::ensure!(prepared.len() <= 65536);
        crate::background::save(ORIGINAL_FILE, &prepared)?;
        crate::background::save(GUARD_FILE, &serde_json::to_vec(&keys)?)?;
    }
    // Only after this commit may hardware::write run.
    crate::background::save(ORIGINAL_FILE, &data)
}
fn marker(g: usize) -> String {
    format!("power-restore-{g}.pending")
}
pub fn begin_restore(g: usize, checked: bool) -> anyhow::Result<()> {
    let path = crate::dir().join(marker(g));
    // Never downgrade a pre-existing interrupted restore marker to a provisional
    // checked marker that a stale retry is allowed to clean up.
    if checked && path.try_exists().unwrap_or(true) {
        return Ok(());
    }
    crate::background::save(&marker(g), if checked { b"checked" } else { b"restore" })
}
fn reconcile_checked_marker(path: &std::path::Path, matched: bool, promote: impl FnOnce()) {
    if std::fs::read(path).ok().as_deref() == Some(b"checked") {
        if matched {
            promote();
        } else {
            let _ = std::fs::remove_file(path);
        }
    }
}

impl Report {
    // Discovery versions track membership, not enumeration order. Use a
    // canonical rank only within the checked generation, never a UI index.
    pub fn screen_rank(&self, id: &str) -> Option<usize> {
        self.screens.iter().any(|(key, _)| key == id).then(|| {
            self.screens
                .iter()
                .filter(|(key, _)| key.as_str() < id)
                .count()
        })
    }
    fn update_discovery(&mut self, previous: &Self) {
        let changed = self.scan_request != previous.scan_request || !self.same_devices(previous);
        self.discovery = previous.discovery.wrapping_add(u64::from(changed));
    }
    pub fn same_devices(&self, previous: &Self) -> bool {
        !(self.screens_scanned != previous.screens_scanned
            || self.incomplete != previous.incomplete
            || self.unreadable != previous.unreadable
            || self.screens.len() != previous.screens.len()
            || self
                .screens
                .iter()
                .any(|(id, _)| !previous.screens.iter().any(|(old, _)| old == id)))
    }
    pub fn offline(&self, id: &str) -> bool {
        self.screens_scanned
            && !self.incomplete
            && !self.unreadable.contains(id)
            && !self.screens.iter().any(|(k, _)| k == id)
    }
    fn list_originals(&mut self, originals: &Originals) {
        self.revision = std::array::from_fn(|g| snapshot_revision(originals, g));
        for item in originals.values() {
            let display = if item.skip_timeout() {
                "原值异常，保留当前设置"
            } else {
                &item.display
            };
            self.originals[item.group].push(format!("{} · {display}", item.label))
        }
    }
    fn check_restores(&mut self) {
        for g in 0..3 {
            if crate::dir().join(marker(g)).try_exists().unwrap_or(true) {
                self.pending[g] = true;
                self.faults[g] = true;
                let message = "原始设置尚未恢复完成，请检查设备及备份后重试";
                if !self.status[g].iter().any(|s| s == message) {
                    self.status[g].push(message.into());
                }
            }
        }
    }
    fn warn(&mut self, g: usize, msg: impl Into<String>) {
        self.faults[g] = true;
        self.status[g].push(msg.into())
    }
    // Before a restore, only the initial reading or the original is safe.
    // At final verification the original is the only acceptable reading.
    fn check_restore(
        &mut self,
        dev: &Device,
        original: u32,
        before_write: bool,
        reread: &dyn Fn(&Device) -> anyhow::Result<u32>,
    ) -> Option<u32> {
        match reread(dev) {
            Ok(actual) if actual == original || (before_write && actual == dev.raw) => Some(actual),
            Ok(actual) => {
                self.warn(
                    dev.group(),
                    format!(
                        "{} · 当前为{}，恢复期间数值已变化，已保留备份",
                        dev.label,
                        dev.format(actual)
                    ),
                );
                None
            }
            Err(_) => {
                self.warn(
                    dev.group(),
                    format!("{} · 无法核验设置，已保留备份", dev.label),
                );
                None
            }
        }
    }
}
impl History {
    // Runtime observations share the history's startup IDs. Older files
    // also put a copy on each timeout, including inactive power schemes.
    pub(crate) fn compact(&mut self) {
        for seen in self.seen.values_mut() {
            seen.resolved_prefix.clear();
        }
    }
    fn resolve_start(&mut self, id: u64) {
        if id == 0 || id == self.resolved_startup || self.resolved_prefix.contains(&id) {
            return;
        }
        if self.resolved_startup != 0 {
            if self.resolved_prefix.len() >= 16 {
                self.resolved_prefix.remove(0);
            }
            self.resolved_prefix.push(self.resolved_startup);
        }
        self.resolved_startup = id;
    }
    fn observe_supply(&mut self, action: Action, ac: Option<bool>) {
        // Notifications can invalidate a hold, but only a worker reading
        // authorizes a device write.
        let sample = ac.or(match action {
            Action::Refresh { ac, battery, .. } if ac != battery => Some(ac),
            _ => None,
        });
        if matches!(action, Action::Resume)
            || action.crossed_supply(ac)
            || matches!((self.ac, sample), (Some(a), Some(b)) if a != b)
        {
            // Explicitly resuming the plan invalidates all three groups too.
            self.supply_epoch = self.supply_epoch.max(1).saturating_add(1);
            self.reset_pending = true;
        }
        if sample.is_some() {
            self.ac = sample;
        }
    }
}

impl Engine {
    fn starting(&self) -> bool {
        self.last.is_none() || self.waiting_supply
    }
    fn observe_offline(&mut self, devices: &[Device], r: &Report) {
        for (key, seen) in &mut self.history.seen {
            if group_of(key) != 0 {
                continue;
            }
            if let Some(dev) = devices.iter().find(|dev| &dev.id == key) {
                // The first online reading may be the power-on default.
                // A subsequent change while writes are blocked is a new edit.
                if seen.offline
                    && seen
                        .replug_raw
                        .replace(dev.raw)
                        .is_some_and(|raw| raw != dev.raw)
                {
                    // Persist the edit before another unplug can erase it.
                    seen.actual = dev.raw;
                    seen.held = true;
                    seen.offline = false;
                    seen.replug_raw = None;
                }
            } else if r.offline(key) {
                seen.offline = true;
                seen.replug_raw = None;
            }
        }
    }
    fn blocked_scan(&mut self, input: &Input, devices: &[Device], r: &Report) {
        if !input.rules.enabled[0] {
            self.blocked_unified.clear();
            return;
        }
        self.observe_offline(devices, r);
        // Further edits may arrive before the guard becomes readable.
        for dev in devices.iter().filter(|dev| dev.group() == 0) {
            if let Some(seen) = self.history.seen.get_mut(&dev.id)
                && !seen.offline
                && seen.held
                && r.ac == Some(seen.ac)
            {
                seen.actual = dev.raw;
            }
        }
        // Remember first enrollment even before we can open the guard.
        // Do not remove ownership evidence while backups are unavailable.
        for (id, seen) in &mut self.history.seen {
            if group_of(id) != 0 || seen.profiled {
                continue;
            }
            if input.rules.screens.contains_key(id) {
                if self.blocked_unified.remove(id) {
                    seen.profile_revision = input.versions.revision(id);
                    seen.profiled = true;
                }
            } else if input.rules.unified && devices.iter().any(|d| &d.id == id) {
                self.blocked_unified.insert(id.clone());
            }
        }
    }
    fn defer_observation(&mut self, action: Action, ac: Option<bool>) {
        if !self.starting() {
            self.history.observe_supply(action, ac);
            return;
        }
        let h = &mut self.history;
        let mut live = History {
            ac: self
                .collecting_startup
                .then_some(h.startup_sample)
                .flatten(),
            ..Default::default()
        };
        live.observe_supply(action, ac);
        if live.ac.is_none() && !live.reset_pending {
            return;
        }
        if !self.collecting_startup {
            if h.startup_sample.is_some() || h.startup_reset {
                // Collapse a redundant sample before dropping a real transition.
                if h.earlier_starts.len() >= 16 {
                    if let Some(i) = h
                        .earlier_starts
                        .windows(2)
                        .position(|pair| !pair[1].reset && pair[0].sample == pair[1].sample)
                    {
                        h.earlier_starts.remove(i + 1);
                    } else {
                        h.earlier_starts.remove(0);
                        h.earlier_starts[0].reset = true;
                    }
                }
                h.earlier_starts.push(Startup {
                    id: h.startup_id,
                    sample: h.startup_sample.take(),
                    reset: std::mem::take(&mut h.startup_reset),
                });
            }
            self.collecting_startup = true;
            h.startup_id = jiff::Timestamp::now().as_nanosecond() as u64;
        }
        h.startup_sample = live.ac;
        h.startup_reset |= live.reset_pending;
    }
    fn run(
        &mut self,
        input: &Input,
        action: Action,
        now: ZonedDateTime,
        devices: &mut [Device],
        r: &mut Report,
        current: impl Fn() -> bool,
    ) {
        for dev in devices
            .iter()
            .filter(|d| d.group() == 1 && suspect_timeout(d.raw))
        {
            if self.observed.get(&dev.id) != Some(&dev.raw) {
                crate::background::log(&format!(
                    "待机 · Windows 读取异常 · {} · 原始秒数 {}",
                    dev.label, dev.raw
                ));
            }
        }
        let mut originals = match read_originals(&self.history) {
            Ok(records) => records,
            Err(err) => {
                self.blocked_scan(input, devices, r);
                self.defer_observation(action, r.ac);
                let missing = err
                    .downcast_ref::<std::io::Error>()
                    .is_some_and(|e| e.kind() == std::io::ErrorKind::NotFound);
                let message = if missing {
                    "原始设置备份缺失，已停止写入。请找回 power-originals.json 后重新检测"
                } else {
                    "原始设置文件无法读取或内容不一致，已停止写入，请检查备份"
                };
                for g in 0..3 {
                    r.status[g].clear();
                    r.warn(g, message)
                }
                return;
            }
        };
        // A crash can also happen after the verified originals were removed
        // but before clearing the pending flag. Reconcile only a readable,
        // committed snapshot and manifest; never discard evidence on I/O errors.
        if self.last.is_none()
            && crate::dir().join(ORIGINAL_FILE).is_file()
            && crate::dir().join(GUARD_FILE).is_file()
        {
            for g in 0..3 {
                let path = crate::dir().join(marker(g));
                if path.is_file() && !originals.values().any(|v| v.group == g) {
                    let _ = std::fs::remove_file(path);
                }
            }
        }
        let mut action = action;
        if let Action::Restore(g, Some(expected)) = action {
            let path = crate::dir().join(marker(g));
            let matched = expected == snapshot_revision(&originals, g);
            reconcile_checked_marker(&path, matched, || {
                let _ = crate::background::save(&marker(g), b"restore");
            });
            if !matched {
                r.warn(g, "恢复清单已变化，请重新检测并确认");
                action = Action::Update;
            }
        }
        self.apply(
            input,
            action,
            now,
            devices,
            r,
            &mut originals,
            &current,
            &hardware::reread,
            persist,
        );
        if let Action::Restore(g, _) = action
            && !originals.values().any(|v| v.group == g)
            && let Err(err) = std::fs::remove_file(crate::dir().join(marker(g)))
            && err.kind() != std::io::ErrorKind::NotFound
        {
            r.warn(g, "恢复标记清理失败，请检查数据目录");
        }
    }
    // None defers timeout reconciliation only. Screen discovery, schedules
    // and explicit restores in other groups still run during that wait.
    fn reconcile_supply(
        &mut self,
        input: &Input,
        action: Action,
        now: &ZonedDateTime,
        devices: &[Device],
        r: &Report,
        originals: &Originals,
    ) -> Option<(bool, u64)> {
        let rules = &input.rules;
        // Establish the newest durable supply before comparing live samples.
        // In particular, an unknown first read must not leave an older AC bit
        // next to the recovered checkpoint until the second read.
        let startup_ac = self.history.startup_sample.or(r.ac);
        // A legacy pending checkpoint cannot be reconciled until the supply
        // is known. Do not publish stale runtime values back into the backup.
        let waiting = self.starting()
            && startup_ac.is_none()
            && self.history.supply_epoch == 0
            && rules.enabled[1]
            && !self.history.startup_reset
            && !self.history.reset_pending
            && !matches!(action, Action::Restore(1, _))
            && !matches!(action, Action::Resume)
            && originals.values().any(|item| {
                item.group == 1
                    && !item.applied
                    && item
                        .checkpoint
                        .as_ref()
                        .is_some_and(|s| s.supply_epoch == 0 && s.held)
            });
        if waiting {
            self.defer_observation(action, r.ac);
            return None;
        }
        if self.starting()
            && let Some(newest) = originals
                .iter()
                .filter(|(_, item)| item.group == 1)
                .filter_map(|(key, item)| {
                    let seen = item.checkpoint.as_ref()?;
                    // Legacy files have no generation. A pending write whose
                    // intent and manual readback agree can supersede stale state.
                    (seen.supply_epoch != 0
                        || (rules.enabled[1]
                            && !item.applied
                            && item.intent == Some(seen.target)
                            && seen.held
                            && seen.group_revision == input.versions.group_revision(1)
                            && startup_ac == Some(seen.ac)
                            && devices.iter().any(|d| {
                                d.id == *key
                                    && d.raw == seen.actual
                                    && schedule(now, rules.plans[1], input.pos)
                                        .current
                                        .and_then(|day| d.target(rules, seen.ac, day))
                                        == Some(seen.target)
                            })))
                    .then_some(seen)
                })
                .max_by_key(|s| s.supply_epoch)
            && (newest.supply_epoch > self.history.supply_epoch
                || newest.supply_epoch == 0 && self.history.supply_epoch == 0)
        {
            // A durable reset only invalidates observations through its own epoch.
            if newest.supply_epoch > self.history.supply_epoch {
                self.history.reset_pending = false;
                // A failed state write can leave any earlier consumed ID on disk.
                let resolved = |id| {
                    id != 0
                        && (id == newest.resolved_startup || newest.resolved_prefix.contains(&id))
                };
                self.history
                    .resolved_prefix
                    .clone_from(&newest.resolved_prefix);
                self.history.resolved_startup = newest.resolved_startup;
                if resolved(self.history.startup_id) {
                    self.history.startup_sample = None;
                    self.history.startup_reset = false;
                    self.history.earlier_starts.clear();
                } else if let Some(index) = self
                    .history
                    .earlier_starts
                    .iter()
                    .rposition(|s| resolved(s.id))
                {
                    self.history.earlier_starts.drain(..=index);
                }
            }
            if !self.history.reset_pending {
                // Initializing a legacy file to generation one is not a switch.
                if newest.supply_epoch > 1 || self.history.ac != Some(newest.ac) {
                    self.history.seen.clear();
                }
                self.history.ac = Some(newest.ac);
                self.history.supply_epoch = newest.supply_epoch;
            }
        }
        for start in std::mem::take(&mut self.history.earlier_starts) {
            self.history.resolve_start(start.id);
            self.history.observe_supply(Action::Update, start.sample);
            if start.reset {
                self.history.observe_supply(Action::Resume, None);
            }
        }
        let id = std::mem::take(&mut self.history.startup_id);
        self.history.resolve_start(id);
        if let Some(ac) = self.history.startup_sample.take() {
            self.history.observe_supply(Action::Update, Some(ac));
        }
        if std::mem::take(&mut self.history.startup_reset) {
            self.history.observe_supply(Action::Resume, None);
        }
        self.history.observe_supply(action, r.ac);
        let invalidate = std::mem::take(&mut self.history.reset_pending);
        if invalidate {
            self.history.seen.clear();
        }
        let epoch = self.history.supply_epoch;
        if self.history.ac.is_some() {
            self.history.supply_epoch = epoch.max(1);
        }
        Some((invalidate, epoch))
    }
    #[allow(clippy::too_many_arguments)]
    fn apply(
        &mut self,
        input: &Input,
        action: Action,
        now: ZonedDateTime,
        devices: &mut [Device],
        r: &mut Report,
        originals: &mut Originals,
        current: &dyn Fn() -> bool,
        reread: &dyn Fn(&Device) -> anyhow::Result<u32>,
        save: impl Fn(&Originals) -> anyhow::Result<()>,
    ) {
        let rules = &input.rules;
        let restoring = if let Action::Restore(g, _) = action {
            Some(g)
        } else {
            None
        };
        // Supply may recover before the scheme or an individual timeout index.
        // Only allow an unverified legacy candidate across a stale disk AC bit,
        // never across an observed switch, resume or newer checkpoint.
        let legacy_start = self.starting()
            && self.history.supply_epoch == 0
            && !self.history.reset_pending
            && !self.history.startup_reset
            && self
                .history
                .earlier_starts
                .iter()
                .all(|s| !s.reset && s.sample == self.history.startup_sample.or(r.ac))
            && !matches!(action, Action::Resume)
            && !action.crossed_supply(r.ac)
            && self
                .history
                .startup_sample
                .is_none_or(|a| r.ac.is_none_or(|b| a == b))
            && !originals
                .values()
                .any(|o| o.checkpoint.as_ref().is_some_and(|s| s.supply_epoch != 0));
        let supply_changed = self.history.ac.is_some() && r.ac.is_some() && self.history.ac != r.ac;
        let supply = self.reconcile_supply(input, action, &now, devices, r, originals);
        // Keep only the last comparable device samples. A newly attached
        // panel or a different power scheme starts with a fresh baseline.
        self.observed.retain(|key, _| {
            let g = group_of(key);
            (!rules.enabled[g] && !action.reads(g) && !devices.iter().any(|d| d.group() == g))
                || devices.iter().any(|d| &d.id == key)
        });
        let mut verified = Vec::new();
        let mut skipped = Vec::new();
        let mut dirty_scheme = None;
        for g in 0..3 {
            let enabled = rules.enabled[g];
            if g == 0 && enabled && !rules.unified {
                for key in rules.screens.keys() {
                    if r.offline(key) && !devices.iter().any(|d| &d.id == key) {
                        r.status[0].push(format!(
                            "显示器 {} · 离线",
                            &key[key.len().saturating_sub(4)..]
                        ))
                    }
                }
            }
            let plan = rules.plans[g];
            let group_revision = input.versions.group_revision(g);
            let reset = matches!(action, Action::Resume)
                || !enabled
                || self.history.group_revisions[g] != group_revision
                || self.last.as_ref().is_some_and(|old| {
                    // Value changes are checked per target below. Editing the other
                    // monitor, timeout or supply slot must not release this hold.
                    old.rules.plans[g] != plan || !old.rules.enabled[g]
                });
            self.history.group_revisions[g] = group_revision;
            if reset {
                self.history.seen.retain(|key, _| group_of(key) != g)
            }
            // A failed state.json save may leave a previous plan's history on disk.
            // The timeout checkpoint is written with the activation record and
            // may be newer than both the group and supply in state.json.
            // Check its own supply, but never ignore an observed transition.
            if g == 1
                && self.starting()
                && enabled
                && let Some((invalidate, epoch)) = supply
            {
                for (key, item) in originals.iter() {
                    if item.group == 1
                        && let Some(seen) = &item.checkpoint
                        && seen.group_revision == group_revision
                        // Keep it pending if startup cannot read the supply.
                        // No target is applied until last.ac can be checked.
                        && self.history.ac.is_none_or(|ac| ac == seen.ac)
                    {
                        let missing = legacy_start
                            && !item.applied
                            && item.intent == Some(seen.target)
                            && seen.held
                            && !devices.iter().any(|d| &d.id == key);
                        if !missing && (invalidate || seen.supply_epoch != epoch) {
                            continue;
                        }
                        let mut recovered = seen.clone();
                        // Only a disputed checkpoint needs positive readback.
                        // Matching runtime evidence still permits new edits.
                        recovered.needs_readback |=
                            missing && self.history.seen.get(key) != Some(seen);
                        recovered.resolved_prefix.clear();
                        recovered.supply_epoch = self.history.supply_epoch;
                        self.history.seen.insert(key.clone(), recovered);
                    }
                }
            }
            if g == 0 && enabled {
                self.history.seen.retain(|key, seen| {
                    if group_of(key) != 0 {
                        return true;
                    }
                    if rules.screens.contains_key(key) {
                        let revision = input.versions.revision(key);
                        if seen.profile_revision != revision {
                            // Only migrate a live unified observation on first
                            // enrollment. The per-device target check still applies.
                            if seen.profiled
                                || !self.blocked_unified.contains(key)
                                    && !self.last.as_ref().is_some_and(|old| {
                                        old.rules.unified && !old.rules.screens.contains_key(key)
                                    })
                            {
                                return false;
                            }
                            seen.profile_revision = revision;
                        }
                        seen.profiled = true;
                        return true;
                    }
                    // Unified-only screens have no profile to forget. A previously
                    // profiled screen must drop its old hold even after a restart.
                    rules.unified && !seen.profiled
                });
                // Preserve an explicit override while absent, but a monitor's
                // power-on brightness is not a new user edit.
                self.observe_offline(devices, r);
            }
            let sc = if enabled {
                schedule(&now, plan, input.pos)
            } else {
                Default::default()
            };
            r.next[g] = sc.next.map(|(t, _)| t);
            if enabled && sc.clash {
                r.warn(g, "日出日落偏移冲突，已暂停")
            } else if enabled && sc.current.is_none() {
                r.warn(g, "请先在「位置」中设置坐标")
            } else if enabled && r.ac.is_none() {
                r.warn(g, "无法判断供电状态，暂不调节")
            }
            let restore = restoring == Some(g);
            let mut changes = Vec::new();
            let first_event = r.changes.len();
            let source = if restore {
                Source::Restore
            } else if matches!(action, Action::Resume) {
                Source::Resume
            } else if supply_changed {
                Source::Supply
            } else {
                Source::plan(
                    plan.mode,
                    sc.current,
                    sc.previous
                        .is_some_and(|t| now.timestamp().as_second().abs_diff(t) < 60),
                )
            };
            let mut staged = None;
            for dev in devices.iter_mut().filter(|d| d.group() == g) {
                let key = &dev.id;
                let original = originals.get(key);
                if original.is_some_and(|old| !dev.compatible(old)) {
                    r.warn(
                        g,
                        format!("{} · 原值和当前设备范围或显示值不符，已停止写入", dev.label),
                    );
                    continue;
                }
                if g == 0 && !r.incomplete {
                    self.low.observe(dev);
                    if let Action::ForgetLow(rank, _) = action
                        && r.screen_rank(key) == Some(rank)
                    {
                        if !self.low.forget(dev) {
                            r.warn(0, "无法重置亮度验证记录")
                        }
                        r.status[0].push(format!("{} · {}", dev.label, dev.format(dev.raw)));
                        continue;
                    }
                }
                let mut held = false;
                let mut observation = None;
                let mut target = None;
                if restore && original.is_some_and(Original::skip_timeout) {
                    skipped.push(key.clone());
                    r.warn(g, format!("{} · 原值异常，已跳过，保留当前设置", dev.label));
                    continue;
                }
                if restore {
                    if let Some(old) = original.filter(|v| v.group == g) {
                        target = Some(old.raw)
                    }
                } else if enabled
                    && !input.paused
                    && !sc.clash
                    && let (Some(ac), Some(day)) = (r.ac, sc.current)
                    && let Some(value) = dev.target(rules, ac, day)
                {
                    // A refreshed location can move sunrise by a few seconds.
                    // Only a boundary after the observation ends an override.
                    let mut since = now.timestamp().as_second();
                    if let Some(last) = self.history.seen.get(key)
                        && last.ac == ac
                        && (!last.needs_readback || dev.raw == last.actual)
                        && last.since.map_or_else(
                            || last.previous == sc.previous,
                            |start| sc.previous.is_none_or(|event| event <= start),
                        )
                        && last.target == value
                        && last
                            .next
                            .is_none_or(|due| due > now.timestamp().as_second())
                    {
                        held = last.held || !last.offline && dev.raw != last.actual;
                        if !held && last.previous == sc.previous && last.next == r.next[g] {
                            // Stable observations do not need another durable timestamp.
                            since = last.since.unwrap_or(since).min(since);
                        }
                        if last.held && (last.offline || dev.raw == last.actual) {
                            since = last.since.unwrap_or(since).min(since);
                            if last.offline {
                                target = Some(last.actual)
                            }
                        }
                    }
                    // A stored hold may predate a successful index write. Activation
                    // is independent of the decision to write an index again.
                    if g == 1 && original.is_some_and(|o| !o.applied) && current() {
                        if value == dev.raw && original.is_some_and(|o| o.intent == Some(value)) {
                            held = false;
                        }
                        if held {
                            dirty_scheme = hardware::timeout_scheme(dev).or(dirty_scheme);
                        }
                    }
                    observation = Some(Seen {
                        ac,
                        needs_readback: false,
                        resolved_prefix: vec![],
                        resolved_startup: if g == 1 {
                            self.history.resolved_startup
                        } else {
                            0
                        },
                        supply_epoch: if g == 1 { self.history.supply_epoch } else { 0 },
                        previous: sc.previous,
                        next: r.next[g],
                        target: value,
                        actual: dev.raw,
                        held,
                        since: Some(since),
                        offline: false,
                        replug_raw: None,
                        profiled: g == 0 && rules.screens.contains_key(key),
                        profile_revision: if g == 0 {
                            input.versions.revision(key)
                        } else {
                            0
                        },
                        group_revision,
                    });
                    if !held {
                        target = Some(value)
                    }
                }
                let mut manual = false;
                let requested = match action {
                    Action::StepBrightness(rank, _, increase)
                        if g == 0 && r.screen_rank(key) == Some(rank) =>
                    {
                        Some(dev.step_brightness(increase))
                    }
                    Action::TestLow(rank, _, pct)
                        if g == 0
                            && r.screen_rank(key) == Some(rank)
                            && pct <= crate::safety::LOW =>
                    {
                        Some(dev.raw_brightness(pct))
                    }
                    _ => None,
                };
                if let Some(next) = requested
                    && (next != dev.raw || matches!(action, Action::TestLow(..)))
                {
                    manual = true;
                    target = Some(next);
                    if let Some(seen) = &mut observation {
                        seen.held = true;
                    }
                }
                if g == 0
                    && !restore
                    && let Some(value) = target
                    && value != dev.raw
                    && self.low.decision(dev, value, manual) == crate::safety::Decision::Skip
                {
                    r.warn(
                        0,
                        format!(
                            "{} · {} 尚未验证，已跳过。请先在当前设置中试用。",
                            dev.label,
                            dev.format(value)
                        ),
                    );
                    target = None;
                    observation = None;
                }
                if manual
                    && target == Some(dev.raw)
                    && matches!(action, Action::TestLow(..))
                    && self.low.rejected(dev, dev.raw)
                {
                    match self.low.trial(dev, dev.raw, &mut false, None) {
                        Ok(true) => {}
                        Ok(false) => {
                            r.warn(0, "已取消亮度验证");
                            continue;
                        }
                        Err(_) => {
                            r.warn(0, "无法验证当前亮度，请重新检测");
                            continue;
                        }
                    }
                }
                // Do not take ownership if we cannot safely restore the initial
                // reading. Also reject a suspect target from a stale manual hold.
                if g == 1
                    && (target.is_some_and(suspect_timeout)
                        || (original.is_none() && suspect_timeout(dev.raw)))
                {
                    r.warn(g, format!("{} · 超时值异常，请在系统中重新设置", dev.label));
                    target = None;
                    observation = None;
                }
                // A stale TestLow click may now match the freshly observed
                // brightness. Observation verifies it without taking ownership.
                let backup = target
                    .filter(|&value| !manual || g != 0 || value != dev.raw)
                    .and_then(|value| dev.prepare_backup(original, value));
                let needs_backup = backup.is_some();
                if let Some(entry) = backup {
                    let batch = staged.get_or_insert_with(|| originals.clone());
                    if original.is_none() && batch.len() >= MAX_ORIGINALS {
                        r.warn(g, format!("{} · 原值备份已满，未写入", dev.label));
                        continue;
                    }
                    batch.insert(key.clone(), entry);
                }
                changes.push(Adjustment {
                    manual,
                    dev,
                    target,
                    observation,
                    needs_backup,
                });
            }
            // Commit all new originals and timeout intents for this group
            // together. On failure leave the previous snapshot intact in memory.
            let prepared = if let Some(batch) = staged {
                if (restore || current()) && save(&batch).is_ok() {
                    *originals = batch;
                    true
                } else {
                    false
                }
            } else {
                true
            };
            for Adjustment {
                manual,
                dev,
                target,
                observation,
                needs_backup,
            } in changes
            {
                let key = &dev.id;
                let target_kind = match dev.kind {
                    Kind::Screen => Target::Screen(
                        1 + r
                            .screens
                            .iter()
                            .position(|(id, _)| id == key)
                            .unwrap_or_default() as u32,
                    ),
                    Kind::Mode(ac) => Target::Mode(ac),
                    Kind::Timeout(i, ac) => Target::Timeout(i, ac),
                };
                let at = now.timestamp().as_second();
                let before = dev.display_value(dev.raw);
                if let Some(old) = self.observed.insert(key.clone(), before)
                    && old != before
                {
                    r.changes.push(Change {
                        at,
                        target: target_kind,
                        before: old,
                        after: before,
                        source: Source::External,
                        failed: false,
                    });
                }
                let held = observation.as_ref().is_some_and(|s| s.held);
                if let Some(value) = target {
                    if !restore && !current() {
                        continue;
                    }
                    if needs_backup && !prepared {
                        r.warn(g, format!("{} · 备份失败，未写入", dev.label));
                        continue;
                    }
                    // An earlier display may have been waiting for user confirmation.
                    if g == 0 && !restore && !manual && value != dev.raw {
                        let Ok(actual) = reread(dev) else {
                            r.warn(g, format!("{} · 无法核验当前亮度，已跳过", dev.label));
                            continue;
                        };
                        if !current() {
                            continue;
                        }
                        if actual != dev.raw {
                            let after = dev.display_value(actual);
                            self.observed.insert(key.clone(), after);
                            r.changes.push(Change {
                                at: jiff::Timestamp::now().as_second(),
                                target: target_kind,
                                before,
                                after,
                                source: Source::External,
                                failed: false,
                            });
                            dev.raw = actual;
                            if let Some(mut seen) = observation {
                                seen.actual = actual;
                                seen.held = true;
                                seen.since = Some(jiff::Timestamp::now().as_second());
                                self.history.seen.insert(key.clone(), seen);
                            }
                            r.held[g] = true;
                            r.status[g].push(format!(
                                "{} · {} · 手动保持",
                                dev.label,
                                dev.format(actual)
                            ));
                            continue;
                        }
                    }
                    if restore && value != dev.raw {
                        let Some(actual) = r.check_restore(dev, value, true, reread) else {
                            continue;
                        };
                        dev.raw = actual;
                    }
                    if originals.get(key).is_some_and(|old| !old.applied)
                        && value == dev.raw
                        && let Some(id) = hardware::timeout_scheme(dev)
                    {
                        dirty_scheme = Some(id);
                    }
                    if value != dev.raw {
                        if !held && g != 1 {
                            self.history.seen.remove(key);
                        }
                        let mut wrote_scheme = None;
                        // Earlier trials in this batch may have invalidated the registry.
                        let decision = if g == 0 {
                            self.low.decision(dev, value, manual || restore)
                        } else {
                            crate::safety::Decision::Direct
                        };
                        use hardware::WriteOutcome;
                        let write = match decision {
                            crate::safety::Decision::Skip => {
                                r.warn(0, format!("{} · 无法确认亮度验证记录，已跳过", dev.label));
                                continue;
                            }
                            crate::safety::Decision::Trial => {
                                let mut started = false;
                                // The host can revoke an automatic trial while the child is discovering screens.
                                let token = if !manual && !restore {
                                    let mut guard = self.trial_guard.lock().unwrap();
                                    if !current() {
                                        continue;
                                    }
                                    let Some((handle, token)) =
                                        r.ac.and_then(crate::safety::permit)
                                    else {
                                        r.warn(0, "无法授权亮度试用");
                                        continue;
                                    };
                                    *guard = Some(handle);
                                    Some(token)
                                } else {
                                    None
                                };
                                let trial = self.low.trial(dev, value, &mut started, token);
                                self.trial_guard.lock().unwrap().take();
                                if manual
                                    && needs_backup
                                    && !restore
                                    && (!started || matches!(trial, Ok(false)))
                                {
                                    // No hardware write was possible, or rollback was verified.
                                    // Keep the backup for an indeterminate worker outcome.
                                    let mut remaining = originals.clone();
                                    remaining.remove(key);
                                    if save(&remaining).is_ok() {
                                        *originals = remaining;
                                    } else {
                                        r.warn(0, "未能清理本次试用的临时备份");
                                    }
                                }
                                match trial {
                                    Ok(true) => Ok(WriteOutcome::Readback(value)),
                                    Ok(false) => {
                                        r.status[0].push(format!(
                                            "{} · 已撤销试用，恢复至 {}",
                                            dev.label,
                                            dev.format(dev.raw)
                                        ));
                                        continue;
                                    }
                                    Err(e) => {
                                        r.warn(
                                            0,
                                            format!(
                                                "{} · 亮度验证失败，请核对原值 {}",
                                                dev.label,
                                                dev.format(dev.raw)
                                            ),
                                        );
                                        Err(e)
                                    }
                                }
                            }
                            crate::safety::Decision::Direct if g == 1 => hardware::write_timeout(
                                dev,
                                value,
                                &mut wrote_scheme,
                                &|| restore || current(),
                                reread,
                            ),
                            crate::safety::Decision::Direct => {
                                hardware::write(dev, value).map(WriteOutcome::Readback)
                            }
                        };
                        if let Some(id) = wrote_scheme {
                            dirty_scheme = Some(id);
                        }
                        if let Ok(WriteOutcome::External(actual)) = write {
                            let after = dev.display_value(actual);
                            self.observed.insert(key.clone(), after);
                            r.changes.push(Change {
                                at,
                                target: target_kind,
                                before,
                                after,
                                source: Source::External,
                                failed: false,
                            });
                            if actual != value {
                                if restore {
                                    r.warn(
                                        g,
                                        format!("{} · 恢复期间数值已变化，已保留备份", dev.label),
                                    );
                                    continue;
                                }
                                if let Some(mut seen) = observation {
                                    seen.actual = actual;
                                    seen.held = true;
                                    seen.since = Some(jiff::Timestamp::now().as_second());
                                    if let Some(item) = originals.get_mut(key) {
                                        item.intent = None;
                                        item.checkpoint = Some(seen.clone());
                                    }
                                    self.history.seen.insert(key.clone(), seen);
                                }

                                dirty_scheme = hardware::timeout_scheme(dev).or(dirty_scheme);
                                dev.raw = actual;
                                r.held[g] = true;
                                r.warn(
                                    g,
                                    format!(
                                        "{} · {} · 手动保持，批量调整期间数值已变化",
                                        dev.label,
                                        dev.format(actual)
                                    ),
                                );

                                continue;
                            }
                            dirty_scheme = hardware::timeout_scheme(dev).or(dirty_scheme);
                            dev.raw = actual;
                        } else {
                            let after = dev.display_value(value);
                            r.changes.push(Change {
                                at,
                                target: target_kind,
                                before,
                                after,
                                source: if manual { Source::Manual } else { source },
                                failed: !matches!(write, Ok(WriteOutcome::Readback(n)) if n==value),
                            });
                            match write {
                                Ok(WriteOutcome::Readback(actual)) if actual == value => {
                                    self.observed.insert(key.clone(), after);
                                    dev.raw = actual
                                }
                                _ => {
                                    r.warn(g, format!("{} · 写入或回读失败", dev.label));
                                    continue;
                                }
                            }
                        }
                    }
                    if restore {
                        verified.push(key.clone())
                    }
                }
                if let Some(mut seen) = observation {
                    seen.actual = dev.raw;
                    self.history.seen.insert(key.clone(), seen);
                }
                r.held[g] |= held;
                // Other groups may take seconds. Only publish the final reading.
                if restore && target.is_some() {
                    continue;
                }
                r.status[g].push(format!(
                    "{} · {}{}",
                    dev.label,
                    dev.format(dev.raw),
                    if held { " · 手动保持" } else { "" }
                ));
            }
            let mut timeout_changed = false;
            // Apply all successful timeout writes together, before changing
            // the mode. Never reactivate a plan that the user has switched away from.
            if g == 1
                && let Some(scheme) = dirty_scheme.take()
            {
                if hardware::activate(scheme).is_err() {
                    r.warn(1, "电源计划已改变或应用失败，请重试");
                    verified.retain(|k| group_of(k) != 1);
                    for change in &mut r.changes[first_event..] {
                        if change.source != Source::External {
                            change.failed = true
                        }
                    }
                } else {
                    for d in devices.iter().filter(|d| d.group() == 1) {
                        if let Some(item) = originals.get_mut(&d.id) {
                            item.intent = None;
                            item.applied = true;
                        }
                    }
                    timeout_changed = true;
                }
            }
            if g == 1 && supply.is_some() {
                // Keep the last confirmed readback while activation is pending.
                // After activation only an active hold needs to survive a stale
                // runtime snapshot. Never restore the checkpoint's value directly.
                // max_by_key chooses the last equal epoch. Store the shared
                // prefix once, on that checkpoint, not on every index.
                let mut prefix = Some(&self.history.resolved_prefix);
                for (key, item) in originals
                    .iter_mut()
                    .rev()
                    .filter(|(_, item)| item.group == 1)
                {
                    if !item.applied || item.checkpoint.is_some() {
                        let mut observed = self
                            .history
                            .seen
                            .get(key)
                            .filter(|s| !item.applied || s.held)
                            .cloned();
                        if let Some(s) = &mut observed
                            && s.supply_epoch == self.history.supply_epoch
                            && let Some(ids) = prefix.take()
                        {
                            s.resolved_prefix.clone_from(ids);
                            s.resolved_startup = self.history.resolved_startup;
                        }
                        if item.checkpoint != observed {
                            item.checkpoint = observed;
                            timeout_changed = true;
                        }
                    }
                }
                if timeout_changed && restoring != Some(1) && save(originals).is_err() {
                    r.warn(1, "无法保存电源计划生效状态，下次将重试");
                }
            }
        }
        if let Some(g) = restoring {
            if !originals.values().any(|v| v.group == g) {
                r.warn(g, "没有可恢复的原始记录，未执行恢复");
            } else {
                verified.retain(|key| {
                    let Some(dev) = devices.iter().find(|d| &d.id == key) else {
                        return false;
                    };
                    let Some(actual) = r.check_restore(dev, originals[key].raw, false, reread)
                    else {
                        return false;
                    };
                    r.status[g].push(format!("{} · {}", dev.label, dev.format(actual)));
                    true
                });
                let mut remaining = originals.clone();
                for key in verified.into_iter().chain(skipped.iter().cloned()) {
                    remaining.remove(&key);
                }
                if save(&remaining).is_ok() {
                    *originals = remaining
                } else {
                    r.warn(g, "无法更新恢复记录")
                }
                if originals.values().any(|v| v.group == g) {
                    r.warn(g, "仍有设置未恢复，请检查设备和电源计划后重试")
                } else if !skipped.is_empty() {
                    r.status[g].push("异常原值已单独存档，自动调节已停用".into())
                } else {
                    r.status[g].push("已恢复原始设置，自动调节已停用".into())
                }
            }
        }
        r.list_originals(originals);
        self.history
            .seen
            .retain(|key, _| originals.contains_key(key));
        self.waiting_supply = supply.is_none();
        self.blocked_unified.clear();
        if self.last.as_ref() != Some(input) {
            self.last = Some(input.clone());
        }
    }
}
fn group_of(key: &str) -> usize {
    if key.starts_with("timeout-") {
        1
    } else if key.starts_with("mode-") {
        2
    } else {
        0
    }
}
