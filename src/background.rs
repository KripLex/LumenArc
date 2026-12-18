use crate::diagnostics::Event;
use crate::location::{Job, Outcome};
use crate::startup::startup;
use crate::{core::*, ipc::*, native::*, *};
use anyhow::{Result, ensure};
use chrono::Local;
use std::{fs, io::Write, sync::mpsc::*, time::Duration};
pub fn log(m: &str) {
    let p = dir().join("lumenarc.log");
    if p.metadata().is_ok_and(|v| v.len() > 512 * 1024) {
        let _ = fs::rename(&p, dir().join("previous.log"));
    }
    if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(p) {
        let line = format!(
            "{} [{} pid={}] {m}\n",
            Local::now(),
            env!("CARGO_PKG_VERSION"),
            std::process::id()
        );
        let _ = f.write_all(line.as_bytes());
    }
}
fn save(n: &str, b: &[u8]) -> Result<()> {
    let p = dir().join(n);
    let tmp = p.with_extension("tmp");
    let mut f = fs::File::create(&tmp)?;
    f.write_all(b)?;
    f.sync_all()?;
    drop(f);
    fs::rename(tmp, p)?;
    Ok(())
}
fn config(c: &Config) -> Result<()> {
    save("config.toml", toml::to_string_pretty(c)?.as_bytes())
}
fn load<T: Default>(
    name: &str,
    bad: &mut bool,
    read_only: &mut bool,
    parse: impl FnOnce(&str) -> Option<T>,
) -> T {
    let p = dir().join(name);
    let data = match fs::File::open(&p).and_then(|f| {
        use std::io::Read;
        let mut data = Vec::new();
        f.take(65537).read_to_end(&mut data)?;
        Ok(data)
    }) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return T::default(),
        Err(_) => {
            *bad = true;
            *read_only = true;
            return T::default();
        }
    };
    if data.len() <= 65536
        && let Some(v) = std::str::from_utf8(&data).ok().and_then(parse)
    {
        return v;
    }
    *bad = true;
    if fs::rename(
        &p,
        p.with_extension(format!("broken-{}", Local::now().timestamp_millis())),
    )
    .is_err()
    {
        *read_only = true;
    }
    T::default()
}
pub fn run(rx: Receiver<(Cmd, Option<Sender<View>>)>, tx: Tx, hwnd: usize) {
    let mut bad = false;
    let mut read_only = false;
    let mut cfg = load("config.toml", &mut bad, &mut read_only, |s| {
        toml::from_str::<Config>(s).ok().filter(Config::valid)
    });
    let config_bad = bad;
    let mut state = load("state.json", &mut bad, &mut read_only, |s| {
        serde_json::from_str::<State>(s).ok().filter(|s| {
            s.status.len() <= 1024
                && s.switched
                    .iter()
                    .flatten()
                    .all(|v| chrono::DateTime::from_timestamp(v.1, 0).is_some())
                && s.cache.is_none_or(|v| {
                    valid(v.0) && chrono::DateTime::from_timestamp(v.1, 0).is_some()
                })
                && s.holds
                    .iter()
                    .flatten()
                    .all(|v| chrono::DateTime::from_timestamp(v.1, 0).is_some())
        })
    });
    if bad {
        // A corrupt state file must not silently destroy the user's valid plan.
        if !config_bad && dir().join("config.toml").exists() {
            let backup = dir().join(format!("config.backup-{}", Local::now().timestamp_millis()));
            if fs::copy(dir().join("config.toml"), backup).is_err() {
                log("无法备份计划，已停止自动执行");
                read_only = true;
            }
        }
        // A damaged runtime snapshot must not silently opt a user back in
        // to sampling or change their launch and display preferences.
        cfg.plans = Config::default().plans;
        if config_bad {
            cfg.sampling = false;
        }
        state = State::default()
    }
    let mut msg = if bad {
        "文件损坏，已备份并回退手动".to_string()
    } else {
        String::new()
    };
    let mut config_pending = false;
    if read_only {
        msg = "文件无法读取或备份，已回退手动。请检查权限后重启".into()
    } else if (bad || !dir().join("config.toml").exists()) && config(&cfg).is_err() {
        config_pending = true;
        msg = "配置保存失败".into()
    }
    let started = Local::now().timestamp();
    let mut retry = [None; 2];
    let mut state_failed = false;
    let mut samples = diagnostics::Recorder::default();
    let mut startup_ok = startup(None, cfg.auto && !read_only).unwrap_or_else(|_| {
        log("登录启动项核对失败，请在设置中检查自启路径");
        if msg.is_empty() {
            msg = "请在设置中检查登录启动项".into();
        }
        false
    });
    let mut generation = 0u64;
    let mut job: Option<Job> = None;
    let mut settle = None;
    let mut prior_high = false;
    let mut errors: [Option<String>; 2] = [None, None];
    let mut actual = [true; 2];
    let mut prev = (!bad && dir().join("state.json").is_file()).then(|| state.clone());
    let mut revision = 0isize;
    let mut zone = None;
    let mut wait = Duration::ZERO;
    let mut initial = true;
    log("后台启动");
    if cfg.sampling {
        samples.start("host", started, Event::HostStart)
    }
    loop {
        let (cmd, reply) = match rx.recv_timeout(wait) {
            Ok(x) => x,
            Err(RecvTimeoutError::Timeout) => (Cmd::Tick, None),
            _ => break,
        };
        let now = Local::now();
        let t = now.timestamp();
        let mut manual = [None; 2];
        let mut refresh = false;
        let mut force = [false; 2];
        if !matches!(cmd, Cmd::Get | Cmd::Show | Cmd::Tick | Cmd::Found(..)) {
            msg.clear()
        }
        let quit = matches!(cmd, Cmd::Quit);
        let invalidate = !matches!(cmd, Cmd::Get | Cmd::Show | Cmd::Quit);
        let request_geo = matches!(cmd, Cmd::Locate);
        let importing = matches!(cmd, Cmd::Import(_));
        let cmd = if request_geo {
            let mut automatic = cfg.clone();
            automatic.manual = None;
            Cmd::Save(automatic)
        } else {
            cmd
        };
        match cmd {
            Cmd::Check => match startup(None, false) {
                Ok(active) => startup_ok = active,
                Err(_) => msg = "无法读取登录启动项".into(),
            },
            Cmd::Show => show(),
            Cmd::Paint(idx, v) => {
                for (i, a) in manual.iter_mut().enumerate() {
                    if idx == 2 || idx == i {
                        *a = Some(v)
                    }
                }
            }
            Cmd::Retry(i) if i < 2 => {
                manual[i] = retry[i];
                errors[i] = None;
            }
            Cmd::Save(mut c) | Cmd::Import(mut c) => {
                let result = (|| -> Result<()> {
                    if importing {
                        c.auto = cfg.auto;
                        c.sampling = cfg.sampling;
                    }
                    ensure!(!read_only && c.valid());
                    for (i, p) in c.plans.iter().enumerate() {
                        if p.mode == 2 && (*p != cfg.plans[i] || c.manual != cfg.manual) {
                            ensure!(!schedule(now, *p, c.pos(&state)).clash)
                        }
                    }
                    let update_run =
                        !importing && (c.auto != cfg.auto || c.auto != startup_ok && c == cfg);
                    if importing && c != cfg {
                        save(
                            "before-import.toml",
                            toml::to_string_pretty(&cfg)?.as_bytes(),
                        )?;
                    }
                    if c != cfg || config_pending {
                        config(&c)?;
                        config_pending = false;
                    }
                    if update_run {
                        match startup(Some(c.auto), false) {
                            Ok(active) => startup_ok = active,
                            Err(err) => {
                                config_pending = config(&cfg).is_err();
                                return Err(err);
                            }
                        }
                    }
                    for i in 0..2 {
                        if c.plans[i] != cfg.plans[i]
                            || c.manual != cfg.manual && c.plans[i].mode == 2
                        {
                            state.holds[i] = None;
                            retry[i] = None;
                            errors[i] = None;
                            force[i] = true
                        }
                    }
                    if c.manual.is_some() && c.manual != cfg.manual {
                        generation += 1;
                        state.geo = false;
                        state.status = "已使用手动位置".into();
                    }
                    if request_geo {
                        state.geo = true;
                        refresh = true;
                    }
                    if c.sampling != cfg.sampling {
                        settle = None;
                        log(if c.sampling {
                            "性能采样已开启"
                        } else {
                            "性能采样已暂停"
                        });
                    }
                    cfg = c;
                    Ok(())
                })();
                if result.is_err() {
                    log("保存失败，请检查计划、文件和自启权限")
                } else if importing {
                    log("已导入配置")
                }
                msg = if result.is_ok() {
                    "已保存"
                } else {
                    "保存失败，请检查时间、坐标或自启权限"
                }
                .into();
            }
            Cmd::Restore(i) if i < 2 => {
                state.holds[i] = None;
                retry[i] = None;
                errors[i] = None;
                force[i] = true
            }
            Cmd::Pause => state.paused = true,
            Cmd::ClearSamples => {
                msg = if cfg.sampling {
                    "请先关闭采样，再清除记录"
                } else if diagnostics::clear().is_ok() {
                    samples = diagnostics::Recorder::default();
                    "采样记录已清除"
                } else {
                    "未能清除所有采样，请检查文件权限后重试"
                }
                .into()
            }
            Cmd::Resume => {
                retry = [None; 2];
                errors = [None, None];
                state.paused = false;
                state.holds = [None; 2];
                force = [true; 2]
            }
            Cmd::Clear => {
                generation += 1;
                state.cache = None;
                state.geo = false;
                state.status = "缓存已清除".into()
            }
            Cmd::Found(id, status) if state.geo && generation == id && job.is_some() => {
                let Some(active) = job.take() else { continue };
                let elapsed = active.start.elapsed().as_millis();
                let result = active.finish(status);
                let (event, label) = match result {
                    Outcome::Fix(_) => (Event::LocationOk, "成功"),
                    Outcome::Denied => (Event::LocationDenied, "未授权"),
                    Outcome::Timeout => (Event::LocationTimeout, "超时"),
                    Outcome::WorkerError => (Event::LocationError, "子进程失败"),
                    Outcome::Unavailable => (Event::LocationFailed, "不可用"),
                };
                log(&format!("定位 #{id} {label}，用时 {elapsed} ms"));
                if cfg.sampling {
                    samples.event("host", 0, event, Some(id));
                    settle = Some((t + 10, id));
                }
                if let Outcome::Fix(p) = result {
                    if state.cache.map(|v| v.0) != Some(p) {
                        for (i, plan) in cfg.plans.iter().enumerate() {
                            if plan.mode == 2 {
                                state.holds[i] = None;
                                force[i] = true;
                            }
                        }
                    }
                    state.cache = Some((p, t));
                    state.status = "已授权 · 定位成功".into()
                } else {
                    let denied = matches!(result, Outcome::Denied);
                    if denied {
                        state.geo = false
                    }
                    state.status = format!(
                        "{} · {}",
                        match result {
                            Outcome::Denied => "已撤权",
                            Outcome::Timeout => "定位超时",
                            Outcome::WorkerError => "定位进程异常",
                            _ => "定位失败",
                        },
                        if state.cache.is_some() {
                            "使用缓存"
                        } else {
                            "请手填坐标"
                        }
                    );
                }
            }
            _ => (),
        }
        if job
            .as_ref()
            .is_some_and(|j| quit || j.id != generation || !state.geo)
        {
            let id = job.as_ref().map(|j| j.id);
            drop(job.take());
            log("已取消定位");
            if cfg.sampling {
                samples.event("host", 0, Event::LocationCancelled, id)
            }
        }
        let offset = (state.geo && cfg.manual.is_none()).then(zone_name);
        if state.geo
            && !quit
            && job.is_none()
            && cfg.manual.is_none()
            && (refresh
                || initial && state.status == "正在定位…"
                || (zone.is_some() && offset != zone
                    || t.saturating_sub(state.attempt) >= 86400
                    || state.attempt > t))
        {
            state.attempt = t;
            state.status = "正在定位…".into();
            generation += 1;
            settle = None;
            if cfg.sampling {
                samples.event("host", 0, Event::LocationBegin, Some(generation))
            }
            log(&format!("定位 #{generation} 开始"));
            match Job::begin(&tx, generation) {
                Ok(j) => job = Some(j),
                Err(_) => {
                    state.status = if state.cache.is_some() {
                        "定位启动失败 · 使用缓存"
                    } else {
                        "定位启动失败 · 请手填坐标"
                    }
                    .into();
                    log("定位进程启动失败");
                    if cfg.sampling {
                        samples.event("host", 0, Event::LocationError, Some(generation));
                        settle = Some((t + 10, generation));
                    }
                }
            }
        }
        zone = offset;
        initial = false;
        let hc = high();
        if prior_high && !hc {
            force = [true; 2];
        }
        prior_high = hc;
        let mut next = fixed(&Local, now.date_naive().succ_opt().unwrap(), 0).unwrap_or(t + 86400);
        if !quit && let Some(due) = samples.record(cfg.sampling, t, "host", 0) {
            next = next.min(due)
        }
        if !quit
            && cfg.sampling
            && let Some((due, id)) = settle
        {
            if t >= due {
                samples.event("host", 0, Event::LocationSettled, Some(id));
                settle = None;
            } else {
                next = next.min(due)
            }
        }
        if config_pending && !read_only && config(&cfg).is_ok() {
            config_pending = false;
            if msg == "配置保存失败" {
                msg.clear()
            }
        }
        let watching = watching();
        if !watching || config_pending {
            next = next.min(t + 60)
        }
        let mut events = [None; 2];
        let mut conflict = [false; 2];
        if state.geo && cfg.manual.is_none() {
            next = next.min(state.attempt.saturating_add(86400))
        }
        let mut changed = false;
        for i in 0..2 {
            let sc = schedule(now, cfg.plans[i], cfg.pos(&state));
            events[i] = sc.next;
            conflict[i] = sc.clash;
            if cfg.plans[i].mode == 2 && cfg.pos(&state).is_none() {
                state.holds[i] = None
            }
            if let Some((n, _)) = sc.next {
                next = next.min(n)
            }
            if let Some((_, h)) = state.holds[i]
                && h > t
            {
                next = next.min(h)
            }
            let label = ["应用", "系统"][i];
            let Ok(a) = get(i) else {
                if manual[i].is_some() {
                    retry[i] = manual[i]
                }
                if errors[i].is_none() {
                    log(&format!("{label}颜色读取失败"))
                }
                errors[i] = Some(format!("{label}颜色读取失败"));
                next = next.min(t + 60);
                continue;
            };
            if manual[i].is_some() {
                retry[i] = None
            }
            if force[i] || hc && manual[i].is_none() {
                state.last[i] = Some(a)
            }
            let old_hold = state.holds[i];
            let b = decide(&mut state, i, t, &sc, a, manual[i], hc || quit);
            let mut error = None;
            actual[i] = a;
            if b != a {
                if paint(i, b).is_ok() {
                    state.switched[i] = Some((b, t, manual[i].is_some()));
                    retry[i] = None;
                    changed = true;
                    actual[i] = b;
                    log(&format!(
                        "{label}已切换为{}（{}）",
                        if b { "浅色" } else { "深色" },
                        if manual[i].is_some() {
                            "手动"
                        } else {
                            "计划"
                        }
                    ))
                } else {
                    // Failed manual paint must never install a new override.
                    if manual[i].is_some() {
                        state.holds[i] = old_hold;
                        retry[i] = manual[i];
                    }
                    let failure = format!("{label}写入失败");
                    if errors[i].as_ref() != Some(&failure) {
                        log(&failure)
                    }
                    error = Some(failure);
                    next = next.min(t + 60)
                }
            }
            if error.is_some()
                || manual[i].is_some()
                || b != a
                || retry[i].is_none() && errors[i].is_some()
            {
                errors[i] = error;
            }
            state.last[i] = Some(actual[i]);
        }
        if changed {
            broadcast()
        }
        if !read_only && prev.as_ref() != Some(&state) {
            if save("state.json", &serde_json::to_vec(&state).unwrap()).is_ok() {
                if state_failed {
                    log("状态文件写入已恢复");
                    state_failed = false;
                }
                prev = Some(state.clone())
            } else {
                if !state_failed {
                    log("状态文件写入失败，稍后重试");
                    state_failed = true;
                }
                next = next.min(t + 60);
            }
        } else if !read_only {
            state_failed = false;
        }
        if invalidate {
            revision = revision.wrapping_add(1);
            unsafe {
                SetWindowLongPtrW(hwnd as _, GWLP_USERDATA, revision);
            }
        }
        let exit_now = quit && reply.is_none();
        if let Some(r) = reply {
            let _ = r.send(View {
                started,
                next: events,
                conflict,
                retry,
                watching,
                tray: tray_ready(),
                storage_error: state_failed || config_pending || read_only,
                sample_error: samples.failed,
                last_sample: samples.last,
                sample: samples.latest,
                cfg: cfg.clone(),
                state: state.clone(),
                actual,
                msg: msg.clone(),
                high: hc,
                errors: errors.clone(),
                startup: startup_ok,
            });
        }
        if exit_now {
            if cfg.sampling {
                samples.event("host", 0, Event::HostExit, None)
            }
            log("后台正常退出");
            unsafe {
                windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(
                    hwnd as _,
                    windows_sys::Win32::UI::WindowsAndMessaging::WM_CLOSE,
                    0,
                    0,
                )
            };
            break;
        }
        // Measure from the end of work and preserve subsecond precision.
        wait = Duration::from_millis((next * 1000 - Local::now().timestamp_millis()).max(1) as u64);
    }
}
