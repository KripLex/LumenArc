use ::serde::{Deserialize, Serialize};
use jiff::{
    Timestamp, ToSpan, ZonedDateTime,
    civil::Date,
    tz::{AmbiguousOffset, TimeZone},
};
#[derive(Clone, Copy, Debug, Serialize, Deserialize, Default, PartialEq)]
pub struct Plan {
    pub mode: u8,
    pub times: [i32; 2],
    pub offsets: [i32; 2],
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Config {
    #[serde(default)]
    pub power: Box<crate::power::Rules>,
    #[serde(default = "sampling_default")]
    pub sampling: bool,
    pub plans: [Plan; 2],
    pub manual: Option<[f64; 2]>,
    pub appearance: u8,
    pub auto: bool,
}
fn sampling_default() -> bool {
    true
}
impl Default for Config {
    fn default() -> Self {
        Self {
            power: Default::default(),
            sampling: true,
            plans: [Plan {
                times: [420, 1140],
                ..Default::default()
            }; 2],
            manual: None,
            appearance: 0,
            auto: false,
        }
    }
}
pub type Stamp = i64;
#[derive(Clone, Debug, Serialize, Deserialize, Default, PartialEq)]
#[serde(default)]
pub struct State {
    pub power: crate::power::History,
    pub plan_revisions: [u32; 2],
    pub switched: [Option<(bool, Stamp, bool)>; 2],
    pub paused: bool,
    pub high_contrast: bool,
    pub holds: [Option<(bool, Stamp)>; 2],
    pub hold_since: [Option<Stamp>; 2],
    pub last: [Option<bool>; 2],
    pub cache: Option<([f64; 2], Stamp)>,
    pub geo: bool,
    pub status: String,
    pub attempt: i64,
}
impl State {
    // Persist the transition across host restarts. A missing baseline stays
    // missing until that particular target can be read successfully.
    pub fn observe_contrast(&mut self, high: bool) {
        if self.high_contrast && !high {
            self.last = [None; 2];
        }
        self.high_contrast = high;
    }

    pub fn stop_location(&mut self, manual: bool) {
        self.geo = false;
        self.status = if manual {
            "已使用手动位置"
        } else if self.cache.is_some() {
            "使用缓存，自动定位已停用"
        } else {
            "等待位置，自动定位已停用"
        }
        .into();
    }

    pub fn clear_hold(&mut self, i: usize) {
        self.holds[i] = None;
        self.hold_since[i] = None;
    }

    // Use the current timezone's event interval, also on the first pass
    // after restarting. Never renew an override across a missed event.
    pub fn reconcile_hold(&mut self, i: usize, now: Stamp, sc: &Schedule) {
        let Some((color, end)) = self.holds[i] else {
            return;
        };
        let Some((next, _)) = sc.next else {
            self.clear_hold(i);
            return;
        };
        if sc.current.is_none() || sc.clash || end <= now || next <= now {
            self.clear_hold(i);
        } else if let Some(since) = self.hold_since[i] {
            if sc.previous.is_some_and(|event| event > since) {
                self.clear_hold(i);
            } else {
                // If the clock went backwards, anchor subsequent checks
                // to the rewound time so the next event can still expire it.
                self.hold_since[i] = Some(since.min(now));
                self.holds[i] = Some((color, next));
            }
        } else {
            self.holds[i] = Some((color, end.min(next)));
        }
    }

    pub fn refresh_solar_hold(&mut self, i: usize, now: &ZonedDateTime, plan: Plan, pos: [f64; 2]) {
        let Some((color, deadline)) = self.holds[i] else {
            return;
        };
        let t = now.timestamp().as_second();
        if deadline <= t {
            self.clear_hold(i);
            return;
        }
        // Recalculate from the override, not the refresh. An event may
        // already have passed at the new location. Legacy holds lack an
        // origin, so never extend them beyond their original deadline.
        let origin = self.hold_since[i]
            .filter(|&start| (0..=371 * 86400).contains(&t.saturating_sub(start)))
            .and_then(|start| {
                Timestamp::from_second(start)
                    .ok()
                    .map(|ts| ts.to_zoned_datetime(now.time_zone().clone()))
            });
        let legacy = origin.is_none();
        let sc = schedule(origin.as_ref().unwrap_or(now), plan, Some(pos));
        if !sc.clash
            && let Some((end, _)) = sc.next
            && end > t
        {
            self.holds[i] = Some((color, if legacy { deadline.min(end) } else { end }));
        } else {
            self.clear_hold(i);
        }
    }

