use crate::core::*;
use jiff::{
    SignedDuration, Timestamp, ZonedDateTime,
    civil::date,
    tz::{TimeZone, offset},
};
fn utc(t: i64) -> ZonedDateTime {
    Timestamp::from_second(t)
        .unwrap()
        .to_zoned_datetime(TimeZone::UTC)
}
fn now() -> ZonedDateTime {
    date(2026, 3, 20)
        .at(12, 0, 0, 0)
        .to_zoned_datetime(TimeZone::UTC)
        .unwrap()
}
fn plan(mode: u8) -> Plan {
    Plan {
        mode,
        times: [420, 1140],
        offsets: [0, 0],
    }
}
#[test]
fn fresh_location_is_not_vetoed_by_a_conflicting_winter_cache() {
    let at = date(2026, 12, 18)
        .at(12, 0, 0, 0)
        .to_zoned_datetime(TimeZone::UTC)
        .unwrap();
    let mut cfg = Config {
        manual: Some([0., 0.]),
        ..Config::default()
    };
    cfg.plans[0] = Plan {
        offsets: [120, -120],
        ..plan(2)
    };
    let mut automatic = cfg.clone();
    automatic.manual = None;
    let mut state = State {
        cache: Some(([65., 0.], at.timestamp().as_second())),
        ..State::default()
    };
    assert!(automatic.solar_conflict(&cfg, &state, &at, false));
    assert!(!automatic.solar_conflict(&cfg, &state, &at, true));
    let stale = schedule(&at, automatic.plans[0], automatic.pos(&state));
    assert!(stale.clash);
    assert!(!decide(
        &mut state,
        0,
        at.timestamp().as_second(),
        &stale,
        false,
        None,
        false
    ));
    state.cache = Some(([1., 0.], at.timestamp().as_second()));
    let fresh = schedule(&at, automatic.plans[0], automatic.pos(&state));
    assert!(!fresh.clash);
    assert!(decide(
        &mut state,
        0,
        at.timestamp().as_second(),
        &fresh,
        false,
        None,
        false
    ));
}

