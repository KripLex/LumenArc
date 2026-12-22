pub mod adapters;
#[cfg(test)]
#[path = "peripherals/official/src/hid/mod.rs"]
mod hid;
#[path = "peripherals/official/src/packets.rs"]
mod packets;
#[path = "peripherals/official/src/protocol.rs"]
pub(crate) mod protocol;
pub use protocol::Reading;
use protocol::Work;
pub const LIMIT: usize = 18;
mod plans;
use crate::core::{Plan, schedule};
use crate::safety::{M6, MX, verified_rates};
use jiff::ZonedDateTime;
use plans::{Plans, Profile};
use serde::{Deserialize, Serialize};
pub fn rates(i: usize) -> &'static [u16] {
    if i == 0 { MX } else { M6 }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Rule {
    pub plan: Plan,
    pub hz: [u16; 2],
}
impl Default for Rule {
    fn default() -> Self {
        Self {
            plan: Plan {
                times: [420, 1140],
                ..Default::default()
            },
            hz: [1000, 500],
        }
    }
}
impl Rule {
    fn valid_for(self, n: usize) -> bool {
        self.valid(n / 2) && self.hz.iter().all(|hz| verified_rates(n).contains(hz))
    }
    fn valid(self, i: usize) -> bool {
        self.valid_options(rates(i))
    }
    fn valid_options(self, options: &[u16]) -> bool {
        let p = self.plan;
        p.mode <= 2
            && (p.mode != 1 || p.times[0] != p.times[1])
            && p.times.iter().all(|v| (0..1440).contains(v))
            && p.offsets.iter().all(|v| (-120..=120).contains(v))
            && self.hz.iter().all(|v| options.contains(v))
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Device {
    pub armed: bool,
    last_slot: Option<usize>,
    pub pending: bool,
    pub failed: bool,
    pub readings: [Reading; 2],
    pub rule: Rule,
    pub since: Option<i64>,
    pub hold: Option<(u16, i64)>,
    pub target: Option<u16>,
    pub next: Option<i64>,
    pub simulated: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limits: Option<[[u16; 12]; 2]>,
    pub linked: bool,
    pub external_power: bool,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub enum Change {
    Plan(usize, Rule),
    Set(u16),
    Apply(u64, u16),
    Enable(u64),
    Disable(usize),
    Restore(usize),
}
impl Reading {
    #[cfg(test)]
    fn charging(self, model: usize) -> bool {
        self.is_charging(model == 0)
    }
    pub fn is_charging(self, external_power: bool) -> bool {
        // MX 8.3 HID reports external power only. Infer charging below full.
        self.flag == Some(true)
            && (self.bluetooth || !external_power || self.percent.is_some_and(|v| v < 100))
    }
}
impl Device {
    pub fn connected(&self) -> bool {
        self.readings.iter().any(|r| r.present || r.ambiguous)
    }
    pub fn can_save_slot(&self, i: usize, slot: usize) -> bool {
        self.configurable()
            && !self.pending
            && self.slot(i) == slot
            && !self.readings[slot].bluetooth
            && !self.readings[slot].other
            && !self.choices(i).is_empty()
    }
    pub fn configurable(&self) -> bool {
        self.connected()
            && !self.readings[0].other
            && (self.readings[0].present || !self.readings[1].bluetooth)
    }
    pub fn plan_ready(&self, i: usize) -> bool {
        self.armed
            && self.configurable()
            && self.link(i).is_some()
            && !self.readings[self.slot(i)].waiting
            && !self.failed
    }
    pub fn slot(&self, i: usize) -> usize {
        if self.readings[0].present || self.readings[0].ambiguous {
            0
        } else if self.readings[1].present || self.readings[1].ambiguous {
            1
        } else {
            self.last_slot.unwrap_or(usize::from(i == 0))
        }
    }
    pub fn choices(&self, i: usize) -> &[u16] {
        if let Some(limits) = &self.limits {
            let rates = &limits[self.slot(i)];
            return &rates[..rates.iter().position(|h| *h == 0).unwrap_or(rates.len())];
        }
        if self.simulated {
            return rates(i);
        }
        verified_rates(i * 2 + self.slot(i))
    }
    pub fn link(&self, i: usize) -> Option<(u64, u16)> {
        let r = self.readings[self.slot(i)];
        if !r.present || r.ambiguous || r.bluetooth {
            return None;
        }
        let hz = r.rates[self.slot(i)]?;
        (r.supported && r.session != 0 && self.choices(i).contains(&hz)).then_some((r.session, hz))
    }
    fn evaluate(
        &mut self,
        now: &ZonedDateTime,
        pos: Option<[f64; 2]>,
        paused: bool,
        manual: Option<u16>,
        model: usize,
    ) {
        let sc = schedule(now, self.rule.plan, pos);
        self.next = sc.next.map(|v| v.0).filter(|_| !sc.clash);
        if let Some((hz, end)) = self.hold {
            self.hold =
                crate::core::hold_deadline(now.timestamp().as_second(), self.since, end, &sc)
                    .map(|t| (hz, t));
            if self.hold.is_none() {
                self.since = None;
            }
        }
        let planned = sc
            .current
            .filter(|_| !sc.clash)
            .map(|day| self.rule.hz[usize::from(!day)]);
        self.target = manual.or_else(|| {
            if paused {
                None
            } else {
                planned.map(|v| self.hold.map_or(v, |h| h.0))
            }
        });
        // Real writes are queued by Scheduler and acknowledged by the HID worker.
        if !self.simulated || (!self.armed && manual.is_none()) {
            return;
        }
        if let Some(hz) = self.target {
            let r = &mut self.readings[0];
            if !r.present {
                return;
            }
            if r.rates[0] != Some(hz)
                && let Some(readback) = packets::simulate(model, r.rates, hz)
            {
                r.rates = readback
            }
            if self.armed && manual.is_some() && r.rates[0] == manual {
                self.hold = self.next.map(|end| (hz, end));
                self.since = self.next.map(|_| now.timestamp().as_second())
            }
        }
    }
}
#[derive(Clone, Copy)]
struct Retry {
    slot: usize,
    session: Option<u64>,
    rate: u16,
    until: i64,
    attempts: u32,
}
impl Retry {
    fn deadline(self, slot: usize, session: u64, rate: u16, now: i64) -> Option<i64> {
        (self.matches(slot, session, rate) && self.until > now).then_some(self.until)
    }
    fn matches(self, slot: usize, session: u64, rate: u16) -> bool {
        self.slot == slot && self.session.is_none_or(|s| s == session) && self.rate == rate
    }
}
pub struct Scheduler {
    fingerprints: Vec<String>,
    retry: Vec<(String, Retry)>,
    plans: Plans,
    keys: Vec<String>,
    unreadable: bool,
    pub storage_error: bool,
    enrolled: [bool; LIMIT],
    pending_slot: [Option<usize>; LIMIT],
    auto_ticket: [Option<std::sync::Arc<()>>; LIMIT],
    requested: [Option<u16>; LIMIT],
    pending_hold: [Option<(i64, i64)>; LIMIT],
    pub devices: Vec<Device>,
    wake: Vec<std::sync::mpsc::SyncSender<Work>>,
    manual: [Option<u16>; LIMIT],
}
impl Default for Scheduler {
    fn default() -> Self {
        Self {
            plans: Plans::default(),
            keys: plans::OFFICIAL.map(str::to_owned).to_vec(),
            unreadable: false,
            storage_error: false,
            fingerprints: vec![],
            retry: vec![],
            enrolled: [true; LIMIT],
            pending_slot: [None; LIMIT],
            auto_ticket: std::array::from_fn(|_| None),
            requested: [None; LIMIT],
            pending_hold: [None; LIMIT],
            devices: vec![Device::default(); 2],
            wake: Vec::new(),
            manual: [None; LIMIT],
        }
    }
}
impl Scheduler {
    fn from_plans(
        plans: Option<Plans>,
        wake: Vec<std::sync::mpsc::SyncSender<Work>>,
        mock: bool,
    ) -> Self {
        let mut m = Self {
            unreadable: plans.is_none(),
            storage_error: plans.is_none(),
            plans: plans.unwrap_or_default(),
            wake,
            ..Default::default()
        };
        for (i, d) in m.devices.iter_mut().enumerate() {
            if mock {
                d.simulated = true;
                d.readings[0] = Reading {
                    present: true,
                    supported: true,
                    session: 1,
                    percent: Some([84, 99][i]),
                    flag: Some(true),
                    rates: [Some(1000); 2],
                    at: jiff::Timestamp::now().as_second(),
                    ..Default::default()
                };
            }
            m.plans.interfaces[2 * i + d.slot(i)].select(d);
        }
        m
    }

    fn flush(&mut self) {
        self.storage_error = self.unreadable || !self.plans.save();
    }

    fn sync_profile(&mut self, i: usize) {
        let d = &self.devices[i];
        if !self.enrolled[i] {
            return;
        }
        let slot = self.plans.profile(&self.keys[i], d.slot(i));
        let profile = Profile::capture(d);
        if *slot != profile {
            *slot = profile;
            self.flush();
        }
    }

    pub fn cancel_automatic(&mut self) {
        self.auto_ticket = std::array::from_fn(|_| None);
    }
    pub fn resume(&mut self) {
        self.pending_hold = [None; LIMIT];
        self.manual = [None; LIMIT];
        self.requested = [None; LIMIT];
        for d in &mut self.devices {
            d.hold = None;
            d.since = None;
        }
        let mut changed = false;
        for p in self
            .plans
            .interfaces
            .iter_mut()
            .chain(self.plans.profiles.values_mut().flatten())
        {
            changed |= p.hold.take().is_some();
            p.since = None;
        }
        if changed {
            self.flush()
        }
    }
    fn refresh(&self) {
        for s in &self.wake {
            let _ = s.try_send(Work::Refresh);
        }
    }
    pub fn report(&mut self, i: usize, readings: [Reading; 2]) {
        let d = &mut self.devices[i];
        let old_slot = d.slot(i);
        let old = d.link(i);
        let waiting = d.readings[old_slot].waiting;
        d.last_slot = Some(old_slot);
        d.readings = readings;
        let slot = d.slot(i);
        if old_slot != slot && self.enrolled[i] {
            self.plans.profile(&self.keys[i], slot).select(d);
        }
        if old_slot != slot
            || old.map(|v| v.0) != d.link(i).map(|v| v.0)
            || waiting != readings[slot].waiting
            || self.manual[i].is_some() && old != d.link(i)
        {
            self.requested[i] = None;
            self.manual[i] = None;
        }
    }
    pub fn deferred(&mut self, i: usize) {
        let d = &mut self.devices[i];
        d.pending = false;
        if self.pending_slot[i] == Some(d.slot(i)) {
            d.readings[d.slot(i)].waiting = true;
        }
        self.auto_ticket[i] = None;
        self.pending_slot[i] = None;
        self.pending_hold[i] = None;
        self.requested[i] = None;
    }
    pub fn done(&mut self, i: usize, hz: u16, ok: bool) {
        self.auto_ticket[i] = None;
        let Some(slot) = self.pending_slot[i].take() else {
            return;
        };
        let d = &mut self.devices[i];
        d.pending = false;
        let end = self.pending_hold[i].take();
        let profile = self.plans.profile(&self.keys[i], slot);
        let before = *profile;
        if !ok {
            profile.enabled = false;
            profile.hold = None;
            profile.since = None;
        } else if let Some((t, start)) = end {
            profile.since = Some(start);
            profile.hold = Some((hz, t));
        }
        if slot == d.slot(i) {
            d.failed = !ok;
            d.armed = profile.enabled;
            d.hold = profile.hold;
            d.since = profile.since;
        }
        if before != *profile {
            self.flush()
        }
        let d = &mut self.devices[i];
        if !ok || slot != d.slot(i) {
            return;
        }
        if d.linked || d.limits.is_none() && i == 1 {
            d.readings[slot].rates = [Some(hz); 2]
        } else {
            d.readings[slot].rates[slot] = Some(hz)
        }
    }
    pub fn change(&mut self, i: usize, c: Change) -> &'static str {
        let Some(d) = self.devices.get_mut(i) else {
            return "未知设备";
        };
        if d.readings[d.slot(i)].bluetooth {
            return "蓝牙模式仅支持查看电量";
        }
        if d.pending {
            return "正在核对回报率，请稍候";
        }
        let slot = d.slot(i);
        let valid = |rule: Rule| rule.valid_options(d.choices(i));
        let mut profile = Profile::capture(d);
        let message = match c {
            Change::Apply(session, hz)
                if !d.readings[slot].waiting
                    && d.link(i).is_some_and(|v| v.0 == session)
                    && d.choices(i).contains(&hz) =>
            {
                d.failed = false;
                self.manual[i] = Some(hz);
                return "已请求调整，正在核对设备";
            }
            Change::Set(v) if d.simulated && rates(i).contains(&v) => {
                self.manual[i] = Some(v);
                return "已更新外设设置";
            }
            Change::Enable(session)
                if d.rule.plan.mode != 0
                    && valid(d.rule)
                    && d.link(i).is_some_and(|v| v.0 == session) =>
            {
                profile.enabled = true;
                "已启用此模式的计划，重连后自动恢复"
            }
            Change::Disable(s) if s == slot => {
                profile.enabled = false;
                "已停用此模式的计划"
            }
            Change::Plan(s, rule) if d.can_save_slot(i, s) && valid(rule) => {
                profile.rule = rule;
                profile.enabled &= rule.plan.mode != 0;
                if profile.enabled {
                    "计划已保存并启用"
                } else if rule.plan.mode == 0 {
                    "已保存为手动模式"
                } else {
                    "计划已保存，尚未启用自动调节"
                }
            }
            Change::Restore(s) if s == slot => "已恢复此模式的计划",
            _ => return "连接已变化、设备只读或档位无效",
        };
        profile.hold = None;
        profile.since = None;
        if self.unreadable {
            return "无法读取 peripherals.json，请检查文件后重启";
        }
        let mut plans = self.plans.clone();
        if matches!(c, Change::Plan(..) | Change::Enable(_)) && !plans.enroll(&self.keys[i]) {
            return "外设历史配置已满，计划未保存";
        }
        if matches!(c, Change::Plan(..) | Change::Enable(_)) {
            plans.previews.remove(&(self.keys[i].clone(), slot));
        }
        *plans.profile(&self.keys[i], slot) = profile;
        if !plans.save() {
            self.storage_error = true;
            return "外设计划保存失败，设置未更改";
        }
        self.storage_error = false;
        self.plans = plans;
        self.manual[i] = None;
        profile.select(d);
        self.requested[i] = None;
        message
    }
    pub fn update(
        &mut self,
        now: &ZonedDateTime,
        pos: Option<[f64; 2]>,
        paused: bool,
        next: &mut i64,
    ) {
        if paused {
            self.cancel_automatic();
        }
        if self.storage_error && !self.unreadable {
            self.flush()
        }
        for i in 0..self.devices.len() {
            let d = &mut self.devices[i];
            let manual = self.manual[i].take();
            d.evaluate(now, pos, paused, manual, i);
            if d.pending && (d.target != self.requested[i] || !d.armed) {
                self.auto_ticket[i] = None;
            }
            if let Some((_, end)) = d.hold {
                *next = (*next).min(end);
            }
            if let Some(t) = d.next {
                *next = (*next).min(t)
            }
            if !d.simulated && !d.pending {
                if d.target.is_none() {
                    self.requested[i] = None
                }
                if let (Some(to), Some((session, from))) = (d.target, d.link(i))
                    && (manual.is_some()
                        || (d.armed
                            && !d.readings[d.slot(i)].waiting
                            && self.requested[i] != Some(to)))
                {
                    // Reading on a topology notification is safe. It must not
                    // shorten the deadline for the same automatic write.
                    if manual.is_none()
                        && let Some(hash) = self.fingerprints.get(i)
                        && let Some(until) =
                            self.retry
                                .iter()
                                .filter(|(h, _)| h == hash)
                                .find_map(|(_, r)| {
                                    r.deadline(
                                        d.slot(i),
                                        session,
                                        to,
                                        now.timestamp().as_millisecond(),
                                    )
                                })
                    {
                        *next = (*next).min((until + 999) / 1000);
                        self.sync_profile(i);
                        continue;
                    }
                    let ticket = manual.is_none().then(std::sync::Arc::<()>::default);
                    let hold = manual.and(d.next).filter(|_| d.armed);
                    self.requested[i] = Some(to);
                    if from == to {
                        if let Some(t) = hold {
                            d.hold = Some((to, t));
                            d.since = Some(now.timestamp().as_second())
                        }
                    } else if let Some(s) = self.wake.get(i) {
                        match s.try_send(Work::Write {
                            session,
                            from,
                            to,
                            automatic: ticket.as_ref().map(std::sync::Arc::downgrade),
                        }) {
                            Ok(()) => {
                                self.auto_ticket[i] = ticket;
                                self.pending_slot[i] = Some(d.slot(i));
                                self.pending_hold[i] =
                                    hold.map(|t| (t, now.timestamp().as_second()));
                                d.pending = true;
                            }
                            Err(std::sync::mpsc::TrySendError::Full(_)) => {
                                // A queued refresh can temporarily occupy the worker queue.
                                self.requested[i] = None;
                                *next = (*next).min(now.timestamp().as_second() + 2);
                                self.manual[i] = manual;
                            }
                            Err(std::sync::mpsc::TrySendError::Disconnected(_)) => {
                                self.requested[i] = None;
                                d.readings[d.slot(i)].supported = false;
                            }
                        }
                    }
                }
            }
            self.sync_profile(i);
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    #[ignore = "read-only hardware discovery with an isolated schedule queue"]
    fn detect_after_restart() {
        use super::hid::{Report, start};
        use std::sync::mpsc::{channel, sync_channel};
        let mut plans = Plans::default();
        for (n, p) in plans.interfaces.iter_mut().enumerate() {
            p.enabled = true;
            p.rule.plan.mode = 1;
            p.rule.hz = [if n % 2 == 0 { 500 } else { 125 }; 2];
        }
        for pass in 1..=2 {
            // Drop every real HID sender before evaluating any rules. Only
            // the first read from each worker can reach this test.
            let (tx, rx) = channel();
            for i in 0..2 {
                drop(start(tx.clone(), i));
            }
            let (fake, queue) = sync_channel(2);
            let mut m = Scheduler::from_plans(
                Plans::decode(&serde_json::to_vec(&plans).unwrap()),
                vec![fake.clone(), fake],
                false,
            );
            let mut seen = [false; 2];
            for _ in 0..2 {
                let (i, r) = match rx.recv_timeout(std::time::Duration::from_secs(15)).unwrap() {
                    Report::Status(i, r) => (i, r),
                    Report::Done(ok) => panic!("unexpected write {ok}"),
                    Report::Deferred => panic!("unexpected deferral"),
                };
                m.report(i, r);
                let d = m.devices[i];
                let slot = d.slot(i);
                seen[i] = r[slot].present;
                assert_eq!(d.rule, plans.interfaces[2 * i + slot].rule);
                assert!(d.armed);
                println!(
                    "pass {pass} model {i} slot {slot} present={} ready={} rate={:?} planned={}",
                    seen[i],
                    d.link(i).is_some() && !r[slot].waiting,
                    d.link(i).map(|v| v.1),
                    d.rule.hz[0]
                );
            }
            assert!(
                seen.into_iter().any(|v| v),
                "no supported peripherals connected"
            );
            let mut next = i64::MAX;
            m.update(&ZonedDateTime::now(), None, false, &mut next);
            let expected = m
                .devices
                .iter()
                .enumerate()
                .filter(|(i, d)| {
                    d.link(*i).is_some_and(|(_, hz)| {
                        hz != d.rule.hz[0] && !d.readings[d.slot(*i)].waiting
                    })
                })
                .count();
            assert_eq!(queue.try_iter().count(), expected);
        }
    }

    use super::*;

    #[test]
    fn retry_is_scoped_to_the_failed_write_and_expires_at_deadline() {
        let mut r = Retry {
            slot: 0,
            session: Some(42),
            rate: 500,
            until: 50,
            attempts: 1,
        };
        assert_eq!(r.deadline(0, 42, 500, 49), Some(50));
        assert_eq!(r.deadline(0, 42, 500, 50), None);
        assert_eq!(r.deadline(1, 42, 500, 49), None);
        assert_eq!(r.deadline(0, 43, 500, 49), None);
        assert_eq!(r.deadline(0, 42, 125, 49), None);
        // v1 generates a new local session for every reconnect.
        r.session = None;
        assert_eq!(r.deadline(0, 43, 500, 49), Some(50));
    }
    #[test]
    fn queued_manual_write_retries_only_on_the_same_link() {
        for session in [4, 5] {
            let (tx, rx) = std::sync::mpsc::sync_channel(1);
            let mut m = Scheduler {
                wake: vec![tx],
                ..Default::default()
            };
            let mut r = Reading {
                session: 4,
                present: true,
                supported: true,
                rates: [Some(1000); 2],
                ..Default::default()
            };
            m.report(0, [r, Reading::default()]);
            m.devices[0].armed = true;
            m.devices[0].rule.plan.mode = 1;
            m.refresh();
            m.change(0, Change::Apply(4, 500));
            let mut due = i64::MAX;
            m.update(&at(12), None, false, &mut due);
            assert!(matches!(rx.try_recv(), Ok(Work::Refresh)));
            assert!(!m.devices[0].failed && m.devices[0].armed);
            r.session = session;
            m.report(0, [r, Reading::default()]);
            m.update(&at(12), None, false, &mut due);
            if session == 4 {
                assert!(matches!(
                    rx.try_recv(),
                    Ok(Work::Write {
                        session: 4,
                        to: 500,
                        automatic: None,
                        ..
                    })
                ));
            }
            assert!(rx.try_recv().is_err());
        }
    }
    #[test]
    fn fixed_hold_rebases_on_zone_change() {
        let before: ZonedDateTime = "2026-12-21T07:30:00+00:00[UTC]".parse().unwrap();
        let after: ZonedDateTime = "2026-12-21T09:15:00+01:00[Europe/Paris]".parse().unwrap();
        let mut d = Device {
            armed: true,
            simulated: true,
            ..Default::default()
        };
        d.rule.plan = Plan {
            mode: 1,
            times: [540, 1260],
            offsets: [0, 0],
        };
        d.rule.hz = [500, 1000];
        d.readings[0].present = true;
        d.readings[0].rates = [Some(1000); 2];
        d.evaluate(&before, None, false, Some(125), 0);
        let profile = Profile::capture(&d);
        let saved = serde_json::to_vec(&profile).unwrap();
        serde_json::from_slice::<Profile>(&saved)
            .unwrap()
            .select(&mut d);
        assert!(d.hold.unwrap().1 > after.timestamp().as_second());
        d.evaluate(&after, None, false, None, 0);
        assert_eq!(d.hold, None);
        assert_eq!(d.target, Some(500));
    }
    #[test]
    fn queued_automatic_write_expires_on_pause() {
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let mut m = Scheduler {
            wake: vec![tx],
            ..Default::default()
        };
        let r = Reading {
            session: 4,
            present: true,
            supported: true,
            rates: [Some(1000); 2],
            ..Default::default()
        };
        m.report(0, [r, Reading::default()]);
        let d = &mut m.devices[0];
        d.rule.plan.mode = 1;
        d.rule.hz = [500; 2];
        d.armed = true;
        let mut due = i64::MAX;
        m.update(&at(12), None, false, &mut due);
        assert!(m.devices[0].pending);
        m.update(&at(12), None, true, &mut due);
        let Work::Write {
            automatic: Some(token),
            ..
        } = rx.try_recv().unwrap()
        else {
            panic!()
        };
        assert!(token.upgrade().is_none());
        m.deferred(0);
        assert!(!m.devices[0].pending);
        m.report(0, [r, Reading::default()]);
        m.change(0, Change::Apply(4, 500));
        m.update(&at(12), None, true, &mut due);
        assert!(matches!(
            rx.try_recv(),
            Ok(Work::Write {
                automatic: None,
                ..
            })
        ));
    }
    #[test]
    fn plan_status_requires_an_active_writable_link() {
        let mut d = Device {
            armed: true,
            ..Default::default()
        };
        assert!(!d.plan_ready(0));
        d.readings[1] = Reading {
            session: 1,
            present: true,
            supported: true,
            rates: [Some(500); 2],
            ..Default::default()
        };
        assert!(d.plan_ready(0));
        d.readings[1].bluetooth = true;
        assert!(!d.plan_ready(0));
        d.readings[1].bluetooth = false;
        d.readings[1].waiting = true;
        assert!(!d.plan_ready(0));
    }
    #[test]
    fn charging_requires_positive_status() {
        let mut r = Reading {
            percent: Some(100),
            flag: Some(false),
            ..Default::default()
        };
        assert!(!r.charging(1));
        r.flag = Some(true);
        assert!(r.charging(1));
        assert!(!r.charging(0));
        r.percent = Some(90);
        assert!(r.charging(0));
        r.bluetooth = true;
        r.flag = None;
        assert!(!r.charging(0));
        r.flag = Some(true);
        assert!(r.charging(0));
    }

    #[test]
    fn bluetooth_and_disconnect_remove_controls_and_invalidate_writes() {
        for model in 0..2 {
            let mut m = Scheduler::default();
            let empty = Reading::default();
            let mut radio = Reading {
                present: true,
                supported: true,
                session: 7,
                rates: [Some(1000); 2],
                ..empty
            };
            m.report(model, [empty, radio]);
            assert!(m.devices[model].configurable());
            assert!(m.devices[model].link(model).is_some());
            m.change(model, Change::Apply(7, 125));
            assert_eq!(m.manual[model], Some(125));
            radio.bluetooth = true;
            m.report(model, [empty, radio]);
            assert!(m.devices[model].connected());
            assert!(!m.devices[model].configurable());
            assert_eq!(m.devices[model].link(model), None);
            m.change(model, Change::Apply(7, 125));
            assert_eq!(m.manual[model], None);
            m.report(model, [empty, empty]);
            assert!(!m.devices[model].connected());
            assert!(!m.devices[model].configurable());
        }
    }

    fn at(hour: u8) -> ZonedDateTime {
        format!("2026-12-21T{hour:02}:00:00+08:00[Asia/Shanghai]")
            .parse()
            .unwrap()
    }
    #[test]
    fn mx_usb_manual_and_solar_are_scoped_to_the_active_interface() {
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let mut m = Scheduler {
            devices: vec![Device::default(); 2],
            wake: vec![tx],
            manual: [None; LIMIT],
            requested: [None; LIMIT],
            pending_hold: [None; LIMIT],
            ..Default::default()
        };
        let usb = Reading {
            present: true,
            supported: true,
            session: 42,
            rates: [Some(4000), Some(1000)],
            ..Default::default()
        };
        let receiver = Reading { session: 43, ..usb };
        m.report(0, [usb, receiver]);
        assert_eq!(m.devices[0].choices(0), MX);
        assert_eq!(m.devices[0].link(0), Some((42, 4000)));
        let pos = Some([31., 121.]);
        let mut due = i64::MAX;
        for &rate in MX {
            m.change(0, Change::Apply(42, rate));
            m.update(&at(12), pos, false, &mut due);
            assert!(matches!(rx.try_recv(),Ok(Work::Write{session:42,to,..}) if to==rate));
            m.done(0, rate, true);
            assert_eq!(m.devices[0].readings[0].rates, [Some(rate), Some(1000)]);
            assert_eq!(m.devices[0].readings[1], receiver);
        }
        let rule = Rule {
            plan: Plan {
                mode: 2,
                times: [420, 1140],
                offsets: [0; 2],
            },
            hz: [2000, 4000],
        };
        assert!(rule.valid(0));
        m.devices[0].rule = serde_json::from_str(&serde_json::to_string(&rule).unwrap()).unwrap();
        m.change(0, Change::Enable(42));
        for (hour, rate) in [(12, 2000), (23, 4000)] {
            m.update(&at(hour), pos, false, &mut due);
            assert!(matches!(rx.try_recv(),Ok(Work::Write{session:42,to,..}) if to==rate));
            m.done(0, rate, true);
        }
        m.report(0, [Reading::default(), receiver]);
        assert_eq!(m.devices[0].choices(0), &[125, 250, 500, 1000]);
        m.change(0, Change::Enable(43));
        m.change(0, Change::Apply(43, 8000));
        m.update(&at(23), pos, false, &mut due);
        assert!(!m.devices[0].armed && rx.try_recv().is_err());
        m.report(
            0,
            [
                Reading {
                    ambiguous: true,
                    ..Default::default()
                },
                receiver,
            ],
        );
        assert!(m.devices[0].link(0).is_none());
    }
    #[test]
    fn mx_low_rates_manual_solar_and_restore() {
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let mut m = Scheduler {
            devices: vec![Device::default(); 2],
            wake: vec![tx],
            manual: [None; LIMIT],
            requested: [None; LIMIT],
            pending_hold: [None; LIMIT],
            ..Default::default()
        };
        let receiver = Reading {
            present: true,
            supported: true,
            session: 42,
            rates: [Some(4000), Some(1000)],
            ..Default::default()
        };
        m.report(0, [Reading::default(), receiver]);
        m.devices[0].rule = Rule {
            plan: Plan {
                mode: 2,
                times: [420, 1140],
                offsets: [0; 2],
            },
            hz: [250, 125],
        };
        m.change(0, Change::Enable(42));
        let pos = Some([31., 121.]);
        let mut due = i64::MAX;
        for (hour, action, expected) in [
            (12, Some(Change::Apply(42, 125)), 125),
            (13, Some(Change::Restore(1)), 250),
            (21, None, 125),
            (22, Some(Change::Apply(42, 250)), 250),
        ] {
            if let Some(action) = action {
                m.change(0, action);
            }
            m.update(&at(hour), pos, false, &mut due);
            assert!(matches!(rx.try_recv(),Ok(Work::Write{session:42,to,..}) if to==expected));
            m.done(0, expected, true);
            assert_eq!(m.devices[0].readings[1].rates, [Some(4000), Some(expected)]);
            assert_eq!(m.devices[0].link(0), Some((42, expected)));
            m.update(&at(hour), pos, false, &mut due);
            assert!(rx.try_recv().is_err());
        }
        m.change(0, Change::Apply(42, 2000));
        m.update(&at(23), pos, false, &mut due);
        assert!(rx.try_recv().is_err());
    }
    #[test]
    fn scheduling_requires_binding_and_verified_feedback() {
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let mut m = Scheduler {
            devices: vec![Device::default(); 2],
            wake: vec![tx],
            manual: [None; LIMIT],
            requested: [None; LIMIT],
            pending_hold: [None; LIMIT],
            ..Default::default()
        };
        let mut r = Reading {
            present: true,
            supported: true,
            session: 1,
            rates: [Some(4000), Some(1000)],
            ..Default::default()
        };
        m.report(0, [Reading::default(), r]);
        m.devices[0].rule.plan.mode = 1;
        m.devices[0].rule.hz = [500, 1000];
        let update = |m: &mut Scheduler, hour, paused| {
            let mut due = i64::MAX;
            m.update(&at(hour), None, paused, &mut due)
        };
        update(&mut m, 18, false);
        assert!(rx.try_recv().is_err());
        m.change(0, Change::Enable(1));
        update(&mut m, 18, true);
        assert!(rx.try_recv().is_err());
        m.change(0, Change::Apply(1, 500));
        update(&mut m, 18, false);
        assert!(matches!(
            rx.try_recv(),
            Ok(Work::Write {
                session: 1,
                from: 1000,
                to: 500,
                ..
            })
        ));
        assert!(m.devices[0].pending && m.devices[0].hold.is_none());
        m.done(0, 500, true);
        assert!(m.devices[0].hold.is_some());
        update(&mut m, 18, false);
        assert!(rx.try_recv().is_err());
        update(&mut m, 20, false);
        assert!(matches!(
            rx.try_recv(),
            Ok(Work::Write {
                session: 1,
                from: 500,
                to: 1000,
                ..
            })
        ));
        m.done(0, 1000, false);
        update(&mut m, 21, false);
        assert!(m.devices[0].failed && !m.devices[0].armed && rx.try_recv().is_err());
        m.change(0, Change::Enable(1));
        r.session = 2;
        m.report(0, [Reading::default(), r]);
        m.change(0, Change::Apply(1, 125));
        update(&mut m, 18, false);
        assert!(m.devices[0].armed);
        assert!(matches!(
            rx.try_recv(),
            Ok(Work::Write {
                session: 2,
                to: 500,
                ..
            })
        ));
    }
    #[test]
    fn wireless_waits_for_wake_and_does_not_enable_usb() {
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let mut m = Scheduler {
            devices: vec![Device::default(); 2],
            wake: vec![tx.clone(), tx],
            manual: [None; LIMIT],
            requested: [None; LIMIT],
            pending_hold: [None; LIMIT],
            ..Default::default()
        };
        let mut r = Reading {
            present: true,
            supported: true,
            session: 7,
            rates: [Some(1000); 2],
            ..Default::default()
        };
        m.report(1, [Reading::default(), r]);
        m.devices[1].rule.plan.mode = 1;
        m.change(1, Change::Enable(7));
        let mut due = i64::MAX;
        m.update(&at(20), None, false, &mut due);
        assert!(matches!(
            rx.try_recv(),
            Ok(Work::Write {
                session: 7,
                from: 1000,
                to: 500,
                ..
            })
        ));
        m.deferred(1);
        m.update(&at(21), None, false, &mut due);
        assert!(rx.try_recv().is_err() && m.devices[1].armed);
        m.report(1, [Reading::default(), r]);
        m.update(&at(22), None, false, &mut due);
        assert!(rx.try_recv().is_ok());
        m.done(1, 500, true);
        assert_eq!(m.devices[1].readings[1].rates, [Some(500); 2]);
        assert_eq!(m.devices[1].readings[0].rates, [None; 2]);
        r.session = 8;
        m.report(1, [r, Reading::default()]);
        assert!(!m.devices[1].armed);
        m.change(1, Change::Apply(7, 500));
        m.update(&at(22), None, false, &mut due);
        assert!(rx.try_recv().is_err());
    }
    #[test]
    fn only_the_active_transport_accepts_a_draft() {
        let mut device = Device::default();
        for slot in [0, 1, 0] {
            device.readings = Default::default();
            device.readings[slot] = Reading {
                present: true,
                supported: true,
                session: 9,
                rates: [Some(500); 2],
                ..Default::default()
            };
            assert!(device.can_save_slot(0, slot));
            assert!(!device.can_save_slot(0, 1 - slot));
            device.pending = true;
            assert!(!device.can_save_slot(0, slot));
            device.pending = false;
        }
    }

    #[test]
    fn m6_125_supports_independent_transport_plans() {
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let mut m = Scheduler {
            devices: vec![Device::default(); 2],
            wake: vec![tx.clone(), tx],
            manual: [None; LIMIT],
            requested: [None; LIMIT],
            pending_hold: [None; LIMIT],
            ..Default::default()
        };
        let radio = Reading {
            present: true,
            supported: true,
            session: 9,
            rates: [Some(1000); 2],
            ..Default::default()
        };
        m.report(1, [Reading::default(), radio]);
        assert_eq!(m.devices[1].choices(1), &[125, 500, 1000]);
        assert_eq!(m.devices[0].choices(0), &[125, 250, 500, 1000]);
        let rule = Rule {
            plan: Plan {
                mode: 2,
                times: [420, 1140],
                offsets: [0; 2],
            },
            hz: [1000, 125],
        };
        assert!(rule.valid(1));
        m.devices[1].rule = serde_json::from_str(&serde_json::to_string(&rule).unwrap()).unwrap();
        m.change(1, Change::Enable(9));
        let mut due = i64::MAX;
        let pos = Some([31., 121.]);
        m.change(1, Change::Apply(9, 125));
        m.update(&at(12), pos, false, &mut due);
        assert!(matches!(
            rx.try_recv(),
            Ok(Work::Write {
                session: 9,
                from: 1000,
                to: 125,
                ..
            })
        ));
        m.done(1, 125, true);
        assert_eq!(m.devices[1].link(1), Some((9, 125)));
        assert!(m.devices[1].hold.is_some());
        m.change(1, Change::Restore(1));
        m.update(&at(13), pos, false, &mut due);
        assert!(matches!(
            rx.try_recv(),
            Ok(Work::Write {
                session: 9,
                from: 125,
                to: 1000,
                ..
            })
        ));
        m.done(1, 1000, true);
        m.update(&at(22), pos, false, &mut due);
        assert!(matches!(
            rx.try_recv(),
            Ok(Work::Write {
                session: 9,
                from: 1000,
                to: 125,
                ..
            })
        ));
        m.done(1, 125, true);
        m.update(&at(23), pos, false, &mut due);
        assert!(rx.try_recv().is_err());
        let usb = Reading {
            session: 10,
            ..radio
        };
        m.report(1, [usb, Reading::default()]);
        assert_eq!(m.devices[1].choices(1), &[125, 500, 1000]);
        m.change(1, Change::Apply(9, 125));
        m.update(&at(23), pos, false, &mut due);
        assert!(!m.devices[1].armed && rx.try_recv().is_err());
        m.devices[1].rule = rule;
        m.change(1, Change::Enable(10));
        m.update(&at(23), pos, false, &mut due);
        assert!(matches!(
            rx.try_recv(),
            Ok(Work::Write {
                session: 10,
                from: 1000,
                to: 125,
                ..
            })
        ));
        m.done(1, 125, true);
        assert_eq!(m.devices[1].readings[0].rates, [Some(125); 2]);
        assert_eq!(m.devices[1].link(1), Some((10, 125)));
        m.change(1, Change::Apply(10, 500));
        m.update(&at(23), pos, false, &mut due);
        assert!(matches!(
            rx.try_recv(),
            Ok(Work::Write {
                session: 10,
                from: 125,
                to: 500,
                ..
            })
        ));
        m.done(1, 500, true);
        m.change(1, Change::Apply(10, 125));
        m.update(&at(23), pos, false, &mut due);
        assert!(matches!(
            rx.try_recv(),
            Ok(Work::Write {
                session: 10,
                from: 500,
                to: 125,
                ..
            })
        ));
    }
    #[test]
    fn legacy_rules_are_templates_only_for_compatible_transports() {
        let mut mx = Rule::default();
        mx.plan.mode = 1;
        mx.hz = [8000, 2000];
        let mut mouse = mx;
        mouse.hz = [500, 125];
        let plans = Plans::decode(&serde_json::to_vec(&[mx, mouse]).unwrap()).unwrap();
        assert_eq!(
            plans.interfaces.map(|p| p.rule),
            [mx, Rule::default(), mouse, mouse]
        );
        assert!(plans.interfaces.iter().all(|p| !p.enabled));
        let mut bad = plans.clone();
        bad.interfaces[1] = Profile {
            rule: mx,
            enabled: true,
            hold: None,
            since: None,
        };
        assert!(Plans::decode(&serde_json::to_vec(&bad).unwrap()).is_none());
        assert!(Plans::decode(b"{}").is_none());
    }
    #[test]
    fn restart_and_hotplug_reselect_each_plan_and_expire_overrides() {
        for i in 0..2 {
            let (tx, rx) = std::sync::mpsc::sync_channel(1);
            let start = |plans: Plans| {
                Scheduler::from_plans(
                    Plans::decode(&serde_json::to_vec(&plans).unwrap()),
                    vec![tx.clone(), tx.clone()],
                    false,
                )
            };
            let mut m = start(Plans::default());
            let off = Reading::default();
            let usb = Reading {
                present: true,
                supported: true,
                session: 10,
                rates: [Some(1000); 2],
                ..off
            };
            let radio = Reading { session: 11, ..usb };
            let mut rule = Rule::default();
            rule.plan.mode = 1;
            let fast = if i == 0 { 8000 } else { 500 };
            let tick = |m: &mut Scheduler, hour, paused| {
                let mut next = i64::MAX;
                m.update(&at(hour), None, paused, &mut next)
            };
            let check = |m: &mut Scheduler, session, hz| {
                assert!(
                    matches!(rx.try_recv(),Ok(Work::Write{session:s,to,..}) if s==session && to==hz)
                );
                m.done(i, hz, true);
            };
            for (slot, r, hz) in [(0, [usb, radio], fast), (1, [off, radio], 125)] {
                m.report(i, r);
                rule.hz = [hz, 1000];
                m.change(i, Change::Plan(slot, rule));
                m.change(i, Change::Enable(r[slot].session));
                tick(&mut m, 12, false);
                check(&mut m, r[slot].session, hz);
            }
            m.change(i, Change::Apply(11, 500));
            tick(&mut m, 13, false);
            check(&mut m, 11, 500);
            m = start(m.plans);
            tick(&mut m, 14, false);
            m.report(
                i,
                [
                    off,
                    Reading {
                        ambiguous: true,
                        ..radio
                    },
                ],
            );
            tick(&mut m, 14, false);
            m.report(
                i,
                [
                    off,
                    Reading {
                        waiting: true,
                        ..radio
                    },
                ],
            );
            tick(&mut m, 14, false);
            let awake = Reading {
                session: 15,
                ..radio
            };
            m.report(i, [off, awake]);
            tick(&mut m, 14, true);
            assert!(rx.try_recv().is_err());
            tick(&mut m, 14, false);
            check(&mut m, 15, 500);
            m.report(i, [off, off]);
            tick(&mut m, 15, false);
            m.report(i, [usb, awake]);
            m.change(i, Change::Disable(1));
            m.change(i, Change::Plan(1, rule));
            assert_eq!(m.devices[i].rule.hz[0], fast);
            tick(&mut m, 16, false);
            check(&mut m, 10, fast);
            m.change(i, Change::Disable(0));
            m = start(m.plans);
            m.report(i, [usb, awake]);
            tick(&mut m, 17, false);
            assert!(!m.devices[i].armed && rx.try_recv().is_err());
            m.report(
                i,
                [
                    off,
                    Reading {
                        rates: [Some(500); 2],
                        ..awake
                    },
                ],
            );
            tick(&mut m, 21, false);
            assert!(m.devices[i].hold.is_none());
            check(&mut m, 15, 1000);
            tick(&mut m, 21, false);
            assert!(rx.try_recv().is_err());
        }
    }

    #[test]
    fn independent_hold() {
        let mut a = Device {
            simulated: true,
            armed: true,
            ..Default::default()
        };
        a.readings[0].present = true;
        a.readings[0].rates = [Some(1000); 2];
        a.rule.plan.mode = 1;
        a.rule.plan.times = [420, 1320];
        let mut b = a;
        b.rule.plan.times[1] = 1260;
        a.evaluate(&at(20), None, false, Some(125), 0);
        a.evaluate(&at(21), None, false, None, 0);
        b.evaluate(&at(21), None, false, None, 0);
        assert_eq!(a.target, Some(125));
        assert_eq!(b.target, Some(500));
        a.evaluate(&at(22), None, false, None, 0);
        assert_eq!(a.target, Some(500));
        assert_eq!(a.hold, None);
        a.evaluate(&at(23), None, true, None, 0);
        assert_eq!(a.target, None);
    }
    #[test]
    fn solar_and_gate() {
        let mut d = Device::default();
        d.rule.plan.mode = 2;
        d.evaluate(&at(12), None, false, None, 0);
        assert_eq!(d.target, None);
        d.evaluate(&at(12), Some([31., 121.]), false, None, 0);
        assert_eq!(d.target, Some(1000));
        assert_eq!(d.readings[0].rates[0], None);
        d.rule.hz[0] = 8000;
        assert!(!d.rule.valid(1));
    }
}
