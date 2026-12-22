//! A render can request the same solar calculation for the daylight bar
//! and both plans. Keep at most those three results, local to this panel.
use crate::core::{Plan, Schedule, schedule};
use jiff::ZonedDateTime;

#[derive(Default)]
pub(super) struct Previews {
    instant: Option<(i64, i32)>,
    entries: Vec<(Plan, [f64; 2], Schedule)>,
}

impl Previews {
    pub(super) fn get(
        &mut self,
        now: &ZonedDateTime,
        plan: Plan,
        pos: Option<[f64; 2]>,
    ) -> Schedule {
        let Some(coords) = pos.filter(|_| plan.mode == 2) else {
            return schedule(now, plan, pos);
        };
        // The scheduler compares whole seconds, including event boundaries.
        // A clock adjustment or local offset change also invalidates the frame.
        let key = (now.timestamp().as_second(), now.offset().seconds());
        if self.instant != Some(key) {
            self.entries.clear();
            self.instant = Some(key);
        }
        if let Some((_, _, value)) = self
            .entries
            .iter()
            .find(|(p, c, _)| *p == plan && *c == coords)
        {
            return value.clone();
        }
        let value = schedule(now, plan, pos);
        if self.entries.len() == 3 {
            self.entries.remove(0);
        }
        self.entries.push((plan, coords, value.clone()));
        value
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::{
        Timestamp,
        civil::date,
        tz::{TimeZone, offset},
    };

    #[test]
    fn edits_and_local_offset_changes_refresh_the_preview() {
        let mut cache = Previews::default();
        let now = date(2026, 6, 15)
            .at(18, 0, 0, 0)
            .to_zoned_datetime(TimeZone::UTC)
            .unwrap();
        let pos = Some([31.23, 121.47]);
        let mut plan = Plan {
            mode: 2,
            ..Plan::default()
        };
        let first = cache.get(&now, plan, pos);
        assert_eq!(cache.get(&now, plan, pos).today, first.today);
        assert_eq!(cache.entries.len(), 1);
        plan.offsets[0] = 5;
        assert_ne!(cache.get(&now, plan, pos).today, first.today);
        for n in 1..8 {
            let place = Some([31.23, 120. + f64::from(n)]);
            assert_eq!(
                cache.get(&now, plan, place).next,
                schedule(&now, plan, place).next
            );
            assert!(cache.entries.len() <= 3);
        }
        let local = now.with_time_zone(TimeZone::fixed(offset(8)));
        assert_eq!(
            cache.get(&local, plan, pos).today,
            schedule(&local, plan, pos).today
        );
        assert_eq!(cache.entries.len(), 1);
    }

    #[test]
    fn crossing_and_rewinding_a_sunrise_never_reuses_the_previous_second() {
        let mut cache = Previews::default();
        let plan = Plan {
            mode: 2,
            ..Plan::default()
        };
        let pos = Some([0., 0.]);
        let midnight = date(2026, 6, 15)
            .at(0, 0, 0, 0)
            .to_zoned_datetime(TimeZone::UTC)
            .unwrap();
        let dawn = cache.get(&midnight, plan, pos).today[0].unwrap();
        for t in [dawn - 1, dawn, dawn - 1] {
            let now = Timestamp::from_second(t)
                .unwrap()
                .to_zoned_datetime(TimeZone::UTC);
            assert_eq!(cache.get(&now, plan, pos).current, Some(t == dawn));
        }
    }
}
