mod editors;
mod previews;
mod support;
use crate::diagnostics::Event as SampleEvent;
use crate::fluent::*;
use crate::{
    core::{Config, Plan, schedule},
    ipc::{Cmd, View, call},
};
use chrono::{Local, TimeZone};
use editors::{Coordinates, Editors, sync_theme};
use gpui::{prelude::*, *};
use gpui_kit::component::scroll::ScrollableElement;
use std::time::Duration;
use support::{Confirm, Transfer};
pub fn title() -> &'static str {
    if crate::sandbox() {
        static TITLE: std::sync::OnceLock<String> = std::sync::OnceLock::new();
        TITLE.get_or_init(|| format!("晨昏线 · LumenArc（隔离测试）{}", crate::instance()))
    } else {
        "晨昏线 · LumenArc"
    }
}
const PAGES: [&str; 5] = ["概览", "自动计划", "位置", "诊断", "设置"];
const MODES: [&str; 3] = ["手动", "固定时间", "日出日落"];

// Draw the small mark directly. A single bitmap would allocate GPUI's
// full color texture atlas in every settings process.
fn brand(side: f32) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        |b, _, w, _| {
            let s = b.size.width;
            let pos = |x: f32, y: f32| b.origin + point(s * x, s * y);
            let gradient = |a, b| {
                linear_gradient(
                    145.,
                    linear_color_stop(rgb(a), 0.),
                    linear_color_stop(rgb(b), 1.),
                )
            };
            let disk = |x, y, d| Bounds::new(pos(x, y), size(s * d, s * d));
            let light = rgb(0xfffbe1);
            w.paint_quad(
                fill(disk(0.0175, 0.0175, 0.965), gradient(0xffed87, 0xff6e19))
                    .corner_radii(s * 0.5),
            );
            w.paint_quad(fill(disk(0.225, 0.27, 0.23), light).corner_radii(s * 0.12));
            // Normalized intersections of the globe and the two edges of
            // the luminous arc in build.rs, slightly wider for 22–27 px.
            for (a, z, r, c) in [
                (
                    pos(0.85375, 0.17187),
                    pos(0.30503, 0.94135),
                    0.805,
                    Background::from(light),
                ),
                (
                    pos(0.88170, 0.20486),
                    pos(0.34532, 0.95703),
                    0.765,
                    gradient(0x6579ff, 0x17135e),
                ),
            ] {
                let mut lens = PathBuilder::fill();
                lens.move_to(a);
                lens.arc_to(point(s * 0.4825, s * 0.4825), px(0.), false, true, z);
                lens.arc_to(point(s * r, s * r), px(0.), false, true, a);
                lens.close();
                if let Ok(path) = lens.build() {
                    w.paint_path(path, c)
                }
            }
            let mut stars = PathBuilder::fill();
            for (x, y, r) in [
                (0.715, 0.595, 0.094),
                (0.565, 0.78, 0.042),
                (0.845, 0.42, 0.032),
            ] {
                let center = pos(x, y);
                stars.move_to(pos(x, y - r));
                for p in [
                    pos(x + r * 0.82, y),
                    pos(x, y + r),
                    pos(x - r * 0.82, y),
                    pos(x, y - r),
                ] {
                    stars.curve_to(p, center);
                }
                stars.close();
            }
            if let Ok(path) = stars.build() {
                w.paint_path(path, rgb(0xf4faff))
            }
        },
    )
    .size(px(side))
    .flex_none()
}

