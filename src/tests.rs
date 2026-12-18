use crate::core::*;
use chrono::*;
use chrono_tz::America::New_York;
fn now() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 3, 20, 12, 0, 0).unwrap()
}
fn plan(mode: u8) -> Plan {
    Plan {
        mode,
        times: [420, 1140],
        offsets: [0, 0],
    }
}
#[test]
fn combinations() {
    for a in 0..3 {
        for b in 0..3 {
            let mut state = State::default();
            for (i, m) in [a, b].into_iter().enumerate() {
                let s = schedule(now(), plan(m), Some([0., 0.]));
                assert_eq!(
                    decide(&mut state, i, now().timestamp(), &s, false, None, false),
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
            schedule(now().with_hour(h).unwrap() + Duration::days(8), p, None).current,
            Some(want)
        )
    }
}
#[test]
fn dst() {
    for (month, d, m, h, min) in [(3, 8, 150, 7, 0), (11, 1, 90, 5, 30)] {
        let day = NaiveDate::from_ymd_opt(2026, month, d).unwrap();
        assert_eq!(
            fixed(&New_York, day, m),
            Some(
                Utc.with_ymd_and_hms(2026, month, d, h, min, 0)
                    .unwrap()
                    .timestamp()
            )
        )
    }
    let mut p = plan(1);
    p.times[0] = 90;
    let n = Utc
        .with_ymd_and_hms(2026, 11, 1, 6, 0, 0)
        .unwrap()
        .with_timezone(&New_York);
    assert!(!schedule(n, p, None).next.unwrap().1)
}
#[test]
fn dateline() {
    for (lon, h) in [(-157.4, 14), (179., 12), (-179., -12), (0., 0)] {
        let n = now().with_timezone(&FixedOffset::east_opt(h * 3600).unwrap());
        let a = schedule(n, plan(2), Some([0., lon]));
        for (t, hour) in a.today.into_iter().zip([6, 18]) {
            let local = n.timezone().timestamp_opt(t.unwrap(), 0).unwrap();
            assert_eq!(local.date_naive(), n.date_naive());
            assert!((local.hour() as i32 - hour).abs() <= 1)
        }
    }
}
#[test]
fn polar() {
    for lat in [78., -78., 89., -89., 90., -90.] {
        let n = Utc.with_ymd_and_hms(2026, 6, 21, 12, 0, 0).unwrap();
        let s = schedule(n, plan(2), Some([lat, 15.]));
        assert_eq!(s.current, Some(lat > 0.), "{lat}");
        assert_eq!(s.today, [None; 2]);
        assert!(s.next.is_some())
    }
}
#[test]
fn offset() {
    let mut p = plan(2);
    let pos = Some([30., 90.]);
    let a = schedule(now(), p, pos);
    p.offsets = [-120, 120];
    let b = schedule(now(), p, pos);
    assert_eq!(b.today[1].unwrap() - a.today[1].unwrap(), 7200);
    assert!(b.today[0].unwrap() > a.today[0].unwrap() + 72000)
}
#[test]
fn external_restart_expiry() {
    let t = now().timestamp();
    let sc = schedule(now(), plan(1), None);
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
    let sc = schedule(now(), plan(2), None);
    assert!(sc.current.is_none() && sc.next.is_none());
    let sc = schedule(now(), plan(1), None);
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
        let noon = Utc.with_ymd_and_hms(2026, month, 21, 12, 0, 0).unwrap();
        let mut p = plan(2);
        p.offsets = offsets;
        let sc = schedule(noon, p, Some([65.0, 0.]));
        assert!(sc.clash, "month={month} {sc:?}");
        let mut state = State::default();
        for actual in [false, true] {
            assert_eq!(
                decide(&mut state, 0, noon.timestamp(), &sc, actual, None, false),
                actual
            );
        }
    }
}

#[test]
fn spring_gap_collapsed_events_use_last_wall_time() {
    let n = New_York.with_ymd_and_hms(2026, 3, 8, 1, 59, 59).unwrap();
    for (times, light) in [([125, 170], false), ([175, 150], true)] {
        let sc = schedule(n, Plan { times, ..plan(1) }, None);
        assert!(!sc.clash);
        assert_eq!(sc.next, Some((n.timestamp() + 1, light)));
        let at = schedule(n + Duration::seconds(1), Plan { times, ..plan(1) }, None);
        assert_eq!(at.current, Some(light));
        assert!(at.next.unwrap().0 > n.timestamp() + 3600);
    }
}

#[test]
fn different_hold_deadlines_and_exact_expiry() {
    let t = now().timestamp();
    let mut s = State::default();
    for (i, hour) in [13, 18].into_iter().enumerate() {
        let mut p = plan(1);
        p.times[1] = 60 * hour;
        let sc = schedule(now(), p, None);
        assert!(decide(&mut s, i, t, &sc, true, Some(true), false));
        s.last[i] = Some(true);
    }
    let at = now() + Duration::hours(1);
    let sc = schedule(
        at,
        Plan {
            times: [420, 780],
            ..plan(1)
        },
        None,
    );
    assert!(!decide(&mut s, 0, at.timestamp(), &sc, true, None, false));
    assert!(s.holds[0].is_none());
    assert_eq!(s.holds[1], Some((true, t + 6 * 3600)));
}

#[test]
fn shanghai_solar_events_follow_local_date() {
    let zone = chrono_tz::Asia::Shanghai;
    for (month, rise, set) in [
        (6, 4 * 60 + 50, 19 * 60 + 1),
        (12, 6 * 60 + 48, 16 * 60 + 55),
    ] {
        let n = zone.with_ymd_and_hms(2026, month, 21, 12, 0, 0).unwrap();
        let sc = schedule(n, plan(2), Some([31.23, 121.47]));
        for (t, want) in sc.today.into_iter().zip([rise, set]) {
            let event = zone.timestamp_opt(t.unwrap(), 0).unwrap();
            assert_eq!(event.date_naive(), n.date_naive());
            assert!(
                (event.num_seconds_from_midnight() as i32 / 60 - want).abs() <= 2,
                "{event}"
            );
        }
    }
}

#[test]
fn schedule_year_boundaries_and_solar_transitions() {
    for (zone, pos) in [
        (chrono_tz::Europe::Oslo, [69.65, 18.96]),
        (chrono_tz::Australia::Sydney, [-33.87, 151.21]),
        (chrono_tz::Pacific::Kiritimati, [1.87, -157.4]),
    ] {
        let base = zone.with_ymd_and_hms(2025, 12, 31, 12, 0, 0).unwrap();
        for i in 0..367 {
            let n = base + Duration::days(i);
            let sc = schedule(n, plan(2), Some(pos));
            assert!(!sc.clash && sc.current.is_some(), "{n} {sc:?}");
            let (t, value) = sc.next.unwrap();
            assert!(t > n.timestamp());
            let at = schedule(zone.timestamp_opt(t, 0).unwrap(), plan(2), Some(pos));
            assert_eq!(at.current, Some(value), "{n} {at:?}");
            assert!(at.next.unwrap().0 > t);
        }
    }
}

#[test]
fn config_toml_round_trip_and_range_boundaries() {
    let cfg = Config {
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
    let at = Utc.with_ymd_and_hms(2026, 12, 31, 23, 30, 0).unwrap();
    let before = schedule(at, p, None);
    let _ = decide(
        &mut state,
        0,
        at.timestamp(),
        &before,
        false,
        Some(true),
        false,
    );
    state.last[0] = Some(true);
    let after = at + Duration::hours(45);
    let sc = schedule(after, p, None);
    assert!(!decide(
        &mut state,
        0,
        after.timestamp(),
        &sc,
        true,
        None,
        false
    ));
    assert!(state.holds[0].is_none());
    assert!(sc.next.unwrap().0 > after.timestamp());
}

#[test]
fn accelerated_three_days_keeps_independent_schedules_and_hold_deadlines() {
    let start = Utc.with_ymd_and_hms(2026, 6, 20, 0, 0, 0).unwrap();
    let mut s = State::default();
    let mut actual = [false; 2];
    let mut switches = [0; 2];
    for n in 0..4320 {
        let t = start + Duration::minutes(n);
        for i in 0..2 {
            let sc = schedule(t, plan(i as u8 + 1), Some([0., 0.]));
            let manual = (i == 0 && n == 600).then_some(false);
            let next = decide(&mut s, i, t.timestamp(), &sc, actual[i], manual, false);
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
