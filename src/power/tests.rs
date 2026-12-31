use super::*;
use jiff::tz::TimeZone;
fn screen(id: &str, raw: u32) -> Device {
    Device {
        id: id.to_owned(),
        label: id.to_owned(),
        kind: Kind::Screen,
        raw,
        min: 0,
        max: 100,
        levels: vec![],
        port: hardware::Port::Mock,
    }
}
fn at(h: u32) -> ZonedDateTime {
    jiff::civil::date(2026, 5, 14)
        .at(h.try_into().unwrap(), 0, 0, 0)
        .to_zoned_datetime(TimeZone::system())
        .unwrap()
}
fn config() -> Input {
    Input {
        rules: Rules {
            enabled: [true; 3],
            ..Default::default()
        },
        paused: false,
        versions: ScreenVersions::default(),
        pos: None,
    }
}
#[derive(Default)]
struct TestRig {
    engine: Engine,
    originals: Originals,
}
impl TestRig {
    fn step(
        &mut self,
        c: &Input,
        devices: &mut [Device],
        hour: u32,
        ac: Option<bool>,
        action: Action,
    ) -> Report {
        let mut r = Report {
            ac,
            screens_scanned: true,
            ..Default::default()
        };
        self.engine.apply(
            c,
            action,
            at(hour),
            devices,
            &mut r,
            &mut self.originals,
            &|| true,
            &|d| Ok(d.raw),
            |_| Ok(()),
        );
        r
    }
}
#[test]
#[ignore = "Explicit, read-only Windows hardware check; no scheduler or writes"]
fn windows_read_only_probe() {
    assert!(
        std::env::var_os("LUMENARC_WMI_TEST_EXE").is_some(),
        "请指定测试用 LumenArc.exe"
    );
    assert!(
        !crate::sandbox(),
        "Clear the mock directory for this opt-in check"
    );
    let mut report = Report {
        ac: supply(),
        ..Default::default()
    };
    let devices = hardware::read(&mut report, &Rules::default(), Action::Scan);
    let mut ids = std::collections::BTreeSet::new();
    for d in &devices {
        assert!(ids.insert(&d.id), "ambiguous device mapping");
        assert!((d.min..=d.max).contains(&d.raw));
        hardware::reread(d).expect("restore verification read");
        if let hardware::Port::Internal(panel) = &d.port {
            // Prepare the in-memory WMI input object, never call ExecMethod.
            panel
                .check_parameters()
                .expect("WmiSetBrightness parameter types");
        }
    }
    let count = |g| devices.iter().filter(|d| d.group() == g).count();
    println!(
        "Supply detected: {}, WMI: {}, DDC/CI: {}, timeouts: {}/6, power modes: {}/2, unsupported/read errors: {:?}",
        report.ac.is_some(),
        devices
            .iter()
            .filter(|d| matches!(d.port, hardware::Port::Internal(_)))
            .count(),
        devices
            .iter()
            .filter(|d| matches!(d.port, hardware::Port::Screen(_)))
            .count(),
        count(1),
        count(2),
        report.status.each_ref().map(Vec::len)
    );
    assert!(report.ac.is_some() || report.faults.contains(&true));
}