// Use the same DirectWrite font set as GPUI, without a collection refresh
// when the optional family isn't installed. GPUI falls back to regular
// Segoe UI for the missing family, even for a semibold request.
fn wordmark_font() -> (&'static str, FontWeight) {
    use windows::Win32::Graphics::DirectWrite::*;
    static FONT: std::sync::OnceLock<(&str, FontWeight)> = std::sync::OnceLock::new();
    *FONT.get_or_init(|| {
        let available = || -> windows::core::Result<bool> {
            // SAFETY: The shared factory and COM interfaces stay on the UI
            // thread. Only a static family name and weight are cached.
            unsafe {
                let factory: IDWriteFactory5 = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
                let mut fonts = None;
                factory.GetSystemFontCollection(false, &mut fonts, false)?;
                let Some(fonts) = fonts else { return Ok(false) };
                let matched = fonts.GetFontSet()?.GetMatchingFonts(
                    windows::core::w!("Segoe UI Variable"),
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    DWRITE_FONT_STRETCH_NORMAL,
                    DWRITE_FONT_STYLE_NORMAL,
                )?;
                Ok(matched.GetFontCount() > 0)
            }
        };
        if available().unwrap_or(true) {
            ("Segoe UI Variable", FontWeight::SEMIBOLD)
        } else {
            ("Segoe UI", FontWeight::NORMAL)
        }
    })
}
#[derive(Clone)]
enum Action {
    Sampling,
    Transfer(Transfer),
    Accept,
    Cancel,
    Erase,
    Connect,
    Page(usize),
    Send(Cmd),
    Mode(usize, u8),
    Reset,
    Coords,
    Geo,
    Logs,
    AutoStart,
    Appearance(u8),
    Apply,
}
struct Panel {
    v: View,
    draft: Config,
    page: usize,
    focus: FocusHandle,
    next_id: std::cell::Cell<usize>,
    scroll: ScrollHandle,
    revision: u64,
    busy: bool,
    connected: bool,
    confirm: Option<Confirm>,
    samples: crate::diagnostics::Recorder,
    opened: std::time::Instant,
    editors: Option<Box<Editors>>,
    coords: Option<Coordinates>,
    previews: previews::Previews,
    note: String,
    dark: bool,
    compact: bool,
}
fn time(t: Option<i64>, date: bool) -> String {
    t.and_then(|t| Local.timestamp_opt(t, 0).single())
        .map(|local| {
            local
                .format(if date { "%m/%d %H:%M" } else { "%H:%M" })
                .to_string()
        })
        .unwrap_or("—".into())
}
fn color(v: bool) -> &'static str {
    if v { "浅色" } else { "深色" }
}
impl Drop for Panel {
    fn drop(&mut self) {
        if self.v.cfg.sampling {
            self.samples
                .event("ui", self.page as u8, SampleEvent::UiClose, None);
        }
        crate::background::log(&format!(
            "管理窗口关闭，存续 {} ms",
            self.opened.elapsed().as_millis()
        ));
    }
}
impl Panel {
    // Page navigation initializes the controls before any of their actions can run.
    // Keep them alive afterwards, including unsaved input and scroll positions.
    fn editors(&self) -> &Editors {
        self.editors.as_deref().expect("editor page initialized")
    }
    fn coords(&self) -> &Coordinates {
        self.coords.as_ref().expect("location page initialized")
    }
    fn send(&mut self, c: Cmd, cx: &mut Context<Self>) {
        let save = matches!(c, Cmd::Save(_) | Cmd::Locate);
        let quit = matches!(c, Cmd::Quit);
        let importing = matches!(c, Cmd::Import(_));
        let reconnect = matches!(c, Cmd::Check);
        let locate = matches!(c, Cmd::Locate);
        self.busy = true;
        self.revision += 1;
        cx.spawn(async move |this, cx| {
            let result = cx.background_executor().spawn(async move { call(c) }).await;
            let _ = this.update(cx, |s, cx| {
                s.busy = false;
                s.revision += 1;
                match result {
                    Ok(v) => {
                        if s.v.started == 0 {
                            s.draft = v.cfg.clone();
                            s.editors = None;
                            s.coords = None;
                        }
                        s.connected = true;
                        if importing && v.msg == "已保存" {
                            s.editors = None;
                            s.coords = None;
                            s.draft = v.cfg.clone();
                            s.note = "已导入配置".into();
                        }
                        if s.v.cfg.sampling != v.cfg.sampling {
                            s.samples.record(
                                v.cfg.sampling,
                                Local::now().timestamp(),
                                "ui",
                                s.page as u8,
                            );
                        }
                        if reconnect && v.msg.is_empty() {
                            s.note = "已连接后台".into()
                        }
                        if locate && v.msg == "已保存" {
                            s.coords = None;
                        }
                        if v.msg == "已保存" && save && s.page == 2 && !locate {
                            s.note = "手动坐标已保存".into()
                        }
                        if save && v.msg == "已保存" && s.page == 1 {
                            s.draft = v.cfg.clone();
                            s.note = "计划已保存".into();
                        }
                        s.v = v;
                        if quit {
                            cx.quit()
                        }
                    }
                    Err(_) => {
                        s.connected = false;
                        s.note = "后台未响应，草稿仍保留".into()
                    }
                }
                cx.notify()
            });
        })
        .detach();
    }
    fn act(&mut self, a: Action, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        if !self.connected
            && !matches!(
                a,
                Action::Connect
                    | Action::Cancel
                    | Action::Accept
                    | Action::Page(_)
                    | Action::Logs
                    | Action::Transfer(Transfer::Report)
            )
        {
            self.note = "请先重新连接后台".into();
            cx.notify();
            return;
        }
        self.note.clear();
        match a {
            Action::Sampling => {
                let mut cfg = self.v.cfg.clone();
                cfg.sampling = !cfg.sampling;
                self.send(Cmd::Save(cfg), cx);
            }
            Action::Transfer(op) => self.transfer(op, cx),
            Action::Connect => {
                if crate::host_revision().is_none() {
                    crate::spawn("--background")
                }
                self.send(Cmd::Check, cx);
            }
            Action::Cancel => {
                self.confirm = None;
                self.focus.focus(w, cx);
            }
            Action::Erase => self.confirm = Some(Confirm::Clear),
            Action::Accept => match self.confirm.take() {
                Some(Confirm::Close) => w.remove_window(),
                Some(Confirm::Exit) => self.send(Cmd::Quit, cx),
                Some(Confirm::Clear) => self.send(Cmd::ClearSamples, cx),
                Some(Confirm::Import(c)) => self.send(Cmd::Import(c), cx),
                None => (),
            },
            Action::Send(Cmd::Quit) if self.dirty(cx) => self.confirm = Some(Confirm::Exit),
            Action::Page(p) => {
                if p == 1 && self.editors.is_none() {
                    self.editors = Some(Box::new(Editors::new(&self.draft, w, cx)));
                } else if p == 2 && self.coords.is_none() {
                    self.coords = Some(Coordinates::new(&self.v.cfg, w, cx));
                }
                self.scroll.set_offset(point(px(0.), px(0.)));
                self.page = p;
            }
            Action::Send(c) => self.send(c, cx),
            Action::Mode(i, m) => {
                if self.page == 0 {
                    let mut cfg = self.v.cfg.clone();
                    cfg.plans[i].mode = m;
                    self.send(Cmd::Save(cfg), cx);
                }
                self.draft.plans[i].mode = m;
            }
            Action::Reset => {
                self.draft = self.v.cfg.clone();
                self.editors().reset_times(&self.draft, w, cx);
                self.note = "已还原到上次保存的计划".into();
            }
            Action::Coords => {
                if let Ok(pos) = self.coords().values(cx) {
                    let mut cfg = self.v.cfg.clone();
                    cfg.manual = Some(pos);
                    self.send(Cmd::Save(cfg), cx)
                }
            }
            Action::Geo => {
                use windows::Devices::Geolocation::*;
                if !crate::sandbox()
                    && let Ok(op) = Geolocator::RequestAccessAsync()
                {
                    cx.spawn(async move |this, cx| {
                        let allowed = op.await == Ok(GeolocationAccessStatus::Allowed);
                        let _ = this.update(cx, |s, cx| {
                            if allowed {
                                s.send(Cmd::Locate, cx)
                            } else {
                                s.note = "定位未获授权，请在 Windows 设置中检查权限".into();
                                cx.notify()
                            }
                        });
                    })
                    .detach()
                } else {
                    self.note = "无法请求定位，请手填坐标".into()
                }
            }
            Action::Appearance(value) => {
                let mut c = self.v.cfg.clone();
                c.appearance = value;
                self.send(Cmd::Save(c), cx)
            }
            Action::AutoStart => {
                let mut c = self.v.cfg.clone();
                c.auto = !c.auto;
                self.send(Cmd::Save(c), cx)
            }
            Action::Logs => {
                let _ = std::process::Command::new("explorer.exe")
                    .arg(crate::dir())
                    .spawn();
            }
            Action::Apply => {
                let mut cfg = self.v.cfg.clone();
                // A user may leave a conflicting pair behind while switching away
                // from fixed hours. Never persist (or block on) those hidden fields.
                for (i, plan) in self.draft.plans.iter_mut().enumerate() {
                    if plan.mode != 1 && plan.times[0] == plan.times[1] {
                        plan.times = cfg.plans[i].times;
                        if let Some(editors) = &self.editors {
                            editors.reset_fixed(i, plan, w, cx);
                        }
                    }
                }
                cfg.plans = self.draft.plans;
                let valid = cfg.valid()
                    && cfg.plans.iter().enumerate().all(|(i, plan)| {
                        plan.mode != 2
                            || self.editors().valid_offsets(i, cx)
                                && !schedule(Local::now(), *plan, cfg.pos(&self.v.state)).clash
                    });
                if valid {
                    self.send(Cmd::Save(cfg), cx)
                } else {
                    self.note = "请先修正计划中的时间或偏移".into()
                }
            }
        }
        cx.notify()
    }
    fn btn(
        &self,
        text: &'static str,
        a: Action,
        on: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let id = self.next_id.get();
        self.next_id.set(id + 1);
        let p = Palette::new(self.dark);
        let nav = matches!(a, Action::Page(_)) && id < PAGES.len();
        let is_mode = matches!(a, Action::Mode(..) | Action::Appearance(_));
        let toggle = matches!(a, Action::AutoStart | Action::Sampling);
        let primary = matches!(
            a,
            Action::Apply | Action::Coords | Action::Connect | Action::Cancel
        );
        let paint = matches!(a, Action::Send(Cmd::Paint(0 | 1, _)));
        let mut control = div()
            .id(id)
            .focusable()
            .tab_stop(true)
            .when(id == 0, |d| d.track_focus(&self.focus))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .gap(px(6.))
            .h(px(32.))
            .px(px(12.))
            .rounded(px(4.))
            .border_1()
            .border_color(rgb(p.stroke))
            .bg(rgb(p.control))
            .cursor_pointer()
            .hover(move |d| d.bg(rgb(p.hover)))
            .active(move |d| d.bg(rgb(p.selected)));
        if nav {
            let symbol = ['\u{e80f}', '\u{e787}', '\u{e707}', '\u{e9d9}', '\u{e713}'][id];
            let bg = if on { p.selected } else { p.shell };
            control = control
                .h(px(38.))
                .w_full()
                .justify_start()
                .px(px(0.))
                .gap(px(11.))
                .bg(rgb(bg))
                .border_color(rgb(bg))
                .rounded(px(5.))
                .child(
                    div()
                        .w(px(3.))
                        .h(px(17.))
                        .rounded_full()
                        .when(on, |d| d.bg(rgb(p.accent))),
                )
                .child(glyph(symbol, 16.))
                .child(text);
        } else if toggle {
            control = control
                .bg(rgb(p.surface))
                .border_color(rgb(p.surface))
                .gap(px(10.))
                .child(text)
                .child(switch(on, p));
        } else {
            if is_mode || paint {
                let bg = if on { p.control } else { p.track };
                control = control
                    .h(px(30.))
                    .px(px(if self.compact { 8. } else { 13. }))
                    .bg(rgb(bg))
                    .border_color(rgb(if on { p.stroke } else { bg }))
                    .when(on, |d| {
                        d.text_color(rgb(p.accent))
                            .font_weight(FontWeight::SEMIBOLD)
                    });
                if on {
                    control = control.child(
                        div()
                            .absolute()
                            .bottom(px(0.))
                            .h(px(3.))
                            .w(px(18.))
                            .rounded_full()
                            .bg(rgb(p.accent)),
                    )
                }
            } else if primary {
                control = control
                    .bg(rgb(p.accent))
                    .border_color(rgb(p.accent))
                    .text_color(rgb(p.on_accent))
                    .hover(move |d| d.bg(rgb(p.pressed)));
            }
            let icon = match a {
                Action::Send(Cmd::Paint(_, true)) => Some('\u{e706}'),
                Action::Send(Cmd::Paint(_, false)) => Some('\u{e708}'),
                Action::Send(Cmd::Pause) => Some('\u{e769}'),
                Action::Send(Cmd::Resume | Cmd::Restore(_)) => Some('\u{e895}'),
                Action::Logs => Some('\u{e838}'),
                Action::Apply => Some('\u{e74e}'),
                Action::Send(Cmd::Quit) => Some('\u{e7e8}'),
                _ => None,
            };
            if let Some(code) = icon {
                control = control.child(glyph(code, 14.))
            }
            control = control.child(text);
        }
        let hotkey = a.clone();
        control
            .focus_visible(move |d| d.border_color(rgb(p.ink)))
            .on_key_down(cx.listener(move |s, e: &KeyDownEvent, w, cx| {
                if matches!(e.keystroke.key.as_str(), "enter" | "space") {
                    cx.stop_propagation();
                    s.act(hotkey.clone(), w, cx);
                }
            }))
            .on_click(cx.listener(move |s, _, w, cx| s.act(a.clone(), w, cx)))
    }
}
impl Render for Panel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.next_id.set(0);
        self.compact = window.viewport_size().width < px(850.);
        if self.page == 1 && self.editors.is_none() {
            self.editors = Some(Box::new(Editors::new(&self.draft, window, cx)));
        }
        if self.page == 2 && self.coords.is_none() {
            self.coords = Some(Coordinates::new(&self.v.cfg, window, cx));
        }
        let v = &self.v;
        let cfg = &v.cfg;
        let now = Local::now();
        let dark = cfg.appearance == 2 || cfg.appearance == 0 && !v.actual[0];
        if self.dark != dark {
            sync_theme(dark, cx);
            self.dark = dark;
        }
        let p = Palette::new(self.dark);
        let pad = if self.compact { 16. } else { 28. };
        if let Some(question) = &self.confirm {
            if !self.focus.is_focused(window) && window.focused(cx).is_none() {
                self.focus.focus(window, cx)
            }
            return self.question(question, p, cx).into_any_element();
        }
        let (family, weight) = wordmark_font();
        let mut nav = col()
            .w(px(if self.compact { 142. } else { 186. }))
            .flex_none()
            .p(px(10.))
            .pt(px(22.))
            .gap(px(4.))
            .child(
                row()
                    .px(px(if self.compact { 4. } else { 12. }))
                    .mb(px(20.))
                    .gap(px(if self.compact { 6. } else { 9. }))
                    .child(brand(if self.compact { 22. } else { 27. }))
                    .child(
                        div()
                            .font_family(family)
                            .font_weight(weight)
                            .text_size(px(if self.compact { 16. } else { 21. }))
                            .child("LumenArc"),
                    ),
            );
        for (i, name) in PAGES.iter().enumerate() {
            if i == 4 {
                nav = nav.child(div().flex_1()).child(p.rule())
            }
            nav = nav.child(self.btn(name, Action::Page(i), self.page == i, cx));
        }
        let (state, paused) = if !self.connected {
            ("后台未连接", true)
        } else if v.storage_error
            || v.errors.iter().any(Option::is_some)
            || !v.tray
            || !v.watching
            || v.sample_error
            || self.samples.failed
        {
            ("需要检查", true)
        } else if v.high {
            ("高对比度下暂停", true)
        } else if v.state.paused {
            ("自动切换已暂停", true)
        } else {
            ("后台运行中", false)
        };
        let mut body = col()
            .px(px(pad))
            .pt(px(23.))
            .pb(px(24.))
            .gap(px(14.))
            .child(
                row()
                    .justify_between()
                    .mb(px(4.))
                    .child(
                        div()
                            .text_size(px(28.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(PAGES[self.page]),
                    )
                    .child(p.status(state, paused)),
            );
        if !self.connected {
            body = body.child(
                p.card()
                    .child("无法连接后台，当前显示上次读取的状态。")
                    .child(self.btn("重新连接", Action::Connect, false, cx)),
            );
        }
        if v.storage_error {
            body = body.child(p.hint("文件读写异常，请检查数据目录权限。"))
        }
        for (i, error) in v.errors.iter().enumerate() {
            if let Some(error) = error {
                body = body.child(
                    row()
                        .justify_between()
                        .child(div().text_color(rgb(p.danger)).child(error.clone()))
                        .child(self.btn("重试", Action::Send(Cmd::Retry(i)), false, cx)),
                )
            }
        }
        let pos = cfg.pos(&v.state);
        if self.page == 0 {
            let sc = self.previews.get(
                now,
                Plan {
                    mode: 2,
                    ..Default::default()
                },
                pos,
            );
            let clock = col()
                .gap(px(1.))
                .child(p.hint(now.format("%Y 年 %-m 月 %-d 日").to_string()))
                .child(
                    div()
                        .font_family("Segoe UI")
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(30.))
                        .child(now.format("%H:%M").to_string()),
                );
            let mut header = row().justify_between().child(clock);
            if pos.is_some() {
                let mut times = row().gap(px(if self.compact { 16. } else { 36. }));
                for (j, (code, label, tint)) in
                    [('\u{e706}', "日出", p.amber), ('\u{e708}', "日落", p.night)]
                        .into_iter()
                        .enumerate()
                {
                    times = times.child(
                        row()
                            .child(div().text_color(rgb(tint)).child(glyph(code, 22.)))
                            .child(
                                col().gap(px(1.)).child(p.hint(label)).child(
                                    div()
                                        .text_size(px(19.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(time(sc.today[j], false)),
                                ),
                            ),
                    );
                }
                header = header.child(times)
            } else {
                header = header.child(
                    col()
                        .items_end()
                        .gap(px(6.))
                        .child(p.hint("设置位置后显示今日日出和日落"))
                        .child(self.btn("设置位置", Action::Page(2), false, cx)),
                )
            }
            body = body
                .child(
                    p.card()
                        .gap(px(6.))
                        .child(header)
                        .child(daylight(&sc, now, p)),
                )
                .child(
                    div()
                        .mt(px(6.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("颜色模式"),
                );
        }
        let mut invalid_plan = false;
        if self.page <= 1 {
            for i in 0..2 {
                let plan = if self.page == 0 {
                    cfg.plans[i]
                } else {
                    self.draft.plans[i]
                };
                let sc = self.previews.get(now, plan, pos);
                let offset_error =
                    self.page == 1 && plan.mode == 2 && !self.editors().valid_offsets(i, cx);
                let invalid =
                    plan.mode == 1 && plan.times[0] == plan.times[1] || sc.clash || offset_error;
                invalid_plan |= invalid;
                let mut detail = if plan.mode == 1 && plan.times[0] == plan.times[1] {
                    "浅色和深色时刻必须不同".into()
                } else if offset_error {
                    "偏移须为 −120 到 120 之间的整数".into()
                } else if sc.clash {
                    "偏移使事件重叠或逆序，请调整".into()
                } else if plan.mode == 0 {
                    "手动控制".into()
                } else if pos.is_none() && plan.mode == 2 {
                    "缺少位置，日出日落计划已暂停".into()
                } else if let Some((t, b)) = sc.next {
                    format!("{} 切换为{}", time(Some(t), true), color(b))
                } else {
                    "暂无切换".into()
                };
                let held = v.state.holds[i].filter(|_| self.page == 0);
                if let Some((_, t)) = held {
                    detail = format!("临时覆盖至 {}", time(Some(t), true))
                }
                let (icon, name) = [('\u{e71d}', "应用"), ('\u{e7f4}', "Windows 界面")][i];
                let mut modes = p.group();
                for (j, label) in MODES.iter().enumerate() {
                    modes = modes.child(self.btn(
                        label,
                        Action::Mode(i, j as u8),
                        plan.mode == j as u8,
                        cx,
                    ));
                }
                let mut card = p.card().child(
                    row()
                        .justify_between()
                        .child(heading(icon, name))
                        .child(modes),
                );
                let description = p
                    .hint(detail)
                    .when(invalid, |d| d.text_color(rgb(p.danger)));
                if self.page == 0 {
                    let actual = v.actual[i];
                    let picker = p
                        .group()
                        .child(self.btn("浅色", Action::Send(Cmd::Paint(i, true)), actual, cx))
                        .child(self.btn("深色", Action::Send(Cmd::Paint(i, false)), !actual, cx));
                    let mut controls = row().child(picker);
                    if held.is_some() {
                        controls = controls.child(self.btn(
                            "恢复此项",
                            Action::Send(Cmd::Restore(i)),
                            false,
                            cx,
                        ))
                    }
                    card = card
                        .gap(px(10.))
                        .child(row().justify_between().child(description).child(controls));
                } else {
                    if plan.mode != 0 {
                        card = card.child(p.rule());
                        for j in 0..2 {
                            let fixed = plan.mode == 1;
                            let label = if fixed {
                                format!("切换为{}", color(j == 0))
                            } else {
                                ["日出偏移", "日落偏移"][j].into()
                            };
                            let left = row()
                                .child(glyph(if j == 0 { '\u{e706}' } else { '\u{e708}' }, 16.))
                                .child(label);
                            let index = i * 2 + j;
                            let controls = if fixed {
                                self.editors().time(index, invalid, p, self.busy, cx)
                            } else {
                                row()
                                    .child(p.hint(format!(
                                        "今日 {}",
                                        if invalid {
                                            "—".into()
                                        } else {
                                            time(sc.today[j], false)
                                        }
                                    )))
                                    .child(self.editors().offset(index, self.busy))
                                    .child("分钟")
                            };
                            card = card.child(row().justify_between().child(left).child(controls))
                        }
                    }
                    card = card.child(
                        row()
                            .justify_between()
                            .child(description)
                            .child(p.hint(format!("当前为{}", color(v.actual[i])))),
                    );
                }
                body = body.child(card)
            }
            if self.page == 0 {
                let paint = row()
                    .child(self.btn("全部浅色", Action::Send(Cmd::Paint(2, true)), false, cx))
                    .child(self.btn("全部深色", Action::Send(Cmd::Paint(2, false)), false, cx));
                let pause = row()
                    .child(self.btn("暂停", Action::Send(Cmd::Pause), false, cx))
                    .child(self.btn("恢复计划", Action::Send(Cmd::Resume), false, cx));
                body = body.child(row().justify_between().child(paint).child(pause))
            }
        } else if self.page == 2 {
            let status = if v.state.status.is_empty() {
                "尚未请求权限"
            } else {
                &v.state.status
            };
            let position = pos
                .map(|x| format!("纬度 {}°     经度 {}°", x[0], x[1]))
                .unwrap_or("暂无位置".into());
            let source = if cfg.manual.is_some() {
                "手动坐标"
            } else if v.state.cache.is_some() {
                "Windows 定位"
            } else {
                "未设置"
            };
            body = body.child(
                p.card()
                    .child(
                        row()
                            .justify_between()
                            .child(heading('\u{e707}', "当前位置"))
                            .child(p.hint(source)),
                    )
                    .child(position)
                    .child(p.rule())
                    .child(
                        row()
                            .justify_between()
                            .child(status.to_string())
                            .child(p.hint(format!(
                                "上次定位   {}",
                                time(v.state.cache.map(|x| x.1), true)
                            ))),
                    )
                    .child(
                        row()
                            .child(self.btn("使用 Windows 定位", Action::Geo, true, cx))
                            .child(self.btn("清除缓存", Action::Send(Cmd::Clear), false, cx)),
                    ),
            );
            let fields = self.coords().coordinates(p, self.busy, cx);
            let values = self.coords().values(cx);
            let apply = self
                .btn("使用手动坐标", Action::Coords, false, cx)
                .when(values.is_err(), |button| {
                    button.opacity(0.55).cursor_not_allowed()
                });
            let mut actions = row().justify_between().child(apply);
            if let Ok(location) = values {
                let solar = self.previews.get(
                    now,
                    Plan {
                        mode: 2,
                        ..Default::default()
                    },
                    Some(location),
                );
                actions = actions.child(
                    row()
                        .child(p.hint("本机时间"))
                        .child(div().text_color(rgb(p.amber)).child(glyph('\u{e706}', 16.)))
                        .child(time(solar.today[0], false))
                        .child(div().text_color(rgb(p.night)).child(glyph('\u{e708}', 16.)))
                        .child(time(solar.today[1], false)),
                );
            }
            body = body
                .child(
                    p.card()
                        .child(heading('\u{e70f}', "手动输入"))
                        .child(p.hint("南纬和西经填负数。可在任一框粘贴“纬度, 经度”。"))
                        .child(fields)
                        .child(actions),
                )
                .child(
                    p.hint("日出日落在本地计算。清除定位缓存会停用自动定位，手动坐标不受影响。"),
                );
        } else if self.page == 3 {
            body = self.diagnostics(body, p, cx);
        } else {
            let mut themes = p.group();
            for (i, label) in ["跟随应用", "浅色", "深色"].iter().enumerate() {
                themes = themes.child(self.btn(
                    label,
                    Action::Appearance(i as u8),
                    cfg.appearance == i as u8,
                    cx,
                ));
            }
            let mut startup = row().child(self.btn(
                if cfg.auto { "已开启" } else { "已关闭" },
                Action::AutoStart,
                cfg.auto,
                cx,
            ));
            if cfg.auto != v.startup {
                startup = startup.child(self.btn(
                    "修复自启路径",
                    Action::Send(Cmd::Save(cfg.clone())),
                    false,
                    cx,
                ))
            }
            let appearance = row()
                .justify_between()
                .child(heading('\u{e790}', "界面外观"))
                .child(themes);
            let login = row()
                .justify_between()
                .child(heading('\u{e7e8}', "登录时自动启动"))
                .child(startup);
            let about = row()
                .justify_between()
                .child(heading('\u{e946}', "关于晨昏线"))
                .child(p.hint(concat!(
                    "LumenArc  ",
                    env!("CARGO_PKG_VERSION"),
                    "   ·   Windows x64"
                )));
            let actions = row()
                .child(self.btn("打开日志目录", Action::Logs, false, cx))
                .child(self.btn("退出晨昏线", Action::Send(Cmd::Quit), false, cx));
            body =
                body.child(p.card().child(appearance))
                    .child(
                        p.card().child(login).child(
                            p.hint("后台运行时仅显示托盘图标。点击托盘图标可重新打开窗口。"),
                        ),
                    )
                    .child(
                        p.card()
                            .child(heading('\u{e8b7}', "配置备份"))
                            .child(p.hint(
                                "导出已保存的计划、外观和手动坐标。导入保留本机自启与采样设置。",
                            ))
                            .child(
                                row()
                                    .child(self.btn(
                                        "导出配置",
                                        Action::Transfer(Transfer::Export),
                                        false,
                                        cx,
                                    ))
                                    .child(self.btn(
                                        "导入配置",
                                        Action::Transfer(Transfer::Import),
                                        false,
                                        cx,
                                    )),
                            ),
                    )
                    .child(p.card().child(about).child(actions));
        }
        let message = if !self.note.is_empty() {
            self.note.as_str()
        } else if v.msg == "已保存" {
            ""
        } else {
            v.msg.as_str()
        };
        let mut content = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .bg(rgb(p.page))
            .border_l_1()
            .border_color(rgb(p.stroke))
            .child(
                div()
                    .id("content")
                    .flex_1()
                    .min_h_0()
                    .track_scroll(&self.scroll)
                    .overflow_y_scroll()
                    .child(body)
                    .vertical_scrollbar(&self.scroll),
            );
        if self.page != 1 && !message.is_empty() {
            content = content.child(
                row()
                    .flex_none()
                    .px(px(pad))
                    .py(px(10.))
                    .border_t_1()
                    .border_color(rgb(p.stroke))
                    .bg(rgb(p.surface))
                    .child(p.hint(message.to_owned())),
            );
        }
        if self.page == 1 {
            let status = if invalid_plan {
                "请修正时间或偏移"
            } else if !message.is_empty() {
                message
            } else if self.draft.plans != cfg.plans {
                "有未保存的更改"
            } else {
                "24 小时制 · 正数延后，负数提前"
            };
            let save = self
                .btn("保存计划", Action::Apply, true, cx)
                .when(invalid_plan, |button| {
                    button.opacity(0.5).cursor_not_allowed()
                });
            let reset = self.btn("还原", Action::Reset, false, cx);
            content = content.child(
                row()
                    .flex_none()
                    .justify_between()
                    .px(px(pad))
                    .py(px(15.))
                    .bg(rgb(p.surface))
                    .border_t_1()
                    .border_color(rgb(p.stroke))
                    .child(
                        p.hint(status)
                            .when(invalid_plan, |d| d.text_color(rgb(p.danger))),
                    )
                    .child(row().child(reset).child(save)),
            );
        }
        div()
            .on_key_down(cx.listener(|s, e: &KeyDownEvent, w, cx| {
                if e.keystroke.key == "escape" {
                    if s.editors
                        .as_ref()
                        .is_some_and(|editors| editors.focused(w, cx))
                        || s.coords
                            .as_ref()
                            .is_some_and(|coords| coords.focused(w, cx))
                    {
                        s.focus.focus(w, cx)
                    } else if s.allow_close(false, cx) {
                        w.remove_window()
                    }
                }
            }))
            .size_full()
            .flex()
            .font_family("Microsoft YaHei UI")
            .text_size(px(14.))
            .text_color(rgb(p.ink))
            .bg(rgb(p.shell))
            .child(nav)
            .child(content)
            .into_any_element()
    }
}
pub fn run() {
    crate::background::log("管理进程启动");
    let first_revision = crate::host_revision();
    let initial = std::thread::spawn(|| call(Cmd::Get));
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            editors::init_kit(cx);
            let mut v = initial.join().ok().and_then(Result::ok).unwrap_or_default();
            let connected = v.started != 0;
            if !connected {
                crate::background::log("设置界面无法连接后台");
                v.cfg.sampling = false;
                v.actual = [true; 2];
            }
            let dark = v.cfg.appearance == 2 || v.cfg.appearance == 0 && !v.actual[0];
            sync_theme(dark, cx);
            cx.on_window_closed(|cx, _| cx.quit()).detach();
            let (bounds, min_size, display_id) = support::initial_bounds(cx);
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    window_min_size: Some(min_size),
                    display_id,
                    ..Default::default()
                },
                cx,
                move |w, cx| {
                    w.set_window_title(title());
                    crate::shell::attach(w);
                    cx.new(|cx: &mut Context<Panel>| {
                        let focus = cx.focus_handle().tab_stop(true);
                        w.focus(&focus, cx);
                        let panel = cx.weak_entity();
                        let opened = std::time::Instant::now();
                        crate::background::log("管理窗口打开");
                        let mut samples = crate::diagnostics::Recorder::default();
                        if v.cfg.sampling {
                            samples.start("ui", Local::now().timestamp(), SampleEvent::UiOpen);
                        }
                        w.on_window_should_close(cx, move |w, cx| {
                            let quit = crate::shell::take_quit(w);
                            panel
                                .update(cx, |s, cx| s.allow_close(quit, cx))
                                .unwrap_or(true)
                        });
                        cx.spawn(async move |this, cx| {
                            cx.background_executor()
                                .timer(Duration::from_millis(500))
                                .await;
                            let mut first = true;
                            loop {
                                if this
                                    .update(cx, |s, cx| {
                                        let failed = s.samples.failed;
                                        if first && s.v.cfg.sampling {
                                            s.samples.event(
                                                "ui",
                                                s.page as u8,
                                                SampleEvent::UiReady,
                                                None,
                                            );
                                        } else {
                                            s.samples.record(
                                                s.v.cfg.sampling,
                                                Local::now().timestamp(),
                                                "ui",
                                                s.page as u8,
                                            );
                                        }
                                        first = false;
                                        if failed != s.samples.failed {
                                            cx.notify()
                                        }
                                    })
                                    .is_err()
                                {
                                    break;
                                }
                                cx.background_executor()
                                    .timer(Duration::from_secs(300))
                                    .await;
                            }
                        })
                        .detach();
                        cx.spawn(async move |this, cx| {
                            let mut minute = Local::now().timestamp() / 60;
                            let mut seen = first_revision;
                            loop {
                                cx.background_executor().timer(Duration::from_secs(5)).await;
                                let host = crate::host_revision();
                                // Preserve the five-second reaction time without a pipe
                                // connection and new worker for each idle refresh.
                                if host.is_some()
                                    && this.read_with(cx, |s, _| s.connected).unwrap_or(false)
                                    && host == seen
                                    && Local::now().timestamp() / 60 == minute
                                {
                                    continue;
                                }
                                let Ok((revision, false)) =
                                    this.read_with(cx, |s, _| (s.revision, s.busy))
                                else {
                                    if this.upgrade().is_none() {
                                        break;
                                    }
                                    continue;
                                };
                                let result = cx
                                    .background_executor()
                                    .spawn(async { call(Cmd::Get) })
                                    .await;
                                if this
                                    .update(cx, |s, cx| {
                                        if revision != s.revision {
                                            return;
                                        }
                                        if let Ok(v) = result {
                                            seen = host;
                                            let now = Local::now().timestamp() / 60;
                                            if s.connected && v == s.v && minute == now {
                                                return;
                                            }
                                            if !s.connected {
                                                s.note = "已恢复后台连接".into()
                                            }
                                            if s.v.started == 0 {
                                                s.draft = v.cfg.clone();
                                                s.editors = None;
                                                s.coords = None;
                                            }
                                            s.connected = true;
                                            minute = now;
                                            s.v = v;
                                            cx.notify()
                                        } else {
                                            s.connected = false;
                                            s.note = "后台连接中断，草稿仍保留".into();
                                            cx.notify()
                                        }
                                    })
                                    .is_err()
                                {
                                    break;
                                }
                            }
                        })
                        .detach();
                        Panel {
                            draft: v.cfg.clone(),
                            editors: None,
                            coords: None,
                            previews: Default::default(),
                            v,
                            page: 0,
                            focus,
                            next_id: Default::default(),
                            scroll: ScrollHandle::new(),
                            revision: 0,
                            busy: false,
                            connected,
                            confirm: None,
                            samples,
                            opened,
                            note: String::new(),
                            dark,
                            compact: false,
                        }
                    })
                },
            )
            .detach_and_log_err(cx);
            cx.activate(true);
        });
    crate::background::log("管理进程正常退出");
}
