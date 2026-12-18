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
#[derive(Default, Clone, Copy)]
struct Edits {
    plans: u64,
    coords: u64,
}

// Retain the intent across both IPC timeouts. The current page can be
// different by the time a receipt is delivered.
#[derive(Clone, Copy)]
enum SaveEffect {
    Mode(usize, u8),
    Plans,
    Coordinates,
    Locate,
    Import,
    Other,
}
impl SaveEffect {
    fn for_command(command: &Cmd, current: &Config, page: usize) -> Self {
        match command {
            Cmd::Import(_) => Self::Import,
            Cmd::Locate => Self::Locate,
            Cmd::Save(c) if page == 0 => (0..2)
                .find(|&i| c.plans[i].mode != current.plans[i].mode)
                .map_or(Self::Other, |i| Self::Mode(i, c.plans[i].mode)),
            Cmd::Save(_) if page == 1 => Self::Plans,
            Cmd::Save(_) if page == 2 => Self::Coordinates,
            _ => Self::Other,
        }
    }
}
struct Pending {
    id: crate::ipc::OperationId,
    effect: SaveEffect,
    edits: Edits,
}
struct Panel {
    v: View,
    draft: Config,
    page: usize,
    focus: FocusHandle,
    next_id: std::cell::Cell<usize>,
    scroll: ScrollHandle,
    revision: u64,
    pending: Option<Pending>,
    edits: Edits,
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
    fn saved(&mut self, effect: SaveEffect, submitted: Edits, cfg: &Config) {
        match effect {
            SaveEffect::Mode(i, mode) if cfg.plans[i].mode == mode => {
                // Only the selected mode was committed, not the other drafts.
                self.draft.plans[i].mode = mode;
            }
            SaveEffect::Plans => {
                if submitted.plans == self.edits.plans {
                    self.draft.plans = cfg.plans;
                }
                self.note = "计划已保存".into();
            }
            SaveEffect::Coordinates => self.note = "手动坐标已保存".into(),
            SaveEffect::Locate | SaveEffect::Import => {
                if submitted.coords == self.edits.coords {
                    self.coords = None;
                }
                if matches!(effect, SaveEffect::Import) {
                    if submitted.plans == self.edits.plans {
                        self.editors = None;
                        self.draft = cfg.clone();
                    }
                    self.note = "已导入配置".into();
                }
            }
            _ => {}
        }
    }
    fn reconnected(&mut self, v: &View) {
        self.note = match self.pending.take() {
            Some(pending) => match &v.receipt {
                Some(r) if r.id == pending.id && !r.message.is_empty() => {
                    if crate::ipc::config_saved(&r.message) {
                        self.saved(pending.effect, pending.edits, &v.cfg);
                    }
                    format!("上次操作结果 · {}", r.message)
                }
                Some(r) if r.id == pending.id => "上次操作已处理，请核对当前状态".into(),
                _ => "上次操作结果无法确认，请核对当前设置后再操作".into(),
            },
            None => "已恢复后台连接".into(),
        };
    }
    // Both the reconnect button and the background poll can deliver the
    // first real configuration. Keep even a partially typed coordinate pair.
    fn initialize_draft(&mut self, cfg: &Config, cx: &App) {
        if self.v.started == 0 {
            self.draft = cfg.clone();
            self.editors = None;
            if !self.coords.as_ref().is_some_and(|c| c.dirty(None, cx)) {
                self.coords = None;
            }
        }
    }
    // Page navigation initializes the controls before any of their actions can run.
    // Keep them alive afterwards, including unsaved input and scroll positions.
    fn editors(&self) -> &Editors {
        self.editors.as_deref().expect("editor page initialized")
    }
    fn coords(&self) -> &Coordinates {
        self.coords.as_ref().expect("location page initialized")
    }
    fn send(&mut self, c: Cmd, cx: &mut Context<Self>) {
        let effect = SaveEffect::for_command(&c, &self.v.cfg, self.page);
        let edits = self.edits;
        let quit = matches!(c, Cmd::Quit);
        let reconnect = matches!(c, Cmd::Check);
        self.busy = true;
        self.revision += 1;
        cx.spawn(async move |this, cx| {
            let result = cx.background_executor().spawn(async move { call(c) }).await;
            let _ = this.update(cx, |s, cx| {
                s.busy = false;
                s.revision += 1;
                match result {
                    Ok(v) => {
                        s.initialize_draft(&v.cfg, cx);
                        if !s.connected && reconnect {
                            s.reconnected(&v);
                        } else if reconnect && v.msg.is_empty() {
                            s.note = "已连接后台".into()
                        }
                        s.connected = true;
                        if crate::ipc::config_saved(&v.msg) {
                            s.saved(effect, edits, &v.cfg);
                        }
                        if s.v.cfg.sampling != v.cfg.sampling {
                            s.samples.record(
                                v.cfg.sampling,
                                Local::now().timestamp(),
                                "ui",
                                s.page as u8,
                            );
                        }
                        s.v = v;
                        if quit {
                            cx.quit()
                        }
                    }
                    Err(err) => {
                        s.connected = false;
                        if let Some(e) = err.downcast_ref::<crate::ipc::Unconfirmed>() {
                            s.pending = Some(Pending {
                                id: e.0,
                                effect,
                                edits,
                            });
                        }
                        s.note = if s.pending.is_some() {
                            "命令已发送，结果待确认。重连后请核对，勿重复提交。"
                        } else if quit {
                            "退出结果待确认，请检查托盘状态"
                        } else {
                            "后台未响应，草稿仍保留"
                        }
                        .into()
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
                } else {
                    self.draft.plans[i].mode = m;
                }
            }
            Action::Reset => {
                self.draft = self.v.cfg.clone();
                self.editors().reset_times(&self.draft, w, cx);
                self.note = "已还原到上次保存的计划".into();
            }
            Action::Coords => match self.coords().values(cx) {
                Ok(pos) => {
                    let mut cfg = self.v.cfg.clone();
                    cfg.manual = Some(pos);
                    self.send(Cmd::Save(cfg), cx)
                }
                Err(err) => self.note = err.into(),
            },
            Action::Geo => {
                use windows::Devices::Geolocation::*;
                // A new request, edit, transfer or command supersedes the
                // pending permission dialog before any Locate is sent.
                self.revision += 1;
                let revision = self.revision;
                let coordinates = self.edits.coords;
                let host = self.v.started;
                let manual = self.v.cfg.manual;
                let op = (!crate::sandbox()).then(Geolocator::RequestAccessAsync);
                self.note = "正在请求定位权限…".into();
                cx.spawn(async move |this, cx| {
                    let allowed = match op {
                        Some(Ok(op)) => {
                            op.await.ok().map(|s| s == GeolocationAccessStatus::Allowed)
                        }
                        None if crate::dir().join("mock-permission").exists() => {
                            cx.background_executor().timer(Duration::from_secs(3)).await;
                            Some(true)
                        }
                        _ => None,
                    };
                    let _ = this.update(cx, |s, cx| {
                        if s.revision != revision
                            || s.edits.coords != coordinates
                            || s.busy
                            || !s.connected
                            || s.v.started != host
                            || s.v.cfg.manual != manual
                            || s.confirm.is_some()
                        {
                            return;
                        }
                        match allowed {
                            Some(true) => {
                                s.note.clear();
                                s.send(Cmd::Locate, cx)
                            }
                            Some(false) => {
                                s.note = "定位未获授权，请在 Windows 设置中检查权限".into()
                            }
                            None => s.note = "无法请求定位，请手填坐标".into(),
                        }
                        cx.notify()
                    });
                })
                .detach()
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
    fn nav_btn(
        &self,
        index: usize,
        text: &'static str,
        on: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let id = self.next_id.get();
        self.next_id.set(id + 1);
        let p = Palette::new(self.dark);
        let symbol = ['\u{e80f}', '\u{e787}', '\u{e707}', '\u{e9d9}', '\u{e713}'][index];
        let bg = if on { p.selected } else { p.shell };
        let border = if on { p.stroke_subtle } else { p.shell };
        let action = Action::Page(index);
        let hotkey = action.clone();
        div()
            .id(id)
            .focusable()
            .tab_stop(true)
            .when(id == 0, |d| d.track_focus(&self.focus))
            .flex()
            .flex_none()
            .items_center()
            .justify_start()
            .h(px(38.))
            .w_full()
            .pl(px(5.))
            .pr(px(10.))
            .gap(px(10.))
            .rounded(px(6.))
            .border_1()
            .border_color(rgb(border))
            .bg(rgb(bg))
            .cursor_pointer()
            .hover(move |d| d.bg(rgb(if on { p.selected } else { p.hover })))
            .active(move |d| d.bg(rgb(p.selected)))
            .when(on, |d| d.font_weight(FontWeight::SEMIBOLD))
            .child(
                div()
                    .w(px(3.))
                    .h(px(16.))
                    .rounded_full()
                    .when(on, |d| d.bg(rgb(p.accent))),
            )
            .child(
                div()
                    .text_color(rgb(if on { p.accent } else { p.muted }))
                    .child(glyph(symbol, 16.)),
            )
            .child(text)
            .focus_visible(move |d| d.border_color(rgb(p.ink)))
            .on_key_down(cx.listener(move |s, e: &KeyDownEvent, w, cx| {
                if matches!(e.keystroke.key.as_str(), "enter" | "space") {
                    cx.stop_propagation();
                    s.act(hotkey.clone(), w, cx);
                }
            }))
            .on_click(cx.listener(move |s, _, w, cx| s.act(action.clone(), w, cx)))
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
        let is_mode = matches!(a, Action::Mode(..) | Action::Appearance(_));
        let toggle = matches!(a, Action::AutoStart | Action::Sampling);
        let primary = matches!(
            a,
            Action::Apply | Action::Coords | Action::Connect | Action::Cancel
        );
        let destructive = matches!(a, Action::Send(Cmd::Quit) | Action::Erase)
            || (matches!(a, Action::Accept) && on);
        let paint = matches!(a, Action::Send(Cmd::Paint(0 | 1, _)));
        // GPUI accepts exactly one hover refinement per element.
        let hover: Hsla = if (is_mode || paint) && on {
            rgb(p.control).into()
        } else if primary {
            rgb(p.pressed).into()
        } else if destructive {
            rgba(p.danger_soft).into()
        } else {
            rgb(p.hover).into()
        };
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
            .rounded(px(6.))
            .border_1()
            .border_color(rgb(p.stroke))
            .bg(rgb(p.control))
            .cursor_pointer()
            .hover(move |d| d.bg(hover))
            .active(move |d| d.bg(rgb(p.selected)));
        if toggle {
            control = control
                .bg(rgb(p.surface))
                .border_color(rgb(p.surface))
                .px(px(6.))
                .gap(px(10.))
                .child(
                    div()
                        .text_size(px(13.))
                        .text_color(rgb(if on { p.ink } else { p.muted }))
                        .child(text),
                )
                .child(switch(on, p));
        } else {
            if is_mode || paint {
                let bg = if on { p.control } else { p.track };
                control = control
                    .h(px(28.))
                    .px(px(if self.compact { 9. } else { 13. }))
                    .rounded(px(5.))
                    .bg(rgb(bg))
                    .border_color(rgb(if on { p.stroke } else { bg }))
                    .when(on, |d| {
                        d.text_color(rgb(p.accent))
                            .font_weight(FontWeight::SEMIBOLD)
                            .shadow(p.control_shadow())
                    })
                    .when(!on, |d| d.text_color(rgb(p.muted)));
            } else if primary {
                control = control
                    .bg(rgb(p.accent))
                    .border_color(rgb(p.accent))
                    .text_color(rgb(p.on_accent))
                    .font_weight(FontWeight::MEDIUM);
            } else if destructive {
                control = control
                    .text_color(rgb(p.danger))
                    .border_color(rgba((p.danger << 8) | if p.is_dark { 0x45 } else { 0x38 }));
            } else if on {
                control = control
                    .bg(rgba(p.amber_soft))
                    .border_color(rgba((p.amber << 8) | if p.is_dark { 0x45 } else { 0x38 }))
                    .text_color(rgb(p.amber))
                    .font_weight(FontWeight::MEDIUM);
            }
            let (icon, icon_color) = match a {
                Action::Send(Cmd::Paint(_, true)) => (Some('\u{e706}'), Some(p.amber)),
                Action::Send(Cmd::Paint(_, false)) => (Some('\u{e708}'), Some(p.night)),
                Action::Send(Cmd::Pause) => (Some('\u{e769}'), None),
                Action::Send(Cmd::Resume | Cmd::Restore(_)) => (Some('\u{e895}'), None),
                Action::Logs => (Some('\u{e838}'), None),
                Action::Apply => (Some('\u{e74e}'), None),
                Action::Send(Cmd::Quit) => (Some('\u{e7e8}'), Some(p.danger)),
                Action::Geo => (Some('\u{e81d}'), Some(p.accent)),
                Action::Page(2) => (Some('\u{e707}'), Some(p.accent)),
                Action::Connect => (Some('\u{e72c}'), None),
                Action::Erase => (Some('\u{e74d}'), Some(p.danger)),
                Action::Transfer(Transfer::Export | Transfer::Report) => (Some('\u{ede1}'), None),
                Action::Transfer(Transfer::Import) => (Some('\u{e8b5}'), None),
                _ => (None, None),
            };
            if let Some(code) = icon {
                let mut g = glyph(code, 14.);
                if let Some(tint) = icon_color
                    && !primary
                {
                    g = g.text_color(rgb(tint));
                }
                control = control.child(g);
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
        let brand_label = col().gap(px(0.)).child(
            div()
                .font_family(family)
                .font_weight(weight)
                .text_size(px(if self.compact { 16. } else { 19. }))
                .child("LumenArc"),
        );
        let brand_label = if self.compact {
            brand_label
        } else {
            brand_label.child(
                div()
                    .text_size(px(11.))
                    .text_color(rgb(p.muted))
                    .child("晨昏线"),
            )
        };
        let mut nav = col()
            .w(px(if self.compact { 142. } else { 188. }))
            .flex_none()
            .p(px(10.))
            .pt(px(20.))
            .pb(px(12.))
            .gap(px(4.))
            .child(
                row()
                    .px(px(if self.compact { 4. } else { 10. }))
                    .mb(px(18.))
                    .gap(px(if self.compact { 7. } else { 10. }))
                    .child(brand(if self.compact { 22. } else { 28. }))
                    .child(brand_label),
            );
        for (i, name) in PAGES.iter().enumerate() {
            if i == 4 {
                nav = nav
                    .child(div().flex_1())
                    .child(div().w_full().h(px(1.)).my(px(4.)).bg(rgb(p.stroke)));
            }
            nav = nav.child(self.nav_btn(i, name, self.page == i, cx));
        }
        let (state, tone) = if !self.connected {
            ("后台未连接", StatusTone::Error)
        } else if v.storage_error
            || v.errors.iter().any(Option::is_some)
            || !v.tray
            || !v.watching
            || v.sample_error
            || self.samples.failed
        {
            ("需要检查", StatusTone::Warn)
        } else if v.high {
            ("高对比度下暂停", StatusTone::Warn)
        } else if v.state.paused {
            ("自动切换已暂停", StatusTone::Warn)
        } else {
            ("后台运行中", StatusTone::Ok)
        };
        let mut body = col()
            .px(px(pad))
            .pt(px(20.))
            .pb(px(20.))
            .gap(px(12.))
            .child(
                row()
                    .justify_between()
                    .mb(px(2.))
                    .child(
                        div()
                            .text_size(px(26.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(PAGES[self.page]),
                    )
                    .child(p.status(state, tone)),
            );
        if !self.connected {
            body = body.child(
                p.card()
                    .border_color(rgba((p.danger << 8) | if p.is_dark { 0x44 } else { 0x35 }))
                    .child(
                        row()
                            .justify_between()
                            .child(
                                row()
                                    .gap(px(10.))
                                    .child(p.icon_badge('\u{e7ba}', p.danger_soft, p.danger))
                                    .child("无法连接后台，当前显示上次读取的状态。"),
                            )
                            .child(self.btn("重新连接", Action::Connect, false, cx)),
                    ),
            );
        }
        if v.storage_error {
            body = body.child(
                row()
                    .px(px(14.))
                    .py(px(10.))
                    .rounded(px(8.))
                    .bg(rgba(p.amber_soft))
                    .border_1()
                    .border_color(rgba((p.amber << 8) | if p.is_dark { 0x3a } else { 0x2c }))
                    .gap(px(8.))
                    .child(div().text_color(rgb(p.amber)).child(glyph('\u{e7ba}', 15.)))
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(rgb(p.amber))
                            .child("文件读写异常，请检查数据目录权限。"),
                    ),
            );
        }
        for (i, error) in v.errors.iter().enumerate() {
            if let Some(error) = error {
                body = body.child(
                    row()
                        .justify_between()
                        .px(px(14.))
                        .py(px(9.))
                        .rounded(px(8.))
                        .bg(rgba(p.danger_soft))
                        .border_1()
                        .border_color(rgba((p.danger << 8) | if p.is_dark { 0x3a } else { 0x2c }))
                        .child(
                            row()
                                .gap(px(8.))
                                .child(
                                    div()
                                        .text_color(rgb(p.danger))
                                        .child(glyph('\u{e783}', 15.)),
                                )
                                .child(
                                    div()
                                        .text_size(px(13.))
                                        .text_color(rgb(p.danger))
                                        .child(error.clone()),
                                ),
                        )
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
                        .text_size(px(32.))
                        .child(now.format("%H:%M").to_string()),
                );
            let mut header = row().justify_between().child(clock);
            if pos.is_some() {
                let mut times = row().gap(px(if self.compact { 8. } else { 12. }));
                for (j, (code, label, bg, tint)) in [
                    ('\u{e706}', "日出", p.amber_soft, p.amber),
                    ('\u{e708}', "日落", p.night_soft, p.night),
                ]
                .into_iter()
                .enumerate()
                {
                    times = times.child(
                        row()
                            .px(px(if self.compact { 10. } else { 12. }))
                            .py(px(8.))
                            .gap(px(9.))
                            .rounded(px(8.))
                            .bg(rgb(p.surface_alt))
                            .border_1()
                            .border_color(rgb(p.stroke_subtle))
                            .child(p.icon_badge(code, bg, tint))
                            .child(
                                col()
                                    .gap(px(0.))
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .text_color(rgb(p.muted))
                                            .child(label),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(18.))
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
                        .gap(px(8.))
                        .child(header)
                        .child(daylight(&sc, now, p)),
                )
                .child(
                    div()
                        .mt(px(2.))
                        .text_size(px(13.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(p.muted))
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
                        .child(p.heading_tinted(icon, name, p.accent_soft, p.accent))
                        .child(modes),
                );
                let description = if held.is_some() {
                    p.badge(p.amber_soft, p.amber, detail)
                } else {
                    p.hint(detail)
                        .when(invalid, |d| d.text_color(rgb(p.danger)))
                };
                if self.page == 0 {
                    let actual = v.actual[i];
                    let picker = p
                        .group()
                        .child(self.btn("浅色", Action::Send(Cmd::Paint(i, true)), actual, cx))
                        .child(self.btn("深色", Action::Send(Cmd::Paint(i, false)), !actual, cx));
                    let mut controls = row().gap(px(8.)).child(picker);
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
                            let (sym, tint) = if j == 0 {
                                ('\u{e706}', p.amber)
                            } else {
                                ('\u{e708}', p.night)
                            };
                            let left = row()
                                .gap(px(8.))
                                .child(div().text_color(rgb(tint)).child(glyph(sym, 16.)))
                                .child(label);
                            let index = i * 2 + j;
                            let controls = if fixed {
                                self.editors().time(index, invalid, p, self.busy, cx)
                            } else {
                                row()
                                    .gap(px(8.))
                                    .child(p.muted_badge(format!(
                                        "今日 {}",
                                        if invalid {
                                            "—".into()
                                        } else {
                                            time(sc.today[j], false)
                                        }
                                    )))
                                    .child(self.editors().offset(index, self.busy))
                                    .child(p.hint("分钟"))
                            };
                            card = card.child(row().justify_between().child(left).child(controls))
                        }
                    }
                    card = card.child(p.rule()).child(
                        row()
                            .justify_between()
                            .child(description)
                            .child(p.muted_badge(format!("当前为{}", color(v.actual[i])))),
                    );
                }
                body = body.child(card)
            }
            if self.page == 0 {
                let paint = row()
                    .gap(px(8.))
                    .child(self.btn("全部浅色", Action::Send(Cmd::Paint(2, true)), false, cx))
                    .child(self.btn("全部深色", Action::Send(Cmd::Paint(2, false)), false, cx));
                let pause = row()
                    .gap(px(8.))
                    .child(self.btn("暂停", Action::Send(Cmd::Pause), v.state.paused, cx))
                    .child(self.btn("恢复计划", Action::Send(Cmd::Resume), false, cx));
                body = body.child(
                    row()
                        .justify_between()
                        .px(px(14.))
                        .py(px(10.))
                        .rounded(px(10.))
                        .bg(rgb(p.surface))
                        .border_1()
                        .border_color(rgb(p.stroke))
                        .shadow(p.card_shadow())
                        .child(paint)
                        .child(pause),
                )
            }
        } else if self.page == 2 {
            let status = if cfg.manual.is_some() {
                "已使用手动位置"
            } else if v.state.status.is_empty() {
                "尚未请求权限"
            } else {
                &v.state.status
            };
            let source_badge = if cfg.manual.is_some() {
                p.badge(p.accent_soft, p.accent, "手动坐标")
            } else if !v.state.geo && v.state.cache.is_some() {
                p.badge(p.amber_soft, p.amber, "仅使用定位缓存")
            } else if v.state.cache.is_some() {
                p.badge(p.success_soft, p.success, "Windows 定位")
            } else {
                p.muted_badge("未设置")
            };
            let coords_display = if let Some(x) = pos {
                row()
                    .gap(px(10.))
                    .child(p.stat_tile("纬度", format!("{}°", x[0])))
                    .child(p.stat_tile("经度", format!("{}°", x[1])))
            } else {
                row()
                    .px(px(12.))
                    .py(px(10.))
                    .rounded(px(7.))
                    .bg(rgb(p.surface_alt))
                    .border_1()
                    .border_color(rgb(p.stroke_subtle))
                    .child(p.hint("暂无位置 · 请使用 Windows 定位或在下方手动输入坐标"))
            };
            body = body.child(
                p.card()
                    .child(
                        row()
                            .justify_between()
                            .child(p.heading_tinted(
                                '\u{e707}',
                                "当前位置",
                                p.accent_soft,
                                p.accent,
                            ))
                            .child(source_badge),
                    )
                    .child(coords_display)
                    .child(p.rule())
                    .child(
                        row()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(status.to_string()),
                            )
                            .child(p.muted_badge(format!(
                                "上次定位 {}",
                                time(v.state.cache.map(|x| x.1), true)
                            ))),
                    )
                    .child(
                        row()
                            .gap(px(8.))
                            .child(self.btn("使用 Windows 定位", Action::Geo, false, cx))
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
                        .gap(px(8.))
                        .px(px(11.))
                        .py(px(6.))
                        .rounded(px(7.))
                        .bg(rgb(p.surface_alt))
                        .border_1()
                        .border_color(rgb(p.stroke_subtle))
                        .child(p.hint("本机时间"))
                        .child(div().text_color(rgb(p.amber)).child(glyph('\u{e706}', 15.)))
                        .child(
                            div()
                                .text_size(px(13.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(time(solar.today[0], false)),
                        )
                        .child(div().text_color(rgb(p.night)).child(glyph('\u{e708}', 15.)))
                        .child(
                            div()
                                .text_size(px(13.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(time(solar.today[1], false)),
                        ),
                );
            }
            body = body
                .child(
                    p.card()
                        .child(p.heading_tinted('\u{e70f}', "手动输入", p.accent_soft, p.accent))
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
            let mut startup = row().gap(px(8.)).child(self.btn(
                if cfg.auto { "已开启" } else { "已关闭" },
                Action::AutoStart,
                cfg.auto,
                cx,
            ));
            if cfg.auto != v.startup {
                startup = startup.child(self.btn(
                    "修复自启路径",
                    Action::Send(Cmd::RepairStartup),
                    false,
                    cx,
                ))
            }
            let appearance = row()
                .justify_between()
                .child(
                    row()
                        .gap(px(10.))
                        .child(p.icon_badge('\u{e790}', p.accent_soft, p.accent))
                        .child(
                            col()
                                .gap(px(1.))
                                .child(
                                    div()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_size(px(15.5))
                                        .child("界面外观"),
                                )
                                .child(p.hint("管理界面的浅色或深色主题")),
                        ),
                )
                .child(themes);
            let login = row()
                .justify_between()
                .child(p.heading_tinted('\u{e7e8}', "登录时自动启动", p.accent_soft, p.accent))
                .child(startup);
            let about = row()
                .justify_between()
                .child(
                    row().gap(px(10.)).child(brand(26.)).child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(15.5))
                            .child("关于晨昏线"),
                    ),
                )
                .child(p.muted_badge(concat!(
                    "LumenArc ",
                    env!("CARGO_PKG_VERSION"),
                    " · Windows x64"
                )));
            let actions = row()
                .gap(px(8.))
                .child(self.btn("打开日志目录", Action::Logs, false, cx))
                .child(self.btn("退出晨昏线", Action::Send(Cmd::Quit), false, cx));
            body = body
                .child(p.card().child(appearance))
                .child(
                    p.card()
                        .gap(px(10.))
                        .child(login)
                        .child(p.hint("后台运行时仅显示托盘图标。点击托盘图标可重新打开窗口。")),
                )
                .child(
                    p.card()
                        .gap(px(10.))
                        .child(p.heading_tinted('\u{e8b7}', "配置备份", p.accent_soft, p.accent))
                        .child(
                            p.hint(
                                "导出已保存的计划、外观和手动坐标。导入保留本机自启与采样设置。",
                            ),
                        )
                        .child(
                            row()
                                .gap(px(8.))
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
                .child(
                    p.card()
                        .gap(px(12.))
                        .child(about)
                        .child(p.rule())
                        .child(actions),
                );
        }
        let message = if v.msg == crate::ipc::STATE_PENDING
            || v.msg.starts_with(crate::ipc::BACKUP_FALLBACK)
        {
            v.msg.as_str()
        } else if !self.note.is_empty() {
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
                    .gap(px(8.))
                    .border_t_1()
                    .border_color(rgb(p.stroke))
                    .bg(rgb(p.surface))
                    .child(div().size(px(6.)).rounded_full().bg(rgb(p.accent)))
                    .child(p.hint(message.to_owned())),
            );
        }
        if self.page == 1 {
            let has_changes = self.draft.plans != cfg.plans;
            let status = if invalid_plan {
                "请修正时间或偏移"
            } else if !message.is_empty() {
                message
            } else if has_changes {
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
            let status_view = row()
                .gap(px(8.))
                .when(invalid_plan || has_changes, |r| {
                    r.child(div().size(px(7.)).rounded_full().bg(rgb(if invalid_plan {
                        p.danger
                    } else {
                        p.amber
                    })))
                })
                .child(
                    p.hint(status)
                        .when(invalid_plan, |d| d.text_color(rgb(p.danger)))
                        .when(!invalid_plan && has_changes, |d| {
                            d.text_color(rgb(p.amber)).font_weight(FontWeight::MEDIUM)
                        }),
                );
            content = content.child(
                row()
                    .flex_none()
                    .justify_between()
                    .px(px(pad))
                    .py(px(13.))
                    .bg(rgb(p.surface))
                    .border_t_1()
                    .border_color(rgb(p.stroke))
                    .child(status_view)
                    .child(row().gap(px(8.)).child(reset).child(save)),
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
    let initial = std::thread::spawn(|| {
        if crate::sandbox() && crate::dir().join("mock-first-disconnect").exists() {
            anyhow::bail!("测试首次连接失败");
        }
        call(Cmd::Get)
    });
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
                                                s.reconnected(&v)
                                            }
                                            s.initialize_draft(&v.cfg, cx);
                                            s.connected = true;
                                            minute = now;
                                            s.v = v;
                                            cx.notify()
                                        } else {
                                            s.revision += 1;
                                            s.connected = false;
                                            if s.pending.is_none() {
                                                s.note = "后台连接中断，草稿仍保留".into();
                                            }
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
                            pending: None,
                            edits: Edits::default(),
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
