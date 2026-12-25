//! One registry, scheduler and operation queue for bundled and local adapters.
mod manifest;
mod runner;
use super::{Change, Device, Reading, Rule, Scheduler, Work, plans::Plans};
use crate::ipc::{Cmd, Tx};
use anyhow::{Context, Result, bail, ensure};
use jiff::ZonedDateTime;
use manifest::{Manifest, Spec};
use runner::Status;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    sync::{Weak, mpsc},
};

pub(crate) fn open_guide_or_folder(guide: bool) -> Result<()> {
    let root = manifest::root();
    let document = manifest::ensure_guide(&root);
    if guide {
        let path = document.context("无法准备适配文档，请检查设备目录的写入权限")?;
        let windows = std::env::var_os("SystemRoot").context("无法定位系统目录")?;
        std::process::Command::new(std::path::PathBuf::from(windows).join("System32/notepad.exe"))
            .arg(path)
            .spawn()
            .context("无法启动记事本，请在设备目录中打开适配器开发指南")?;
    } else {
        // Keep the existing folder action available even if the guide cannot be written.
        ensure!(root.is_dir(), "无法创建外部设备目录");
        std::process::Command::new("explorer.exe")
            .arg(root)
            .spawn()
            .context("无法打开外部设备目录")?;
        document.context("已打开设备目录，但无法生成适配文档")?;
    }
    Ok(())
}

type Snapshot = [super::Profile; 2];

fn restore_if_unchanged(current: &mut Snapshot, prior: Snapshot) -> bool {
    let mut disabled = prior;
    for slot in &mut disabled {
        slot.disable();
    }
    if *current != disabled {
        return false;
    }
    *current = prior;
    true
}