#[test]
fn high_contrast_exit_survives_restart_without_hiding_later_external_changes() {
    let mut state: State = serde_json::from_str(r#"{"last":[true,true]}"#).unwrap();
    state.observe_contrast(false);
    assert_eq!(state.last, [Some(true); 2]); // Legacy normal restart.
    state.observe_contrast(true);
    let mut state: State = serde_json::from_slice(&serde_json::to_vec(&state).unwrap()).unwrap();
    state.observe_contrast(false);
    assert_eq!(state.last, [None; 2]);
    let at = now();
    let sc = schedule(&at, plan(1), None);
    assert!(decide(
        &mut state,
        0,
        at.timestamp().as_second(),
        &sc,
        false,
        None,
        false
    ));
    assert!(state.holds[0].is_none());
    state.last[0] = Some(true);
    state.observe_contrast(false);
    assert_eq!(state.last, [Some(true), None]);
    assert!(!decide(
        &mut state,
        0,
        at.timestamp().as_second() + 1,
        &sc,
        false,
        None,
        false
    ));
    assert!(state.holds[0].is_some());
}

#[test]
fn plan_revisions_keep_unrelated_overrides_and_invalidate_stale_observations() {
    let cfg = Config {
        plans: [plan(1), plan(2)],
        ..Default::default()
    };
    let mut edited = cfg.clone();
    edited.appearance = 2;
    edited.auto = true;
    edited.sampling = false;
    assert_eq!(cfg.next_revisions(&edited, [3, 5]), [3, 5]);
    edited.manual = Some([31., 121.]);
    let revisions = cfg.next_revisions(&edited, [3, 5]);
    assert_eq!(revisions, [3, 6]);
    let mut s = State {
        plan_revisions: [3, 5],
        holds: [Some((true, 200)); 2],
        hold_since: [Some(100); 2],
        last: [Some(true); 2],
        paused: true,
        ..Default::default()
    };
    s.bind_plans(revisions);
    assert_eq!(s.holds, [Some((true, 200)), None]);
    assert_eq!(s.hold_since, [Some(100), None]);
    assert_eq!(s.last, [Some(true), None]);
    assert!(s.paused);
    // Even changing back before the next successful state write must
    // invalidate a snapshot from the first configuration.
    assert_eq!(edited.next_revisions(&cfg, revisions), [3, 7]);
}

#[test]
fn solar_refresh_tracks_the_first_event_after_the_override() {
    let start = now();
    let solar = plan(2);
    let initial = schedule(&start, solar, Some([0., 0.]));
    for lon in [-15., 15.] {
        let mut s = State::default();
        decide(
            &mut s,
            0,
            start.timestamp().as_second(),
            &initial,
            true,
            Some(false),
            false,
        );
        s.last[0] = Some(false);
        let mut s: State = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        let pos = [0., lon];
        let updated = schedule(&start, solar, Some(pos));
        let end = updated.next.unwrap().0;
        assert_ne!(initial.next.unwrap().0, end);
        s.refresh_solar_hold(
            0,
            &(start.clone() + SignedDuration::from_mins(10)),
            solar,
            pos,
        );
        assert_eq!(s.holds[0], Some((false, end)));
        assert_eq!(s.hold_since[0], Some(start.timestamp().as_second()));
        // At the event the hold expires, even if the requested colour
        // happens to match the new period.
        let sc = schedule(&utc(end), solar, Some(pos));
        decide(&mut s, 0, end, &sc, false, None, false);
        assert!(s.holds[0].is_none() && s.hold_since[0].is_none());
    }
}

#[test]
fn refresh_does_not_renew_expired_or_crossed_events() {
    let start = now();
    let p = plan(2);
    let sc = schedule(&start, p, Some([0., 0.]));
    let old_end = sc.next.unwrap().0;
    let mut s = State::default();
    decide(
        &mut s,
        0,
        start.timestamp().as_second(),
        &sc,
        true,
        Some(false),
        false,
    );
    let mut expired = s.clone();
    expired.refresh_solar_hold(0, &utc(old_end), p, [0., -15.]);
    assert!(expired.holds[0].is_none());
    let moved = [0., 45.];
    let later = start.clone() + SignedDuration::from_hours(4);
    assert!(schedule(&start, p, Some(moved)).next.unwrap().0 < later.timestamp().as_second());
    assert!(later.timestamp().as_second() < old_end);
    s.refresh_solar_hold(0, &later, p, moved);
    assert!(s.holds[0].is_none());
    let mut legacy: State =
        serde_json::from_str(&format!(r#"{{"holds":[[false,{old_end}],null]}}"#)).unwrap();
    legacy.bind_plans([0; 2]);
    legacy.refresh_solar_hold(0, &later, p, [0., -15.]);
    assert_eq!(legacy.holds[0], Some((false, old_end)));
}

#[test]
fn timezone_change_uses_first_event_in_new_zone_even_after_restart() {
    let at = now();
    let p = plan(1);
    let mut s = State::default();
    let before = schedule(&at, p, None);
    decide(
        &mut s,
        0,
        at.timestamp().as_second(),
        &before,
        true,
        Some(true),
        false,
    );
    s.last[0] = Some(true);
    let snapshot = serde_json::to_string(&s).unwrap();
    for hours in [-3, 3] {
        let mut state: State = serde_json::from_str(&snapshot).unwrap();
        let zone = TimeZone::fixed(offset(hours));
        let after = (at.clone() + SignedDuration::from_hours(1)).with_time_zone(zone.clone());
        let sc = schedule(&after, p, None);
        let end = sc.next.unwrap().0;
        assert_ne!(end, before.next.unwrap().0);
        assert!(decide(
            &mut state,
            0,
            after.timestamp().as_second(),
            &sc,
            true,
            None,
            false
        ));
        assert_eq!(state.holds[0], Some((true, end)));
        let sc = schedule(&utc(end).with_time_zone(zone.clone()), p, None);
        assert!(!decide(&mut state, 0, end, &sc, true, None, false));
        assert!(state.holds[0].is_none());
    }
    // No intermediate poll before the newly scheduled dark event.
    let jumped =
        (at.clone() + SignedDuration::from_hours(5)).with_time_zone(TimeZone::fixed(offset(3)));
    assert!(!decide(
        &mut s,
        0,
        jumped.timestamp().as_second(),
        &schedule(&jumped, p, None),
        true,
        None,
        false
    ));
    assert!(s.holds[0].is_none());
}

#[test]
fn rewinding_clock_does_not_skip_repeated_event() {
    let at = now().with().hour(20).build().unwrap();
    let p = plan(1);
    let mut s = State::default();
    decide(
        &mut s,
        0,
        at.timestamp().as_second(),
        &schedule(&at, p, None),
        false,
        Some(true),
        false,
    );
    s.last[0] = Some(true);
    for (hour, expected) in [(18, true), (19, false)] {
        let t = at.with().hour(hour).build().unwrap();
        assert_eq!(
            decide(
                &mut s,
                0,
                t.timestamp().as_second(),
                &schedule(&t, p, None),
                true,
                None,
                false
            ),
            expected
        );
    }
    assert!(s.hold_since[0].is_none());
}

#[test]
fn combinations() {
    for a in 0..3 {
        for b in 0..3 {
            let mut state = State::default();
            for (i, m) in [a, b].into_iter().enumerate() {
                let s = schedule(&now(), plan(m), Some([0., 0.]));
                assert_eq!(
                    decide(
                        &mut state,
                        i,
                        now().timestamp().as_second(),
                        &s,
                        false,
                        None,
                        false
                    ),
                    m != 0
                )
            }
        }
    }
}
#[test]
fn missed_and_midnight() {
    let mut p = plan(1);
    p.times = [1200, 360];
    for (h, want) in [(2, true), (6, false), (19, false), (20, true), (23, true)] {
        assert_eq!(
            schedule(
                &(now().with().hour(h).build().unwrap() + SignedDuration::from_hours(24 * 8)),
                p,
                None
            )
            .current,
            Some(want)
        )
    }
}
#[test]
fn dst() {
    for (month, d, m, h, min) in [(3, 8, 150, 7, 0), (11, 1, 90, 5, 30)] {
        let day = jiff::civil::Date::new(2026, month, d).unwrap();
        assert_eq!(
            fixed(&TimeZone::get("America/New_York").unwrap(), day, m),
            Some(
                date(2026, month, d)
                    .at(h, min, 0, 0)
                    .to_zoned_datetime(TimeZone::UTC)
                    .unwrap()
                    .timestamp()
                    .as_second()
            )
        )
    }
    let mut p = plan(1);
    p.times[0] = 90;
    let n = date(2026, 11, 1)
        .at(6, 0, 0, 0)
        .to_zoned_datetime(TimeZone::UTC)
        .unwrap()
        .in_tz("America/New_York")
        .unwrap();
    assert!(!schedule(&n, p, None).next.unwrap().1)
}
#[test]
fn subhour_dst_gap_and_fold_use_first_valid_minute_and_first_occurrence() {
    let zone = TimeZone::get("Australia/Lord_Howe").unwrap();
    // Spring advances from 02:00 to 02:30. A 02:15 rule fires at 02:30.
    let spring = date(2026, 10, 4);
    let expected = spring
        .at(2, 30, 0, 0)
        .to_zoned_datetime(zone.clone())
        .unwrap();
    assert_eq!(
        fixed(&zone, spring, 135),
        Some(expected.timestamp().as_second())
    );
    // Both occurrences of 01:45 exist in autumn. The earlier has UTC+11.
    let autumn = date(2026, 4, 5);
    let first = autumn
        .at(1, 45, 0, 0)
        .to_zoned_datetime(TimeZone::fixed(offset(11)))
        .unwrap();
    assert_eq!(
        fixed(&zone, autumn, 105),
        Some(first.timestamp().as_second())
    );
}

#[test]
fn skipped_calendar_day_advances_to_next_midnight() {
    let zone = TimeZone::get("Pacific/Apia").unwrap();
    let skipped = date(2011, 12, 30);
    let expected = date(2011, 12, 31)
        .at(0, 0, 0, 0)
        .to_zoned_datetime(zone.clone())
        .unwrap();
    for minute in [0, 720, 1439] {
        assert_eq!(
            fixed(&zone, skipped, minute),
            Some(expected.timestamp().as_second())
        );
    }
}

#[test]
fn dateline() {
    for (lon, h) in [(-157.4, 14), (179., 12), (-179., -12), (0., 0)] {
        let n = now().with_time_zone(TimeZone::fixed(offset(h)));
        let a = schedule(&n, plan(2), Some([0., lon]));
        for (t, hour) in a.today.into_iter().zip([6, 18]) {
            let local = n
                .time_zone()
                .to_datetime(Timestamp::from_second(t.unwrap()).unwrap());
            assert_eq!(local.date(), n.date());
            assert!((local.hour() as i32 - hour).abs() <= 1)
        }
    }
}
#[test]
fn polar_transition_finds_both_crossings_before_solar_noon() {
    let day = date(2026, 9, 25)
        .at(0, 0, 0, 0)
        .to_zoned_datetime(TimeZone::UTC)
        .unwrap();
    let pos = Some([89.90, 30.]);
    let dawn = day.clone() + SignedDuration::from_secs(4 * 3600 + 26 * 60 + 45);
    let dusk = day.clone() + SignedDuration::from_secs(9 * 3600 + 39 * 60 + 52);
    let expected = [
        Some(dawn.timestamp().as_second()),
        Some(dusk.timestamp().as_second()),
    ];
    for (now, light) in [
        (dawn.clone() - SignedDuration::from_secs(1), false),
        (dawn.clone(), true),
        (day.clone() + SignedDuration::from_hours(7), true),
        (dusk.clone() - SignedDuration::from_secs(1), true),
        (dusk.clone(), false),
    ] {
        let sc = schedule(&now, plan(2), pos);
        assert_eq!(sc.today, expected);
        assert_eq!(sc.current, Some(light));
        assert!(!sc.clash);
        if now < dawn {
            assert_eq!(sc.next, Some((dawn.timestamp().as_second(), true)));
        } else if now < dusk {
            assert_eq!(sc.next, Some((dusk.timestamp().as_second(), false)));
        }
    }
    let west = TimeZone::fixed(offset(-5));
    let local = (day.clone() + SignedDuration::from_hours(7)).with_time_zone(west);
    let mut p = plan(2);
    p.offsets = [-10, 15];
    let shifted = schedule(&local, p, pos);
    assert_eq!(shifted.today[0], None);
    assert_eq!(shifted.previous, Some(dawn.timestamp().as_second() - 600));
    assert_eq!(
        shifted.next,
        Some((dusk.timestamp().as_second() + 900, false))
    );
}

#[test]
fn polar() {
    for lat in [78., -78., 89., -89., 90., -90.] {
        let n = date(2026, 6, 21)
            .at(12, 0, 0, 0)
            .to_zoned_datetime(TimeZone::UTC)
            .unwrap();
        let s = schedule(&n, plan(2), Some([lat, 15.]));
        assert_eq!(s.current, Some(lat > 0.), "{lat}");
        assert_eq!(s.today, [None; 2]);
        assert!(s.next.is_some())
    }
}
#[test]
fn solar_offsets_cross_midnight() {
    let mut p = plan(2);
    let pos = Some([30., 90.]);
    let a = schedule(&now(), p, pos);
    p.offsets = [-120, 120];
    let b = schedule(&now(), p, pos);
    assert_eq!(b.today[1].unwrap() - a.today[1].unwrap(), 7200);
    assert!(b.today[0].unwrap() > a.today[0].unwrap() + 72000)
}
#[test]
fn external_restart_expiry() {
    let t = now().timestamp().as_second();
    let sc = schedule(&now(), plan(1), None);
    let mut s = State {
        last: [Some(true); 2],
        ..Default::default()
    };
    assert!(!decide(&mut s, 0, t, &sc, false, None, false));
    assert!(s.holds[1].is_none());
    s.last[0] = Some(false);
    let mut s: State = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
    assert!(!decide(&mut s, 0, t + 10, &sc, false, None, false));
    assert!(decide(&mut s, 0, t + 86400, &sc, false, None, false));
    assert!(s.holds[0].is_none())
}
#[test]
fn blocked_and_missing() {
    let mut s = State::default();
    let sc = schedule(&now(), plan(2), None);
    assert!(sc.current.is_none() && sc.next.is_none());
    let sc = schedule(&now(), plan(1), None);
    assert!(!decide(&mut s, 0, 0, &sc, false, None, true));
    s.paused = true;
    assert!(!decide(&mut s, 1, 0, &sc, false, None, false));
}
#[test]
fn validation() {
    let mut c = Config::default();
    assert!(c.valid());
    c.plans[0].offsets[1] = 121;
    assert!(!c.valid());
    c.plans[0] = plan(1);
    c.plans[0].times = [50; 2];
    assert!(!c.valid());
    assert!(!valid([90.1, 0.]));
    assert!(!valid([0., 181.]));
}

#[test]
fn reversed_solar_intervals_are_blocked() {
    for (month, offsets) in [(12, [120, -120]), (6, [-120, 120])] {
        let noon = date(2026, month, 21)
            .at(12, 0, 0, 0)
            .to_zoned_datetime(TimeZone::UTC)
            .unwrap();
        let mut p = plan(2);
        p.offsets = offsets;
        let sc = schedule(&noon, p, Some([65.0, 0.]));
        assert!(sc.clash, "month={month} {sc:?}");
        let mut state = State::default();
        for actual in [false, true] {
            assert_eq!(
                decide(
                    &mut state,
                    0,
                    noon.timestamp().as_second(),
                    &sc,
                    actual,
                    None,
                    false
                ),
                actual
            );
        }
    }
}

#[test]
fn spring_gap_collapsed_events_use_last_wall_time() {
    let n = date(2026, 3, 8)
        .at(1, 59, 59, 0)
        .to_zoned_datetime(TimeZone::get("America/New_York").unwrap())
        .unwrap();
    for (times, light) in [([125, 170], false), ([175, 150], true)] {
        let sc = schedule(&n, Plan { times, ..plan(1) }, None);
        assert!(!sc.clash);
        assert_eq!(sc.next, Some((n.timestamp().as_second() + 1, light)));
        let at = schedule(
            &(n.clone() + SignedDuration::from_secs(1)),
            Plan { times, ..plan(1) },
            None,
        );
        assert_eq!(at.current, Some(light));
        assert!(at.next.unwrap().0 > n.timestamp().as_second() + 3600);
    }
}

#[test]
fn different_hold_deadlines_and_exact_expiry() {
    let t = now().timestamp().as_second();
    let mut s = State::default();
    for (i, hour) in [13, 18].into_iter().enumerate() {
        let mut p = plan(1);
        p.times[1] = 60 * hour;
        let sc = schedule(&now(), p, None);
        assert!(decide(&mut s, i, t, &sc, true, Some(true), false));
        s.last[i] = Some(true);
    }
    let at = now() + SignedDuration::from_hours(1);
    let sc = schedule(
        &at,
        Plan {
            times: [420, 780],
            ..plan(1)
        },
        None,
    );
    assert!(!decide(
        &mut s,
        0,
        at.timestamp().as_second(),
        &sc,
        true,
        None,
        false
    ));
    assert!(s.holds[0].is_none());
    assert_eq!(s.holds[1], Some((true, t + 6 * 3600)));
}

#[test]
fn shanghai_solar_events_follow_local_date() {
    let zone = TimeZone::get("Asia/Shanghai").unwrap();
    for (month, rise, set) in [
        (6, 4 * 60 + 50, 19 * 60 + 1),
        (12, 6 * 60 + 48, 16 * 60 + 55),
    ] {
        let n = date(2026, month, 21)
            .at(12, 0, 0, 0)
            .to_zoned_datetime(zone.clone())
            .unwrap();
        let sc = schedule(&n, plan(2), Some([31.23, 121.47]));
        for (t, want) in sc.today.into_iter().zip([rise, set]) {
            let event = zone.to_datetime(Timestamp::from_second(t.unwrap()).unwrap());
            assert_eq!(event.date(), n.date());
            assert!(
                (i32::from(event.hour()) * 60 + i32::from(event.minute()) - want).abs() <= 2,
                "{event}"
            );
        }
    }
}

#[test]
fn schedule_year_boundaries_and_solar_transitions() {
    for (zone, pos) in [
        (TimeZone::get("Europe/Oslo").unwrap(), [69.65, 18.96]),
        (TimeZone::get("Australia/Sydney").unwrap(), [-33.87, 151.21]),
        (TimeZone::get("Pacific/Kiritimati").unwrap(), [1.87, -157.4]),
    ] {
        let base = date(2025, 12, 31)
            .at(12, 0, 0, 0)
            .to_zoned_datetime(zone.clone())
            .unwrap();
        for i in 0..367 {
            let n = base.clone() + SignedDuration::from_hours(24 * i);
            let sc = schedule(&n, plan(2), Some(pos));
            assert!(!sc.clash && sc.current.is_some(), "{n} {sc:?}");
            let (t, value) = sc.next.unwrap();
            assert!(t > n.timestamp().as_second());
            let at = schedule(&utc(t).with_time_zone(zone.clone()), plan(2), Some(pos));
            assert_eq!(at.current, Some(value), "{n} {at:?}");
            assert!(at.next.unwrap().0 > t);
        }
    }
}

#[test]
fn config_toml_round_trip_and_range_boundaries() {
    let cfg = Config {
        power: Default::default(),
        sampling: false,
        plans: [
            Plan {
                times: [0, 1439],
                ..plan(1)
            },
            Plan {
                offsets: [-120, 120],
                ..plan(2)
            },
        ],
        manual: Some([-90., 180.]),
        auto: true,
        appearance: 2,
    };
    assert!(cfg.valid());
    assert_eq!(
        toml::from_str::<Config>(&toml::to_string_pretty(&cfg).unwrap()).unwrap(),
        cfg
    );
    assert!(!valid([f64::NAN, 1.]));
    assert!(!valid([1., f64::INFINITY]));
}

#[test]
fn legacy_files_get_new_defaults_and_no_invented_history() {
    let cfg:Config=toml::from_str("appearance=0\nauto=false\n[[plans]]\nmode=0\ntimes=[420,1140]\noffsets=[0,0]\n[[plans]]\nmode=0\ntimes=[420,1140]\noffsets=[0,0]").unwrap();
    assert_eq!(cfg, Config::default());
    assert!(cfg.sampling);
    let state: State = serde_json::from_str(r#"{"paused":true,"last":[true,false]}"#).unwrap();
    assert_eq!(state.switched, [None, None]);
    assert!(state.paused);
}

#[test]
fn former_taskbar_preference_is_ignored_and_not_exported() {
    let expected = Config::default();
    let raw = toml::to_string(&expected).unwrap();
    for old in [true, false] {
        let cfg: Config = toml::from_str(&format!("tray_only = {old}\n{raw}")).unwrap();
        assert_eq!(cfg, expected);
        assert_eq!(toml::to_string(&cfg).unwrap(), raw);
    }
}

#[test]
fn suspended_across_midnight_and_multiple_events_recomputes_current_theme() {
    let mut state = State::default();
    let p = plan(1);
    let at = date(2026, 12, 31)
        .at(23, 30, 0, 0)
        .to_zoned_datetime(TimeZone::UTC)
        .unwrap();
    let before = schedule(&at, p, None);
    let _ = decide(
        &mut state,
        0,
        at.timestamp().as_second(),
        &before,
        false,
        Some(true),
        false,
    );
    state.last[0] = Some(true);
    let after = at.clone() + SignedDuration::from_hours(45);
    let sc = schedule(&after, p, None);
    assert!(!decide(
        &mut state,
        0,
        after.timestamp().as_second(),
        &sc,
        true,
        None,
        false
    ));
    assert!(state.holds[0].is_none());
    assert!(sc.next.unwrap().0 > after.timestamp().as_second());
}

#[test]
fn accelerated_three_days_keeps_independent_schedules_and_hold_deadlines() {
    let start = date(2026, 6, 20)
        .at(0, 0, 0, 0)
        .to_zoned_datetime(TimeZone::UTC)
        .unwrap();
    let mut s = State::default();
    let mut actual = [false; 2];
    let mut switches = [0; 2];
    for n in 0..4320 {
        let t = start.clone() + SignedDuration::from_mins(n);
        for i in 0..2 {
            let sc = schedule(&t, plan(i as u8 + 1), Some([0., 0.]));
            let manual = (i == 0 && n == 600).then_some(false);
            let next = decide(
                &mut s,
                i,
                t.timestamp().as_second(),
                &sc,
                actual[i],
                manual,
                false,
            );
            if next != actual[i] {
                switches[i] += 1;
            }
            actual[i] = next;
            s.last[i] = Some(next);
            if i == 0 && (600..1140).contains(&n) {
                assert!(!next)
            } else {
                assert_eq!(Some(next), sc.current)
            }
        }
    }
    assert_eq!(switches, [6, 6]);
}

#[test]
fn tray_menu_tracks_automatic_mode() {
    use crate::{Cmd, UPDATE_SECTION, tray_items};
    for paused in [true, false] {
        let [open, mode, update, quit] = tray_items(paused);
        assert!(matches!(open, ("打开面板", Cmd::Show)));
        if paused {
            assert!(matches!(mode, ("启用自动模式", Cmd::Resume)));
        } else {
            assert!(matches!(mode, ("暂停自动模式", Cmd::Pause)));
        }
        assert!(matches!(
            update,
            ("检查更新", Cmd::ShowSection(UPDATE_SECTION))
        ));
        assert!(matches!(quit, ("退出程序", Cmd::Quit)));
    }
}