#[test]
fn saving_another_screen_must_not_cancel_manual_brightness() {
    let mut c = config();
    c.rules.unified = false;
    c.rules.screens.insert("a".into(), [80; 4]);
    c.rules.screens.insert("b".into(), [40; 4]);
    let mut devices = [screen("a", 70), screen("b", 60)];
    let mut rig = TestRig::default();
    rig.step(&c, &mut devices, 8, Some(true), Action::Update);
    devices[0].raw = 51;
    rig.step(&c, &mut devices, 9, Some(true), Action::Update);
    c.rules.screens.insert("b".into(), [33; 4]);
    rig.step(&c, &mut devices, 10, Some(true), Action::Update);
    assert_eq!(devices.each_ref().map(|d| d.raw), [51, 33]);
}
#[test]
fn legacy_config_defaults_to_no_new_writes() {
    let cfg:crate::core::Config=toml::from_str("appearance=0\nauto=false\n[[plans]]\nmode=1\ntimes=[420,1140]\noffsets=[0,0]\n[[plans]]\nmode=2\ntimes=[420,1140]\noffsets=[0,0]").unwrap();
    assert_eq!(cfg.power.enabled, [false; 3]);
    assert_eq!(cfg.plans[1].mode, 2);
    let mut rule = Rules::default();
    rule.brightness[1] = 101;
    assert!(!rule.valid());
    rule.brightness[1] = 50;
    rule.seconds[1][1] = 61;
    assert!(!rule.valid());
    rule.seconds[1][1] = 0;
    assert!(rule.valid());
    rule.plans[2].times = [100, 100];
    assert!(!rule.valid());
}
#[test]
fn independent_screens_and_external_hold_until_event() {
    let mut c = config();
    c.rules.unified = false;
    c.rules.screens.insert("a".into(), [80, 40, 60, 25]);
    c.rules.screens.insert("b".into(), [65, 30, 50, 20]);
    let mut d = [screen("a", 70), screen("b", 55), screen("unknown", 15)];
    let mut rig = TestRig::default();
    rig.step(&c, &mut d, 8, Some(true), Action::Update);
    assert_eq!(d.each_ref().map(|v| v.raw), [80, 65, 15]);
    d[0].raw = 50;
    let r = rig.step(&c, &mut d, 14, Some(true), Action::Update);
    assert!(r.status[0][0].contains("手动保持"));
    assert!(!r.status[0][1].contains("手动保持"));
    rig.engine.history =
        serde_json::from_str(&serde_json::to_string(&rig.engine.history).unwrap()).unwrap();
    rig.engine.last = None;
    rig.step(&c, &mut d, 15, Some(true), Action::Update);
    assert_eq!(d[0].raw, 50);
    rig.step(&c, &mut d, 16, Some(false), Action::Update);
    assert_eq!(d.each_ref().map(|v| v.raw), [60, 50, 15]);
    d[0].raw = 77;
    rig.step(&c, &mut d, 17, Some(false), Action::Update);
    rig.step(&c, &mut d, 19, Some(false), Action::Update);
    assert_eq!(d.each_ref().map(|v| v.raw), [25, 20, 15]);
    assert_eq!(rig.originals["a"].raw, 70);
}
#[test]
fn no_backup_or_stale_generation_cannot_write() {
    let mut engine = Engine::default();
    let mut d = [screen("a", 93)];
    let mut r = Report {
        ac: Some(true),
        ..Default::default()
    };
    let mut originals = Originals::new();
    engine.apply(
        &config(),
        Action::Update,
        at(8),
        &mut d,
        &mut r,
        &mut originals,
        &|| true,
        &|dev| Ok(dev.raw),
        |_| anyhow::bail!("disk full"),
    );
    assert!(originals.is_empty() && r.faults[0]);
    engine.apply(
        &config(),
        Action::Update,
        at(8),
        &mut d,
        &mut r,
        &mut originals,
        &|| false,
        &|dev| Ok(dev.raw),
        |_| Ok(()),
    );
    assert_eq!(d[0].raw, 93);
}
#[test]
fn restoration_retries_only_missing_devices_and_stays_disabled() {
    let mut c = config();
    let mut d = [screen("a", 42), screen("b", 71)];
    let mut rig = TestRig::default();
    rig.step(&c, &mut d, 10, Some(true), Action::Update);
    c.rules.enabled[0] = false;
    let r = rig.step(&c, &mut d[..1], 11, Some(true), Action::Restore(0, None));
    assert!(r.faults[0]);
    assert_eq!(rig.originals.len(), 1);
    assert_eq!(d[0].raw, 42);
    d[0].raw = 51;
    rig.step(&c, &mut d, 12, Some(true), Action::Restore(0, None));
    assert!(rig.originals.is_empty());
    rig.step(&c, &mut d, 20, Some(false), Action::Resume);
    assert_eq!(d.each_ref().map(|v| v.raw), [51, 71]);
}
#[test]
fn solar_wait_unknown_source_pause_and_quantized_brightness() {
    let mut c = config();
    c.rules.plans[0].mode = 2;
    let mut d = [screen("a", 51)];
    d[0].levels = vec![0, 15, 39, 79, 100];
    let mut rig = TestRig::default();
    rig.step(&c, &mut d, 12, Some(true), Action::Update);
    c.pos = Some([30., 120.]);
    rig.step(&c, &mut d, 12, None, Action::Update);
    c.paused = true;
    rig.step(&c, &mut d, 12, Some(true), Action::Update);
    assert!(rig.originals.is_empty());
    assert_eq!(d[0].raw, 51);
    c.paused = false;
    rig.step(&c, &mut d, 12, Some(true), Action::Resume);
    assert!(matches!(d[0].raw, 39 | 79));
}
#[test]
fn suspect_timeouts_are_neither_adopted_nor_restored() {
    for (plug, raw) in [(false, 2_147_483_647), (true, 2_147_484_547)] {
        let mut d = timeout_index(1, 2, plug, raw);
        let mut initial = TestRig::default();
        let first = initial.step(
            &config(),
            std::slice::from_mut(&mut d),
            9,
            Some(plug),
            Action::Update,
        );
        assert!(first.faults[1] && initial.originals.is_empty());
        assert_eq!(d.raw, raw);
        assert!(
            hardware::write_timeout(&d, raw, &mut None, &|| true, &|_| panic!(
                "must reject before I/O"
            ))
            .is_err()
        );
        let old = d.prepare_backup(None, 900).unwrap();
        assert_eq!(old.display, format!("{raw} 秒"));
        assert!(old.valid(&d.id) && d.compatible(&old));
        assert_eq!(d.format(raw), "超时值异常");
        let records = Originals::from([(d.id.clone(), old)]);
        let mut report = Report::default();
        report.list_originals(&records);
        assert_eq!(
            report.originals[1],
            [format!("{} · 原值异常，保留当前设置", d.label)]
        );
        let mut rig = TestRig {
            originals: records,
            ..Default::default()
        };
        let mut c = config();
        c.rules.enabled[1] = false;
        d.raw = 900;
        let other = timeout_index(1, 1, plug, 172_800);
        rig.originals
            .insert(other.id.clone(), other.prepare_backup(None, 60).unwrap());
        let mut devices = [d, timeout_index(1, 1, plug, 60)];
        let result = rig.step(&c, &mut devices, 9, Some(plug), Action::Restore(1, None));
        assert_eq!(devices[0].raw, 900);
        assert_eq!(devices[1].raw, 172_800);
        assert!(result.faults[1] && rig.originals.is_empty());
    }
    assert_eq!(duration_label(2, 86_400), "1440 分钟");
    assert_eq!(duration_label(2, 86_401), "86401 秒");
    assert_eq!(duration_label(2, u32::MAX), "超时值异常");
    assert_eq!(duration_label(2, 0), "系统自适应");
    assert_eq!(duration_label(1, 0), "永不");
    assert_eq!(duration_label(0, 1500), "25 分钟");
    assert_eq!(duration_label(2, 91), "91 秒");
}
#[test]
#[ignore = "Read-only Windows power scheme comparison with powercfg"]
fn windows_timeout_indices() {
    assert!(!crate::sandbox());
    let mut r = Report::default();
    let rules = Rules {
        enabled: [false, true, false],
        ..Default::default()
    };
    let devices = hardware::read(&mut r, &rules, Action::Update);
    for d in &devices {
        assert_eq!(hardware::reread(d).unwrap(), d.raw);
        println!("{} {} {}", d.id, d.label, d.raw);
    }
    assert_eq!(devices.len(), 6);
}
#[test]
fn skipped_timeout_archive_is_required_before_backup_removal() {
    const CHILD: &str = "LUMENARC_ARCHIVE_TEST_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let temp = std::env::temp_dir().join(format!(
            "lumenarc-archive-{}",
            jiff::Timestamp::now().as_nanosecond()
        ));
        std::fs::create_dir(&temp).unwrap();
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .env(CHILD, "1")
            .env("LUMENARC_TEST_DIR", &temp)
            .arg("skipped_timeout_archive_is_required_before_backup_removal")
            .status()
            .unwrap();
        assert!(status.success());
        std::fs::remove_dir_all(temp).unwrap();
        return;
    }
    assert!(crate::sandbox());
    let dev = timeout_index(1, 2, false, 2_147_483_647);
    let old = dev.prepare_backup(None, 900).unwrap();
    let records = Originals::from([(dev.id.clone(), old.clone())]);
    persist(&records).unwrap();
    let stem = format!("power-skipped-{}-{}", dev.id, dev.raw);
    let fail = crate::dir().join(format!("mock-fail-save-{stem}"));
    std::fs::create_dir(&fail).unwrap();
    assert!(persist(&Originals::new()).is_err());
    assert_eq!(read_originals(&History::default()).unwrap(), records);
    std::fs::remove_dir(fail).unwrap();
    let mut input = config();
    input.rules.enabled = [false; 3];
    begin_restore(1, true).unwrap();
    let mut current = timeout_index(1, 2, false, 900);
    let mut report = Report::default();
    Engine::default().run(
        &input,
        Action::Restore(1, Some(snapshot_revision(&records, 1))),
        at(9),
        std::slice::from_mut(&mut current),
        &mut report,
        || true,
    );
    assert_eq!(current.raw, 900);
    assert!(!crate::dir().join(format!("mock-{}", dev.id)).exists());
    assert!(!crate::dir().join(marker(1)).exists());
    assert_eq!(
        load_file::<Original>(&format!("{stem}.json")).unwrap(),
        Some(old)
    );
    assert!(read_originals(&History::default()).unwrap().is_empty());
}
#[test]
fn timeout_and_mode_use_their_own_supply_slots() {
    let c = config();
    let mut d = screen("x", 0);
    d.kind = Kind::Timeout(0, false);
    assert_eq!(d.target(&c.rules, true, false), Some(120));
    d.kind = Kind::Timeout(1, true);
    assert_eq!(d.target(&c.rules, false, true), Some(1800));
    d.kind = Kind::Timeout(2, true);
    assert_eq!(d.format(0), "系统自适应");
    d.kind = Kind::Mode(false);
    assert_eq!(d.target(&c.rules, true, false), Some(0));
    d.kind = Kind::Mode(true);
    assert_eq!(d.target(&c.rules, false, true), Some(2));
}
#[test]
fn editing_sleep_does_not_release_a_manual_screen_timeout() {
    let mut c = config();
    let mut d = [screen("timeout-screen", 300), screen("timeout-sleep", 300)];
    d[0].kind = Kind::Timeout(0, true);
    d[1].kind = Kind::Timeout(1, true);
    for x in &mut d {
        x.max = u32::MAX;
    }
    let mut rig = TestRig::default();
    rig.step(&c, &mut d, 8, Some(true), Action::Update);
    d[0].raw = 120;
    rig.step(&c, &mut d, 9, Some(true), Action::Update);
    c.rules.seconds[1][0] = 2400;
    rig.step(&c, &mut d, 10, Some(true), Action::Update);
    assert_eq!(d.each_ref().map(|x| x.raw), [120, 2400]);
    rig.step(&c, &mut d, 11, Some(true), Action::Resume);
    assert_eq!(d[0].raw, 600);
}
#[test]
fn saving_one_tab_does_not_commit_other_drafts() {
    let mut saved = Rules::default();
    let mut draft = saved.clone();
    draft.modes[0] = Mode::Efficiency;
    draft.brightness[0] = 34;
    saved.copy_group(&draft, 0);
    assert_eq!(saved.brightness[0], 34);
    assert_eq!(saved.modes[0], Mode::Performance);
    assert!(draft.changed(&saved, 2));
}

#[test]
fn solar_refresh_preserves_override_until_recalculated_boundary() {
    let mut c = config();
    c.rules.plans[0].mode = 2;
    // Keep virtual noon independent of the test machine's time zone.
    let noon = at(12);
    let lon = noon.offset().seconds() as f64 / 240.;
    c.pos = Some([30., lon]);
    let mut rig = TestRig::default();
    let mut d = [screen("a", 70)];
    rig.step(&c, &mut d, 10, Some(true), Action::Update);
    assert_eq!(d[0].raw, 80);
    d[0].raw = 51;
    let initial = rig.step(&c, &mut d, 11, Some(true), Action::Update);
    let previous = rig.engine.history.seen["a"].previous;
    rig.engine = Engine {
        history: serde_json::from_slice(&serde_json::to_vec(&rig.engine.history).unwrap()).unwrap(),
        ..Default::default()
    };
    c.pos = Some([30., lon + 0.01]);
    let refreshed = rig.step(&c, &mut d, 12, Some(true), Action::Update);
    assert_ne!(rig.engine.history.seen["a"].previous, previous);
    assert_ne!(initial.next[0], refreshed.next[0]);
    assert_eq!(d[0].raw, 51);
    assert!(rig.engine.history.seen["a"].held);
    rig.step(&c, &mut d, 23, Some(true), Action::Update);
    assert_eq!(d[0].raw, 40);
}

#[test]
fn reconnect_distinguishes_power_on_defaults_from_explicit_overrides() {
    let c = config();
    let mut rig = TestRig::default();
    let mut d = [screen("screen-a", 70), screen("screen-b", 55)];
    rig.step(&c, &mut d, 8, Some(true), Action::Update);
    d[1].raw = 44;
    rig.step(&c, &mut d, 9, Some(true), Action::Scan);
    rig.step(&c, &mut [], 10, Some(true), Action::Scan);
    for dev in &mut d {
        dev.raw = 70
    }
    rig.step(&c, &mut d, 11, Some(true), Action::Scan);
    assert_eq!(d.each_ref().map(|v| v.raw), [80, 44]);
    assert!(!rig.engine.history.seen["screen-a"].held);
    assert!(rig.engine.history.seen["screen-b"].held);
    rig.step(&c, &mut [], 12, Some(true), Action::Scan);
    rig.step(&c, &mut d, 20, Some(true), Action::Scan);
    assert_eq!(d.each_ref().map(|v| v.raw), [40, 40]);
}