    // Never interpret a previous plan's last observation as an external
    // colour change under the new plan, even if the first read fails.
    pub fn bind_plans(&mut self, revisions: [u32; 2]) {
        for (i, revision) in revisions.into_iter().enumerate() {
            if self.plan_revisions[i] != revision {
                self.clear_hold(i);
                self.last[i] = None;
                self.plan_revisions[i] = revision;
            }
        }
    }
}
pub fn valid(p: [f64; 2]) -> bool {
    p[0].abs() <= 90. && p[1].abs() <= 180.
}
impl Config {
    pub fn next_revisions(&self, new: &Self, revisions: [u32; 2]) -> [u32; 2] {
        std::array::from_fn(|i| {
            let changed = new.plans[i] != self.plans[i]
                || new.plans[i].mode == 2 && new.manual != self.manual;
            if changed {
                revisions[i].checked_add(1).unwrap_or(1)
            } else {
                revisions[i]
            }
        })
    }
    pub fn valid(&self) -> bool {
        self.power.valid()
            && self.appearance < 3
            && self.manual.is_none_or(valid)
            && self.plans.iter().all(|p| {
                p.mode <= 2
                    && p.times[0] != p.times[1]
                    && p.times.iter().all(|v| (0..1440).contains(v))
                    && p.offsets.iter().all(|v| (-120..=120).contains(v))
            })
    }
    pub fn pos(&self, s: &State) -> Option<[f64; 2]> {
        self.manual.or(s.cache.map(|v| v.0))
    }

