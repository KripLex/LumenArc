use ::serde::{Deserialize, Serialize};
use chrono::*;
#[derive(Clone, Copy, Debug, Serialize, Deserialize, Default, PartialEq)]
pub struct Plan {
    pub mode: u8,
    pub times: [i32; 2],
    pub offsets: [i32; 2],
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Config {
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
    pub switched: [Option<(bool, Stamp, bool)>; 2],
    pub paused: bool,
    pub holds: [Option<(bool, Stamp)>; 2],
    pub last: [Option<bool>; 2],
    pub cache: Option<([f64; 2], Stamp)>,
    pub geo: bool,
    pub status: String,
    pub attempt: i64,
}
pub fn valid(p: [f64; 2]) -> bool {
    p[0].abs() <= 90. && p[1].abs() <= 180.
}
impl Config {
    pub fn valid(&self) -> bool {
        self.appearance < 3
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
}
// NOAA solar coordinates, recomputed at the estimated UTC event.
fn solar(d: NaiveDate, [lat, lon]: [f64; 2], rise: bool) -> Result<i64, bool> {
    let base = d.and_hms_opt(0, 0, 0).unwrap().and_utc().timestamp();
    let coords = |m: f64| {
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
    };
    // Near a polar transition a sunrise may have no corresponding sunset.
    // Bracket each UTC crossing independently, including at either pole.
    if lat.abs() >= 65. {
        let b = lat.to_radians();
        let lit = |m: f64| {
            let (dec, q) = coords(m);
            let hour = ((m + q + 4. * lon - 720.) / 4.).to_radians();
            b.sin() * dec.sin() + b.cos() * dec.cos() * hour.cos() >= (-0.833f64).to_radians().sin()
        };
        let start = -4. * lon - coords(-4. * lon).1;
        let end = 1440. - 4. * lon - coords(1440. - 4. * lon).1;
        let mut points = vec![start, end];
        for k in -2..=3 {
            let t = 720. * k as f64 - 4. * lon;
            let m = t - coords(t).1;
            if m > start && m < end {
                points.push(m)
            }
        }
        points.sort_by(f64::total_cmp);
        for pair in points.windows(2) {
            let (mut lo, mut hi) = (pair[0], pair[1]);
            if lit(lo) != rise && lit(hi) == rise {
                for _ in 0..20 {
                    let mid = (lo + hi) * 0.5;
                    if lit(mid) == rise { hi = mid } else { lo = mid }
                }
                return Ok(base + (hi * 60.).round() as i64);
            }
        }
        return Err(lit((start + end) * 0.5));
    }
    let mut m = 720. - 4. * lon + if rise { -360. } else { 360. };
    for _ in 0..4 {
        let (dec, q) = coords(m);
        let b = lat.to_radians();
        let h = (((-0.833f64).to_radians().sin() - b.sin() * dec.sin()) / (b.cos() * dec.cos()))
            .acos()
            .to_degrees();
        if !h.is_finite() {
            return Err(b.sin() * dec.sin() > (-0.833f64).to_radians().sin());
        }
        m = 720. - 4. * lon - q + if rise { -4. * h } else { 4. * h };
    }
    Ok(base + (60. * m).round() as i64)
}
pub fn fixed<T: TimeZone>(zone: &T, d: NaiveDate, m: i32) -> Option<i64> {
    let start = d.and_hms_opt(0, 0, 0)? + Duration::minutes(m as i64);
    (0..=1440).find_map(|n| {
        zone.from_local_datetime(&(start + Duration::minutes(n)))
            .earliest()
            .map(|v| v.timestamp())
    })
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Schedule {
    pub current: Option<bool>,
    pub next: Option<(i64, bool)>,
    pub today: [Option<i64>; 2],
    pub clash: bool,
}
pub fn schedule<T: TimeZone>(now: DateTime<T>, p: Plan, pos: Option<[f64; 2]>) -> Schedule {
    let mut out = Schedule::default();
    if p.mode == 0 || p.mode == 2 && pos.is_none() {
        return out;
    }
    // Most latitudes only need the seven-day search window.
    let mut events = Vec::with_capacity(14);
    let mut crossings = Vec::with_capacity(if p.mode == 2 { 14 } else { 0 });
    let z = now.timezone();
    let day = now.date_naive();
    for r in 0i64..=370 {
        for delta in [-r, r].into_iter().take(if r == 0 { 1 } else { 2 }) {
            let d = day + Duration::days(delta);
            for i in 0..2 {
                let t = if p.mode == 1 {
                    fixed(&z, d, p.times[i])
                } else {
                    solar(d, pos.unwrap(), i == 0).ok().map(|raw| {
                        let shifted = raw + 60 * p.offsets[i] as i64;
                        crossings.push((raw, shifted));
                        shifted
                    })
                };
                if let Some(t) = t {
                    if z.timestamp_opt(t, 0).unwrap().date_naive() == day {
                        out.today[i] = Some(t)
                    }
                    events.push((t, i == 0));
                }
            }
        }
        if r >= 3
            && (p.mode == 1
                || events.iter().any(|x| x.0 <= now.timestamp())
                    && events.iter().any(|x| x.0 > now.timestamp()))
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
        if t <= now.timestamp() {
            out.current = Some(v)
        } else {
            out.next = Some((t, v));
            break;
        }
    }
    if p.mode == 2 && out.current.is_none() {
        let d = now.naive_utc().date();
        if let (Err(a), Err(b)) = (solar(d, pos.unwrap(), true), solar(d, pos.unwrap(), false))
            && a == b
        {
            out.current = Some(a)
        }
    }
    out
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
    if sc.current.is_none() || sc.clash || s.holds[i].is_some_and(|h| h.1 <= t) {
        s.holds[i] = None
    }
    if sc.clash {
        return manual.unwrap_or(actual);
    }
    if manual.is_some() || !blocked && s.last[i].is_some_and(|a| a != actual) {
        s.holds[i] = sc.next.map(|n| (manual.unwrap_or(actual), n.0));
    }
    manual.unwrap_or_else(|| {
        if blocked || s.paused {
            actual
        } else {
            s.holds[i].map(|h| h.0).or(sc.current).unwrap_or(actual)
        }
    })
}