#[test]
fn historical_displays_allow_new_screens_and_disabling_at_capacity() {
    let mut rules = config().rules;
    rules.unified = false;
    let online = [
        ("screen-in".to_owned(), "internal".to_owned()),
        ("screen-out".to_owned(), "external".to_owned()),
    ];
    for i in 0..16 {
        rules.screens.insert(format!("old-{i}"), [25; 4]);
    }
    rules.include_connected(&online).unwrap();
    assert!(rules.valid());
    assert_eq!(rules.screens.len(), 18);
    assert_eq!(rules.screens["old-0"], [25; 4]);
    rules.screens = (0..MAX_SAVED_SCREENS)
        .map(|i| (format!("old-{i}"), [25; 4]))
        .collect();
    let before = rules.clone();
    assert!(rules.include_connected(&online).is_err());
    assert_eq!(rules, before);
    rules.enabled[0] = false;
    rules.include_connected(&online).unwrap();
    assert!(rules.valid());
    assert_eq!(rules.screens, before.screens);
}

#[test]
fn timeout_restore_must_log_intent_before_changing_an_index() {
    let mut c = config();
    let mut d = screen("timeout-0", 900);
    d.kind = Kind::Timeout(0, true);
    d.max = u32::MAX;
    let mut rig = TestRig::default();
    rig.step(
        &c,
        std::slice::from_mut(&mut d),
        8,
        Some(true),
        Action::Update,
    );
    assert_eq!(d.raw, 600);
    rig.originals.get_mut("timeout-0").unwrap().applied = true;
    c.rules.enabled[1] = false;
    let mut report = Report {
        ac: Some(true),
        ..Default::default()
    };
    rig.engine.apply(
        &c,
        Action::Restore(1, None),
        at(9),
        std::slice::from_mut(&mut d),
        &mut report,
        &mut rig.originals,
        &|| true,
        &|dev| Ok(dev.raw),
        |records| {
            if !records["timeout-0"].applied {
                anyhow::bail!("storage failure")
            }
            Ok(())
        },
    );
    assert_eq!(d.raw, 600);
    assert!(report.faults[1] && rig.originals.contains_key("timeout-0"));
    let legacy: Original =
        serde_json::from_str(r#"{"group":1,"label":"AC","raw":900,"display":"15 min"}"#).unwrap();
    assert!(!legacy.applied);
}

#[test]
fn snapshot_values_must_match_the_preview_and_current_device() {
    let mut rig = TestRig::default();
    let mut devices = [screen("screen-a", 70)];
    let mut c = config();
    let preview = rig.step(&c, &mut devices, 8, Some(true), Action::Update);
    let version = preview.revision[0];
    let mut old = rig.originals["screen-a"].clone();
    assert!(old.valid("screen-a"));
    old.raw = 10;
    assert!(!old.valid("screen-a"));
    old.range = None;
    assert!(!devices[0].compatible(&old)); // legacy records still require a matching readout
    old.raw = 70;
    assert!(devices[0].compatible(&old));
    old.group = 2;
    old.raw = 1;
    old.display = "平衡".into();
    assert!(old.valid("mode-true"));
    old.raw = 2;
    assert!(!old.valid("mode-true"));
    old.group = 1;
    old.raw = 900;
    old.display = "15 分钟".into();
    let key = format!("timeout-{:032x}-2-true", 0);
    assert!(old.valid(&key));
    old.raw = 0;
    assert!(!old.valid(&key));
    old.display = "系统自适应".into();
    assert!(old.valid(&key));
    devices[0].max = 200;
    c.rules.enabled[0] = false;
    let report = rig.step(&c, &mut devices, 9, Some(true), Action::Restore(0, None));
    assert!(report.faults[0]);
    assert_eq!(devices[0].raw, 80);
    assert!(rig.originals.contains_key("screen-a"));
    rig.originals.get_mut("screen-a").unwrap().raw = 20;
    assert_ne!(version, snapshot_revision(&rig.originals, 0));
}

#[test]
fn removing_a_display_forgets_its_hold_but_keeps_its_backup() {
    let mut c = config();
    c.rules.unified = false;
    c.rules.screens.insert("screen-a".into(), [63; 4]);
    let mut devices = [screen("screen-a", 70)];
    let mut rig = TestRig::default();
    rig.step(&c, &mut devices, 8, Some(true), Action::Scan);
    devices[0].raw = 43;
    rig.step(&c, &mut devices, 9, Some(true), Action::Scan);
    rig.step(&c, &mut [], 10, Some(true), Action::Scan);
    assert!(rig.engine.history.seen["screen-a"].offline);
    c.rules.screens.clear();
    rig.step(&c, &mut [], 11, Some(true), Action::Update);
    assert!(rig.engine.history.seen.is_empty());
    devices[0].raw = 52;
    rig.step(&c, &mut devices, 12, Some(true), Action::Scan);
    c.rules.screens.insert("screen-a".into(), [63; 4]);
    rig.step(&c, &mut devices, 13, Some(true), Action::Update);
    assert_eq!(devices[0].raw, 63);
    assert_eq!(rig.originals["screen-a"].raw, 70);
}

#[test]
fn unreadable_and_uncertain_devices_are_not_disconnected() {
    for incomplete in [false, true] {
        let c = config();
        let mut devices = [screen("screen-a", 70)];
        let mut rig = TestRig::default();
        rig.step(&c, &mut devices, 8, Some(true), Action::Scan);
        let mut r = Report {
            ac: Some(true),
            incomplete,
            ..Default::default()
        };
        if !incomplete {
            r.unreadable.insert("screen-a".into());
        }
        assert!(!r.offline("screen-a"));
        rig.engine.apply(
            &c,
            Action::Scan,
            at(9),
            &mut [],
            &mut r,
            &mut rig.originals,
            &|| true,
            &|dev| Ok(dev.raw),
            |_| Ok(()),
        );
        assert!(!rig.engine.history.seen["screen-a"].offline);
        devices[0].raw = 52;
        rig.step(&c, &mut devices, 10, Some(true), Action::Scan);
        assert!(rig.engine.history.seen["screen-a"].held);
        assert_eq!(devices[0].raw, 52);
    }
}

#[test]
fn quiet_checks_leave_durable_history_unchanged_until_a_real_event() {
    let c = config();
    let mut devices = [screen("screen-a", 70)];
    let mut rig = TestRig::default();
    rig.step(&c, &mut devices, 8, Some(true), Action::Scan);
    let before = rig.engine.history.clone();
    for h in 9..13 {
        rig.step(&c, &mut devices, h, Some(true), Action::Update);
        assert_eq!(rig.engine.history, before);
    }
    devices[0].raw = 55;
    rig.step(&c, &mut devices, 14, Some(true), Action::Update);
    let manual = rig.engine.history.clone();
    assert_eq!(
        manual.seen["screen-a"].since,
        Some(at(14).timestamp().as_second())
    );
    rig.step(&c, &mut devices, 15, Some(true), Action::Update);
    assert_eq!(rig.engine.history, manual);
    rig.step(&c, &mut devices, 19, Some(true), Action::Update);
    assert_eq!(devices[0].raw, 40);
    assert!(!rig.engine.history.seen["screen-a"].held);
}

#[test]
fn notification_releases_hold_even_when_worker_loses_supply() {
    for (notified, expected) in [(true, 51), (false, 63)] {
        let mut c = config();
        c.rules.brightness = [63; 4];
        let mut rig = TestRig::default();
        let mut d = [screen("screen-in", 70)];
        rig.step(&c, &mut d, 8, Some(true), Action::Scan);
        d[0].raw = 51;
        rig.step(&c, &mut d, 9, Some(true), Action::Scan);
        assert!(rig.engine.history.seen["screen-in"].held);
        rig.step(&c, &mut d, 10, None, Action::refresh(false, Some(notified)));
        assert_eq!(d[0].raw, 51);
        rig.step(
            &c,
            &mut d,
            11,
            Some(true),
            Action::refresh(false, Some(true)),
        );
        assert_eq!(d[0].raw, expected);
        assert_eq!(rig.engine.history.seen["screen-in"].held, notified);
    }
}

#[test]
fn supply_round_trip_survives_a_coalesced_refresh_but_duplicates_do_not_cancel_holds() {
    let c = config();
    let mut rig = TestRig::default();
    let mut d = [screen("screen-a", 70)];
    rig.step(&c, &mut d, 8, Some(true), Action::Scan);
    d[0].raw = 51;
    rig.step(&c, &mut d, 9, Some(true), Action::Scan);
    let mut same = Action::refresh(false, Some(true));
    same.merge_refresh(Action::refresh(false, Some(true)));
    rig.step(&c, &mut d, 10, Some(true), same);
    assert_eq!(d[0].raw, 51);
    let mut event = Action::Update;
    event.merge_refresh(Action::refresh(false, Some(false)));
    event.merge_refresh(Action::refresh(true, None));
    assert!(event.reads(0) && event.crossed_supply(Some(true)));
    event.merge_refresh(Action::refresh(false, Some(true)));
    rig.step(&c, &mut d, 11, Some(true), event);
    assert_eq!(d[0].raw, 80);
    assert!(!rig.engine.history.seen["screen-a"].held);
}

#[test]
fn unified_mode_only_forgets_explicitly_removed_devices() {
    let mut c = config();
    c.rules.unified = false;
    c.rules.brightness = [63; 4];
    for id in ["a", "b"] {
        c.rules.screens.insert(id.to_owned(), [63; 4]);
    }
    let mut rig = TestRig::default();
    let mut d = [screen("a", 70), screen("b", 55)];
    rig.step(&c, &mut d, 8, Some(true), Action::Scan);
    d[0].raw = 43;
    d[1].raw = 49;
    rig.step(&c, &mut d, 9, Some(true), Action::Scan);
    rig.step(&c, &mut [], 10, Some(true), Action::Scan);
    c.rules.unified = true;
    c.rules.screens.remove("a");
    rig.step(&c, &mut [], 11, Some(true), Action::Update);
    d[0].raw = 70;
    d[1].raw = 55;
    rig.step(&c, &mut d, 12, Some(true), Action::Scan);
    assert_eq!([d[0].raw, d[1].raw], [63, 49]);
    assert_eq!(rig.originals["a"].raw, 70);
    assert!(rig.engine.history.seen["b"].held);
}

#[test]
fn restart_distinguishes_removed_profiles_from_unified_only_displays() {
    let mut c = config();
    c.rules.screens.insert("a".into(), c.rules.brightness);
    let mut rig = TestRig::default();
    let mut devices = [screen("a", 70), screen("b", 65)];
    rig.step(&c, &mut devices, 8, Some(true), Action::Scan);
    devices[0].raw = 43;
    devices[1].raw = 51;
    rig.step(&c, &mut devices, 9, Some(true), Action::Scan);
    rig.step(&c, &mut [], 10, Some(true), Action::Scan);
    let stale = serde_json::to_vec(&rig.engine.history).unwrap();
    c.rules.screens.clear();
    rig.engine = Engine {
        history: serde_json::from_slice(&stale).unwrap(),
        ..Default::default()
    };
    devices[0].raw = 70;
    devices[1].raw = 65;
    rig.step(&c, &mut devices, 11, Some(true), Action::Update);
    assert_eq!(devices.each_ref().map(|d| d.raw), [80, 51]);
    assert!(!rig.engine.history.seen["a"].held);
    assert!(rig.engine.history.seen["b"].held);
    assert_eq!(rig.originals.len(), 2);
}

#[test]
fn discovery_must_have_run_before_a_screen_can_be_forgotten() {
    let unknown = Report::default();
    assert!(!unknown.offline("screen-out"));
    let mut scanned = Report {
        screens_scanned: true,
        ..Default::default()
    };
    scanned.update_discovery(&unknown);
    assert!(scanned.offline("screen-out"));
    assert_ne!(scanned.discovery, unknown.discovery);
    scanned.incomplete = true;
    assert!(!scanned.offline("screen-out"));
}

#[test]
fn first_split_preserves_only_unchanged_live_targets() {
    let mut c = config();
    c.rules.brightness = [63; 4];
    let mut rig = TestRig::default();
    let mut devices = [screen("a", 70), screen("b", 65)];
    rig.step(&c, &mut devices, 8, Some(true), Action::Scan);
    devices[0].raw = 51;
    devices[1].raw = 43;
    rig.step(&c, &mut devices, 9, Some(true), Action::Scan);
    let old = c.rules.clone();
    c.rules.unified = false;
    c.rules.screens.insert("a".into(), [63; 4]);
    c.rules.screens.insert("b".into(), [33; 4]);
    c.versions = c.versions.updated(&old, &c.rules).unwrap();
    rig.step(&c, &mut devices, 10, Some(true), Action::Update);
    rig.step(&c, &mut devices, 11, Some(true), Action::Scan);
    assert_eq!(devices.each_ref().map(|d| d.raw), [51, 33]);
    assert!(rig.engine.history.seen["a"].held);
    assert!(!rig.engine.history.seen["b"].held);
    assert_eq!(
        rig.engine.history.seen["a"].profile_revision,
        c.versions.revision("a")
    );
}

#[test]
fn new_profile_rejects_stale_hold_without_disturbing_other_screens() {
    let mut c = config();
    c.rules.unified = false;
    for key in ["a", "b"] {
        c.rules.screens.insert(key.to_owned(), [63; 4]);
    }
    c.versions = c.versions.updated(&Rules::default(), &c.rules).unwrap();
    let mut rig = TestRig::default();
    let mut devices = [screen("a", 70), screen("b", 65)];
    rig.step(&c, &mut devices, 8, Some(true), Action::Scan);
    devices[0].raw = 43;
    devices[1].raw = 51;
    rig.step(&c, &mut devices, 9, Some(true), Action::Scan);
    rig.step(&c, &mut [], 10, Some(true), Action::Scan);
    let mut removed = c.rules.clone();
    removed.screens.remove("a");
    let versions = c.versions.updated(&c.rules, &removed).unwrap();
    let readded = versions.updated(&removed, &c.rules).unwrap();
    assert_ne!(readded.revision("a"), c.versions.revision("a"));
    assert_eq!(readded.revision("b"), c.versions.revision("b"));
    c.versions = toml::from_str(&toml::to_string(&readded).unwrap()).unwrap();
    rig.engine.last = None;
    devices[0].raw = 52;
    devices[1].raw = 65;
    rig.step(&c, &mut devices, 11, Some(true), Action::Update);
    assert_eq!(devices.each_ref().map(|d| d.raw), [63, 51]);
    assert!(!rig.engine.history.seen["a"].held);
    assert!(rig.engine.history.seen["b"].held);
    assert_eq!(rig.originals.len(), 2);
}

#[test]
fn screen_versions_validate_and_group_revisions_drop_stale_holds() {
    let partial: ScreenVersions = toml::from_str("serial = 2\n").unwrap();
    assert_eq!(partial.serial, 2);
    assert!(partial.active.is_empty());
    assert_eq!(partial.groups, [0; 3]);

    let mut rules = Rules::default();
    rules.screens.insert("a".into(), [63; 4]);
    let bad_serial: ScreenVersions = toml::from_str("serial = 1\n[active]\na = 2\n").unwrap();
    assert!(!bad_serial.valid(&rules));
    let orphan: ScreenVersions = toml::from_str("serial = 2\n[active]\nb = 2\n").unwrap();
    assert!(!orphan.valid(&rules));

    let mut c = config();
    c.rules.unified = true;
    c.rules.brightness = [63; 4];
    c.versions = c.versions.updated(&Rules::default(), &c.rules).unwrap();
    assert!(c.versions.valid(&c.rules));

    let mut rig = TestRig::default();
    let mut devices = [screen("a", 70), screen("mode-true", 1)];
    devices[1].kind = Kind::Mode(true);
    devices[1].max = 2;
    rig.step(&c, &mut devices, 8, Some(true), Action::Update);
    devices[0].raw = 43;
    devices[1].raw = 0;
    rig.step(&c, &mut devices, 9, Some(true), Action::Update);
    assert!(rig.engine.history.seen["a"].held);
    assert!(rig.engine.history.seen["mode-true"].held);
    let stale = serde_json::to_vec(&rig.engine.history).unwrap();

    let mut disabled = c.rules.clone();
    disabled.enabled[0] = false;
    let v_disabled = c.versions.updated(&c.rules, &disabled).unwrap();
    c.versions = v_disabled.updated(&disabled, &c.rules).unwrap();
    assert_ne!(c.versions.group_revision(0), 1);
    assert_eq!(c.versions.group_revision(2), 1);

    rig.engine = Engine {
        history: serde_json::from_slice(&stale).unwrap(),
        ..Default::default()
    };
    devices[0].raw = 43;
    devices[1].raw = 0;
    rig.step(&c, &mut devices, 10, Some(true), Action::Update);
    assert_eq!(devices[0].raw, 63);
    assert!(!rig.engine.history.seen["a"].held);
    assert_eq!(devices[1].raw, 0);
    assert!(rig.engine.history.seen["mode-true"].held);
}

#[test]
fn restore_checks_reread_conflicts_and_failures() {
    use std::cell::Cell;
    let mut c = config();
    let mut rig = TestRig::default();
    let mut devices = [screen("a", 70), screen("b", 65)];
    rig.step(&c, &mut devices, 8, Some(true), Action::Update);
    assert_eq!(devices.each_ref().map(|d| d.raw), [80, 80]);
    c.rules.enabled[0] = false;

    let mut report = Report {
        ac: Some(true),
        screens_scanned: true,
        ..Default::default()
    };
    rig.engine.apply(
        &c,
        Action::Restore(0, None),
        at(9),
        &mut devices,
        &mut report,
        &mut rig.originals,
        &|| true,
        &|d| Ok(if d.id == "a" { 52 } else { d.raw }),
        |_| Ok(()),
    );
    assert!(report.faults[0]);
    assert!(report.status[0].iter().any(|s| s.contains("数值已变化")));
    assert_eq!(devices.each_ref().map(|d| d.raw), [80, 65]);
    assert!(rig.originals.contains_key("a") && !rig.originals.contains_key("b"));

    let calls = Cell::new(0u32);
    let mut report = Report {
        ac: Some(true),
        screens_scanned: true,
        ..Default::default()
    };
    rig.engine.apply(
        &c,
        Action::Restore(0, None),
        at(10),
        &mut devices[..1],
        &mut report,
        &mut rig.originals,
        &|| true,
        &|d| {
            let n = calls.get();
            calls.set(n + 1);
            Ok(if n == 0 { d.raw } else { 52 })
        },
        |_| Ok(()),
    );
    assert!(report.faults[0]);
    assert!(report.status[0].iter().any(|s| s.contains("数值已变化")));
    assert!(rig.originals.contains_key("a"));

    devices[0].raw = 52;
    let mut report = Report {
        ac: Some(true),
        screens_scanned: true,
        ..Default::default()
    };
    rig.engine.apply(
        &c,
        Action::Restore(0, None),
        at(11),
        &mut devices[..1],
        &mut report,
        &mut rig.originals,
        &|| true,
        &|_| anyhow::bail!("ddc read failed"),
        |_| Ok(()),
    );
    assert!(report.faults[0]);
    assert!(report.status[0].iter().any(|s| s.contains("无法核验设置")));
    assert!(rig.originals.contains_key("a"));
}

#[test]
fn upgrading_timeout_metadata_preserves_unrelated_holds() {
    let mut c = config();
    c.rules.brightness = [63; 4];
    c.rules.seconds[0] = [600; 4];
    let mut rig = TestRig::default();
    let mut d = [screen("screen-a", 70), screen("timeout-0", 900)];
    d[1].kind = Kind::Timeout(0, true);
    d[1].max = u32::MAX;
    rig.step(&c, &mut d, 8, Some(true), Action::Scan);
    d[0].raw = 51;
    d[1].raw = 720;
    rig.step(&c, &mut d, 9, Some(true), Action::Scan);
    // The checkpoint was upgraded but state.json could not be replaced.
    let mut legacy = rig.engine.history.clone();
    legacy.supply_epoch = 0;
    for seen in legacy.seen.values_mut() {
        seen.supply_epoch = 0;
    }
    rig.engine = Engine {
        history: legacy.clone(),
        ..Default::default()
    };
    rig.step(&c, &mut d, 10, Some(true), Action::Update);
    assert_eq!(d[0].raw, 51);
    assert!(rig.engine.history.seen["screen-a"].held);

    // A real round trip to battery and back must still invalidate old holds.
    rig.originals
        .get_mut("timeout-0")
        .unwrap()
        .checkpoint
        .as_mut()
        .unwrap()
        .supply_epoch = 3;
    rig.engine = Engine {
        history: legacy,
        ..Default::default()
    };
    rig.step(&c, &mut d, 11, Some(true), Action::Update);
    assert_eq!(d[0].raw, 63);
}

#[test]
fn legacy_checkpoint_waits_for_first_supply_read_even_during_brightness_restore() {
    let mut results = Vec::new();
    for (unknown, restore) in [(false, false), (true, false), (true, true)] {
        let mut c = config();
        c.rules.enabled = [false, true, false];
        c.rules.seconds[0] = [300; 4];
        c.versions = c.versions.updated(&Rules::default(), &c.rules).unwrap();
        let mut rig = TestRig::default();
        let mut d = [screen(
            "timeout-00000000000000000000000000000000-0-false",
            900,
        )];
        d[0].kind = Kind::Timeout(0, false);
        d[0].max = u32::MAX;
        rig.step(&c, &mut d, 8, Some(true), Action::Scan);
        let mut old = rig.engine.history.clone();
        old.supply_epoch = 0;
        for seen in old.seen.values_mut() {
            seen.supply_epoch = 0;
        }
        c.rules.seconds[0] = [300, 300, 600, 600];
        rig.step(&c, &mut d, 9, Some(false), Action::Update);
        d[0].raw = 720;
        rig.step(&c, &mut d, 10, Some(false), Action::Scan);
        let item = rig.originals.get_mut(&d[0].id).unwrap();
        assert!(!item.applied && item.intent == Some(600));
        let cp = item.checkpoint.as_mut().unwrap();
        assert!(cp.held && !cp.ac && cp.actual == 720);
        cp.supply_epoch = 0;
        rig.engine = Engine {
            history: old,
            ..Default::default()
        };
        let panel = screen("screen-in", 70);
        let original = panel.prepare_backup(None, 63).unwrap();
        rig.originals.insert(panel.id, original);
        if unknown {
            let report = rig.step(&c, &mut d, 11, None, Action::Update);
            assert_eq!(report.originals[0].len(), 1);
            assert_eq!(
                rig.originals[&d[0].id].checkpoint.as_ref().unwrap().actual,
                720
            );
            if restore {
                let [timeout] = d;
                let mut devs = [timeout, screen("screen-in", 63)];
                rig.step(
                    &c,
                    &mut devs,
                    11,
                    None,
                    Action::Restore(0, Some(report.revision[0])),
                );
                assert_eq!(devs[1].raw, 70);
                assert!(!rig.originals.contains_key("screen-in"));
                let [timeout, _] = devs;
                d = [timeout];
                assert_eq!(d[0].raw, 720);
                assert_eq!(
                    rig.originals[&d[0].id].checkpoint.as_ref().unwrap().actual,
                    720
                );
            }
        }
        rig.step(&c, &mut d, 11, Some(false), Action::Update);
        assert!(rig.engine.history.seen[&d[0].id].held);
        results.push(d[0].raw);
    }
    assert_eq!(results, [720, 720, 720]);
}

#[test]
fn legacy_timeout_wait_keeps_screen_discovery() {
    let mut results = Vec::new();
    for legacy in [false, true] {
        let mut c = config();
        c.rules.enabled = [true, true, false];
        c.rules.brightness = [63; 4];
        c.rules.seconds[0] = [600; 4];
        let mut rig = TestRig::default();
        let mut d = [
            screen("timeout-00000000000000000000000000000000-0-true", 900),
            screen("screen-out", 70),
        ];
        d[0].kind = Kind::Timeout(0, true);
        d[0].max = u32::MAX;
        rig.step(&c, &mut d, 8, Some(true), Action::Scan);
        d[0].raw = 720;
        d[1].raw = 51;
        rig.step(&c, &mut d, 9, Some(true), Action::Scan);
        assert!(rig.engine.history.seen["screen-out"].held);
        let o = rig.originals.get_mut(&d[0].id).unwrap();
        assert!(!o.applied && o.intent == Some(600) && o.checkpoint.as_ref().unwrap().held);
        if legacy {
            o.checkpoint.as_mut().unwrap().supply_epoch = 0;
            rig.engine.history.supply_epoch = 0;
            for s in rig.engine.history.seen.values_mut() {
                s.supply_epoch = 0;
            }
        }
        rig.engine.last = None;
        let r = rig.step(&c, &mut d[..1], 10, None, Action::Scan);

        assert!(rig.engine.history.seen["screen-out"].offline);
        assert!(r.next[0].is_some() && r.next[1].is_some());
        d[1].raw = 70;
        rig.step(&c, &mut d, 11, Some(true), Action::Scan);

        results.push(d[1].raw);
    }
    assert_eq!(results, [51, 51]);
}

#[test]
fn consumed_startup_sample_cannot_override_a_later_checkpoint() {
    let mut c = config();
    c.rules.seconds[0] = [600; 4];
    let mut d = [screen("timeout-0", 900)];
    d[0].kind = Kind::Timeout(0, false);
    d[0].max = u32::MAX;
    let mut rig = TestRig::default();
    rig.engine.defer_observation(Action::Update, Some(true));
    let stale = rig.engine.history.clone();
    rig.step(&c, &mut d, 8, Some(true), Action::Scan);
    rig.step(&c, &mut d, 9, Some(false), Action::Update);
    d[0].raw = 720;
    rig.step(&c, &mut d, 10, Some(false), Action::Scan);
    let originals = rig.originals.clone();
    for (blocked, switched) in [(false, false), (true, false), (true, true)] {
        rig.originals = originals.clone();
        rig.engine = Engine {
            history: stale.clone(),
            ..Default::default()
        };
        if blocked {
            rig.engine.defer_observation(Action::Scan, Some(false));
            let first = serde_json::to_vec(&rig.engine.history).unwrap();
            for _ in 0..8 {
                rig.engine.defer_observation(Action::Update, Some(false));
                assert_eq!(serde_json::to_vec(&rig.engine.history).unwrap(), first);
            }
            if switched {
                rig.engine.defer_observation(Action::Scan, Some(true));
                rig.engine.defer_observation(Action::Scan, Some(false));
            }
            // Another restart before the guard becomes readable.
            rig.engine = Engine {
                history: serde_json::from_slice(&serde_json::to_vec(&rig.engine.history).unwrap())
                    .unwrap(),
                ..Default::default()
            };
        }
        rig.step(&c, &mut d, 11, Some(false), Action::Update);
        assert_eq!(d[0].raw, if switched { 600 } else { 720 });
        assert_eq!(rig.engine.history.seen[&d[0].id].held, !switched);
    }
}

#[test]
fn checkpoint_order_survives_backup_and_runtime_failures() {
    let mut c = config();
    c.rules.seconds[0] = [600; 4];
    for (epoch, pending, interrupted, expected) in [
        (1, false, false, 720),
        (2, true, false, 720),
        (3, true, false, 600),
        (4, true, false, 600),
        (1, false, true, 600),
    ] {
        let mut rig = TestRig::default();
        let mut d = [screen("timeout-0", 900)];
        d[0].kind = Kind::Timeout(0, true);
        d[0].max = u32::MAX;
        rig.engine.history.supply_epoch = 3;
        rig.step(&c, &mut d, 8, Some(true), Action::Scan);
        d[0].raw = 720;
        rig.step(&c, &mut d, 9, Some(true), Action::Scan);
        rig.engine = Engine::default();
        rig.engine.history.ac = Some(false);
        rig.engine.history.supply_epoch = epoch;
        rig.engine.history.reset_pending = pending;
        rig.engine.defer_observation(Action::Scan, Some(true));
        if interrupted {
            rig.engine
                .defer_observation(Action::refresh(false, Some(false)), None);
        }
        // A second restart while the guard is locked must not lose live samples.
        rig.engine.history =
            serde_json::from_slice(&serde_json::to_vec(&rig.engine.history).unwrap()).unwrap();
        rig.step(&c, &mut d, 10, Some(true), Action::Scan);
        assert_eq!(d[0].raw, expected);
        assert_eq!(rig.engine.history.seen["timeout-0"].held, expected == 720);
    }
}

#[test]
fn obsolete_legacy_timeout_does_not_clear_brightness() {
    let mut c = config();
    c.rules.brightness = [63; 4];
    c.rules.seconds[0] = [600; 4];
    let mut rig = TestRig::default();
    let mut d = [screen("screen-a", 70), screen("timeout-0", 900)];
    d[1].kind = Kind::Timeout(0, true);
    d[1].max = u32::MAX;
    rig.step(&c, &mut d, 8, Some(true), Action::Scan);
    d[1].raw = 720;
    rig.step(&c, &mut d, 9, Some(true), Action::Scan);
    let mut old = rig.originals["timeout-0"].clone();
    old.checkpoint.as_mut().unwrap().supply_epoch = 0;
    c.rules.seconds[0] = [900; 4];
    // The old host never succeeded in applying or observing the new timeout.
    rig.step(&c, &mut d[..1], 10, Some(false), Action::Scan);
    d[0].raw = 51;
    rig.step(&c, &mut d[..1], 11, Some(false), Action::Scan);
    rig.engine.last = None;
    rig.engine.history.supply_epoch = 0;
    rig.originals.insert("timeout-0".into(), old);
    rig.step(&c, &mut d, 12, Some(false), Action::Update);
    assert_eq!(d.each_ref().map(|v| v.raw), [51, 900]);
    assert!(rig.engine.history.seen["screen-a"].held);
}

#[test]
fn unversioned_checkpoint_needs_evidence_of_a_newer_write() {
    for (applied, expected) in [(false, 720), (true, 600)] {
        let mut c = config();
        c.rules.seconds[0] = [600; 4];
        let mut rig = TestRig::default();
        let mut d = [screen("timeout-0", 900)];
        d[0].kind = Kind::Timeout(0, false);
        d[0].max = u32::MAX;
        rig.step(&c, &mut d, 8, Some(false), Action::Scan);
        d[0].raw = 720;
        rig.step(&c, &mut d, 9, Some(false), Action::Scan);
        let original = rig.originals.get_mut("timeout-0").unwrap();
        original.checkpoint.as_mut().unwrap().supply_epoch = 0;
        original.applied = applied;
        if applied {
            original.intent = None;
        }
        rig.engine = Engine::default();
        rig.engine.history.ac = Some(true);
        rig.step(&c, &mut d, 10, Some(false), Action::Update);
        assert_eq!(d[0].raw, expected);
        assert_eq!(rig.engine.history.seen["timeout-0"].held, !applied);
    }
}

#[test]
fn checkpoint_respects_group_revision_across_failed_state_saves() {
    let mut c = config();
    c.rules.enabled = [false, true, false];
    c.rules.seconds[0] = [600; 4];
    c.versions = c.versions.updated(&Rules::default(), &c.rules).unwrap();
    assert_eq!(c.versions.group_revision(1), 1);

    let mut rig = TestRig::default();
    let mut dev = screen("timeout-00000000000000000000000000000000-0-true", 900);
    dev.kind = Kind::Timeout(0, true);
    dev.max = u32::MAX;
    let mut d = [dev];
    // Simulate a state.json that failed to save before enabling group 1.
    let stale_state = serde_json::to_vec(&rig.engine.history).unwrap();
    rig.step(&c, &mut d, 8, Some(true), Action::Update);
    assert_eq!(d[0].raw, 600);
    // Keep activation pending and record a manual edit into originals.checkpoint.
    d[0].raw = 720;
    rig.step(&c, &mut d, 9, Some(true), Action::Scan);
    assert_eq!(
        rig.originals[&d[0].id]
            .checkpoint
            .as_ref()
            .map(|s| (s.actual, s.held, s.group_revision)),
        Some((720, true, 1))
    );
    let saved_originals = serde_json::to_vec(&rig.originals).unwrap();

    rig.engine = Engine::default();
    rig.engine.history.ac = Some(false);
    rig.step(&c, &mut d, 10, None, Action::Update);
    assert!(rig.originals[&d[0].id].checkpoint.is_some());
    assert!(rig.engine.history.seen[&d[0].id].held);
    rig.step(&c, &mut d, 10, Some(true), Action::Update);
    assert_eq!(d[0].raw, 720);
    assert!(rig.engine.history.seen[&d[0].id].held);

    // The runtime file predates the last switch. The checkpoint is newer.
    for (action, expected) in [
        (Action::Update, 720),
        (Action::refresh(false, Some(false)), 600),
    ] {
        rig.originals = serde_json::from_slice(&saved_originals).unwrap();
        rig.engine = Engine::default();
        rig.engine.history.ac = Some(false);
        d[0].raw = 720;
        rig.step(&c, &mut d, 10, Some(true), action);
        assert_eq!(d[0].raw, expected);
    }
    d[0].raw = 720;

    // Case 1: Restart with stale state.json (group_revisions[1] == 0) under the
    // same active group revision (1). The matching checkpoint must survive.
    rig.originals = serde_json::from_slice(&saved_originals).unwrap();
    rig.engine = Engine {
        history: serde_json::from_slice(&stale_state).unwrap(),
        ..Default::default()
    };
    rig.step(&c, &mut d, 10, Some(true), Action::Update);
    assert_eq!(d[0].raw, 720);
    assert!(rig.engine.history.seen[&d[0].id].held);

    // Case 2: Supply changed across restart (AC -> DC). Checkpoint must not apply.
    let mut dc_stale = rig.engine.history.clone();
    dc_stale.group_revisions[1] = 0;
    rig.originals = serde_json::from_slice(&saved_originals).unwrap();
    rig.engine = Engine {
        history: dc_stale,
        ..Default::default()
    };
    rig.step(&c, &mut d, 10, Some(false), Action::Update);
    assert_eq!(d[0].raw, 600);
    assert!(!rig.engine.history.seen[&d[0].id].held);

    // Case 3: Group 1 was disabled and re-enabled (group_revision 1 -> 2 -> 3)
    // while state.json stayed stale. The old checkpoint (rev 1) must be dropped.
    let mut disabled = c.rules.clone();
    disabled.enabled[1] = false;
    let v_off = c.versions.updated(&c.rules, &disabled).unwrap();
    c.versions = v_off.updated(&disabled, &c.rules).unwrap();
    assert_eq!(c.versions.group_revision(1), 3);
    d[0].raw = 720;
    rig.originals = serde_json::from_slice(&saved_originals).unwrap();
    rig.engine = Engine {
        history: serde_json::from_slice(&stale_state).unwrap(),
        ..Default::default()
    };
    rig.step(&c, &mut d, 10, Some(true), Action::Update);
    assert_eq!(d[0].raw, 600);
    assert!(!rig.engine.history.seen[&d[0].id].held);
}

#[test]
fn ordinary_discovery_versions_membership_and_readability_without_poll_churn() {
    let mut prev = Report::default();
    prev.screens.push(("a".into(), "One".into()));
    prev.screens.push(("b".into(), "Two".into()));
    let mut now = prev.clone();
    now.screens.reverse();
    now.update_discovery(&prev);
    assert_eq!(now.discovery, 0);
    now.screens[0].0 = "c".into();
    now.update_discovery(&prev);
    assert_eq!(now.discovery, 1);
    prev = now.clone();
    now.unreadable.insert("d".into());
    now.update_discovery(&prev);
    assert_eq!(now.discovery, 2);
    prev = now.clone();
    now.incomplete = true;
    now.update_discovery(&prev);
    assert_eq!(now.discovery, 3);
    prev = now.clone();
    now.update_discovery(&prev);
    assert_eq!(now.discovery, 3);
}

#[test]
fn pending_checkpoint_supersedes_stale_runtime_until_the_next_boundary() {
    let mut c = config();
    let mut rig = TestRig::default();
    let mut dev = screen("timeout-00000000000000000000000000000000-0-true", 900);
    dev.kind = Kind::Timeout(0, true);
    dev.max = u32::MAX;
    let mut d = [dev];
    c.rules.seconds[0] = [300; 4];
    rig.step(&c, &mut d, 8, Some(true), Action::Update);
    let stale = rig.engine.history.clone();
    c.rules.seconds[0] = [600; 4];
    rig.step(&c, &mut d, 9, Some(true), Action::Update);
    d[0].raw = 720;
    rig.step(&c, &mut d, 10, Some(true), Action::Scan);
    rig.originals = serde_json::from_slice(&serde_json::to_vec(&rig.originals).unwrap()).unwrap();
    rig.engine = Engine {
        history: stale,
        ..Default::default()
    };
    rig.step(&c, &mut d, 11, Some(true), Action::Update);
    assert_eq!(d[0].raw, 720);
    assert!(rig.engine.history.seen[&d[0].id].held);
    rig.step(&c, &mut d, 19, Some(true), Action::Update);
    assert_eq!(d[0].raw, 600);
}

#[test]
fn each_group_commits_once_before_writes_and_failures_stay_local() {
    use std::cell::RefCell;
    let mut rig = TestRig::default();
    let mut devices = [screen("a", 70), screen("b", 65), screen("mode-true", 1)];
    devices[2].kind = Kind::Mode(true);
    devices[2].max = 2;
    let mut report = Report {
        ac: Some(true),
        ..Default::default()
    };
    let calls = RefCell::new(Vec::new());
    rig.engine.apply(
        &config(),
        Action::Update,
        at(8),
        &mut devices,
        &mut report,
        &mut rig.originals,
        &|| true,
        &|dev| Ok(dev.raw),
        |records| {
            calls
                .borrow_mut()
                .push(records.keys().cloned().collect::<Vec<_>>());
            anyhow::ensure!(!records.contains_key("a"), "first group failed");
            Ok(())
        },
    );
    assert_eq!(calls.into_inner(), vec![vec!["a", "b"], vec!["mode-true"]]);
    assert_eq!(devices.each_ref().map(|d| d.raw), [70, 65, 2]);
    assert_eq!(report.faults, [true, false, false]);
    assert_eq!(rig.originals.len(), 1);
    assert_eq!(rig.originals["mode-true"].raw, 1);
    // Retry must capture current readings, not failed batch values.
    devices[0].raw = 55;
    rig.step(&config(), &mut devices, 9, Some(true), Action::Update);
    assert_eq!(rig.originals["a"].raw, 55);
    assert_eq!(devices.each_ref().map(|d| d.raw), [80, 80, 2]);
}

#[test]
fn cancelled_batch_cannot_write_after_saving_its_intent() {
    use std::cell::Cell;
    let current = Cell::new(true);
    let mut d = [screen("a", 62), screen("b", 60)];
    let mut r = Report {
        ac: Some(true),
        ..Default::default()
    };
    Engine::default().apply(
        &config(),
        Action::Update,
        at(8),
        &mut d,
        &mut r,
        &mut Originals::new(),
        &|| current.get(),
        &|dev| Ok(dev.raw),
        |records| {
            assert_eq!(records.len(), 2);
            current.set(false);
            Ok(())
        },
    );
    assert!(!current.get());
    assert_eq!(d.each_ref().map(|dev| dev.raw), [62, 60]);
}

#[test]
fn unchanged_inputs_share_profiles_and_pause_suppresses_only_routine_ticks() {
    let versions = ScreenVersions::default();
    let (send, rx) = mpsc::channel();
    let mut worker = Worker {
        sampling: SamplingSession::default(),
        trial_guard: Default::default(),
        activity: Arc::new(()),
        send: Some(send),
        scan_request: 0,
        done: mpsc::channel().1,
        epoch: Arc::new(AtomicU64::new(0)),
        last: None,
    };
    let mut rules = config().rules;
    for i in 0..MAX_SAVED_SCREENS {
        rules.screens.insert(format!("screen-{i}"), [65; 4]);
    }
    let request = |action, tick| Request {
        action,
        tick,
        scan: crate::diagnostics::ScanInfo::new(crate::diagnostics::ScanSource::ScanPower),
    };
    worker.update(
        &rules,
        &versions,
        None,
        false,
        request(Action::Update, true),
    );
    let first = rx.try_recv().unwrap();
    worker.update(
        &rules,
        &versions,
        None,
        false,
        request(Action::Update, false),
    );
    assert!(rx.try_recv().is_err());
    worker.update(
        &rules,
        &versions,
        None,
        false,
        request(Action::Update, true),
    );
    assert!(Arc::ptr_eq(&first.input, &rx.try_recv().unwrap().input));
    worker.update(
        &rules,
        &versions,
        None,
        true,
        request(Action::Update, false),
    );
    let paused = rx.try_recv().unwrap();
    assert!(paused.input.paused);
    for _ in 0..10 {
        worker.update(&rules, &versions, None, true, request(Action::Update, true));
    }
    assert!(rx.try_recv().is_err());
    worker.update(&rules, &versions, None, true, request(Action::Scan, false));
    assert!(Arc::ptr_eq(&paused.input, &rx.try_recv().unwrap().input));
    worker.update(
        &rules,
        &versions,
        None,
        true,
        request(Action::Restore(1, None), false),
    );
    assert!(matches!(
        rx.try_recv().unwrap().action,
        Action::Restore(1, None)
    ));
    rules.brightness[0] = 21;
    worker.update(
        &rules,
        &versions,
        None,
        false,
        request(Action::Resume, false),
    );
    let resumed = rx.try_recv().unwrap();
    assert!(!resumed.input.paused);
    assert_eq!(resumed.input.rules.brightness[0], 21);
    assert_eq!(first.input.rules.brightness[0], 80);
}

#[test]
fn timeout_temporarily_unreadable() {
    let mut results = Vec::new();
    for (missing, changed) in [(false, false), (true, false), (true, true)] {
        let mut c = config();
        c.rules.enabled = [false, true, false];
        c.rules.seconds[0] = [300; 4];
        c.versions = c.versions.updated(&Rules::default(), &c.rules).unwrap();
        let mut rig = TestRig::default();
        let mut d = [screen(
            "timeout-00000000000000000000000000000000-0-false",
            900,
        )];
        d[0].kind = Kind::Timeout(0, false);
        d[0].max = u32::MAX;
        rig.step(&c, &mut d, 8, Some(true), Action::Scan);
        let mut old = rig.engine.history.clone();
        old.supply_epoch = 0;
        for seen in old.seen.values_mut() {
            seen.supply_epoch = 0;
        }
        c.rules.seconds[0] = [300, 300, 600, 600];
        rig.step(&c, &mut d, 9, Some(false), Action::Update);
        d[0].raw = 720;
        rig.step(&c, &mut d, 10, Some(false), Action::Scan);
        let item = rig.originals.get_mut(&d[0].id).unwrap();
        assert!(!item.applied && item.intent == Some(600));
        let cp = item.checkpoint.as_mut().unwrap();
        assert!(cp.held && !cp.ac && cp.actual == 720);
        cp.supply_epoch = 0;
        rig.engine = Engine {
            history: old,
            ..Default::default()
        };
        rig.step(&c, &mut d, 11, None, Action::Update);
        if missing {
            rig.step(&c, &mut [], 11, Some(false), Action::Scan);
            assert!(
                rig.originals[&d[0].id]
                    .checkpoint
                    .as_ref()
                    .unwrap()
                    .needs_readback
            );
            if changed {
                d[0].raw = 780;
            }
        }
        rig.step(&c, &mut d, 11, Some(false), Action::Scan);

        results.push(d[0].raw);
    }
    assert_eq!(results, [720, 720, 600]);
}
#[test]
fn switch_to_individual_during_unknown_supply() {
    let mut results = Vec::new();
    for legacy in [false, true] {
        let mut c = config();
        c.rules.enabled = [true, true, false];
        c.rules.brightness = [63; 4];
        c.rules.seconds[0] = [600; 4];
        let mut rig = TestRig::default();
        let mut d = [
            screen("timeout-00000000000000000000000000000000-0-true", 900),
            screen("screen-out", 70),
        ];
        d[0].kind = Kind::Timeout(0, true);
        d[0].max = u32::MAX;
        rig.step(&c, &mut d, 8, Some(true), Action::Scan);
        d[0].raw = 720;
        d[1].raw = 51;
        rig.step(&c, &mut d, 9, Some(true), Action::Scan);
        assert!(rig.engine.history.seen["screen-out"].held);
        let o = rig.originals.get_mut(&d[0].id).unwrap();
        assert!(!o.applied && o.intent == Some(600) && o.checkpoint.as_ref().unwrap().held);
        if legacy {
            o.checkpoint.as_mut().unwrap().supply_epoch = 0;
            rig.engine.history.supply_epoch = 0;
            for s in rig.engine.history.seen.values_mut() {
                s.supply_epoch = 0;
            }
        }
        rig.engine.last = None;
        rig.step(&c, &mut d, 10, None, Action::Scan);
        let prev = c.rules.clone();
        c.rules.unified = false;
        c.rules.screens.insert("screen-out".into(), [63; 4]);
        c.versions = c.versions.updated(&prev, &c.rules).unwrap();
        rig.step(&c, &mut d, 10, None, Action::Update);

        rig.step(&c, &mut d, 11, Some(true), Action::Scan);

        results.push(d[1].raw);
    }
    assert_eq!(results, [51, 51]);
}
#[test]
fn repeated_identical_starts() {
    let mut results = Vec::new();
    for (starts, switched) in [(17, false), (18, false), (22, true)] {
        let mut rig = TestRig::default();
        let mut c = config();
        c.rules.brightness = [63; 4];
        let mut d = [screen("screen-out", 70)];
        rig.step(&c, &mut d, 8, Some(true), Action::Scan);
        d[0].raw = 51;
        rig.step(&c, &mut d, 9, Some(true), Action::Scan);
        for i in 0..starts {
            rig.engine = Engine {
                history: serde_json::from_slice(&serde_json::to_vec(&rig.engine.history).unwrap())
                    .unwrap(),
                ..Default::default()
            };
            rig.engine
                .defer_observation(Action::Update, Some(!switched || i != 1));
        }
        rig.step(&c, &mut d, 10, Some(true), Action::Scan);

        results.push(d[0].raw);
    }
    assert_eq!(results, [51, 51, 63]);
}

fn timeout_index(scheme: usize, field: usize, plug: bool, raw: u32) -> Device {
    let mut dev = screen(&format!("timeout-{scheme:032x}-{field}-{plug}"), raw);
    dev.kind = Kind::Timeout(field, plug);
    dev.label = format!(
        "{} · {}",
        if plug { "插电" } else { "电池" },
        TIMEOUTS[field]
    );
    dev.max = u32::MAX;
    dev
}
fn restart_engine(history: &History) -> Engine {
    Engine {
        history: serde_json::from_slice(&serde_json::to_vec(history).unwrap()).unwrap(),
        ..Default::default()
    }
}
#[test]
fn consistent_legacy_user_change() {
    let mut results = vec![];
    for missing in [false, true] {
        let mut rig = TestRig::default();
        let mut c = config();
        c.rules.enabled = [false, true, false];
        c.rules.seconds[0] = [600; 4];
        c.versions = c.versions.updated(&Rules::default(), &c.rules).unwrap();
        let mut d = [timeout_index(0, 0, true, 900)];
        rig.step(&c, &mut d, 8, Some(true), Action::Scan);
        d[0].raw = 720;
        rig.step(&c, &mut d, 9, Some(true), Action::Scan);
        let key = &d[0].id.clone();
        let cp = rig
            .originals
            .get_mut(key)
            .unwrap()
            .checkpoint
            .as_mut()
            .unwrap();
        cp.supply_epoch = 0;
        rig.engine.history.supply_epoch = 0;
        rig.engine.history.seen.get_mut(key).unwrap().supply_epoch = 0;
        assert!(cp.held && cp.ac && *cp == rig.engine.history.seen[key]);
        rig.engine = restart_engine(&rig.engine.history);
        if missing {
            rig.step(&c, &mut [], 10, Some(true), Action::Scan);
        }
        d[0].raw = 780;
        rig.step(&c, &mut d, 11, Some(true), Action::Scan);

        results.push(d[0].raw);
    }
    assert_eq!(results, [780, 780]);
}
#[test]
fn deferred_duplicate_samples() {
    let mut results = vec![];
    for boots in 0..=2 {
        let mut rig = TestRig::default();
        let mut c = config();
        c.rules.enabled = [false, true, false];
        c.rules.seconds[0] = [300; 4];
        c.versions = c.versions.updated(&Rules::default(), &c.rules).unwrap();
        let mut d = [timeout_index(0, 0, false, 900)];
        rig.step(&c, &mut d, 8, Some(true), Action::Scan);
        let mut stale = rig.engine.history.clone();
        stale.supply_epoch = 0;
        stale.seen.get_mut(&d[0].id).unwrap().supply_epoch = 0;
        c.rules.seconds[0] = [300, 300, 600, 600];
        rig.step(&c, &mut d, 9, Some(false), Action::Scan);
        d[0].raw = 720;
        rig.step(&c, &mut d, 10, Some(false), Action::Scan);
        let cp = rig
            .originals
            .get_mut(&d[0].id)
            .unwrap()
            .checkpoint
            .as_mut()
            .unwrap();
        assert!(cp.held && !cp.ac && cp.actual == 720);
        cp.supply_epoch = 0;
        rig.engine = restart_engine(&stale);
        for _ in 0..boots {
            rig.engine = restart_engine(&rig.engine.history);
            rig.engine.defer_observation(Action::Scan, Some(false));
        }
        rig.step(&c, &mut [], 11, Some(false), Action::Scan);
        assert_eq!(
            rig.originals[&d[0].id].checkpoint.as_ref().unwrap().actual,
            720
        );
        rig.step(&c, &mut d, 12, Some(false), Action::Scan);

        results.push(d[0].raw);
    }
    assert_eq!(results, [720, 720, 720]);
}
#[test]
fn timeout_history_fits_state_and_ipc_after_repeated_starts() {
    let mut c = config();
    c.rules.enabled = [false, true, false];
    c.rules.seconds = [[600; 4]; 3];
    c.versions = c.versions.updated(&Rules::default(), &c.rules).unwrap();
    let mut sizes = vec![];
    for starts in [0, 17] {
        let mut rig = TestRig::default();
        for _ in 0..starts {
            rig.engine = restart_engine(&rig.engine.history);
            rig.engine.defer_observation(Action::Update, Some(true));
        }
        for scheme in 1..=21 {
            let mut d = vec![];
            for ac in [true, false] {
                for field in 0..3 {
                    d.push(timeout_index(scheme, field, ac, 600));
                }
            }
            let r = rig.step(&c, &mut d, 10, Some(true), Action::Scan);
            assert!(rig.originals.values().all(|item| item.applied));
            assert_eq!(rig.originals.len(), scheme * 6);
            let mut view = crate::ipc::View {
                power: r,
                ..Default::default()
            };
            *view.cfg.power = c.rules.clone();

            view.state.power = rig.engine.history.clone();
            let state = serde_json::to_vec(&view.state).unwrap().len();
            let ipc = serde_json::to_vec(&view).unwrap().len();
            if scheme == 21 {
                sizes.push((state, ipc));
            }
        }
    }
    assert!(
        sizes
            .iter()
            .all(|(state, ipc)| *state <= 65536 && *ipc <= 65532)
    );
}
#[test]
fn checked_restore_marker_cleans_on_mismatch_and_preserves_existing_restore() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join(format!(
            "power-marker-{}-{}",
            std::process::id(),
            jiff::Timestamp::now().as_microsecond()
        ));
    std::fs::create_dir_all(&root).unwrap();
    let path = root.join(marker(0));

    // A provisional checked marker is removed when the revision check fails.
    std::fs::write(&path, b"checked").unwrap();
    reconcile_checked_marker(&path, false, || panic!("must not promote on mismatch"));
    assert!(!path.exists());

    // Once a checked restore passes verification, it is promoted to a durable restore marker.
    std::fs::write(&path, b"checked").unwrap();
    reconcile_checked_marker(&path, true, || {
        std::fs::write(&path, b"restore").unwrap();
    });
    assert_eq!(std::fs::read(&path).unwrap(), b"restore");

    // A later stale retry must never clear a pre-existing durable restore marker.
    reconcile_checked_marker(&path, false, || panic!("must not promote on mismatch"));
    assert_eq!(std::fs::read(&path).unwrap(), b"restore");

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn manual_step_uses_fresh_reading_and_survives_enumeration_order() {
    let mut r = Report {
        screens: vec![("b".into(), "two".into()), ("a".into(), "one".into())],
        ..Default::default()
    };
    let rank = r.screen_rank("a").unwrap();
    r.screens.reverse();
    assert_eq!(r.screen_rank("a"), Some(rank));
    assert_ne!(r.screen_rank("b"), Some(rank));
    assert_eq!(r.screen_rank("missing"), None);
    let mut d = screen("a", 63);
    assert_eq!(d.step_brightness(true), 68);
    assert_eq!(d.step_brightness(false), 58);
    d.levels = vec![0, 40, 63, 100];
    assert_eq!(d.step_brightness(true), 100);
    assert_eq!(d.step_brightness(false), 40);
    d.raw = 100;
    assert_eq!(d.step_brightness(true), 100);
    d.raw = 0;
    assert_eq!(d.step_brightness(false), 0);
}

#[test]
fn low_levels_are_bound_to_screen_range_and_firmware_steps() {
    use crate::safety::Decision::*;
    let mut registry = brightness::Registry::default();
    let mut d = screen("first", 5);
    registry.observe(&d);
    assert_eq!(registry.decision(&d, 5, false), Direct);
    assert_eq!(registry.decision(&d, 0, true), Trial);
    assert_eq!(registry.decision(&screen("other", 70), 5, false), Skip);
    d.levels = vec![0, 5, 40, 100];
    assert_eq!(registry.decision(&d, 5, false), Skip);
    registry.observe(&d);
    assert_eq!(registry.decision(&d, 5, false), Direct);
    d.max = 200;
    assert_eq!(registry.decision(&d, 5, false), Skip);
}
#[test]
fn unverified_low_target_does_not_touch_backups_or_stop_other_screens() {
    let mut rig = TestRig::default();
    let mut c = config();
    c.rules.unified = false;
    c.rules.screens.insert("a".into(), [0; 4]);
    c.rules.screens.insert("b".into(), [50; 4]);
    let mut devices = [screen("a", 60), screen("b", 60)];
    let report = rig.step(&c, &mut devices, 11, Some(true), Action::Scan);
    assert!(report.faults[0]);
    assert!(!rig.originals.contains_key("a"));
    assert_eq!(devices[0].raw, 60);
    assert_eq!(devices[1].raw, 50);
}

#[test]
fn sparse_low_trial_targets_follow_actual_hardware_levels() {
    let mut d = screen("sparse", 50);
    d.levels = vec![0, 5, 30, 50, 75, 100];
    assert_eq!(d.low_targets()[15], 5);
    assert!(d.low_targets().get(20).is_none());
    d.levels = vec![15, 50, 100];
    assert!(d.low_targets().is_empty());
}