    // A fresh Locate must be allowed to replace a conflicting old cache.
    // The scheduler still checks the actual position on every pass.
    pub fn solar_conflict(
        &self,
        previous: &Self,
        state: &State,
        now: &ZonedDateTime,
        locating: bool,
    ) -> bool {
        !locating
            && (self.power.plans.iter().enumerate().any(|(i, p)| {
                self.power.enabled[i]
                    && p.mode == 2
                    && (self.power.changed(&previous.power, i) || self.manual != previous.manual)
                    && schedule(now, *p, self.pos(state)).clash
            }) || self.plans.iter().enumerate().any(|(i, p)| {
                p.mode == 2
                    && (*p != previous.plans[i] || self.manual != previous.manual)
                    && schedule(now, *p, self.pos(state)).clash
            }))
    }
}
// NOAA solar coordinates at a UTC minute relative to base.
fn solar_coords(base: i64, m: f64) -> (f64, f64) {
    let t = (base as f64 / 86400. + m / 1440. - 10957.5) / 36525.;
    let l = (280.46646 + t * (36000.76983 + 0.0003032 * t)).to_radians();
    let a = (357.52911 + t * (35999.05029 - 0.0001537 * t)).to_radians();
    let e = 0.016708634 - t * (0.000042037 + 0.0000001267 * t);
    let c = (1.914602 - t * (0.004817 + 0.000014 * t)) * a.sin()
        + (0.019993 - 0.000101 * t) * (2. * a).sin()
        + 0.000289 * (3. * a).sin();
    let w = (125.04 - 1934.136 * t).to_radians();
    let lambda = l + (c - 0.00569 - 0.00478 * w.sin()).to_radians();
    let eps = (23.439291 - t * 0.0130042 + 0.00256 * w.cos()).to_radians();
    let dec = (eps.sin() * lambda.sin()).asin();
    let y = (eps / 2.).tan().powi(2);
    let q = 4.
        * (y * (2. * l).sin() - 2. * e * a.sin() + 4. * e * y * a.sin() * (2. * l).cos()
            - 0.5 * y * y * (4. * l).sin()
            - 1.25 * e * e * (2. * a).sin())
        .to_degrees();
    (dec, q)
}

// Signed distance from the horizon threshold in sine-of-altitude units.
// Use absolute whole seconds so adjacent UTC days agree at midnight.
fn horizon(t: i64, [lat, lon]: [f64; 2]) -> f64 {
    let secs = t.rem_euclid(86400);
    let m = secs as f64 / 60.;
    let (dec, q) = solar_coords(t - secs, m);
    let hour = ((m + q + 4. * lon - 720.) / 4.).to_radians();
    let b = lat.to_radians();
    b.sin() * dec.sin() + b.cos() * dec.cos() * hour.cos() - (-0.833f64).to_radians().sin()
}

// A sloping declination can move the extremum away from solar noon or
// midnight. Search both halves unless linear interpolation plus its error
// bound excludes a crossing. Each interval owns (lo, hi], never lo.
fn scan_horizon(
    pos: [f64; 2],
    curvature: f64,
    (lo, a): (i64, f64),
    (hi, b): (i64, f64),
    emit: &mut impl FnMut(i64, bool),
) {
    let same = (a >= 0.) == (b >= 0.);
    if hi - lo == 1 {
        if !same {
            emit(hi, b >= 0.);
        }
        return;
    }
    // For |f''| <= M, deviation from the chord is <= M * width² / 8.
    let minutes = (hi - lo) as f64 / 60.;
    if same && a.abs().min(b.abs()) > curvature * minutes * minutes / 8. {
        return;
    }
    let mid = lo + (hi - lo) / 2;
    let h = horizon(mid, pos);
    scan_horizon(pos, curvature, (lo, a), (mid, h), emit);
    scan_horizon(pos, curvature, (mid, h), (hi, b), emit);
}

fn solar_events(d: Date, pos: [f64; 2], mut emit: impl FnMut(i64, bool)) {
    let Ok(base_ts) = TimeZone::UTC.to_timestamp(d.at(0, 0, 0, 0)) else {
        return;
    };
    let base = base_ts.as_second();
    if pos[0].abs() >= 65. {
        // The daily cosine contributes about (2π / 1440)² * cos(lat)
        // per minute². Allow for the equation of time and slow declination
        // changes, including at the poles where the daily term vanishes.
        let curvature = 2.5e-5 * pos[0].to_radians().cos().abs() + 1e-8;
        let end = base + 86400;
        scan_horizon(
            pos,
            curvature,
            (base, horizon(base, pos)),
            (end, horizon(end, pos)),
            &mut emit,
        );
    } else {
        for rise in [true, false] {
            if let Some(t) = solar_event(base, pos, rise) {
                emit(t, rise);
            }
        }
    }
}

fn solar_event(base: i64, [lat, lon]: [f64; 2], rise: bool) -> Option<i64> {
    let mut m = 720. - 4. * lon + if rise { -360. } else { 360. };
    for _ in 0..4 {
        let (dec, q) = solar_coords(base, m);
        let b = lat.to_radians();
        let h = (((-0.833f64).to_radians().sin() - b.sin() * dec.sin()) / (b.cos() * dec.cos()))
            .acos()
            .to_degrees();
        if !h.is_finite() {
            return None;
        }
        m = 720. - 4. * lon - q + if rise { -4. * h } else { 4. * h };
    }
    Some(base + (60. * m).round() as i64)
}

#[cfg(test)]
#[test]
fn polar_search_matches_every_second_of_transition_and_seasonal_days() {
    for (month, day, pos) in [
        (9, 25, [89.90, 30.]),
        (3, 18, [89.894, 100.]),
        (3, 18, [90., 0.]),
        (3, 22, [-90., 0.]),
        (6, 21, [78., 15.]),
        (12, 21, [78., 15.]),
        (6, 21, [-78., -170.]),
        (12, 21, [-78., -170.]),
        (3, 20, [-65., 179.9]),
        (9, 22, [65., -179.9]),
    ] {
        let date = Date::new(2026, month, day).unwrap();
        let start = TimeZone::UTC
            .to_timestamp(date.at(0, 0, 0, 0))
            .unwrap()
            .as_second();
        let mut expected = Vec::new();
        let mut lit = horizon(start, pos) >= 0.;
        for t in start + 1..=start + 86400 {
            let now_lit = horizon(t, pos) >= 0.;
            if now_lit != lit {
                expected.push((t, now_lit));
                lit = now_lit;
            }
        }
        let mut found = Vec::new();
        solar_events(date, pos, |t, rise| found.push((t, rise)));
        assert_eq!(found, expected, "{date} {pos:?}");
        if pos[0].abs() == 90. {
            assert_eq!(found.len(), 1);
        }
    }
}

pub fn fixed(zone: &TimeZone, d: Date, m: i32) -> Option<i64> {
    // In a spring gap, advance to the first valid minute (not by the
    // length of the gap). In a fold, run once at the earlier instant.
    let start = d.at(0, 0, 0, 0).checked_add(m.minutes()).ok()?;
    (0..=1440).find_map(|n| {
        let candidate = zone.to_ambiguous_timestamp(start.checked_add(n.minutes()).ok()?);
        match candidate.offset() {
            AmbiguousOffset::Gap { .. } => None,
            _ => candidate.earlier().ok().map(|ts| ts.as_second()),
        }
    })
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Schedule {
    pub current: Option<bool>,
    pub previous: Option<Stamp>,
    pub next: Option<(i64, bool)>,
    pub today: [Option<i64>; 2],
    pub clash: bool,
}
pub fn schedule(now: &ZonedDateTime, p: Plan, pos: Option<[f64; 2]>) -> Schedule {
    let mut out = Schedule::default();
    if !matches!(p.mode, 1 | 2) || p.mode == 2 && pos.is_none() {
        return out;
    }
    // Most latitudes only need the seven-day search window.
    let mut events = Vec::with_capacity(14);
    let mut crossings = Vec::with_capacity(if p.mode == 2 { 14 } else { 0 });
    let z = now.time_zone();
    let day = now.date();
    for r in 0i64..=370 {
        for delta in [-r, r].into_iter().take(if r == 0 { 1 } else { 2 }) {
            let Ok(d) = day.checked_add(delta.days()) else {
                continue;
            };
            let mut record = |t: i64, light: bool| {
                let Ok(ts) = Timestamp::from_second(t) else {
                    return;
                };
                if z.to_datetime(ts).date() == day {
                    out.today[usize::from(!light)] = Some(t);
                }
                events.push((t, light));
            };
            if p.mode == 1 {
                for (i, minutes) in p.times.into_iter().enumerate() {
                    if let Some(t) = fixed(z, d, minutes) {
                        record(t, i == 0);
                    }
                }
            } else {
                solar_events(d, pos.unwrap(), |raw, rise| {
                    let shifted = raw + 60 * i64::from(p.offsets[usize::from(!rise)]);
                    crossings.push((raw, shifted));
                    record(shifted, rise);
                });
            }
        }
        if r >= 3
            && (p.mode == 1
                || events.iter().any(|x| x.0 <= now.timestamp().as_second())
                    && events.iter().any(|x| x.0 > now.timestamp().as_second()))
        {
            break;
        }
    }
    // Compare in astronomical order, including sunset -> next sunrise.
    // A DST gap can merge fixed times. At that instant the later wall time wins.
    crossings.sort_unstable();
    out.clash = crossings.windows(2).any(|w| w[0].1 >= w[1].1);
    events.sort_unstable_by_key(|&(t, light)| (t, p.times[usize::from(!light)]));
    if p.mode == 1 {
        events.reverse();
        events.dedup_by_key(|e| e.0);
        events.reverse();
    }
    for (t, v) in events {
        if t <= now.timestamp().as_second() {
            out.previous = Some(t);
            out.current = Some(v)
        } else {
            out.next = Some((t, v));
            break;
        }
    }
    if p.mode == 2 && out.current.is_none() {
        out.current = Some(horizon(now.timestamp().as_second(), pos.unwrap()) >= 0.);
    }
    out
}
// Legacy holds without an origin must never be extended.
pub fn hold_deadline(now: i64, since: Option<i64>, end: i64, sc: &Schedule) -> Option<i64> {
    if end <= now || sc.clash || sc.current.is_none() {
        return None;
    }
    let next = sc.next?.0;
    match since {
        Some(start) if sc.previous.is_some_and(|event| event > start) => None,
        Some(_) => Some(next),
        None => Some(end.min(next)),
    }
}
pub fn decide(
    s: &mut State,
    i: usize,
    t: i64,
    sc: &Schedule,
    actual: bool,
    manual: Option<bool>,
    blocked: bool,
) -> bool {
    s.reconcile_hold(i, t, sc);
    if sc.clash {
        return manual.unwrap_or(actual);
    }
    if manual.is_some() || !blocked && s.last[i].is_some_and(|a| a != actual) {
        s.holds[i] = sc.next.map(|n| (manual.unwrap_or(actual), n.0));
        s.hold_since[i] = sc.next.map(|_| t);
    }
    manual.unwrap_or_else(|| {
        if blocked || s.paused {
            actual
        } else {
            s.holds[i].map(|h| h.0).or(sc.current).unwrap_or(actual)
        }
    })
}
