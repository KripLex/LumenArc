//! Refresh rates are persisted in millihertz. Exact DXGI fractions stay in the worker.
mod hardware;
use crate::activity::{Change, Source, Target};
use crate::core::{Plan, schedule};
use jiff::ZonedDateTime;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub fn hz(v: u32) -> String {
    let s = format!("{:.3}", v as f64 / 1000.);
    format!("{} Hz", s.trim_end_matches('0').trim_end_matches('.'))
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, Default, PartialEq)]
pub struct Rule {
    pub plan: Plan, // 0 manual, 1 fixed, 2 solar, 3 power source only
    pub rates: [[u32; 2]; 2],
}
#[derive(Clone, Debug, Serialize, Deserialize, Default, PartialEq)]
pub struct Monitor {
    pub key: String,
    pub label: String,
    pub mhz: u32,
    pub options: Vec<u32>,
    pub reason: String,
    pub verified: Vec<u32>,
    pub rule: Rule,
    pub original: Option<u32>,
    pub held: bool,
    pub fault: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default, PartialEq)]
pub struct View {
    pub monitors: Vec<Monitor>,
    pub busy: bool,
    #[serde(default)]
    pub storage_error: bool,
    pub status: String,
    pub ac: Option<bool>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Action {
    Scan,
    Apply(String, u32, u32),
    Save(String, Rule),
    SaveAll(BTreeMap<String, Rule>),
    Restore(String),
    RestoreChecked(String, u32, u32),
    Forget(String),
    Resume(String),
}
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Request {
    key: String,
    from: u32,
    to: u32,
    trial: bool,
    #[serde(default)]
    permit: Option<(String, bool)>,
}
use crate::safety::{authorized, permit};
impl Request {
    fn authorized(&self) -> bool {
        self.authorized_for(crate::power::supply)
    }
    fn authorized_for(&self, supply: impl FnOnce() -> Option<bool>) -> bool {
        authorized(self.permit.as_ref(), supply)
    }
}
pub fn worker() -> anyhow::Result<bool> {
    use std::io::Read;
    let req: Request = serde_json::from_reader(std::io::stdin().take(4096))?;
    hardware::run(&req)
}
#[derive(Clone, Debug, Serialize, Deserialize, Default, PartialEq)]
struct Profile {
    #[serde(default)]
    since: Option<i64>,
    rule: Rule,
    verified: Vec<u32>,
    original: Option<u32>,
    hold: Option<(bool, Option<i64>, u32)>,
    #[serde(default)]
    blocked: bool,
}
impl Rule {
    fn valid(&self) -> bool {
        let p = self.plan;
        p.mode <= 3
            && p.times.iter().all(|v| (0..1440).contains(v))
            && p.offsets.iter().all(|v| (-120..=120).contains(v))
            && (p.mode != 1 || p.times[0] != p.times[1])
    }
    fn period(&self, now: &ZonedDateTime, pos: Option<[f64; 2]>) -> Option<(usize, Option<i64>)> {
        match self.plan.mode {
            3 => Some((0, None)),
            1 | 2 => {
                let sc = schedule(now, self.plan, pos);
                if sc.clash {
                    None
                } else {
                    Some((usize::from(!sc.current?), sc.next.map(|v| v.0)))
                }
            }
            _ => None,
        }
    }
}
impl Monitor {
    // Hardware keys append resolution and rotation to the stable screen ID.
    // Mock rate profiles keep their historical keys across test runs.
    pub fn screen_id(&self) -> Option<&str> {
        match self.key.as_str() {
            "mock-0" => Some("screen-in"),
            "mock-1" => Some("screen-out"),
            key => key.rsplit_once('-')?.0.rsplit_once('-').map(|(id, _)| id),
        }
    }
    fn initial_profile(&self) -> Profile {
        Profile {
            rule: Rule {
                plan: Plan {
                    times: [420, 1140],
                    ..Default::default()
                },
                rates: [[self.mhz; 2]; 2],
            },
            ..Default::default()
        }
    }
    fn register_current(&self, profiles: &mut Profiles) -> bool {
        if !self.reason.is_empty()
            || !self.options.contains(&self.mhz)
            || profiles.len() >= 64 && !profiles.contains_key(&self.key)
        {
            return false;
        }
        let p = profiles
            .entry(self.key.clone())
            .or_insert_with(|| self.initial_profile());
        if p.blocked || p.verified.len() >= 256 || p.verified.contains(&self.mhz) {
            return false;
        }
        p.verified.push(self.mhz);
        true
    }
    fn permits(&self, hz: u32) -> bool {
        self.options.contains(&hz) && self.verified.contains(&hz)
    }
    pub fn can_restore(&self, original: u32) -> bool {
        self.reason.is_empty() && self.options.contains(&original)
    }
    pub fn can_edit_plan(&self, rule: &Rule) -> bool {
        self.reason.is_empty() || rule.plan.mode == 0
    }
    pub fn allowed(&self, rule: &Rule) -> bool {
        rule.valid()
            && (rule.plan.mode == 0
                || rule.rates.iter().all(|pair| {
                    self.permits(pair[0]) && (rule.plan.mode == 3 || self.permits(pair[1]))
                }))
    }
}
type Profiles = BTreeMap<String, Profile>;
#[derive(Clone, Debug)]
pub enum Event {
    Scanned(Option<Vec<Monitor>>),
    Finished(Option<bool>),
}
struct Job {
    guard: Option<std::os::windows::io::OwnedHandle>,
    new_original: bool,
    since: Option<i64>,
    req: Request,
    source: Source,
    hold: Option<(bool, Option<i64>, u32)>,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum ScanSchedule {
    Idle,
    AfterBurst,
    At(i64),
}

pub struct Manager {
    profiles: Profiles,
    pub view: View,
    tx: crate::ipc::Tx,
    pending: Option<Job>,
    rescan: bool,
    read_only: bool,
    scan_schedule: ScanSchedule,
    last: BTreeMap<String, (bool, usize)>,
}
fn read() -> Option<Profiles> {
    match std::fs::read(crate::dir().join("refresh.json")) {
        Ok(data) => {
            let profiles: Profiles = serde_json::from_slice(&data).ok()?;
            (profiles.len() <= 64
                && profiles
                    .values()
                    .all(|p| p.rule.valid() && p.verified.len() <= 256))
            .then_some(profiles)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(Profiles::new()),
        _ => None,
    }
}
fn mock_scan() -> Vec<Monitor> {
    if let Ok(delay) = std::fs::read_to_string(crate::dir().join("mock-rate-scan-ms"))
        && let Ok(ms) = delay.trim().parse::<u64>()
    {
        std::thread::sleep(std::time::Duration::from_millis(ms.min(3000)));
    }
    (0..2)
        .map(|i| {
            let key = format!("mock-{i}");
            let mhz = std::fs::read_to_string(crate::dir().join(&key))
                .ok()
                .and_then(|v| v.trim().parse().ok())
                .unwrap_or(120000);
            Monitor {
                key,
                label: format!("测试显示器 {}", i + 1),
                mhz,
                options: vec![59940, 60000, 120000, 144000],
                ..Default::default()
            }
        })
        .collect()
}
impl Manager {
    pub fn new(tx: crate::ipc::Tx, read_only: bool) -> Self {
        let settings = read();
        let mut m = Self {
            read_only: read_only || settings.is_none(),
            profiles: settings.unwrap_or_default(),
            tx,
            view: View::default(),
            pending: None,
            rescan: false,
            scan_schedule: ScanSchedule::Idle,
            last: Default::default(),
        };
        if !m.profiles.is_empty() {
            m.scan()
        }
        m
    }
    fn tracking_displays(&self) -> bool {
        !self.profiles.is_empty() || !self.view.monitors.is_empty() || self.view.busy
    }
    pub fn topology_changed(&mut self) {
        if self.tracking_displays() {
            // Invalidate immediately. Only the read waits for the host's burst timer.
            self.scan_schedule = ScanSchedule::AfterBurst;
        }
    }
    pub fn finish_burst(&mut self) {
        // An explicit scan started after the last notification already counts.
        if self.scan_schedule == ScanSchedule::AfterBurst {
            self.scan();
        }
    }
    pub fn wake(&mut self) {
        if self.tracking_displays() {
            self.scan_schedule = ScanSchedule::At(jiff::Timestamp::now().as_second() + 1);
        }
    }
    fn awaiting_scan(&self) -> bool {
        self.view.busy || self.scan_schedule != ScanSchedule::Idle
    }
    fn scan(&mut self) {
        if self.view.busy {
            self.rescan = true;
            return;
        }
        self.view.busy = true;
        self.scan_schedule = ScanSchedule::Idle;
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let data = if crate::sandbox() {
                Some(mock_scan())
            } else {
                hardware::scan().ok()
            };
            let _ = tx.send((crate::ipc::Cmd::RefreshEvent(Event::Scanned(data)), None));
        });
    }
    pub fn cancel_automatic(&mut self) {
        if let Some(job) = &mut self.pending {
            job.guard = None;
        }
    }
    fn submit(&mut self, job: Job) {
        let req = job.req.clone();
        self.view.busy = true;
        self.view.status = if req.trial {
            "请在倒计时结束前确认，超时将恢复原刷新率。"
        } else {
            "正在核对显示模式…"
        }
        .into();
        self.pending = Some(job);
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let outcome = if crate::sandbox() {
                if !mock_scan()
                    .iter()
                    .any(|m| m.key == req.key && m.mhz == req.from)
                {
                    None
                } else if !req.authorized() {
                    Some(false)
                } else if req.from == req.to {
                    Some(true)
                } else if req.trial && !crate::dir().join("mock-refresh-keep").exists() {
                    Some(false)
                } else {
                    std::fs::write(crate::dir().join(req.key), req.to.to_string())
                        .ok()
                        .map(|_| true)
                }
            } else {
                crate::safety::launch("--refresh-worker", &req).ok()
            };
            let _ = tx.send((
                crate::ipc::Cmd::RefreshEvent(Event::Finished(outcome)),
                None,
            ));
        });
    }
    fn persist(&mut self) -> bool {
        if self.read_only
            || self.profiles.values().any(|p| p.verified.len() > 256)
            || crate::background::save("refresh.json", &serde_json::to_vec(&self.profiles).unwrap())
                .is_err()
        {
            self.read_only = true;
            self.view.storage_error = true;
            self.view.status =
                "刷新率配置无法读写，已暂停调节。请检查 refresh.json 后重启。".into();
            return false;
        }
        true
    }
    fn project(&mut self) {
        for m in &mut self.view.monitors {
            let profile = self.profiles.get(&m.key);
            m.verified = profile
                .into_iter()
                .flat_map(|p| p.verified.iter().copied())
                .filter(|hz| m.options.contains(hz))
                .collect();
            m.original = profile.and_then(|p| p.original);
            m.held = profile.is_some_and(|p| p.hold.is_some());
            m.rule = profile
                .map(|p| p.rule)
                .unwrap_or_else(|| m.initial_profile().rule);
            m.fault = if profile.is_some_and(|p| p.blocked) {
                "计划已暂停，请核对档位并重新保存。"
            } else if !m.allowed(&m.rule) {
                "计划档位已不可用，请重新验证并保存。"
            } else {
                ""
            }
            .into();
        }
    }
    pub fn resume(&mut self) {
        self.last.clear();
        if let Some(j) = &mut self.pending {
            j.hold = None
        }
        if self.profiles.values().any(|p| p.hold.is_some()) {
            for p in self.profiles.values_mut() {
                p.hold = None
            }
            self.persist();
            self.project();
        }
    }

    // Notifications carry the sample captured before the host queue drained.
    pub fn observe_supply(&mut self, ac: bool) {
        if self.read_only {
            return;
        }
        if let Some(j) = &mut self.pending {
            if j.hold.is_some_and(|h| h.0 != ac) {
                j.hold = None;
                j.since = None;
                self.last.remove(&j.req.key);
            }
            if j.req.permit.as_ref().is_some_and(|(_, s)| *s != ac) {
                j.guard = None;
            }
        }
        let mut changed = false;
        for (key, p) in &mut self.profiles {
            if p.hold.is_some_and(|h| h.0 != ac) {
                p.hold = None;
                p.since = None;
                self.last.remove(key);
                changed = true;
            }
        }
        if changed {
            self.persist();
            self.project();
        }
    }

    // Keep the host responsive while checking the baseline. Only one scan
    // can be in flight, and no display mutation is accepted until it returns.
    pub fn begin_save(&mut self, action: &Action) -> bool {
        if self.read_only || self.awaiting_scan() {
            return false;
        }
        let needs_scan = match action {
            Action::Save(_, r) => r.plan.mode != 0,
            Action::SaveAll(rules) => rules.values().any(|r| r.plan.mode != 0),
            _ => false,
        };
        if needs_scan {
            self.scan();
        }
        needs_scan
    }

    pub fn save_matches(&self, action: &Action, event: &Event) -> bool {
        if self.scan_schedule != ScanSchedule::Idle {
            return false;
        }
        let Event::Scanned(Some(screens)) = event else {
            return false;
        };
        let matches = |key: &String, rule: &Rule| {
            self.view.monitors.iter().any(|old| {
                &old.key == key
                    && old.allowed(rule)
                    && screens
                        .iter()
                        .any(|m| &m.key == key && m.options == old.options)
            })
        };
        match action {
            Action::Save(k, r) => matches(k, r),
            Action::SaveAll(batch) => batch.iter().all(|(k, r)| matches(k, r)),
            _ => false,
        }
    }

    fn save_rules(
        &mut self,
        rules: BTreeMap<String, Rule>,
        now: &ZonedDateTime,
        pos: Option<[f64; 2]>,
    ) -> &'static str {
        if rules.is_empty() {
            return "没有可保存的刷新率计划";
        }
        let mut staged = self.profiles.clone();
        for (key, rule) in &rules {
            let Some(m) = self.view.monitors.iter().find(|m| &m.key == key) else {
                return "显示器已变化，请重新检测";
            };
            if !m.allowed(rule)
                || (rule.plan.mode == 2 && (pos.is_none() || schedule(now, rule.plan, pos).clash))
            {
                return "显示模式已变化或档位尚未确认";
            }
            let p = staged
                .entry(key.clone())
                .or_insert_with(|| m.initial_profile());
            if rule.plan.mode != 0 {
                if !m.reason.is_empty() || !m.options.contains(&m.mhz) {
                    return "显示模式已变化，请重新检测";
                }
                p.original.get_or_insert(m.mhz);
            }
            p.rule = *rule;
            p.hold = None;
            p.since = None;
            p.blocked = false;
        }
        if staged.len() > 64 {
            return "已达到显示器配置上限";
        }
        let old = std::mem::replace(&mut self.profiles, staged);
        if !self.persist() {
            self.profiles = old;
            return "刷新率设置保存失败";
        }
        for key in rules.keys() {
            self.last.remove(key);
        }
        self.project();
        self.view.status.clear();
        "已更新刷新率设置"
    }

    pub fn action(
        &mut self,
        a: Action,
        now: &ZonedDateTime,
        pos: Option<[f64; 2]>,
    ) -> &'static str {
        if matches!(a, Action::Scan) {
            self.scan();
            return "";
        }
        if self.read_only {
            return "刷新率配置只读";
        }
        if self.awaiting_scan() {
            return "正在检测或切换刷新率，请稍候";
        }
        let key = match &a {
            Action::Scan => unreachable!(),
            Action::Save(k, r) => {
                return self.save_rules(BTreeMap::from([(k.clone(), *r)]), now, pos);
            }
            Action::SaveAll(batch) => return self.save_rules(batch.clone(), now, pos),
            Action::Forget(k)
            | Action::Resume(k)
            | Action::RestoreChecked(k, ..)
            | Action::Restore(k)
            | Action::Apply(k, ..) => k.clone(),
        };
        let Some(m) = self.view.monitors.iter().find(|m| m.key == key).cloned() else {
            return "显示器已变化，请重新检测";
        };
        if !self.profiles.contains_key(&key) && self.profiles.len() >= 64 {
            return "已达到显示器配置上限";
        }
        let mut p = self.profiles.get(&key).cloned().unwrap_or_else(|| Profile {
            rule: m.rule,
            ..Default::default()
        });
        let mut job = None;
        let a = match a {
            Action::RestoreChecked(k, from, to) if m.mhz == from && p.original == Some(to) => {
                Action::Restore(k)
            }
            Action::RestoreChecked(..) => return "恢复清单已变化，请重新确认",
            other => other,
        };
        let since = Some(now.timestamp().as_second());
        match a {
            Action::Forget(_) => {
                p.verified.retain(|v| *v == m.mhz);
                p.hold = None;
                if p.rule.plan.mode != 0 {
                    p.blocked = true
                }
            }
            Action::Resume(_) => p.hold = None,
            Action::Restore(_) if p.original.is_some_and(|v| m.can_restore(v)) => {
                let to = p.original.unwrap();
                job = Some(Job {
                    guard: None,
                    new_original: false,
                    since: None,
                    req: Request {
                        permit: None,
                        key: key.clone(),
                        from: m.mhz,
                        to,
                        trial: crate::safety::refresh(m.permits(to), true)
                            == crate::safety::Decision::Trial,
                    },
                    source: Source::Restore,
                    hold: None,
                });
            }
            Action::Apply(_, from, to)
                if m.reason.is_empty() && from == m.mhz && m.options.contains(&to) =>
            {
                let hold = crate::power::supply()
                    .zip(p.rule.period(now, pos).map(|v| v.1))
                    .map(|(ac, end)| (ac, end, to));
                if from == to {
                    if !p.verified.contains(&to) {
                        p.verified.push(to)
                    }
                    p.hold = hold;
                    p.since = since;
                } else {
                    let new_original = p.original.is_none();
                    p.original.get_or_insert(from);
                    job = Some(Job {
                        guard: None,
                        new_original,
                        since,
                        req: Request {
                            permit: None,
                            key: key.clone(),
                            from,
                            to,
                            trial: crate::safety::refresh(m.permits(to), true)
                                == crate::safety::Decision::Trial,
                        },
                        source: Source::Manual,
                        hold,
                    });
                }
            }
            _ => return "显示模式已变化或档位尚未确认",
        }
        if p.verified.len() > 256
            || (p.verified.len() == 256
                && job
                    .as_ref()
                    .is_some_and(|j| !p.verified.contains(&j.req.to)))
        {
            return "已达验证档位上限";
        }
        let old = self.profiles.insert(key.clone(), p);
        if job.is_none() {
            self.last.remove(&key);
        }
        if !self.persist() {
            if let Some(prev) = old {
                self.profiles.insert(key, prev);
            } else {
                self.profiles.remove(&key);
            }
            return "刷新率设置保存失败";
        }
        self.project();
        if let Some(job) = job {
            self.submit(job);
            ""
        } else {
            self.view.status.clear();
            "已更新刷新率设置"
        }
    }
    pub fn event(&mut self, e: Event, history: &mut crate::activity::Journal, at: i64) {
        self.view.busy = false;
        let record =
            |history: &mut crate::activity::Journal, i: usize, before, after, source, failed| {
                history.push(Change {
                    at,
                    target: Target::Refresh(i as u32 + 1),
                    before,
                    after,
                    source,
                    failed,
                })
            };
        match e {
            // A notification arrived during this read. Don't enroll a stale
            // mode or replace the last good reading before the follow-up scan.
            Event::Scanned(_) if self.scan_schedule != ScanSchedule::Idle => {}
            Event::Scanned(data) => {
                if data.is_none() {
                    self.view.status = "无法识别当前显示模式，将稍后重试。".into();
                    self.scan_schedule = ScanSchedule::At(at + 15);
                } else if self.view.status.starts_with("无法识别") {
                    self.view.status.clear()
                }
                let screens = data.unwrap_or_default();
                let mut enrolled = false;
                if !self.read_only && self.pending.is_none() {
                    for m in &screens {
                        enrolled |= m.register_current(&mut self.profiles);
                    }
                }
                let mut external_hold_changed = false;
                for (i, m) in screens.iter().enumerate() {
                    if let Some(old) = self.view.monitors.iter().find(|o| o.key == m.key)
                        && old.mhz != m.mhz
                    {
                        record(history, i, old.mhz, m.mhz, Source::External, false);
                        if self.view.status.starts_with("已切换至") {
                            self.view.status.clear();
                        }
                        // Do not replay a superseded manual rate on the next host start.
                        if !self.read_only
                            && m.reason.is_empty()
                            && m.options.contains(&m.mhz)
                            && let Some(profile) = self.profiles.get_mut(&m.key)
                            && let Some(hold) = &mut profile.hold
                            && hold.2 != m.mhz
                        {
                            hold.2 = m.mhz;
                            external_hold_changed = true;
                        }
                    }
                }
                if enrolled || external_hold_changed {
                    self.persist();
                }
                self.last
                    .retain(|k, _| screens.iter().any(|m| m.key == *k && m.reason.is_empty()));
                self.view.monitors = screens;
                self.project();
            }
            Event::Finished(result) => {
                let Some(job) = self.pending.take() else {
                    return;
                };
                let req = job.req;
                let p = self.profiles.get_mut(&req.key).unwrap();
                if let Some((i, m)) = self
                    .view
                    .monitors
                    .iter_mut()
                    .enumerate()
                    .find(|(_, m)| m.key == req.key)
                {
                    if result != Some(false) {
                        record(history, i, req.from, req.to, job.source, result.is_none())
                    }
                    if result == Some(true) {
                        m.mhz = req.to
                    }
                }
                self.view.status = match result {
                    Some(true) => {
                        if !p.verified.contains(&req.to) {
                            p.verified.push(req.to)
                        }
                        if job.source == Source::Restore {
                            p.rule.plan.mode = 0;
                            p.original = None;
                            p.blocked = false
                        }
                        p.hold = job.hold;
                        p.since = job.since;
                        format!("已切换至 {}", hz(req.to))
                    }
                    Some(false) if job.source == Source::Restore => {
                        "已取消恢复，刷新率和计划保持不变。".into()
                    }
                    Some(false) if req.permit.is_some() => {
                        self.last.remove(&req.key);
                        "已取消自动切换".into()
                    }
                    Some(false) => {
                        if job.new_original {
                            p.original = None;
                        }
                        "已取消更改并恢复原刷新率。".into()
                    }
                    None => {
                        p.blocked = true;
                        "无法确认刷新率，已停止此屏计划。请检查 Windows 显示设置。".into()
                    }
                };
                self.persist();
                self.project();
                self.rescan = true;
            }
        }
        if std::mem::take(&mut self.rescan) {
            self.scan()
        }
    }

    pub fn update(
        &mut self,
        now: &ZonedDateTime,
        pos: Option<[f64; 2]>,
        paused: bool,
        next: &mut i64,
    ) {
        let at = now.timestamp().as_second();
        if paused {
            self.cancel_automatic();
        }
        if let ScanSchedule::At(due) = self.scan_schedule
            && !self.view.busy
        {
            if due <= at {
                self.scan()
            } else {
                *next = (*next).min(due)
            }
        }
        if self.read_only {
            self.view.storage_error = true;
            self.view.status = "刷新率设置只读，请检查本机配置文件。".into();
            return;
        }
        if self.view.monitors.is_empty() && self.profiles.is_empty() {
            return;
        }
        let ac = crate::power::supply();
        self.view.ac = ac;
        if self
            .pending
            .as_ref()
            .and_then(|j| j.req.permit.as_ref())
            .is_some_and(|(_, s)| Some(*s) != ac)
        {
            self.cancel_automatic();
        }
        let Some(ac) = ac else {
            *next = (*next).min(at + 30);
            return;
        };
        let mut changed = false;
        for (key, p) in &mut self.profiles {
            let Some((s, end, rate)) = p.hold else {
                continue;
            };
            let revised = if s != ac {
                None
            } else if let Some(end) = end {
                let sc = schedule(now, p.rule.plan, pos);
                crate::core::hold_deadline(at, p.since, end, &sc).map(|deadline| {
                    *next = (*next).min(deadline);
                    (s, Some(deadline), rate)
                })
            } else {
                p.hold
            };
            if revised != p.hold {
                p.hold = revised;
                if revised.is_none() {
                    self.last.remove(key);
                }
                changed = true;
            }
        }
        if changed {
            self.project();
            if !self.persist() {
                return;
            }
        }
        if paused || self.awaiting_scan() {
            return;
        }
        for m in &self.view.monitors {
            if !m.reason.is_empty() || !m.fault.is_empty() {
                continue;
            }
            let Some((slot, end)) = m.rule.period(now, pos) else {
                continue;
            };
            if let Some(t) = end {
                *next = (*next).min(t)
            }
            let hold = self.profiles.get(&m.key).and_then(|p| p.hold);
            let target = hold.map_or(m.rule.rates[usize::from(!ac)][slot], |v| v.2);
            let previous = self.last.insert(m.key.clone(), (ac, slot));
            if previous == Some((ac, slot))
                || target == m.mhz
                || crate::safety::refresh(m.permits(target), false)
                    != crate::safety::Decision::Direct
            {
                continue;
            }
            let source = if hold.is_some() {
                Source::Resume
            } else if m.rule.plan.mode == 3 || previous.is_some_and(|s| s.0 != ac) {
                Source::Supply
            } else {
                Source::plan(m.rule.plan.mode, Some(slot == 0), previous.is_some())
            };
            let Some((guard, token)) = permit(ac) else {
                self.last.remove(&m.key);
                self.view.status = "无法授权自动刷新率切换，稍后重试".into();
                *next = (*next).min(at + 30);
                return;
            };
            let req = Request {
                permit: Some(token),
                key: m.key.clone(),
                from: m.mhz,
                to: target,
                trial: false,
            };
            self.submit(Job {
                guard: Some(guard),
                new_original: false,
                since: self.profiles.get(&m.key).and_then(|p| p.since),
                req,
                source,
                hold,
            });
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn at(h: u8) -> ZonedDateTime {
        format!("2026-12-21T{h:02}:00:00+08:00[Asia/Shanghai]")
            .parse()
            .unwrap()
    }
    fn rule(mode: u8) -> Rule {
        Rule {
            plan: Plan {
                mode,
                times: [420, 1140],
                offsets: [0, 0],
            },
            rates: [[120000, 100000], [60000, 59940]],
        }
    }
    #[test]
    fn supply_only_needs_no_coordinates() {
        let plan = rule(3);
        assert_eq!(plan.period(&at(12), None), Some((0, None)));
        assert_eq!(schedule(&at(12), plan.plan, None).next, None);
    }
    #[test]
    fn automatic_permission_expires_with_owner_or_supply() {
        let (guard, token) = permit(true).unwrap();
        let mut req = Request {
            key: "mock-0".into(),
            from: 120000,
            to: 60000,
            trial: false,
            permit: Some(token),
        };
        let child: Request = serde_json::from_slice(&serde_json::to_vec(&req).unwrap()).unwrap();
        assert!(child.authorized_for(|| Some(true)));
        assert!(!child.authorized_for(|| Some(false)));
        assert!(!child.authorized_for(|| None));
        drop(guard);
        assert!(!child.authorized_for(|| Some(true)));
        req.permit = None;
        assert!(req.authorized_for(|| None));
    }
    #[test]
    fn schedule_modes_and_supply_are_independent() {
        let pos = Some([31., 121.]);
        assert_eq!(rule(0).period(&at(12), pos), None);
        assert_eq!(rule(2).period(&at(12), None), None);
        for mode in [1, 2, 3] {
            let r = rule(mode);
            for (hour, expected) in [(12, 0), (22, 1)] {
                let (slot, end) = r.period(&at(hour), pos).unwrap();
                if mode == 3 {
                    assert_eq!((slot, end), (0, None))
                } else {
                    assert_eq!(slot, expected);
                    assert!(end.unwrap() > at(hour).timestamp().as_second());
                }
                assert_ne!(r.rates[0][slot], r.rates[1][slot]);
            }
        }
    }
    #[test]
    fn restore_requires_supported_monitor_and_available_original() {
        let mut m = Monitor {
            options: vec![60000, 120000],
            ..Default::default()
        };
        assert!(m.can_restore(60000));
        assert!(!m.can_restore(59940));
        m.reason = "镜像显示".into();
        assert!(!m.can_restore(60000));
    }
    #[test]
    fn only_verified_and_still_available_rates_may_be_scheduled() {
        let mut m = Monitor {
            verified: vec![60000, 120000],
            options: vec![59940, 60000, 100000, 120000],
            ..Default::default()
        };
        assert!(m.allowed(&rule(3)));
        assert!(!m.allowed(&rule(1)));
        m.verified.extend([59940, 100000]);
        assert!(m.allowed(&rule(1)));
        m.options.remove(0);
        assert!(!m.allowed(&rule(2)));
        assert!(!m.allowed(&rule(4)));
        let mut invalid = rule(1);
        invalid.plan.times = [420, 420];
        assert!(!invalid.valid());
        assert_eq!(hz(59940), "59.94 Hz");
        assert_eq!(hz(60000), "60 Hz");
    }
    #[test]
    fn automatic_verification_is_scoped_and_skips_unsafe_readings() {
        let mut profiles = Profiles::new();
        let mut m = Monitor {
            key: "first".into(),
            mhz: 59940,
            options: vec![59940, 60000],
            ..Default::default()
        };
        assert!(m.register_current(&mut profiles));
        assert!(!m.register_current(&mut profiles));
        assert_eq!(profiles["first"].verified, [59940]);
        m.mhz = 60000;
        profiles.get_mut("first").unwrap().blocked = true;
        assert!(!m.register_current(&mut profiles));
        m.key = "second".into();
        m.reason = "DRR".into();
        assert!(!m.register_current(&mut profiles));
        m.reason.clear();
        m.mhz = 120000;
        assert!(!m.register_current(&mut profiles));
        assert!(!profiles.contains_key("second"));
    }
    #[test]
    fn topology_change_invalidates_in_flight_verification_and_old_actions() {
        let (tx, _) = std::sync::mpsc::channel();
        let screen = Monitor {
            key: "a".into(),
            mhz: 120000,
            options: vec![60000, 120000],
            verified: vec![60000, 120000],
            ..Default::default()
        };
        let save = Action::Save("a".into(), rule(3));
        let response = Event::Scanned(Some(vec![screen.clone()]));
        let mut manager = Manager {
            tx,
            profiles: Profiles::default(),
            view: View {
                monitors: vec![screen],
                busy: true,
                ..Default::default()
            },
            pending: None,
            rescan: false,
            read_only: false,
            scan_schedule: ScanSchedule::Idle,
            last: BTreeMap::new(),
        };
        assert!(manager.save_matches(&save, &response));
        manager.topology_changed();
        assert!(!manager.save_matches(&save, &response));
        manager.event(response, &mut crate::activity::Journal::default(), 1);
        assert!(!manager.view.busy);
        assert!(manager.profiles.is_empty());
        assert!(!manager.begin_save(&save));
        for action in [
            save,
            Action::Apply("a".into(), 120000, 120000),
            Action::Apply("a".into(), 120000, 60000),
            Action::Forget("a".into()),
            Action::Restore("a".into()),
        ] {
            assert_eq!(
                manager.action(action, &at(12), None),
                "正在检测或切换刷新率，请稍候"
            );
        }
        assert!(manager.profiles.is_empty());
        assert!(manager.pending.is_none());
    }

    #[test]
    fn supply_round_trip_invalidates_only_the_pending_manual_period() {
        let (tx, _) = std::sync::mpsc::channel();
        let mut manager = Manager {
            tx,
            profiles: Profiles::default(),
            view: View::default(),
            pending: Some(Job {
                guard: None,
                new_original: false,
                since: Some(1),
                req: Request {
                    key: "a".into(),
                    from: 120000,
                    to: 60000,
                    trial: false,
                    permit: None,
                },
                source: Source::Manual,
                hold: Some((true, None, 60000)),
            }),
            rescan: false,
            read_only: false,
            scan_schedule: ScanSchedule::Idle,
            last: BTreeMap::from([("a".into(), (true, 0)), ("b".into(), (true, 0))]),
        };
        manager.observe_supply(true);
        assert!(manager.last.contains_key("a"));
        manager.observe_supply(false);
        manager.observe_supply(true);
        let pending = manager.pending.unwrap();
        assert_eq!((pending.hold, pending.since), (None, None));
        assert!(!manager.last.contains_key("a"));
        assert_eq!(manager.last["b"], (true, 0));
    }

    #[test]
    fn reconnect_discards_previous_period_without_changing_other_monitors() {
        let (tx, _) = std::sync::mpsc::channel();
        let mut manager = Manager {
            tx,
            profiles: Profiles::default(),
            view: View::default(),
            pending: None,
            rescan: false,
            read_only: false,
            scan_schedule: ScanSchedule::Idle,
            last: BTreeMap::from([("a".into(), (true, 0)), ("b".into(), (false, 1))]),
        };
        let mut journal = crate::activity::Journal::default();
        let mut m = Monitor {
            key: "a".into(),
            mhz: 60000,
            ..Default::default()
        };
        manager.event(Event::Scanned(Some(vec![m.clone()])), &mut journal, 1);
        assert!(!manager.last.contains_key("b"));
        assert!(manager.last.contains_key("a"));
        m.mhz = 59940;
        manager.event(Event::Scanned(Some(vec![m])), &mut journal, 2);
        assert_eq!(journal.rows[0].parts().2, "59.94 Hz");
        assert_eq!(journal.rows[0].source, Source::External);
    }
}