const RESTRICTION: &str = "adapter-restriction.json";
const ACCESS: &str = "adapter-access.json";
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Action {
    Run,
    Revoke,
    AllowWrite,
    ReadOnly,
    Enable,
    Disable,
    Set(u16),
    RestoreChecked(usize, u64, u16),
    Control(Change),
}
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct CardList {
    pub cards: Vec<Card>,
    pub warning: String,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Card {
    pub official: bool,
    pub manifest: Manifest,
    pub folder: String,
    pub hash: String,
    pub trusted: bool,
    pub write: bool,
    pub enabled: bool,
    pub pending: bool,
    pub status: Option<Status>,
    pub error: String,
    pub at: Option<i64>,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Grant {
    hash: String,
    write: bool,
    enabled: bool,
    pending: bool,
    // Populated only when the device confirmed no write AND the compensating
    // plan save failed. An ambiguous transaction must never reactivate a rule.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    recovery: Option<Snapshot>,
}

#[derive(Clone, Debug)]
pub enum Event {
    Scan(Vec<Spec>, String, std::collections::BTreeSet<String>),
    Done(String, Result<Outcome, String>),
}
#[derive(Clone, Debug)]
pub enum Outcome {
    Report([Reading; 2]),
    Deferred,
    Prepared,
}
#[derive(Clone, Debug)]
enum Operation {
    Read,
    Refresh,
    Prepare {
        slot: usize,
        session: u64,
        from: u16,
        rate: Option<u16>,
    },
    Write {
        rate: Option<u16>,
        slot: usize,
        session: u64,
        from: u16,
        ticket: Option<Weak<()>>,
    },
}
struct Entry {
    spec: Spec,
    session: runner::Session,
    queue: mpsc::Receiver<Work>,
    task: Option<Operation>,
    prior: Option<Snapshot>,
    due: i64,
    refresh: bool,

    error: String,
    at: Option<i64>,
}
pub struct Manager {
    tx: Tx,
    entries: Vec<Entry>,
    grants: BTreeMap<String, Grant>,
    scanning: bool,
    rescan: bool,
    warning: String,
    storage_error: bool,
    storage_corrupt: bool,
    restriction: Option<(String, bool)>,
    save_retry_at: i64,
    pub engine: Scheduler,
}
fn retry_delay(interval: i64, attempts: u32) -> i64 {
    interval * (1 << attempts.saturating_sub(1).min(5))
}
impl Manager {
    pub fn new(tx: Tx) -> Self {
        let loaded = match fs::File::open(crate::dir().join(ACCESS)) {
            Ok(f) => manifest::bytes(&f, 65536)
                .ok()
                .and_then(|b| serde_json::from_slice(&b).ok()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(BTreeMap::new()),
            _ => None,
        };
        let engine = Scheduler::from_plans(
            Plans::load(),
            vec![],
            crate::sandbox() && crate::dir().join("mock-peripherals").exists(),
        );
        let mut m = Self {
            tx,
            entries: Vec::new(),
            storage_error: loaded.is_none(),
            storage_corrupt: loaded.is_none(),
            restriction: None,
            save_retry_at: 0,
            grants: loaded.unwrap_or_default(),
            scanning: false,
            rescan: false,
            warning: String::new(),
            engine,
        };
        // Replay reductions before registering any program. Never reconstruct a grant.
        match fs::File::open(crate::dir().join(RESTRICTION)) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            file => match file
                .ok()
                .and_then(|f| manifest::bytes(&f, 65536).ok())
                .and_then(|b| serde_json::from_slice::<(String, bool)>(&b).ok())
            {
                Some((id, revoke)) if !m.storage_corrupt => {
                    if revoke {
                        m.grants.remove(&id);
                    } else if let Some(g) = m.grants.get_mut(&id) {
                        g.write = false;
                        g.enabled = false;
                        g.recovery = None;
                    }
                    m.restriction = Some((id, revoke));
                    let _ = m.save();
                }
                _ => {
                    m.storage_corrupt = true;
                    m.storage_error = true;
                }
            },
        }
        if !m.engine.unreadable && !m.storage_corrupt {
            let mut restored = false;
            for (id, grant) in &m.grants {
                if grant.write
                    && !grant.pending
                    && let Some(prior) = grant.recovery
                    && let Some(pair) = m.engine.plans.profiles.get_mut(id)
                {
                    restored |= restore_if_unchanged(pair, prior);
                }
            }
            if restored {
                m.engine.flush();
            }
            m.finish_recovery();
        }
        m.register(manifest::official());
        m.refresh();
        m
    }
    fn finish_recovery(&mut self) {
        if !self.engine.storage_error && self.grants.values().any(|g| g.recovery.is_some()) {
            for g in self.grants.values_mut() {
                g.recovery = None;
            }
            let _ = self.save();
        }
    }
    pub fn resume(&mut self) {
        // A global resume explicitly releases holds, including any whose
        // device operation is still awaiting its final response.
        for e in &mut self.entries {
            if let Some(pair) = &mut e.prior {
                for p in pair {
                    p.since = None;
                    p.hold = None;
                }
            }
        }
        self.engine.resume();
    }
    fn rights(&self, s: &Spec) -> (bool, bool) {
        if s.official {
            return (true, true);
        }
        let g = self
            .grants
            .get(&s.manifest.device.id)
            .filter(|g| g.hash == s.hash && !self.storage_error);
        (
            !s.manifest.program() || g.is_some(),
            g.is_some_and(|g| g.write && !g.pending),
        )
    }
    pub fn view(&self) -> CardList {
        let mut cards = Vec::with_capacity(self.entries.len());
        for (i, e) in self.entries.iter().enumerate() {
            let s = &e.spec;
            let (trusted, write) = self.rights(s);
            let d = &self.engine.devices[i];
            let slot = d.slot(i);
            let r = d.readings[slot];
            let status = e.at.filter(|_| e.error.is_empty()).map(|_| Status {
                connected: r.present,
                connection: r.present.then(|| {
                    if r.other {
                        "other"
                    } else if r.bluetooth {
                        "bluetooth"
                    } else if slot == 0 {
                        "usb"
                    } else {
                        "2.4G"
                    }
                    .to_owned()
                }),
                battery: r.percent,
                charging: r.flag,
                polling_rate: r.rates[slot],
            });
            cards.push(Card {
                manifest: s.manifest.clone(),
                folder: s.folder.clone(),
                hash: s.hash.clone(),
                official: s.official,
                trusted,
                write,
                enabled: d.armed,
                pending: e.task.is_some() || d.pending,
                status,
                error: e.error.clone(),
                at: e.at,
            })
        }
        CardList {
            cards,
            warning: if self.storage_error {
                "适配器授权记录异常，已停用第三方程序，请检查 adapter-access.json".into()
            } else {
                self.warning.clone()
            },
        }
    }
    pub fn writing(&self) -> bool {
        self.engine.devices.iter().any(|d| d.pending)
    }
    pub fn busy(&self) -> bool {
        self.writing() || self.entries.iter().any(|e| e.task.is_some())
    }
    pub fn refresh(&mut self) {
        if self.scanning {
            return;
        }
        if self.writing() || self.entries.iter().any(|e| e.task.is_some()) {
            self.rescan = true;
            return;
        }
        self.rescan = false;
        self.scanning = true;
        let tx = self.tx.clone();
        if std::thread::Builder::new()
            .spawn(move || {
                let (specs, warning, conflicts) = manifest::scan();
                let _ = tx.send((
                    Cmd::AdapterEvent(Event::Scan(specs, warning, conflicts)),
                    None,
                ));
            })
            .is_err()
        {
            self.scanning = false;
            self.warning = "设备扫描未能启动".into()
        }
    }
    fn save_grants(&mut self, grants: &BTreeMap<String, Grant>) -> Result<()> {
        ensure!(!self.storage_corrupt, "授权记录不可读");
        let data = serde_json::to_vec(grants)?;
        if data.len() > 65536 || crate::background::save(ACCESS, &data).is_err() {
            self.storage_error = true;
            self.save_retry_at = jiff::Timestamp::now().as_second().saturating_add(30);
            bail!("适配器授权记录保存失败")
        }
        if self.restriction.is_some() {
            if let Err(e) = fs::remove_file(crate::dir().join(RESTRICTION))
                && e.kind() != std::io::ErrorKind::NotFound
            {
                self.storage_error = true;
                self.save_retry_at = jiff::Timestamp::now().as_second() + 30;
                bail!("授权已收紧，待清理撤权记录")
            }
            self.restriction = None;
        }
        self.storage_error = false;
        self.save_retry_at = 0;
        Ok(())
    }
    fn save(&mut self) -> Result<()> {
        self.save_grants(&self.grants.clone())
    }
    pub fn storage_error(&self) -> bool {
        self.storage_error || self.engine.storage_error
    }
    pub fn allow_exit(&mut self) -> bool {
        self.restriction.is_none() || self.save().is_ok() || self.journal_restriction()
    }
    // Only one restriction can be outstanding: storage errors disable new grants.
    fn journal_restriction(&self) -> bool {
        self.restriction.as_ref().is_some_and(|intent| {
            serde_json::to_vec(intent)
                .is_ok_and(|data| crate::background::save(RESTRICTION, &data).is_ok())
        })
    }
    fn register(&mut self, specs: Vec<Spec>) {
        let old = std::mem::take(&mut self.entries);
        let engine = &mut self.engine;
        engine.fingerprints.clear();
        engine.plans.previews.clear();
        engine.plans.defaults.clear();
        engine.plans.sources.clear();
        engine.wake.clear();
        engine.keys.clear();
        engine.requested.fill(None);
        engine.manual.fill(None);
        engine.devices.resize(specs.len(), Device::default());
        for (i, spec) in specs.into_iter().enumerate() {
            let m = &spec.manifest;
            let id = m.device.id.clone();
            let (tx, queue) = mpsc::sync_channel(1);
            engine.wake.push(tx);
            engine.keys.push(id.clone());
            engine.fingerprints.push(spec.hash.clone());
            let last = old.iter().find(|e| e.spec.hash == spec.hash);
            let d = &mut engine.devices[i];
            if !d.simulated {
                *d = Device::default()
            }
            d.linked = m.capabilities.linked;
            d.external_power = m.capabilities.external_power;
            if !d.simulated {
                let mut limits = [[0; 12]; 2];
                for (slot, l) in limits.iter_mut().enumerate() {
                    let opts = m.rates(slot);
                    l[..opts.len()].copy_from_slice(opts)
                }
                d.limits = Some(limits);
            }
            let g = self.grants.get(&id).filter(|g| g.hash == spec.hash);
            let locked = g.is_some_and(|g| g.pending);
            let missing = !engine.plans.profiles.contains_key(&id);
            let new = missing
                || (m.schema_version == 1 && engine.plans.v1_sources.get(&id) != Some(&spec.hash));
            if m.schema_version == 1 {
                engine.plans.sources.insert(id.clone(), spec.hash.clone());
            }
            let migrate = missing
                && m.schedule.is_some()
                && !self.storage_error
                && !engine.unreadable
                && g.is_some_and(|g| g.enabled && g.write && !g.pending);
            let enrolled = spec.official
                || engine.plans.profiles.contains_key(&id)
                || (m.capabilities.polling_rate_write
                    && engine.plans.profiles.len() < super::plans::MAX_PROFILES);
            engine.enrolled[i] = enrolled;
            if enrolled {
                for slot in 0..2 {
                    // Discovery is not permission to migrate an existing rule.
                    // Keep incompatible and untrusted views out of durable history.
                    let mut view = *engine.plans.profile(&id, slot);
                    let p = &mut view;
                    let opts = m.rates(slot);
                    if new && let Some(plan) = &m.schedule {
                        p.rule = Rule {
                            plan: plan.plan(),
                            hz: plan.hz,
                        };
                        p.enabled = g.is_some_and(|g| g.enabled && g.write);
                    }
                    if !opts.is_empty() && !p.rule.valid_options(opts) {
                        *p = Default::default();
                        p.rule.hz = [*opts.last().unwrap(), opts[0]];
                    }
                    if !spec.official
                        && (opts.is_empty()
                            || !g.is_some_and(|v| v.write && !v.pending)
                            || self.storage_error)
                    {
                        p.disable();
                    }
                    if !spec.official
                        && engine.plans.profiles.contains_key(&id)
                        && (*engine.plans.profile(&id, slot) != view
                            || !g.is_some_and(|v| v.write && !v.pending)
                            || self.storage_error)
                    {
                        engine.plans.previews.insert((id.clone(), slot), view);
                    } else {
                        *engine.plans.profile(&id, slot) = view;
                    }
                }
                engine.plans.profile(&id, d.slot(i)).select(d);
                // Materialize both validated defaults before enrolling a legacy
                // enabled grant. Enrolling first would persist two empty slots.
                if migrate && engine.plans.enroll(&id) {
                    engine.flush();
                }
            }
            let error = if !enrolled && m.capabilities.polling_rate_write {
                "外设历史配置已满，无法新增计划".into()
            } else if locked {
                "上次写入未确认，请先核对设备再授权".into()
            } else {
                String::new()
            };
            self.entries.push(Entry {
                session: last.map(|e| e.session.clone()).unwrap_or_default(),
                spec,
                queue,
                task: None,
                prior: None,
                refresh: true,

                due: 0,
                error,
                at: None,
            })
        }
        engine.refresh();
    }
    pub fn event(&mut self, event: Event, t: i64) {
        match event {
            Event::Scan(specs, warning, conflicts) => {
                self.scanning = false;
                self.warning = warning;
                // An incomplete inventory cannot prove that a grant was removed.
                {
                    let count = self.grants.len();
                    self.grants.retain(|id, g| {
                        match specs.iter().find(|s| &s.manifest.device.id == id) {
                            Some(s) => s.hash == g.hash && s.manifest.program(),
                            None => !conflicts.contains(id) && !self.warning.is_empty(),
                        }
                    });
                    if self.grants.len() < count && !self.storage_error {
                        let _ = self.save();
                    }
                }
                let mut all = self
                    .entries
                    .iter()
                    .filter(|e| e.spec.official)
                    .map(|e| e.spec.clone())
                    .collect::<Vec<_>>();
                all.extend(specs);
                self.register(all);
            }
            Event::Done(hash, result) => {
                let Some(i) = self.entries.iter().position(|e| e.spec.hash == hash) else {
                    return;
                };
                let Some(op) = self.entries[i].task.take() else {
                    return;
                };
                if let Operation::Prepare {
                    slot,
                    session,
                    from,
                    rate,
                } = op
                {
                    if matches!(result, Ok(Outcome::Prepared)) {
                        // No mutation until the worker has verified the physical link.
                        // The actual write reopens and checks it once more.
                        let prior = self
                            .engine
                            .plans
                            .profiles
                            .get(&self.engine.keys[i])
                            .copied();
                        if !self.rights(&self.entries[i].spec).1 || self.disable(i).is_err() {
                            self.engine.devices[i].pending = false;
                            self.entries[i].error = "停用计划保存失败，未执行操作".into();
                            return;
                        }
                        if rate == Some(from) {
                            self.engine.devices[i].pending = false;
                            self.entries[i].error.clear();
                            return;
                        }
                        self.entries[i].prior = prior;
                        self.engine.pending_slot[i] = Some(slot);
                        self.launch(
                            i,
                            Operation::Write {
                                rate,
                                slot,
                                session,
                                from,
                                ticket: None,
                            },
                        );
                        return;
                    }
                    self.engine.devices[i].pending = false;
                }
                let e = &mut self.entries[i];
                let id = &e.spec.manifest.device.id;
                let written = matches!(op, Operation::Write { .. });
                let prior = e.prior.take();
                let ok = result.is_ok();
                let grant = self.grants.get_mut(id);
                let can_write = e.spec.official
                    || (!self.storage_error
                        && grant
                            .as_ref()
                            .is_some_and(|g| g.write && (written || !g.pending)));
                e.due = t + e.spec.manifest.adapter.interval;
                match result {
                    Ok(Outcome::Report(mut readings)) => {
                        if let Operation::Write {
                            slot,
                            session,
                            rate: Some(rate),
                            ..
                        } = op
                        {
                            self.engine.retry.retain(|(hash, r)| {
                                hash != &e.spec.hash || !r.matches(slot, session, rate)
                            });
                        }
                        if e.spec.manifest.schema_version == 1 {
                            static NEXT: std::sync::atomic::AtomicU64 =
                                std::sync::atomic::AtomicU64::new(0);
                            for (slot, r) in readings.iter_mut().enumerate() {
                                let old = self.engine.devices[i].readings[slot];
                                if r.supported {
                                    r.session = if old.supported && old.present {
                                        old.session
                                    } else {
                                        let now = jiff::Timestamp::now().as_nanosecond() as u64;
                                        NEXT.fetch_max(now, std::sync::atomic::Ordering::Relaxed);
                                        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1
                                    };
                                }
                            }
                        }
                        if let Operation::Write { slot, .. } = op {
                            let hz = readings[slot].rates[slot].unwrap_or_default();
                            self.engine.done(i, hz, true);
                        }
                        for r in &mut readings {
                            r.supported &= can_write
                        }
                        self.engine.report(i, readings);
                        e.at = Some(t);
                        if can_write || !grant.as_ref().is_some_and(|g| g.pending) {
                            e.error.clear()
                        }
                    }
                    Ok(Outcome::Prepared) => unreachable!("only a preflight can be prepared"),
                    Ok(Outcome::Deferred) => {
                        if let Operation::Prepare { slot, .. } = op {
                            self.engine.pending_slot[i] = Some(slot);
                        }
                        self.engine.deferred(i);
                        if let Operation::Write {
                            slot,
                            session,
                            rate: Some(rate),
                            ticket: Some(_),
                            ..
                        } = op
                        {
                            let retries = &mut self.engine.retry;
                            let attempts = retries
                                .iter()
                                .find(|(hash, r)| {
                                    hash == &e.spec.hash && r.matches(slot, session, rate)
                                })
                                .map_or(1, |(_, r)| (r.attempts + 1).min(6));
                            let now = jiff::Timestamp::now().as_millisecond();
                            retries.retain(|(hash, r)| {
                                r.until > now
                                    && !(hash == &e.spec.hash && r.matches(slot, session, rate))
                            });
                            // Keep retry state independent of the most recent inventory.
                            if retries.len() >= 1024 {
                                retries.remove(0);
                            }
                            retries.push((
                                e.spec.hash.clone(),
                                super::Retry {
                                    slot,
                                    rate,
                                    session: (e.spec.manifest.schema_version == 2)
                                        .then_some(session),
                                    until: now
                                        + 1000
                                            * retry_delay(
                                                e.spec.manifest.adapter.interval,
                                                attempts,
                                            ),
                                    attempts,
                                },
                            ));
                        }
                        if e.spec.manifest.schema_version == 1 {
                            self.engine.report(i, [Reading::default(); 2]);
                        }
                        e.error = "设备暂未就绪，本次操作未执行".into();
                        if let Some(prior) = prior
                            && let Some(pair) = self.engine.plans.profiles.get_mut(id)
                            && restore_if_unchanged(pair, prior)
                        {
                            let d = &mut self.engine.devices[i];
                            self.engine.plans.profile(id, d.slot(i)).select(d);
                            self.engine.flush();
                            if self.engine.storage_error {
                                if let Some(g) = self.grants.get_mut(id) {
                                    g.recovery = Some(prior);
                                }
                                e.error.push_str("，原计划恢复待保存");
                            }
                        }
                        e.refresh = true;
                    }
                    Err(msg) => {
                        if written {
                            self.engine.done(i, 0, false);
                        }
                        self.engine.report(i, [Reading::default(); 2]);
                        e.at = None;
                        e.error = msg;
                    }
                }
                if written
                    && let Some(g) = self.grants.get_mut(id)
                    && g.hash == e.spec.hash
                {
                    g.pending = !ok;
                    if !ok {
                        g.write = false;
                        g.enabled = false;
                        e.error.push_str("，写入已锁定");
                    }
                    let _ = self.save();
                }
            }
        }
    }
    fn abort_launch(&mut self, i: usize, msg: &str, undo_pending: bool) {
        let id = self.entries[i].spec.manifest.device.id.clone();
        let hash = self.entries[i].spec.hash.clone();
        let op = self.entries[i].task.take();
        let prior = self.entries[i].prior.take();
        if let Some(Operation::Prepare { slot, .. }) = op {
            self.engine.pending_slot[i] = Some(slot);
        }
        self.engine.deferred(i);
        if undo_pending
            && let Some(g) = self.grants.get_mut(&id)
            && g.hash == hash
        {
            g.pending = false;
            let _ = self.save();
        }
        let e = &mut self.entries[i];
        e.error = msg.into();
        if let Some(prior) = prior
            && let Some(pair) = self.engine.plans.profiles.get_mut(&id)
            && restore_if_unchanged(pair, prior)
        {
            let d = &mut self.engine.devices[i];
            self.engine.plans.profile(&id, d.slot(i)).select(d);
            self.engine.flush();
            if self.engine.storage_error {
                if let Some(g) = self.grants.get_mut(&id)
                    && g.hash == hash
                {
                    g.recovery = Some(prior);
                }
                e.error.push_str("，原计划恢复待保存");
            }
        }
        e.refresh = true;
    }
    fn launch(&mut self, i: usize, op: Operation) {
        let spec = self.entries[i].spec.clone();
        let e = &mut self.entries[i];
        let session = e.session.clone();
        e.task = Some(op.clone());
        let tx = self.tx.clone();
        let mut marked_pending = false;
        if matches!(op, Operation::Write { .. }) && !spec.official {
            let mut next_grants = self.grants.clone();
            let granted = next_grants
                .get_mut(&spec.manifest.device.id)
                .is_some_and(|g| {
                    if !g.write || g.pending || g.hash != spec.hash {
                        return false;
                    }
                    g.pending = true;
                    true
                });
            if self.storage_error || !granted {
                self.abort_launch(i, "无法确认写入授权", false);
                return;
            }
            if self.save_grants(&next_grants).is_err() {
                // No subprocess was started yet; defer without locking write access.
                self.abort_launch(i, "适配器授权记录保存失败，本次操作未执行", false);
                return;
            }
            self.grants = next_grants;
            marked_pending = true;
        }
        if std::thread::Builder::new()
            .spawn(move || {
                let result = runner::execute(&spec, op, &session).map_err(|err| {
                    let text = err.to_string();
                    if text.starts_with(|c: char| !c.is_ascii()) && text.len() <= 128 {
                        text
                    } else {
                        "读取失败，请检查文件或适配器".into()
                    }
                });
                let _ = tx.send((Cmd::AdapterEvent(Event::Done(spec.hash, result)), None));
            })
            .is_err()
        {
            self.abort_launch(i, "任务无法启动", marked_pending);
        }
    }
    fn disable(&mut self, i: usize) -> Result<()> {
        if !self.engine.enrolled[i] {
            return Ok(());
        }
        let mut plans = self.engine.plans.clone();
        plans.disable(&self.engine.keys[i]);
        ensure!(
            !self.engine.unreadable && plans.save(),
            "停用计划保存失败，未执行操作"
        );
        self.engine.plans = plans;
        self.engine.storage_error = false;
        let d = &mut self.engine.devices[i];
        d.armed = false;
        d.hold = None;
        d.since = None;
        Ok(())
    }
    fn prepare(&mut self, i: usize, slot: usize, session: u64, from: u16, rate: Option<u16>) {
        self.engine.devices[i].pending = true;
        self.launch(
            i,
            Operation::Prepare {
                slot,
                session,
                from,
                rate,
            },
        );
    }
    fn restrict(&mut self, i: usize, partial: &'static str) -> Result<&'static str> {
        // Stop issuing requests even if one of the two stores is unavailable.
        self.engine.report(i, [Reading::default(); 2]);
        self.engine.devices[i].armed = false;
        self.engine.devices[i].hold = None;
        self.engine.devices[i].since = None;
        let e = &mut self.entries[i];
        e.due = 0;
        e.at = None;
        e.error.clear();
        if self.engine.enrolled[i] {
            // Keep both slots disabled in memory so the next flush retries
            // the intended state even if the plan store is temporarily blocked.
            self.engine.plans.disable(&self.engine.keys[i]);
            self.engine.storage_error = true;
        }
        if self.save().is_err() {
            if self.journal_restriction() {
                bail!("撤权已记录，授权文件待重试，第三方程序已暂停")
            }
            bail!("撤权未能保存，重启可能恢复旧权限，请检查存储后再退出")
        }
        if self.engine.enrolled[i] {
            self.engine.flush();
            if self.engine.storage_error {
                return Ok(partial);
            }
        }
        Ok("")
    }
    pub fn change(&mut self, hash: &str, action: Action) -> Result<&'static str> {
        ensure!(!self.scanning && !self.rescan, "请等待扫描完成");
        let i = self
            .entries
            .iter()
            .position(|e| e.spec.hash == hash)
            .context("适配器已变化，请刷新设备")?;
        let e = &self.entries[i];
        let spec = &e.spec;
        let (trusted, write) = self.rights(spec);
        let d = self.engine.devices[i];
        let slot = d.slot(i);
        let id = spec.manifest.device.id.clone();
        if matches!(
            action,
            Action::AllowWrite
                | Action::Control(_)
                | Action::RestoreChecked(..)
                | Action::Set(_)
                | Action::Enable
        ) {
            ensure!(self.engine.enrolled[i], "外设历史配置已满或设备只读");
        }
        ensure!(!d.pending, "正在核对设备");
        ensure!(
            crate::sandbox()
                || !matches!(action, Action::Set(_) | Action::Enable | Action::Disable),
            "请使用带连接信息的命令"
        );
        if let Action::Control(c) = action {
            ensure!(write, "请先允许写入");
            if let Change::Apply(session, hz) = c
                && spec.manifest.schema_version == 1
            {
                ensure!(
                    d.link(i).is_some_and(|v| v.0 == session)
                        && d.choices(i).contains(&hz)
                        && !d.readings[slot].waiting,
                    "连接已变化"
                );
                ensure!(e.task.is_none(), "正在读取设备，请稍候");
                self.prepare(
                    i,
                    slot,
                    session,
                    d.link(i).context("连接已变化")?.1,
                    Some(hz),
                );
                return Ok("已请求调整，正在核对设备");
            }
            return Ok(self.engine.change(i, c));
        }
        ensure!(
            !spec.official && !self.storage_error && e.task.is_none() && spec.manifest.program(),
            "设备忙或不支持该操作"
        );
        let mut g = self.grants.get(&id).cloned().unwrap_or_default();
        if !matches!(action, Action::Run) {
            ensure!(trusted && g.hash == hash, "请先确认运行权限")
        }
        if matches!(action, Action::Revoke | Action::ReadOnly) {
            self.restriction = Some((id.clone(), matches!(action, Action::Revoke)));
            let _ = self.journal_restriction();
        }
        match action {
            Action::Run => {
                ensure!(!trusted);
                g = Grant {
                    hash: hash.into(),
                    ..Default::default()
                };
            }
            Action::Revoke => {
                self.grants.remove(&id);
                self.entries[i].session.reset();
                return self.restrict(i, "已撤销授权，计划停用未保存");
            }
            Action::AllowWrite => {
                ensure!(spec.manifest.capabilities.polling_rate_write);
                self.disable(i)?;
                ensure!(!self.engine.storage_error, "请检查外设计划存储，未允许写入");
                g.write = true;
                g.pending = false;
                g.enabled = false;
            }
            Action::ReadOnly => {
                g.write = false;
                g.enabled = false;
                g.recovery = None;
                self.grants.insert(id, g);
                return self.restrict(i, "已改为只读，计划停用未保存");
            }
            Action::Enable | Action::Disable => {
                ensure!(write, "请先允许写入");
                let c = if matches!(action, Action::Enable) {
                    Change::Enable(d.link(i).context("设备未连接")?.0)
                } else {
                    Change::Disable(slot)
                };
                let result = self.engine.change(i, c);
                ensure!(
                    self.engine.devices[i].armed == matches!(action, Action::Enable),
                    "{result}"
                );
                g.enabled = self.engine.devices[i].armed;
            }
            Action::Set(_) | Action::RestoreChecked(..) => {
                let (session, from) = d.link(i).context("设备未连接")?;
                ensure!(write && !d.readings[slot].waiting, "设备不可写");
                if let Action::Set(hz) = action {
                    ensure!(d.choices(i).contains(&hz), "不支持该档位");
                    if spec.manifest.schema_version == 1 {
                        self.prepare(i, slot, session, from, Some(hz));
                    } else {
                        self.engine.change(i, Change::Apply(session, hz));
                    }
                } else {
                    ensure!(
                        matches!(action, Action::RestoreChecked(s, t, h) if (s, t, h) == (slot, session, from)),
                        "连接或档位已变化，请重新确认"
                    );
                    ensure!(spec.manifest.capabilities.restore, "适配器不支持恢复");
                    self.prepare(i, slot, session, from, None);
                }
                return Ok("");
            }
            Action::Control(_) => unreachable!(),
        }
        let mut next_grants = self.grants.clone();
        next_grants.insert(id, g);
        self.save_grants(&next_grants)?;
        self.grants = next_grants;
        let e = &mut self.entries[i];
        e.due = 0;
        e.error.clear();
        e.at = None;
        self.engine.report(i, [Reading::default(); 2]);
        Ok("")
    }
    pub fn tick(
        &mut self,
        now: &ZonedDateTime,
        pos: Option<[f64; 2]>,
        paused: bool,
        next: &mut i64,
    ) {
        if self.storage_error && !self.storage_corrupt {
            let t = now.timestamp().as_second();
            if t >= self.save_retry_at && self.save().is_ok() {
                // Re-register so any disabled previews created during the outage clear.
                self.rescan = true;
            }
            if self.storage_error {
                *next = (*next).min(self.save_retry_at.max(t + 1));
            }
        }
        if self.rescan {
            self.refresh()
        }
        if self.scanning {
            return;
        }
        self.engine.update(now, pos, paused, next);
        self.finish_recovery();
        let t = now.timestamp().as_second();
        for i in 0..self.entries.len() {
            let e = &self.entries[i];
            if e.task.is_some()
                || self.engine.devices[i].simulated
                || (e.spec.official
                    && crate::sandbox()
                    && !crate::dir().join("mock-official").exists())
            {
                continue;
            }
            let work = e.queue.try_recv();
            if let Ok(Work::Write {
                session,
                from,
                to,
                automatic,
            }) = work
            {
                let slot = self.engine.pending_slot[i].unwrap_or_default();
                self.launch(
                    i,
                    Operation::Write {
                        rate: Some(to),
                        slot,
                        session,
                        from,
                        ticket: automatic,
                    },
                );
                continue;
            }
            if self.rescan || !self.rights(&e.spec).0 {
                continue;
            }
            if t >= e.due || e.due > t + e.spec.manifest.adapter.interval {
                let op = if std::mem::take(&mut self.entries[i].refresh)
                    || matches!(work, Ok(Work::Refresh))
                {
                    Operation::Refresh
                } else {
                    Operation::Read
                };
                self.launch(i, op)
            } else {
                *next = (*next).min(e.due)
            }
        }
    }
}

#[cfg(test)]
#[test]
fn deferred_retries_are_bounded() {
    assert_eq!(
        [1, 2, 3, 6, 100].map(|n| retry_delay(5, n)),
        [5, 10, 20, 160, 160]
    );
}

#[test]
fn compensation_does_not_replace_a_newer_rule() {
    let mut prior = Snapshot::default();
    prior[0].enabled = true;
    prior[1].hold = Some((500, 100));
    prior[1].since = Some(50);
    let mut current = prior;
    for p in &mut current {
        p.disable();
    }
    assert!(restore_if_unchanged(&mut current, prior));
    assert_eq!(current, prior);
    current[0].disable();
    current[1].disable();
    current[1].rule.hz = [125, 125];
    assert!(!restore_if_unchanged(&mut current, prior));
    assert_eq!(current[1].rule.hz, [125, 125]);
}
