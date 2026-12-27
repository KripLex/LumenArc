use super::*;
use crate::{
    fields::{clock, minutes, offset},
    power::{Mode, Rules, TIMEOUTS},
};
use gpui_component::{
    Disableable,
    input::{InputEvent, InputState, NumberInput},
    slider::{Slider, SliderEvent, SliderState},
    time_field::{TimeField, TimeFieldEvent, TimeFieldState},
};
use std::collections::BTreeMap;

#[derive(Clone)]
pub(super) enum Edit {
    Source(usize),
    Schedule(u8),
    Enable,
    Unify,
    CopySupply,
    Forget(Option<String>),
    Mode(usize, u32),
    Undo,
    Save,
    Restore,
}
impl Edit {
    pub fn segment(&self) -> bool {
        matches!(self, Self::Source(_) | Self::Schedule(_) | Self::Mode(..))
    }
}
#[derive(Default)]
pub(super) struct Editor {
    pub(super) tab: usize,
    source: [usize; 3],
    times: BTreeMap<(usize, usize), Entity<TimeFieldState>>,
    pub(super) clocks: BTreeMap<(usize, usize), editors::ClockState>,
    offsets: BTreeMap<(usize, usize), Entity<InputState>>,
    duration: BTreeMap<(usize, usize), Entity<InputState>>,
    sliders: BTreeMap<(String, usize), Entity<SliderState>>,
}
fn duration(s: &str) -> Option<u32> {
    s.trim()
        .parse::<u32>()
        .ok()
        .filter(|v| *v <= 1440)
        .map(|v| v * 60)
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Reconciled {
    None,
    Reconnected,
    Uncertain,
}
impl Editor {
    pub(super) fn tab(&self) -> usize {
        self.tab
    }
    // Forget is provisional until saved. Reconcile before rendering the new
    // device list so returning, unreadable or uncertain screens cannot deadlock save.
    pub(super) fn reconcile_screens(&mut self, draft: &mut Rules, view: &View) -> Reconciled {
        if !view.power.screens_scanned {
            return Reconciled::None;
        }
        let mut restored = false;
        let mut uncertain = false;
        for (id, values) in &view.cfg.power.screens {
            if !draft.screens.contains_key(id) && !view.power.offline(id) {
                draft.screens.insert(id.clone(), *values);
                self.sliders.retain(|(screen, _), _| screen != id);
                restored = true;
                uncertain |= !view.power.screens.iter().any(|(online, _)| online == id);
            }
        }
        if !restored {
            Reconciled::None
        } else if uncertain {
            Reconciled::Uncertain
        } else {
            Reconciled::Reconnected
        }
    }
    pub(super) fn clear(&mut self, g: usize) {
        self.times.retain(|(i, _), _| *i != g);
        self.offsets.retain(|(i, _), _| *i != g);
        if g == 0 {
            self.sliders.clear()
        }
        if g == 1 {
            self.duration.clear()
        }
    }
    pub(super) fn focused(&self, w: &Window, cx: &App) -> bool {
        self.times
            .values()
            .any(|f| f.focus_handle(cx).is_focused(w))
            || self
                .offsets
                .values()
                .chain(self.duration.values())
                .any(|f| f.focus_handle(cx).is_focused(w))
    }
    fn valid(&self, r: &Rules, unavailable: &[[bool; 3]; 2], g: usize, cx: &App) -> bool {
        let plan = r.plans[g];
        (plan.mode != 2
            || self
                .offsets
                .iter()
                .all(|(&(i, _), field)| i != g || offset(&field.read(cx).value()).is_some()))
            && (g != 1
                || self.duration.iter().all(|(&(i, col), field)| {
                    unavailable[col / 2][i] || duration(&field.read(cx).value()).is_some()
                }))
    }
    fn source_invalid(&self, unavailable: &[[bool; 3]; 2], source: usize, cx: &App) -> bool {
        self.duration.iter().any(|(&(i, col), field)| {
            col / 2 == source
                && !unavailable[source][i]
                && duration(&field.read(cx).value()).is_none()
        })
    }
    pub(super) fn prepare(
        &mut self,
        r: &Rules,
        screens: &[(String, String)],
        w: &mut Window,
        cx: &mut Context<Panel>,
    ) {
        let g = self.tab;
        for j in 0..2 {
            self.clocks
                .entry((g, j))
                .or_insert_with(|| editors::ClockState::new(cx));
            self.times.entry((g, j)).or_insert_with(|| {
                let state = cx.new(|cx| {
                    let mut f = TimeFieldState::new(w, cx);
                    f.set_time(clock(r.plans[g].times[j]), w, cx);
                    f
                });
                cx.subscribe(&state, move |s, _, e: &TimeFieldEvent, cx| {
                    let TimeFieldEvent::Change(t) = e;
                    s.draft.power.plans[g].times[j] = minutes(*t);
                    s.note.clear();
                    cx.notify()
                })
                .detach();
                state
            });
            self.offsets.entry((g, j)).or_insert_with(|| {
                let state = cx.new(|cx| {
                    InputState::new(w, cx)
                        .step(1.)
                        .min(-120.)
                        .max(120.)
                        .default_value(r.plans[g].offsets[j].to_string())
                });
                cx.subscribe(&state, move |s, f, e: &InputEvent, cx| {
                    if matches!(e, InputEvent::Change) {
                        if let Some(n) = offset(&f.read(cx).value()) {
                            s.draft.power.plans[g].offsets[j] = n
                        }
                        s.note.clear();
                        cx.notify()
                    }
                })
                .detach();
                state
            });
            let col = self.source[g] * 2 + j;
            if g == 1 {
                for i in 0..3 {
                    self.duration.entry((i, col)).or_insert_with(|| {
                        let state = cx.new(|cx| {
                            InputState::new(w, cx)
                                .step(1.)
                                .min(0.)
                                .max(1440.)
                                .default_value((r.seconds[i][col] / 60).to_string())
                        });
                        cx.subscribe(&state, move |s, f, e: &InputEvent, cx| {
                            if matches!(e, InputEvent::Change) {
                                if let Some(n) = duration(&f.read(cx).value()) {
                                    s.draft.power.seconds[i][col] = n
                                }
                                s.note.clear();
                                cx.notify()
                            }
                        })
                        .detach();
                        state
                    });
                }
            }
            if g == 0 {
                for id in std::iter::once(String::new()).chain(screens.iter().map(|s| s.0.clone()))
                {
                    self.sliders.entry((id.clone(), col)).or_insert_with(|| {
                        let val = r.screens.get(&id).unwrap_or(&r.brightness)[col];
                        let state = cx.new(|_| {
                            SliderState::new()
                                .min(0.)
                                .max(100.)
                                .step(1.)
                                .default_value(val as f32)
                        });
                        cx.subscribe(&state, move |s, _, e: &SliderEvent, cx| {
                            if let SliderEvent::Change(v) = e {
                                let cfg = &mut s.draft.power;
                                let n = v.start().round() as u32;
                                if id.is_empty() {
                                    cfg.brightness[col] = n
                                } else {
                                    if !cfg.screens.contains_key(&id)
                                        && cfg.screens.len() >= crate::power::MAX_SAVED_SCREENS
                                    {
                                        s.note = "请先移除离线屏幕配置".into();
                                        s.energy.sliders.clear();
                                        cx.notify();
                                        return;
                                    }
                                    let base = cfg.brightness;
                                    cfg.screens.entry(id.clone()).or_insert(base)[col] = n
                                }
                                s.note.clear();
                                cx.notify()
                            }
                        })
                        .detach();
                        state
                    });
                }
            }
        }
    }
}
impl Panel {
    pub(super) fn power_dirty(&self, g: usize, cx: &App) -> bool {
        self.draft.power.changed(&self.v.cfg.power, g)
            || !self
                .energy
                .valid(&self.draft.power, &self.v.power.unavailable, g, cx)
    }
    fn supply_dirty(&self, g: usize, source: usize) -> bool {
        let base = source * 2;
        let d = &self.draft.power;
        let s = &self.v.cfg.power;
        match g {
            0 => {
                if d.unified {
                    d.brightness[base..base + 2] != s.brightness[base..base + 2]
                } else {
                    d.screens.iter().any(|(id, vals)| {
                        let saved = s.screens.get(id).unwrap_or(&s.brightness);
                        saved[base..base + 2] != vals[base..base + 2]
                    })
                }
            }
            1 => (0..3).any(|i| d.seconds[i][base..base + 2] != s.seconds[i][base..base + 2]),
            _ => d.modes[base..base + 2] != s.modes[base..base + 2],
        }
    }
    pub(super) fn edit_power(&mut self, a: Edit, cx: &mut Context<Self>) {
        let g = self.energy.tab;
        let dirty = self.power_dirty(g, cx);
        let d = &mut self.draft.power;
        match a {
            Edit::Source(i) => self.energy.source[g] = i,
            Edit::Schedule(mode) => {
                d.plans[g].mode = mode;
                let offsets_valid =
                    self.energy.offsets.iter().all(|(&(i, _), field)| {
                        i != g || offset(&field.read(cx).value()).is_some()
                    });
                if normalize_hidden(&mut d.plans[g], self.v.cfg.power.plans[g], offsets_valid) {
                    self.energy.times.retain(|(i, _), _| *i != g);
                    self.energy.offsets.retain(|(i, _), _| *i != g);
                }
            }
            Edit::Enable => d.enabled[g] = !d.enabled[g],
            Edit::Mode(j, n) => d.modes[j] = Mode::at(n),
            Edit::Unify => {
                d.unified = !d.unified;
                self.energy.sliders.clear();
            }
            Edit::CopySupply => {
                let src = self.energy.source[g];
                let dst = 1 - src;
                let s_base = src * 2;
                let d_base = dst * 2;
                match g {
                    0 => {
                        for j in 0..2 {
                            d.brightness[d_base + j] = d.brightness[s_base + j];
                        }
                        if !d.unified {
                            for (id, _) in &self.v.power.screens {
                                if !d.screens.contains_key(id)
                                    && d.screens.len() >= crate::power::MAX_SAVED_SCREENS
                                {
                                    continue;
                                }
                                d.screens.entry(id.clone()).or_insert(d.brightness);
                            }
                            for entry in d.screens.values_mut() {
                                for j in 0..2 {
                                    entry[d_base + j] = entry[s_base + j];
                                }
                            }
                        }
                        self.energy.sliders.clear();
                    }
                    1 => {
                        for i in 0..3 {
                            if !self.v.power.unavailable[dst][i] {
                                for j in 0..2 {
                                    d.seconds[i][d_base + j] = d.seconds[i][s_base + j];
                                }
                            }
                        }
                        self.energy.duration.clear();
                    }
                    _ => {
                        for j in 0..2 {
                            d.modes[d_base + j] = d.modes[s_base + j];
                        }
                    }
                }
                self.note = if dst == 1 {
                    "已将插电配置复制到使用电池"
                } else {
                    "已将使用电池配置复制到插电"
                }
                .into();
            }
            Edit::Forget(key) => {
                d.screens.retain(|id, _| {
                    key.as_ref().is_some_and(|k| k != id) || !self.v.power.offline(id)
                });
                self.energy.sliders.clear();
            }
            Edit::Undo => {
                if !dirty {
                    return;
                }
                d.copy_group(&self.v.cfg.power, g);
                self.energy.clear(g)
            }
            Edit::Restore => {
                if dirty {
                    self.note = "请先保存或撤销本页的更改".into()
                } else if self.v.power.originals[g].is_empty() {
                    self.note = "没有可恢复的原始设置".into()
                } else {
                    self.confirm = Some(Confirm::Power(
                        g,
                        self.v.power.revision[g],
                        self.v.power.originals[g].clone(),
                    ))
                }
            }
            Edit::Save => {
                let mut cfg = self.v.cfg.clone();
                let mut candidate = d.clone();
                if g == 0 && candidate.screens.len() > crate::power::MAX_SAVED_SCREENS {
                    self.note = "重新连接后超过 64 台配置上限，请移除离线配置或撤销更改".into();
                    return;
                }
                if g == 0
                    && let Err(reason) = candidate.include_connected(&self.v.power.screens)
                {
                    self.note = reason.into();
                    return;
                }
                if candidate.plans[g].mode == 2
                    && candidate.plans[g].times[0] == candidate.plans[g].times[1]
                {
                    candidate.plans[g].times = cfg.power.plans[g].times;
                }
                cfg.power.copy_group(&candidate, g);
                if !cfg.valid()
                    || !self
                        .energy
                        .valid(&candidate, &self.v.power.unavailable, g, cx)
                {
                    self.note = "请检查时间、偏移（±120 分钟）和超时（0–1440 分钟）".into()
                } else if cfg.solar_conflict(
                    &self.v.cfg,
                    &self.v.state,
                    &ZonedDateTime::now(),
                    false,
                ) {
                    self.note = "日出日落偏移冲突，请调整".into()
                } else if candidate.changed(&self.v.cfg.power, g) {
                    if candidate.plans[g].times != d.plans[g].times {
                        self.energy.times.retain(|(i, _), _| *i != g);
                    }
                    self.draft.power.copy_group(&candidate, g);
                    let command = if g == 0
                        && (cfg.power.screens != self.v.cfg.power.screens
                            || cfg.power.enabled[0] && !cfg.power.unified)
                    {
                        Cmd::SaveChecked(cfg, Some(self.v.power.discovery), self.v.config_revision)
                    } else {
                        Cmd::SaveChecked(cfg, None, self.v.config_revision)
                    };
                    let removed = self
                        .v
                        .cfg
                        .power
                        .screens
                        .keys()
                        .filter(|id| !candidate.screens.contains_key(*id))
                        .count();
                    if g == 0 && removed > 1 {
                        self.confirm = Some(Confirm::Safety(
                            format!("将移除 {removed} 台离线屏幕的亮度计划，保留原始亮度备份。"),
                            Box::new(command),
                        ));
                    } else {
                        self.send(command, cx)
                    }
                }
            }
        }
    }
    pub(super) fn power_overview(&self, p: Palette, cx: &mut Context<Self>) -> Div {
        let v = &self.v;
        let r = &v.power;
        let common = common_reading_time(r.readings);
        let mut card = p.card().gap(px(0.)).child(
            section_header()
                .pb(px(8.))
                .child(p.heading_tinted('\u{e9d9}', "当前状态", p.accent_soft, p.accent))
                .child(
                    row()
                        .gap(px(8.))
                        .when_some(common, |d, t| {
                            d.child(
                                p.hint(format!("更新于 {}", time(Some(t), false)))
                                    .font_features(tabular_nums())
                                    .text_size(px(12.)),
                            )
                        })
                        .child(self.power_source_badge(p))
                        .child(
                            self.btn("刷新", Action::Send(Cmd::ScanPower), cx)
                                .h(px(28.))
                                .px(px(10.)),
                        ),
                ),
        );
        let entry = |page: Page,
                     icon: char,
                     state: &'static str,
                     stamp: Option<i64>,
                     details: Div,
                     cx: &mut Context<Self>| {
            let mut title = col()
                .gap(px(2.))
                .child(div().font_weight(FontWeight::MEDIUM).child(page.title()));
            let mut notes = vec![state.to_string()];
            if common.is_none() && stamp.is_some() {
                notes.push(time(stamp, false));
            }
            let (dot_color, tint) = match state {
                "需检查" => (Some(p.danger), p.danger),
                "计划待检查" | "手动保持" | "已暂停" => (Some(p.amber), p.amber),
                "自动" => (Some(p.success), p.muted),
                _ => (Some(p.stroke), p.muted),
            };
            let mut note_row = row().gap(px(4.5));
            if let Some(dot) = dot_color {
                note_row =
                    note_row.child(div().flex_none().size(px(5.)).rounded_full().bg(rgb(dot)));
            }
            note_row = note_row.child(
                p.hint(notes.join(" · "))
                    .font_features(tabular_nums())
                    .text_color(rgb(tint))
                    .text_size(px(11.5)),
            );
            title = title.child(note_row);
            let label = row()
                .flex_nowrap()
                .gap(px(9.))
                .flex_none()
                .w(px(if self.compact { 112. } else { 135. }))
                .child(div().text_color(rgb(p.accent)).child(glyph(icon, 15.)))
                .child(title);
            let focus_ring = rgb(if p.high_contrast { p.ink } else { p.accent });
            div()
                .id(("overview-item", page as usize))
                .when(test_layout::enabled(), |d| {
                    d.child(test_layout::mark(format!("overview-{}", page.title())))
                })
                .flex()
                .items_center()
                .gap(px(10.))
                .min_h(px(44.))
                .py(px(8.))
                .px(px(8.))
                .rounded(px(7.))
                .border_1()
                .border_color(rgba(0))
                .cursor_pointer()
                .hover(move |d| d.bg(p.inset_bg()).border_color(p.inset_border()))
                .focusable()
                .tab_stop(self.confirm.is_none())
                .focus_visible(move |d| d.border_color(focus_ring))
                .on_click(cx.listener(move |s, _, w, cx| s.act(Action::Page(page), w, cx)))
                .on_key_down(cx.listener(move |s, e: &KeyDownEvent, w, cx| {
                    if matches!(e.keystroke.key.as_str(), "enter" | "space") {
                        cx.stop_propagation();
                        s.act(Action::Page(page), w, cx)
                    }
                }))
                .child(label)
                .child(details.flex_1().min_w_0())
                .child(
                    div()
                        .flex_none()
                        .text_color(rgb(p.muted))
                        .child(glyph('\u{e76c}', 12.)),
                )
        };
        let metrics = || row().gap_x(px(18.)).gap_y(px(5.));
        let state = |fault: bool, enabled: bool, held: bool| {
            if fault {
                "需检查"
            } else if !enabled {
                "手动"
            } else if v.state.paused {
                "已暂停"
            } else if held {
                "手动保持"
            } else {
                "自动"
            }
        };
        let color_state = if v.errors.iter().any(Option::is_some) {
            "需检查"
        } else if v.cfg.plans.iter().all(|pl| pl.mode == 0) {
            "手动"
        } else if v.high || v.state.paused {
            "已暂停"
        } else if v.state.holds.iter().any(Option::is_some) {
            "手动保持"
        } else if v.conflict.contains(&true)
            || v.cfg
                .plans
                .iter()
                .any(|pl| pl.mode == 2 && v.cfg.pos(&v.state).is_none())
        {
            "计划待检查"
        } else {
            "自动"
        };
        let mut colors = metrics();
        for (i, name) in ["应用", "Windows"].iter().enumerate() {
            let reading = v.color_reading(i);
            let value = match reading {
                None => div()
                    .text_size(px(13.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(p.danger))
                    .child("未知"),
                Some(light) => {
                    let (sym, tint, label) = if light {
                        ('\u{e706}', p.amber, "浅色")
                    } else {
                        ('\u{e708}', p.night, "深色")
                    };
                    row()
                        .gap(px(4.))
                        .child(div().text_color(rgb(tint)).child(glyph(sym, 12.)))
                        .child(
                            div()
                                .text_size(px(13.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(p.ink))
                                .child(label),
                        )
                }
            };
            colors = colors.child(row().gap(px(6.)).child(p.hint(*name)).child(value));
        }
        card = card.child(entry(
            Page::Colors,
            '\u{e790}',
            color_state,
            None,
            colors,
            cx,
        ));
        for g in 0..3 {
            let refresh = &v.display.monitors;
            let mode = state(
                r.faults[g]
                    || g == 0
                        && (v.display.storage_error || refresh.iter().any(|m| !m.fault.is_empty())),
                v.cfg.power.enabled[g] || g == 0 && refresh.iter().any(|m| m.rule.plan.mode != 0),
                r.held[g] || g == 0 && refresh.iter().any(|m| m.held),
            );
            let mut details = if g == 0 { col().gap(px(6.)) } else { metrics() };
            let mut count = 0;
            let mut used = vec![false; refresh.len()];
            for line in &r.status[g] {
                if g != 0
                    && r.ac
                        .is_some_and(|ac| line.starts_with(if ac { "电池" } else { "插电" }))
                {
                    continue;
                }
                let text = if g != 0 && r.ac.is_some() {
                    line.strip_prefix("插电 · ")
                        .or_else(|| line.strip_prefix("电池 · "))
                        .unwrap_or(line)
                } else {
                    line
                };
                let held = text.ends_with(" · 手动保持");
                let plain = text.strip_suffix(" · 手动保持").unwrap_or(text);
                let item = if is_warning_line(text) {
                    p.hint(text).text_color(rgb(p.amber))
                } else if let Some((label, value)) = plain.rsplit_once(" · ") {
                    if g == 0 && value.ends_with('%') {
                        let monitor = matching_monitor(&r.screens, label, refresh)
                            .filter(|&idx| !used[idx])
                            .map(|idx| {
                                used[idx] = true;
                                &refresh[idx]
                            });
                        screen_line(p, count, label, Some(value), held, monitor, self.compact)
                    } else {
                        p.readout(label, value)
                            .when(held, |d| d.text_color(rgb(p.amber)))
                    }
                } else {
                    div()
                        .text_size(px(13.))
                        .child(text.to_owned())
                        .when(held, |d| d.text_color(rgb(p.amber)))
                };
                details = details.child(item);
                count += 1;
            }
            if g == 0 {
                for (idx, m) in refresh.iter().enumerate() {
                    if used[idx] {
                        continue;
                    }
                    details = details.child(screen_line(
                        p,
                        count,
                        &m.label,
                        None,
                        false,
                        Some(m),
                        self.compact,
                    ));
                    count += 1;
                }
            }
            if count == 0 {
                details = details.child(p.hint(if r.readings[g].is_none() {
                    "等待读取…"
                } else {
                    "暂无可用读数"
                }));
            }
            card = card.child(p.rule()).child(entry(
                Page::DEVICES[g],
                section_theme(g, p).0,
                mode,
                r.readings[g],
                details,
                cx,
            ));
        }
        let devices = &v.peripherals;
        if devices.iter().any(|d| d.connected() || d.armed || d.failed) {
            let mode = state(
                devices.iter().any(|d| d.failed),
                devices.iter().enumerate().any(|(i, d)| d.plan_ready(i)),
                devices
                    .iter()
                    .enumerate()
                    .any(|(i, d)| d.plan_ready(i) && d.hold.is_some()),
            );
            let mut details = metrics();
            for (i, d) in devices.iter().enumerate() {
                if !d.connected() && !d.armed && !d.failed {
                    continue;
                }
                let slot = d.slot(i);
                let reading = d.readings[slot];
                let mut parts = vec![];
                if d.failed {
                    parts.push("调整失败".into())
                } else if !d.connected() {
                    parts.push("未连接".into())
                } else if reading.ambiguous {
                    parts.push("多个同型号接口".into())
                } else {
                    if reading.bluetooth {
                        parts.push("蓝牙".into())
                    }
                    if let Some(percent) = reading.percent {
                        parts.push(format!("{percent}%"))
                    }
                    if reading.is_charging(d.external_power) {
                        parts.push("充电中".into())
                    }
                    if !reading.bluetooth
                        && let Some(rate) = reading.rates[slot]
                    {
                        parts.push(format!("{rate} Hz"))
                    }
                    if d.hold.is_some() && d.plan_ready(i) {
                        parts.push("手动保持".into())
                    }
                    if parts.is_empty() {
                        parts.push("等待读取".into())
                    }
                }
                let tint = if d.failed {
                    p.danger
                } else if reading.is_charging(d.external_power)
                    || reading.percent.is_some_and(|v| v <= 20)
                    || reading.ambiguous
                {
                    p.amber
                } else {
                    p.ink
                };
                details = details.child(
                    p.readout(
                        v.adapters
                            .cards
                            .get(i)
                            .map_or("设备", |c| c.manifest.device.name.as_str()),
                        parts.join(" · "),
                    )
                    .text_color(rgb(tint)),
                );
            }
            card = card.child(p.rule()).child(entry(
                Page::Peripherals,
                '\u{e765}',
                mode,
                None,
                details,
                cx,
            ));
        }
        card
    }
    pub(super) fn activity_card(&self, p: Palette, cx: &mut Context<Self>) -> Div {
        let rows = &self.journal.rows;
        let filtered: Vec<_> = rows
            .iter()
            .filter(|e| self.activity_filter == 0 || e.target.category() == self.activity_filter)
            .collect();
        let count_label = if self.activity_filter == 0 {
            format!("共 {} 条", rows.len())
        } else {
            format!("{} / {} 条", filtered.len(), rows.len())
        };
        let active_categories = visible_activity_categories(rows, self.activity_filter);
        let mut head = section_header().child(
            row()
                .gap(px(8.))
                .child(p.heading_tinted('\u{e81c}', "自动化记录", p.accent_soft, p.accent))
                .child(p.soft_pill(count_label)),
        );
        if active_categories.len() >= 2 || self.activity_filter != 0 {
            let mut filter_bar = p.group().child(
                self.segment_btn(
                    "全部",
                    Action::ActivityFilter(0),
                    self.activity_filter == 0,
                    cx,
                )
                .h(px(24.))
                .px(px(if self.compact { 7. } else { 9. }))
                .text_size(px(12.)),
            );
            for cat in active_categories {
                let label = match cat {
                    1 => "颜色",
                    2 => "亮度",
                    3 => "待机",
                    4 => "电源",
                    _ => "刷新率",
                };
                filter_bar = filter_bar.child(
                    self.segment_btn(
                        label,
                        Action::ActivityFilter(cat),
                        self.activity_filter == cat,
                        cx,
                    )
                    .h(px(24.))
                    .px(px(if self.compact { 7. } else { 9. }))
                    .text_size(px(12.)),
                );
            }
            head = head.child(filter_bar);
        }
        let mut card = p.card().gap(px(8.)).child(head);
        if self.v.activity_error || self.journal.error {
            card = card.child(p.banner(
                StatusTone::Warn,
                '\u{e7ba}',
                "记录读写异常，请检查数据目录。",
            ));
        }
        if rows.is_empty() {
            return card.child(p.inset_panel().child(
                p.hint("暂无变更。颜色、亮度、刷新率、待机设置和电源模式的变化会显示在这里。"),
            ));
        }
        if filtered.is_empty() {
            return card.child(
                p.inset_panel()
                    .child(p.hint("当前分类下暂无记录，可切换到「全部」查看。")),
            );
        }
        let mut list = col().gap(px(0.));
        for (idx, entry) in filtered.iter().take(self.history_limit).enumerate() {
            if idx > 0 {
                list = list.child(p.rule());
            }
            let (cat_icon, cat_tint) = match entry.target.category() {
                1 => ('\u{e790}', p.accent),
                2 => ('\u{e706}', p.amber),
                3 => ('\u{e708}', p.night),
                5 => ('\u{e7f4}', p.accent),
                _ => ('\u{e945}', p.success),
            };
            let badge = if entry.failed {
                p.badge(
                    p.danger_soft,
                    p.danger,
                    format!("{} · 失败", entry.source.label()),
                )
            } else {
                use crate::activity::Source;
                match entry.source {
                    Source::Sunrise => p.badge(p.amber_soft, p.amber, entry.source.label()),
                    Source::Sunset => p.badge(p.night_soft, p.night, entry.source.label()),
                    Source::Manual | Source::Supply => {
                        p.badge(p.accent_soft, p.accent, entry.source.label())
                    }
                    Source::Resume | Source::Restore => {
                        p.badge(p.success_soft, p.success, entry.source.label())
                    }
                    _ => p.soft_pill(entry.source.label()),
                }
            };
            let (label, before, after) = entry.parts();
            list = list.child(
                row()
                    .justify_between()
                    .py(px(7.))
                    .px(px(6.))
                    .rounded(px(6.))
                    .hover(move |d| d.bg(p.inset_bg()))
                    .gap(px(8.))
                    .flex_wrap()
                    .child(
                        row()
                            .gap(px(10.))
                            .flex_wrap()
                            .child(div().text_color(rgb(cat_tint)).child(glyph(cat_icon, 14.)))
                            .child(
                                div()
                                    .w(px(82.))
                                    .font_family("Segoe UI")
                                    .font_features(tabular_nums())
                                    .text_size(px(12.5))
                                    .text_color(rgb(p.muted))
                                    .child(time(Some(entry.at), true)),
                            )
                            .child(
                                row()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .min_w(px(if self.compact { 82. } else { 110. }))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_size(px(13.5))
                                            .child(label),
                                    )
                                    .child(
                                        row()
                                            .flex_nowrap()
                                            .gap(px(5.))
                                            .px(px(7.))
                                            .py(px(0.5))
                                            .rounded(px(5.))
                                            .bg(p.inset_bg())
                                            .border_1()
                                            .border_color(p.inset_border())
                                            .child(
                                                div()
                                                    .font_family("Segoe UI")
                                                    .font_features(tabular_nums())
                                                    .text_size(px(12.5))
                                                    .text_color(rgb(p.muted))
                                                    .child(before),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(11.5))
                                                    .text_color(rgb(p.muted))
                                                    .child("→"),
                                            )
                                            .child(
                                                div()
                                                    .font_family("Segoe UI")
                                                    .font_features(tabular_nums())
                                                    .text_size(px(13.))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(rgb(if entry.failed {
                                                        p.danger
                                                    } else {
                                                        p.ink
                                                    }))
                                                    .child(after),
                                            ),
                                    ),
                            ),
                    )
                    .child(badge),
            );
        }
        card = card.child(list);
        if filtered.len() > 8 {
            let mut more = row().gap(px(8.)).pt(px(2.));
            if filtered.len() > self.history_limit {
                let remain = filtered.len() - self.history_limit;
                more = more.child(self.named_btn(
                    format!("查看更多（余 {remain} 条）"),
                    Action::History(self.history_limit + 24),
                    cx,
                ))
            }
            if self.history_limit > 8 {
                more = more.child(self.btn("收起", Action::History(8), cx))
            }
            card = card.child(more);
        }
        card
    }
    pub(super) fn power_source_badge(&self, p: Palette) -> Div {
        let (icon, text, bg, fg) = match self.v.power.ac.or(self.v.display.ac) {
            Some(true) => ('\u{e945}', "插电", p.accent_soft, p.accent),
            Some(false) => ('\u{e850}', "使用电池", p.amber_soft, p.amber),
            None => ('\u{e945}', "供电未知", p.night_soft, p.muted),
        };
        row()
            .flex_none()
            .gap(px(5.))
            .px(px(9.))
            .py(px(3.5))
            .rounded_full()
            .bg(rgba(bg))
            .border_1()
            .border_color(rgba((fg << 8) | if p.is_dark { 0x36 } else { 0x24 }))
            .child(div().text_color(rgb(fg)).child(glyph(icon, 12.5)))
            .child(
                div()
                    .text_size(px(12.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(fg))
                    .child(text),
            )
    }
    pub(super) fn power_page(
        &self,
        mut body: Div,
        solar_preview: Option<crate::core::Schedule>,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let busy = self.busy || self.v.verifying_save() || self.confirm.is_some();
        let e = &self.energy;
        let g = e.tab;
        let d = &self.draft.power;
        let plan = d.plans[g];
        let status = &self.v.power;
        let pos = self.v.cfg.pos(&self.v.state);
        let button = |text, edit: Edit, selected, cx: &mut Context<Panel>| {
            if edit.segment() {
                self.segment_btn(text, Action::Power(edit), selected, cx)
            } else if matches!(edit, Edit::Enable | Edit::Unify) {
                self.toggle_btn(text, Action::Power(edit), selected, cx)
            } else {
                self.btn(text, Action::Power(edit), cx)
            }
        };
        let top_right = row().gap(px(8.)).child(self.power_source_badge(p)).child(
            self.btn("重新检测", Action::Send(Cmd::ScanPower), cx)
                .h(px(28.))
                .px(px(10.)),
        );
        body = body.child(
            row()
                .min_h(px(34.))
                .justify_between()
                .child(match g {
                    0 => self.display_tabs(p, cx),
                    1 => p.hint("按时段和供电状态管理关屏、睡眠与休眠"),
                    _ => p.hint("按时段和供电状态管理 Windows 电源偏好"),
                })
                .child(top_right),
        );
        let (sec_icon, sec_bg, sec_fg) = section_theme(g, p);
        let plan_title = ["亮度计划", "待机计划", "电源模式计划"][g];
        let mut plan_head_left = row()
            .gap(px(8.))
            .child(p.heading_tinted(sec_icon, plan_title, sec_bg, sec_fg));
        if self.power_dirty(g, cx) {
            plan_head_left = plan_head_left.child(p.dot_badge(p.amber_soft, p.amber, "未保存"));
        } else if !d.enabled[g] {
            plan_head_left = plan_head_left.child(p.soft_pill("未启用"));
        } else if self.v.state.paused {
            plan_head_left = plan_head_left.child(p.dot_badge(p.amber_soft, p.amber, "已暂停"));
        } else if status.next[g].is_some() {
            plan_head_left = plan_head_left.child(p.dot_badge(
                p.success_soft,
                p.success,
                format!("下次 {}", time(status.next[g], true)),
            ));
        } else {
            plan_head_left = plan_head_left.child(p.dot_badge(p.success_soft, p.success, "已启用"));
        }
        let mut card =
            p.card()
                .gap(px(10.))
                .child(section_header().child(plan_head_left).child(button(
                    "启用计划",
                    Edit::Enable,
                    d.enabled[g],
                    cx,
                )));
        let invalid = plan.mode == 1 && plan.times[0] == plan.times[1];
        let offset_error = plan.mode == 2
            && (0..2).any(|j| offset(&e.offsets[&(g, j)].read(cx).value()).is_none());
        let mode_switch = p
            .group()
            .child(button("固定时间", Edit::Schedule(1), plan.mode == 1, cx))
            .child(button("日出日落", Edit::Schedule(2), plan.mode == 2, cx));
        let mut timing = row().flex_wrap().gap(px(12.));
        for j in 0..2 {
            let (sym, tint) = if j == 0 {
                ('\u{e706}', p.amber)
            } else {
                ('\u{e708}', p.night)
            };
            let label = row()
                .gap(px(5.))
                .child(div().text_color(rgb(tint)).child(glyph(sym, 14.)))
                .child(
                    div()
                        .text_size(px(13.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(p.ink))
                        .child(if plan.mode == 1 {
                            ["白天", "夜间"][j]
                        } else {
                            ["日出偏移", "日落偏移"][j]
                        }),
                );
            let field = if plan.mode == 1 {
                let initial = plan.times[j];
                let reader = cx.weak_entity();
                let writer = cx.weak_entity();
                let picker = super::editors::clock_popover(
                    super::editors::ClockOptions {
                        id: 100 + g * 2 + j,
                        value: initial,
                        p,
                        busy,
                        compact: false,
                    },
                    e.clocks[&(g, j)].clone(),
                    move |cx| {
                        reader
                            .upgrade()
                            .map(|s| s.read(cx).draft.power.plans[g].times[j])
                            .unwrap_or(initial)
                    },
                    move |next, w, cx| {
                        let _ = writer.update(cx, |panel, cx| {
                            panel.draft.power.plans[g].times[j] = next;
                            let chosen = clock(next);
                            if let Some(tf) = panel.energy.times.get(&(g, j)) {
                                tf.update(cx, |state, cx| state.set_time(chosen, w, cx));
                            }
                            panel.note.clear();
                            cx.notify()
                        });
                    },
                );
                row()
                    .gap(px(5.))
                    .child(label)
                    .child(
                        TimeField::new(&e.times[&(g, j)])
                            .w(px(80.))
                            .disabled(busy)
                            .invalid(invalid),
                    )
                    .child(picker)
            } else {
                let field_invalid = offset(&e.offsets[&(g, j)].read(cx).value()).is_none();
                let mut item = row()
                    .gap(px(6.))
                    .child(label)
                    .child(
                        div()
                            .flex()
                            .w(px(128.))
                            .rounded(px(6.))
                            .border_1()
                            .border_color(if field_invalid {
                                Hsla::from(rgb(p.danger))
                            } else {
                                rgba(0).into()
                            })
                            .child(
                                NumberInput::new(&e.offsets[&(g, j)])
                                    .disabled(busy)
                                    .accessibility_label(["日出偏移", "日落偏移"][j]),
                            ),
                    )
                    .child(p.hint("分钟"));
                if let Some(sc) = &solar_preview {
                    let bad = offset_error || sc.clash;
                    let preview_text = format!(
                        "今日 {}",
                        if bad {
                            "—".into()
                        } else {
                            time(sc.today[j], false)
                        }
                    );
                    item = item.child(if bad {
                        p.muted_badge(preview_text)
                    } else if j == 0 {
                        p.badge(p.amber_soft, p.amber, preview_text)
                    } else {
                        p.badge(p.night_soft, p.night, preview_text)
                    });
                }
                item
            };
            timing = timing.child(field)
        }
        let mut schedule_box = p.inset_panel().py(px(9.)).gap(px(8.));
        if plan.mode == 1 && !self.compact {
            schedule_box = schedule_box.child(
                row()
                    .justify_between()
                    .gap(px(12.))
                    .child(
                        row()
                            .gap(px(10.))
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(p.muted))
                                    .child("切换依据"),
                            )
                            .child(mode_switch),
                    )
                    .child(timing),
            );
        } else {
            schedule_box = schedule_box
                .child(
                    row()
                        .justify_between()
                        .child(
                            div()
                                .text_size(px(13.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(p.muted))
                                .child("切换依据"),
                        )
                        .child(mode_switch),
                )
                .child(timing);
        }
        let now = ZonedDateTime::now();
        let strip_sc = if plan.mode == 1 {
            Some(schedule(&now, plan, None))
        } else {
            solar_preview.clone()
        };
        if let Some(ref sc) = strip_sc {
            let strip_clash = invalid || offset_error || sc.clash;
            schedule_box =
                schedule_box.child(schedule_strip(sc, &now, strip_clash, "白天", "夜间", p));
        }
        if invalid {
            schedule_box =
                schedule_box.child(p.hint("白天和夜间时刻必须不同").text_color(rgb(p.danger)));
        } else if offset_error {
            schedule_box = schedule_box.child(
                p.hint("偏移须为 −120 到 120 之间的整数")
                    .text_color(rgb(p.danger)),
            );
        } else if plan.mode == 2 {
            if pos.is_none() {
                schedule_box = schedule_box.child(
                    row()
                        .justify_between()
                        .child(
                            p.hint("尚未设置位置，配置坐标后自动按日出日落切换")
                                .text_color(rgb(p.amber)),
                        )
                        .child(self.btn("设置位置", Action::Page(Page::Location), cx)),
                )
            } else if solar_preview.as_ref().is_some_and(|s| s.clash) {
                schedule_box = schedule_box.child(
                    p.hint("偏移导致事件重叠或逆序，请调整")
                        .text_color(rgb(p.danger)),
                );
            } else {
                schedule_box =
                    schedule_box.child(p.hint("正数延后，负数提前 · 范围 −120 至 120 分钟"))
            }
        }
        card = card.child(schedule_box);
        let ac_live = status.ac == Some(true);
        let dc_live = status.ac == Some(false);
        let active_period = strip_sc.as_ref().and_then(|sc| sc.current);
        let source_matches_live = status.ac.is_none_or(|ac| (e.source[g] == 0) == ac);
        let ac_bad = g == 1 && e.source_invalid(&status.unavailable, 0, cx);
        let dc_bad = g == 1 && e.source_invalid(&status.unavailable, 1, cx);
        let ac_dirty = self.supply_dirty(g, 0);
        let dc_dirty = self.supply_dirty(g, 1);
        let can_copy = supplies_differ(d, g, &status.unavailable, &status.screens);
        let copy_label = if e.source[g] == 0 {
            "复制到电池"
        } else {
            "复制到插电"
        };
        let mut right_tools = row().gap(px(8.));
        if g == 0 {
            right_tools = right_tools.child(button("统一亮度", Edit::Unify, d.unified, cx));
        }
        if can_copy {
            right_tools = right_tools.child(
                button(copy_label, Edit::CopySupply, false, cx)
                    .h(px(28.))
                    .px(px(if self.compact { 8. } else { 10. }))
                    .text_size(px(12.5)),
            );
        }
        let supply_tip = |bad: bool, dirty_other: bool, live: bool| -> Option<&'static str> {
            if bad {
                Some("该供电方案含无效数值")
            } else if dirty_other {
                Some("该供电方案有未保存的更改")
            } else if live {
                Some("当前系统供电状态")
            } else {
                None
            }
        };
        let ac_tip = supply_tip(ac_bad, ac_dirty && e.source[g] != 0, ac_live);
        let dc_tip = supply_tip(dc_bad, dc_dirty && e.source[g] != 1, dc_live);
        let controls = row()
            .justify_between()
            .flex_wrap()
            .gap(px(8.))
            .child(
                p.group()
                    .child(
                        button("插电", Edit::Source(0), e.source[g] == 0, cx)
                            .when(ac_bad, |b| {
                                b.child(div().size(px(5.5)).rounded_full().bg(rgb(p.danger)))
                            })
                            .when(!ac_bad && ac_dirty && e.source[g] != 0, |b| {
                                b.child(div().size(px(5.5)).rounded_full().bg(rgb(p.amber)))
                            })
                            .when(!ac_bad && !(ac_dirty && e.source[g] != 0) && ac_live, |b| {
                                b.child(div().size(px(5.5)).rounded_full().bg(rgb(p.success)))
                            })
                            .when_some(ac_tip, |b, tip| {
                                b.tooltip(move |w, cx| Tooltip::new(tip).build(w, cx))
                            }),
                    )
                    .child(
                        button("使用电池", Edit::Source(1), e.source[g] == 1, cx)
                            .when(dc_bad, |b| {
                                b.child(div().size(px(5.5)).rounded_full().bg(rgb(p.danger)))
                            })
                            .when(!dc_bad && dc_dirty && e.source[g] != 1, |b| {
                                b.child(div().size(px(5.5)).rounded_full().bg(rgb(p.amber)))
                            })
                            .when(!dc_bad && !(dc_dirty && e.source[g] != 1) && dc_live, |b| {
                                b.child(div().size(px(5.5)).rounded_full().bg(rgb(p.success)))
                            })
                            .when_some(dc_tip, |b, tip| {
                                b.tooltip(move |w, cx| Tooltip::new(tip).build(w, cx))
                            }),
                    ),
            )
            .child(right_tools);
        card = card.child(controls);
        let base = e.source[g] * 2;
        if g == 0 {
            let all = vec![(String::new(), "所有可调屏幕".to_owned())];
            let items = if d.unified { &all } else { &status.screens };
            if !d.unified && items.iter().any(|(id, _)| !d.screens.contains_key(id)) {
                card = card.child(p.banner(
                    StatusTone::Warn,
                    '\u{e946}',
                    "检测到未配置的屏幕，启用并保存本页后将纳入自动计划。",
                ));
            }
            for (id, name) in items {
                let mut line = row().gap(px(20.));
                let mut has_unverified_low = false;
                for j in 0..2 {
                    let col_idx = base + j;
                    let val = d.screens.get(id).unwrap_or(&d.brightness)[col_idx];
                    let mut is_low = false;
                    for (sid, _) in &status.screens {
                        if !d.unified && sid != id {
                            continue;
                        }
                        if let Some(actual) = status
                            .low_targets
                            .get(sid)
                            .and_then(|v| v.get(val as usize))
                        {
                            is_low = true;
                            has_unverified_low |= !status
                                .verified_low
                                .get(sid)
                                .is_some_and(|list| list.contains(actual));
                        }
                    }
                    let day = ["白天", "夜间"][j];
                    let is_now_slot = source_matches_live && active_period == Some(j == 0);
                    let (sym, tint, badge_bg) = if j == 0 {
                        ('\u{e706}', p.amber, p.amber_soft)
                    } else {
                        ('\u{e708}', p.night, p.night_soft)
                    };
                    let (pill_bg, pill_fg) = if is_low {
                        (p.amber_soft, p.amber)
                    } else {
                        (badge_bg, tint)
                    };
                    let slider_bar = if j == 0 {
                        if p.is_dark { 0xf2b44b } else { 0xe59422 }
                    } else {
                        p.night
                    };
                    line = line.child(
                        col_box()
                            .child(
                                row()
                                    .justify_between()
                                    .child(
                                        row()
                                            .gap(px(5.))
                                            .child(
                                                div().text_color(rgb(tint)).child(glyph(sym, 13.5)),
                                            )
                                            .child(p.hint(day))
                                            .when(is_now_slot, |r| {
                                                r.child(
                                                    p.badge(badge_bg, tint, "当前")
                                                        .px(px(5.5))
                                                        .py(px(0.5))
                                                        .text_size(px(10.5)),
                                                )
                                            }),
                                    )
                                    .child(
                                        row()
                                            .gap(px(3.))
                                            .px(px(7.))
                                            .py(px(1.))
                                            .rounded(px(5.))
                                            .bg(rgba(pill_bg))
                                            .font_family("Segoe UI")
                                            .font_features(tabular_nums())
                                            .text_size(px(12.5))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(pill_fg))
                                            .when(is_low, |r| r.child(glyph('\u{ea18}', 11.)))
                                            .child(format!("{val}%")),
                                    ),
                            )
                            .child(
                                Slider::new(&e.sliders[&(id.clone(), col_idx)])
                                    .bg(rgb(slider_bar))
                                    .disabled(
                                        busy || !d.unified
                                            && !d.screens.contains_key(id)
                                            && d.screens.len() >= crate::power::MAX_SAVED_SCREENS,
                                    )
                                    .accessibility_label(format!("{name} {day}亮度")),
                            ),
                    );
                }
                let can_step_now = !status.incomplete
                    && !status.pending[0]
                    && !status.screens.is_empty()
                    && status.screens.len() == status.brightness.len();
                let live_badge = (!d.unified && !can_step_now)
                    .then(|| {
                        status.status[0].iter().find_map(|entry| {
                            let rest = entry.strip_prefix(name.as_str())?.strip_prefix(" · ")?;
                            (!is_warning_line(entry)).then_some(rest)
                        })
                    })
                    .flatten();
                let mut screen_head = row().justify_between().child(
                    row()
                        .gap(px(7.))
                        .child(
                            div()
                                .text_color(rgb(p.accent))
                                .child(glyph('\u{e7f4}', 14.5)),
                        )
                        .child(
                            div()
                                .font_weight(FontWeight::MEDIUM)
                                .text_size(px(13.5))
                                .text_color(rgb(p.ink))
                                .child(name.clone()),
                        ),
                );
                if let Some(reading) = live_badge {
                    screen_head = screen_head.child(if reading.contains("手动保持") {
                        p.badge(p.amber_soft, p.amber, format!("当前 {reading}"))
                    } else {
                        p.muted_badge(format!("当前 {reading}"))
                    });
                }
                let mut slider_panel = p.inset_panel().gap(px(9.)).child(screen_head).child(line);
                if has_unverified_low {
                    slider_panel = slider_panel.child(
                        p.hint(if can_step_now {
                            "含未验证的极低亮度（≤10%），请在上方「实时亮度」中先试用确认"
                        } else {
                            "含未验证的极低亮度（≤10%），请在「当前设置」中先试用确认"
                        })
                        .text_color(rgb(p.amber)),
                    );
                }
                card = card.child(slider_panel);
            }
            if !status.screens_scanned {
                card = card.child(p.hint(if d.screens.is_empty() {
                    "正在检测显示器…"
                } else {
                    "正在检测显示器，确认设备列表后可移除离线配置。"
                }))
            } else if !d.unified && items.is_empty() {
                card = card.child(
                    p.inset_panel()
                        .child(p.hint("未检测到可调屏幕，请检查显示器连接和 DDC/CI")),
                )
            }
            let offline: Vec<_> = d
                .screens
                .iter()
                .filter(|(id, _)| status.offline(id))
                .collect();
            if !offline.is_empty() {
                let mut header = row().justify_between().child(
                    row()
                        .gap(px(8.))
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_size(px(14.))
                                .child("未检测到的屏幕"),
                        )
                        .child(p.muted_badge(format!("{} 台", offline.len()))),
                );
                if offline.len() > 1 {
                    header = header.child(button("全部移除", Edit::Forget(None), false, cx))
                }
                card = card
                    .child(p.rule())
                    .child(header)
                    .child(p.hint("移除仅影响本页草稿，保存后生效。原始亮度备份会保留。"));
                for (id, values) in offline {
                    let suffix = &id[id.len().saturating_sub(8)..];
                    card = card.child(
                        row()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(8.))
                            .px(px(12.))
                            .py(px(8.))
                            .rounded(px(7.))
                            .bg(p.inset_bg())
                            .border_1()
                            .border_color(p.inset_border())
                            .child(
                                div()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_size(px(13.5))
                                    .child(format!("屏幕 {suffix}")),
                            )
                            .child(
                                row()
                                    .gap(px(8.))
                                    .child(p.muted_badge(format!(
                                        "白天 {}%  ·  夜间 {}%",
                                        values[base],
                                        values[base + 1]
                                    )))
                                    .child(button(
                                        "移除",
                                        Edit::Forget(Some(id.clone())),
                                        false,
                                        cx,
                                    )),
                            ),
                    );
                }
            }
        } else if g == 1 {
            let mut rows = p.inset_panel().gap(px(8.));
            if !self.compact {
                rows = rows
                    .child(
                        row()
                            .justify_between()
                            .gap(px(8.))
                            .child(
                                div()
                                    .w(px(112.))
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(p.muted))
                                    .child("待机项目"),
                            )
                            .child(
                                row()
                                    .gap(px(14.))
                                    .child(
                                        row()
                                            .flex_nowrap()
                                            .w(px(184.))
                                            .gap(px(5.))
                                            .child(
                                                div()
                                                    .text_color(rgb(p.amber))
                                                    .child(glyph('\u{e706}', 13.)),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(12.))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(rgb(p.muted))
                                                    .child("白天"),
                                            )
                                            .when(
                                                source_matches_live && active_period == Some(true),
                                                |r| {
                                                    r.child(
                                                        p.badge(p.amber_soft, p.amber, "当前")
                                                            .px(px(5.5))
                                                            .py(px(0.5))
                                                            .text_size(px(10.5)),
                                                    )
                                                },
                                            ),
                                    )
                                    .child(
                                        row()
                                            .flex_nowrap()
                                            .w(px(184.))
                                            .gap(px(5.))
                                            .child(
                                                div()
                                                    .text_color(rgb(p.night))
                                                    .child(glyph('\u{e708}', 13.)),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(12.))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(rgb(p.muted))
                                                    .child("夜间"),
                                            )
                                            .when(
                                                source_matches_live && active_period == Some(false),
                                                |r| {
                                                    r.child(
                                                        p.badge(p.night_soft, p.night, "当前")
                                                            .px(px(5.5))
                                                            .py(px(0.5))
                                                            .text_size(px(10.5)),
                                                    )
                                                },
                                            ),
                                    ),
                            ),
                    )
                    .child(p.rule());
            }
            for (i, name) in TIMEOUTS.iter().enumerate() {
                if i > 0 {
                    rows = rows.child(p.rule());
                }
                let unavailable = status.unavailable[e.source[g]][i];
                let mut fields = row()
                    .flex_wrap()
                    .gap(px(if self.compact { 12. } else { 14. }));
                for j in 0..2 {
                    let day = ["白天", "夜间"][j];
                    let (sym, tint) = if j == 0 {
                        ('\u{e706}', p.amber)
                    } else {
                        ('\u{e708}', p.night)
                    };
                    let val = d.seconds[i][base + j];
                    let bad_duration = !unavailable
                        && duration(&e.duration[&(i, base + j)].read(cx).value()).is_none();
                    let unit = format_duration_unit(val, i == 2, unavailable, bad_duration);
                    let is_short =
                        !unavailable && !bad_duration && crate::safety::short_timeout(val);
                    let cell = row()
                        .flex_nowrap()
                        .when(!self.compact, |r| r.w(px(184.)))
                        .gap(px(6.))
                        .when(self.compact, |r| {
                            r.child(div().text_color(rgb(tint)).child(glyph(sym, 13.5)))
                                .child(p.hint(day))
                        })
                        .child(
                            div()
                                .flex()
                                .w(px(116.))
                                .rounded(px(6.))
                                .border_1()
                                .border_color(if bad_duration {
                                    Hsla::from(rgb(p.danger))
                                } else {
                                    rgba(0).into()
                                })
                                .child(
                                    NumberInput::new(&e.duration[&(i, base + j)])
                                        .accessibility_label(format!("{name} {day}分钟"))
                                        .disabled(busy || unavailable),
                                ),
                        )
                        .child(
                            div()
                                .w(px(60.))
                                .whitespace_nowrap()
                                .font_family("Segoe UI")
                                .font_features(tabular_nums())
                                .text_size(px(11.5))
                                .when(is_short, |d| d.font_weight(FontWeight::MEDIUM))
                                .text_color(rgb(if unavailable || bad_duration {
                                    p.danger
                                } else if is_short {
                                    p.amber
                                } else if val == 0 {
                                    p.accent
                                } else {
                                    p.muted
                                }))
                                .child(unit),
                        );
                    fields = fields.child(cell);
                }
                let timeout_icon = ['\u{e7f4}', '\u{e708}', '\u{e823}'][i];
                let timeout_label = row()
                    .flex_nowrap()
                    .gap(px(6.))
                    .child(
                        div()
                            .text_color(rgb(p.accent))
                            .child(glyph(timeout_icon, 13.5)),
                    )
                    .child(
                        div()
                            .font_weight(FontWeight::MEDIUM)
                            .text_size(px(13.5))
                            .text_color(rgb(p.ink))
                            .child(*name),
                    );
                if self.compact {
                    rows = rows.child(
                        col()
                            .gap(px(6.))
                            .child(timeout_label)
                            .child(fields.justify_between()),
                    );
                } else {
                    rows = rows.child(
                        row()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(8.))
                            .child(timeout_label.w(px(112.)))
                            .child(fields),
                    );
                }
            }
            if d.seconds
                .iter()
                .flatten()
                .any(|v| crate::safety::short_timeout(*v))
            {
                card = card.child(p.banner(
                    StatusTone::Warn,
                    '\u{e7ba}',
                    "有待机时间设为 1 分钟，可能很快关屏、睡眠或休眠。请核对插电和电池设置。",
                ));
            }
            card = card
                .child(rows)
                .child(p.hint("单位分钟 · 0 表示永不（休眠为系统自适应）"));
        } else {
            let mut rows = p.inset_panel().gap(px(8.));
            for j in 0..2 {
                if j > 0 {
                    rows = rows.child(p.rule());
                }
                let (sym, tint, soft) = if j == 0 {
                    ('\u{e706}', p.amber, p.amber_soft)
                } else {
                    ('\u{e708}', p.night, p.night_soft)
                };
                let is_now_slot = source_matches_live && active_period == Some(j == 0);
                let mut modes = p.group();
                for (i, m) in crate::power::MODES.iter().enumerate() {
                    modes = modes.child(button(
                        m,
                        Edit::Mode(base + j, i as u32),
                        d.modes[base + j] as usize == i,
                        cx,
                    ))
                }
                rows = rows.child(
                    row()
                        .justify_between()
                        .flex_wrap()
                        .gap(px(8.))
                        .child(
                            row()
                                .gap(px(7.))
                                .child(div().text_color(rgb(tint)).child(glyph(sym, 15.)))
                                .child(
                                    div()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_size(px(13.5))
                                        .child(["白天", "夜间"][j]),
                                )
                                .when(is_now_slot, |r| {
                                    r.child(
                                        p.badge(soft, tint, "当前")
                                            .px(px(5.5))
                                            .py(px(0.5))
                                            .text_size(px(10.5)),
                                    )
                                }),
                        )
                        .child(modes),
                )
            }
            card = card
                .child(rows)
                .child(p.hint("设置 Windows 电源偏好，系统可能按需临时调整。"));
        }
        let can_step_screens = g == 0
            && !status.incomplete
            && !status.pending[0]
            && !status.screens.is_empty()
            && status.screens.len() == status.brightness.len();
        let live_title = if g == 0 && can_step_screens {
            "实时亮度"
        } else {
            "当前设置"
        };
        let mut live_head = section_header().min_h(px(30.)).child(p.heading_tinted(
            if g == 0 && can_step_screens {
                '\u{e706}'
            } else {
                '\u{e9d9}'
            },
            live_title,
            if g == 0 && can_step_screens {
                p.amber_soft
            } else {
                p.accent_soft
            },
            if g == 0 && can_step_screens {
                p.amber
            } else {
                p.accent
            },
        ));
        if !status.originals[g].is_empty() {
            live_head = live_head.child(
                button("恢复原始设置", Edit::Restore, false, cx)
                    .h(px(28.))
                    .px(px(10.))
                    .text_size(px(12.5))
                    .tooltip(|w, cx| {
                        Tooltip::new("恢复启用前的系统原值并停用本页计划，已配置的规则会保留")
                            .build(w, cx)
                    }),
            );
        }
        let mut live = p.card().gap(px(10.)).child(live_head);
        if self.v.cfg.power.enabled[g] && self.v.state.paused {
            live = live.child(p.banner(
                StatusTone::Warn,
                '\u{e769}',
                "计划已暂停，当前显示上次读数。可重新检测或在侧栏恢复自动化。",
            ));
        }
        if status.status[g].is_empty() {
            live = live.child(p.inset_panel().child(p.hint("正在读取设备与系统设置…")))
        } else if can_step_screens {
            let mut alerts = Vec::new();
            let mut offline_names = Vec::new();
            for line in &status.status[g] {
                if !is_reading_tile(line) {
                    alerts.push(line.as_str());
                } else if let Some(name) = line.strip_suffix(" · 离线") {
                    offline_names.push(name);
                }
            }
            let mut screen_list = col().gap(px(8.));
            for (idx, ((id, name), &level)) in
                status.screens.iter().zip(&status.brightness).enumerate()
            {
                if idx > 0 {
                    screen_list = screen_list.child(p.rule());
                }
                let held_screen = status.status[0]
                    .iter()
                    .any(|entry| entry.starts_with(name.as_str()) && entry.contains("手动保持"));
                let adjust = |increase| {
                    Action::Send(Cmd::StepBrightness(id.clone(), status.discovery, increase))
                };
                let values = if d.unified {
                    Some(&d.brightness)
                } else {
                    d.screens.get(id)
                };
                let low: std::collections::BTreeSet<_> = values
                    .into_iter()
                    .flatten()
                    .copied()
                    .filter_map(|pct| status.low_targets.get(id)?.get(pct as usize).copied())
                    .collect();
                let bar_color = if level <= crate::safety::LOW {
                    p.amber
                } else {
                    p.accent
                };
                let (model, suffix) = screen_name(name);
                let full_name = name.clone();
                let mut screen_item = col().gap(px(6.)).child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(12.))
                        .child(
                            row()
                                .flex_none()
                                .w(px(if self.compact { 152. } else { 196. }))
                                .id(("brightness-device", idx))
                                .tooltip(move |w, cx| Tooltip::new(full_name.clone()).build(w, cx))
                                .gap(px(6.))
                                .child(
                                    div()
                                        .flex_none()
                                        .text_color(rgb(p.accent))
                                        .child(glyph('\u{e7f4}', 14.)),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_size(px(13.5))
                                        .child(model.to_owned()),
                                )
                                .when_some(suffix, |r, suffix| {
                                    r.child(p.soft_pill(suffix.to_owned()))
                                })
                                .when(held_screen, |r| {
                                    r.child(
                                        p.badge(p.amber_soft, p.amber, "保持")
                                            .px(px(6.))
                                            .py(px(1.))
                                            .text_size(px(10.5)),
                                    )
                                }),
                        )
                        .child(div().flex_1().min_w(px(48.)).child(p.progress_bar_h(
                            level as f32 / 100.,
                            bar_color,
                            7.,
                        )))
                        .child(
                            row()
                                .flex_none()
                                .gap(px(6.))
                                .child(
                                    self.btn_disabled("−5%", adjust(false), level == 0, cx)
                                        .h(px(26.))
                                        .px(px(9.))
                                        .text_size(px(12.5))
                                        .tooltip(|w, cx| Tooltip::new("降低 5% 亮度").build(w, cx)),
                                )
                                .child(
                                    div()
                                        .w(px(42.))
                                        .when(test_layout::enabled(), |d| {
                                            d.child(test_layout::mark(format!("brightness-{idx}")))
                                        })
                                        .flex()
                                        .justify_center()
                                        .font_family("Segoe UI")
                                        .font_features(tabular_nums())
                                        .text_size(px(13.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .when(level <= crate::safety::LOW, |d| {
                                            d.text_color(rgb(p.amber))
                                        })
                                        .child(format!("{level}%")),
                                )
                                .child(
                                    self.btn_disabled("+5%", adjust(true), level >= 100, cx)
                                        .h(px(26.))
                                        .px(px(9.))
                                        .text_size(px(12.5))
                                        .tooltip(|w, cx| Tooltip::new("提高 5% 亮度").build(w, cx)),
                                ),
                        ),
                );
                if !low.is_empty() {
                    let mut options = row().gap(px(8.)).flex_wrap().child(
                        div()
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(p.muted))
                            .child("极低亮度验证"),
                    );
                    for pct in low {
                        if status
                            .verified_low
                            .get(id)
                            .is_some_and(|v| v.contains(&pct))
                        {
                            options = options.child(
                                p.badge(p.success_soft, p.success, format!("{pct}% 已验证"))
                                    .font_family("Segoe UI")
                                    .text_size(px(11.5)),
                            );
                        } else {
                            options = options.child(
                                self.named_btn(
                                    format!("试用 {pct}%"),
                                    Action::Send(Cmd::TestLow(id.clone(), status.discovery, pct)),
                                    cx,
                                )
                                .h(px(24.))
                                .px(px(8.))
                                .text_size(px(12.)),
                            );
                        }
                    }
                    let trial_tip = if self.v.safety.confirm_low {
                        format!("{} 秒未确认自动恢复", self.v.safety.seconds)
                    } else {
                        "已关闭手动确认".into()
                    };
                    screen_item = screen_item.child(
                        row()
                            .justify_between()
                            .gap(px(8.))
                            .pl(px(20.))
                            .child(options)
                            .child(p.hint(trial_tip).text_size(px(12.))),
                    );
                }
                screen_list = screen_list.child(screen_item);
            }
            live = live.child(screen_list);
            if !offline_names.is_empty() {
                live = live
                    .child(p.rule())
                    .child(render_offline_strip(&offline_names, p));
            }
            for line in alerts {
                live = live.child(render_status_item(line, p, false));
            }
        } else if g == 1 {
            let mut ac_items = Vec::new();
            let mut dc_items = Vec::new();
            let mut other_tiles = row().flex_wrap().gap(px(8.));
            let mut has_other = false;
            let mut alerts = Vec::new();
            for line in &status.status[g] {
                if is_reading_tile(line) {
                    if let Some(rest) = line.strip_prefix("插电 · ") {
                        ac_items.push(rest);
                    } else if let Some(rest) = line.strip_prefix("电池 · ") {
                        dc_items.push(rest);
                    } else {
                        other_tiles = other_tiles.child(render_status_item(line, p, self.compact));
                        has_other = true;
                    }
                } else {
                    alerts.push(line.as_str());
                }
            }
            let mut supply_rows = col().gap(px(8.));
            let mut rendered_rows = 0usize;
            for (is_ac, items, label, icon) in [
                (true, ac_items, "插电", '\u{e945}'),
                (false, dc_items, "电池", '\u{e850}'),
            ] {
                if items.is_empty() {
                    continue;
                }
                if rendered_rows > 0 {
                    supply_rows = supply_rows.child(p.rule());
                }
                rendered_rows += 1;
                let active_supply = status.ac == Some(is_ac);
                let tint = if is_ac { p.accent } else { p.amber };
                let soft = if is_ac { p.accent_soft } else { p.amber_soft };
                let mut metrics_row = row().flex_1().min_w_0().gap_x(px(16.)).gap_y(px(4.));
                for item in items {
                    metrics_row = metrics_row.child(render_inline_reading(item, p));
                }
                supply_rows = supply_rows.child(
                    row()
                        .gap(px(10.))
                        .px(px(6.))
                        .py(px(4.))
                        .rounded(px(6.))
                        .when(active_supply, |r| r.bg(p.inset_bg()))
                        .child(
                            row()
                                .flex_none()
                                .w(px(if self.compact { 84. } else { 104. }))
                                .gap(px(6.))
                                .child(
                                    div()
                                        .text_color(rgb(if active_supply { tint } else { p.muted }))
                                        .child(glyph(icon, 13.5)),
                                )
                                .child(
                                    div()
                                        .text_size(px(13.))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(if active_supply {
                                            p.ink
                                        } else {
                                            p.muted
                                        }))
                                        .child(label),
                                )
                                .when(active_supply, |r| {
                                    r.child(
                                        p.badge(soft, tint, "当前")
                                            .px(px(5.5))
                                            .py(px(1.))
                                            .text_size(px(10.5)),
                                    )
                                }),
                        )
                        .child(metrics_row),
                );
            }
            if rendered_rows > 0 {
                live = live.child(supply_rows);
            }
            if has_other {
                live = live.child(other_tiles);
            }
            for line in alerts {
                live = live.child(render_status_item(line, p, false));
            }
        } else {
            let mut summary = row().flex_wrap().gap(px(10.));
            let mut has_tiles = false;
            let mut offline_names = Vec::new();
            let mut alerts = Vec::new();
            for line in &status.status[g] {
                if is_reading_tile(line) {
                    if g == 0
                        && let Some(name) = line.strip_suffix(" · 离线")
                    {
                        offline_names.push(name);
                    } else if let Some((supply_label, rest)) = line.split_once(" · ")
                        && matches!(supply_label, "插电" | "电池")
                    {
                        let is_ac = supply_label == "插电";
                        let active_supply = status.ac == Some(is_ac);
                        let tint = if is_ac { p.accent } else { p.amber };
                        let soft = if is_ac { p.accent_soft } else { p.amber_soft };
                        let icon = if is_ac { '\u{e945}' } else { '\u{e850}' };
                        let held = rest.ends_with(" · 手动保持");
                        let value = rest.strip_suffix(" · 手动保持").unwrap_or(rest);
                        summary = summary.child(
                            row()
                                .flex_1()
                                .min_w(px(180.))
                                .justify_between()
                                .px(px(11.))
                                .py(px(7.))
                                .rounded(px(7.))
                                .bg(p.inset_bg())
                                .border_1()
                                .border_color(if active_supply {
                                    rgba((tint << 8) | if p.is_dark { 0x52 } else { 0x3a }).into()
                                } else {
                                    p.inset_border()
                                })
                                .child(
                                    row()
                                        .gap(px(6.))
                                        .child(
                                            div()
                                                .text_color(rgb(if active_supply {
                                                    tint
                                                } else {
                                                    p.muted
                                                }))
                                                .child(glyph(icon, 13.5)),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(13.))
                                                .text_color(rgb(if active_supply {
                                                    p.ink
                                                } else {
                                                    p.muted
                                                }))
                                                .child(supply_label.to_owned()),
                                        )
                                        .when(active_supply, |r| {
                                            r.child(
                                                p.badge(soft, tint, "当前")
                                                    .px(px(5.5))
                                                    .py(px(1.))
                                                    .text_size(px(10.5)),
                                            )
                                        }),
                                )
                                .child(
                                    row()
                                        .gap(px(6.))
                                        .child(
                                            div()
                                                .text_size(px(13.5))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(rgb(if held { p.amber } else { p.ink }))
                                                .child(value.to_owned()),
                                        )
                                        .when(held, |r| {
                                            r.child(
                                                p.badge(p.amber_soft, p.amber, "保持")
                                                    .px(px(5.))
                                                    .py(px(0.5))
                                                    .text_size(px(10.5)),
                                            )
                                        }),
                                ),
                        );
                    } else {
                        summary = summary.child(render_status_item(line, p, self.compact));
                    }
                    has_tiles = true;
                } else {
                    alerts.push(line.as_str());
                }
            }
            if has_tiles {
                live = live.child(summary);
            }
            if !offline_names.is_empty() {
                if has_tiles {
                    live = live.child(p.rule());
                }
                live = live.child(render_offline_strip(&offline_names, p));
            }
            for line in alerts {
                live = live.child(render_status_item(line, p, false));
            }
        }
        if g == 0 && can_step_screens {
            body.child(live).child(card)
        } else {
            body.child(card).child(live)
        }
    }
    pub(super) fn power_footer(
        &self,
        p: Palette,
        pad: f32,
        solar_clash: bool,
        message: &str,
        cx: &mut Context<Self>,
    ) -> Div {
        if self.v.verifying_removal.is_some() {
            return div()
                .flex_none()
                .w_full()
                .px(px(pad))
                .py(px(15.))
                .border_t_1()
                .border_color(rgb(p.stroke))
                .bg(p.card_bg())
                .child(
                    row()
                        .w_full()
                        .max_w(px(1020.))
                        .mx_auto()
                        .gap(px(8.))
                        .child(div().size(px(7.)).rounded_full().bg(rgb(p.accent)))
                        .child(p.hint("正在核对屏幕，保存完成前无法撤销或重复提交")),
                );
        }
        let invalid_tab = solar_clash
            || !self.energy.valid(
                &self.draft.power,
                &self.v.power.unavailable,
                self.energy.tab,
                cx,
            )
            || (self.draft.power.plans[self.energy.tab].mode == 1
                && self.draft.power.plans[self.energy.tab].times[0]
                    == self.draft.power.plans[self.energy.tab].times[1]);
        let dirty = self.power_dirty(self.energy.tab, cx);
        let enroll = self.energy.tab == 0
            && self.draft.power.enabled[0]
            && !self.draft.power.unified
            && self
                .v
                .power
                .screens
                .iter()
                .any(|(id, _)| !self.draft.power.screens.contains_key(id));
        let msg_error = !message.is_empty() && is_error_message(message);
        let msg_warn = !message.is_empty() && !msg_error && is_warning_message(message);
        let dot_color = if invalid_tab || msg_error {
            p.danger
        } else if msg_warn || dirty {
            p.amber
        } else {
            p.success
        };
        let status_text = if invalid_tab {
            "请修正本页中的无效数值"
        } else if enroll && !dirty && !msg_error && !msg_warn {
            "新屏幕可加入计划"
        } else if !message.is_empty() {
            message
        } else if dirty {
            "有未保存的更改"
        } else {
            "已保存"
        };
        let text_tone = if invalid_tab || msg_error {
            Some(p.danger)
        } else if msg_warn || dirty {
            Some(p.amber)
        } else {
            None
        };
        self.sticky_footer(
            p,
            pad,
            FooterStatus {
                dot_color,
                text: status_text,
                text_tone,
                show_kbd: !invalid_tab && (dirty || enroll),
            },
            row()
                .gap(px(8.))
                .child(self.undo_btn("撤销更改", Action::Power(Edit::Undo), dirty, cx))
                .child(
                    self.primary_btn(
                        "保存本页",
                        Action::Power(Edit::Save),
                        !(dirty || enroll) || invalid_tab,
                        cx,
                    )
                    .when(invalid_tab, |b| b.cursor_not_allowed()),
                ),
        )
    }
}

fn screen_name(label: &str) -> (&str, Option<&str>) {
    match label.rsplit_once(" · ") {
        Some((model, id)) if id.len() == 4 && id.bytes().all(|b| b.is_ascii_hexdigit()) => {
            (model, Some(id))
        }
        _ => (label, None),
    }
}
fn supplies_differ(
    d: &Rules,
    g: usize,
    unavailable: &[[bool; 3]; 2],
    screens: &[(String, String)],
) -> bool {
    match g {
        0 => {
            if d.unified {
                d.brightness[0..2] != d.brightness[2..4]
            } else {
                d.brightness[0..2] != d.brightness[2..4]
                    || d.screens.values().any(|vals| vals[0..2] != vals[2..4])
                    || screens.iter().any(|(id, _)| {
                        let vals = d.screens.get(id).unwrap_or(&d.brightness);
                        vals[0..2] != vals[2..4]
                    })
            }
        }
        1 => (0..3).any(|i| {
            !unavailable[0][i] && !unavailable[1][i] && d.seconds[i][0..2] != d.seconds[i][2..4]
        }),
        _ => d.modes[0..2] != d.modes[2..4],
    }
}

fn render_inline_reading(item: &str, p: Palette) -> Div {
    let held = item.ends_with(" · 手动保持");
    let plain = item.strip_suffix(" · 手动保持").unwrap_or(item);
    if let Some((label, value)) = plain.rsplit_once(" · ") {
        let mut r = p
            .readout(label, value)
            .when(held, |d| d.text_color(rgb(p.amber)));
        if held {
            r = r.child(
                p.badge(p.amber_soft, p.amber, "保持")
                    .px(px(5.))
                    .py(px(0.5))
                    .text_size(px(10.5)),
            );
        }
        r
    } else {
        p.hint(item)
    }
}

fn visible_activity_categories(
    rows: &std::collections::VecDeque<crate::activity::Change>,
    active_filter: u8,
) -> Vec<u8> {
    let mut present = [false; 6];
    for entry in rows {
        let cat = entry.target.category() as usize;
        if (1..present.len()).contains(&cat) {
            present[cat] = true;
        }
    }
    if (1..present.len()).contains(&(active_filter as usize)) {
        present[active_filter as usize] = true;
    }
    (1..=5).filter(|&cat| present[cat as usize]).collect()
}

fn common_reading_time(times: [Option<i64>; 3]) -> Option<i64> {
    let first = times[0]?;
    times.iter().all(|t| *t == Some(first)).then_some(first)
}

// The refresh key adds resolution and rotation to the full brightness ID.
// A four-character label suffix alone isn't a unique identifier.
fn matching_monitor(
    screens: &[(String, String)],
    label: &str,
    monitors: &[crate::refresh::Monitor],
) -> Option<usize> {
    let mut screens = screens.iter().filter(|(_, name)| name == label);
    let (id, _) = screens.next()?;
    if screens.next().is_some() {
        return None;
    }
    let mut matches = monitors
        .iter()
        .enumerate()
        .filter(|(_, m)| m.screen_id() == Some(id.as_str()));
    let (idx, _) = matches.next()?;
    matches.next().is_none().then_some(idx)
}

fn screen_line(
    p: Palette,
    index: usize,
    label: &str,
    level: Option<&str>,
    held: bool,
    monitor: Option<&crate::refresh::Monitor>,
    compact: bool,
) -> Div {
    let mut values = row().gap_x(px(14.)).gap_y(px(3.));
    if let Some(level) = level {
        let pct = level.strip_suffix('%').and_then(|s| s.parse::<u32>().ok());
        let mut bright_item = row().flex_nowrap().gap(px(6.)).child(
            row()
                .flex_nowrap()
                .gap(px(6.))
                .text_size(px(13.))
                .text_color(rgb(if held { p.amber } else { p.ink }))
                .child(p.hint("亮度"))
                .child(
                    div()
                        .min_w(px(36.))
                        .font_family("Segoe UI")
                        .font_features(tabular_nums())
                        .font_weight(FontWeight::MEDIUM)
                        .child(level.to_owned()),
                ),
        );
        if !compact && let Some(pct) = pct {
            let fill = if held || pct <= crate::safety::LOW {
                p.amber
            } else {
                p.accent
            };
            bright_item = bright_item.child(div().w(px(36.)).child(p.progress_bar_h(
                pct as f32 / 100.,
                fill,
                4.5,
            )));
        }
        values = values.child(bright_item);
        if held {
            values = values.child(p.hint("手动保持").text_color(rgb(p.amber)));
        }
    }
    if let Some(m) = monitor {
        values = values.child(p.readout("刷新率", crate::refresh::hz(m.mhz)));
        if !m.fault.is_empty() {
            values = values.child(p.hint("需检查").text_color(rgb(p.danger)))
        } else if m.held {
            values = values.child(p.hint("手动保持").text_color(rgb(p.amber)))
        }
    }
    let name = if label.starts_with("Generic PnP Monitor") {
        monitor.map(|m| m.label.as_str()).unwrap_or(label)
    } else {
        label
    };
    let name_owned = name.to_string();
    let tip = name_owned.clone();
    row()
        .gap_x(px(10.))
        .gap_y(px(3.))
        .child(
            div()
                .id(("overview-screen", index))
                .w(px(if compact { 108. } else { 144. }))
                .text_size(px(13.))
                .truncate()
                .child(name_owned)
                .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx)),
        )
        .child(values)
}

const MAX_INLINE_OFFLINE: usize = 4;

fn format_duration_unit(secs: u32, is_hibernate: bool, unavailable: bool, bad: bool) -> String {
    if unavailable {
        "不可用".into()
    } else if bad {
        "无效".into()
    } else if secs == 0 {
        if is_hibernate {
            "自适应".into()
        } else {
            "永不".into()
        }
    } else {
        let mins = secs / 60;
        if mins >= 60 {
            if mins.is_multiple_of(60) {
                format!("分 ({}h)", mins / 60)
            } else {
                format!("分 ({}h{}m)", mins / 60, mins % 60)
            }
        } else {
            "分钟".into()
        }
    }
}

fn offline_summary_label(total: usize) -> Option<String> {
    (total > MAX_INLINE_OFFLINE).then(|| format!("等共 {total} 台已断开（可在下方管理）"))
}

fn render_offline_strip(names: &[&str], p: Palette) -> Div {
    let mut strip = row().flex_wrap().gap(px(6.)).child(
        div()
            .text_size(px(12.))
            .text_color(rgb(p.muted))
            .child("离线屏幕"),
    );
    for name in names.iter().take(MAX_INLINE_OFFLINE) {
        strip = strip.child(p.muted_badge((*name).to_owned()).px(px(8.)).py(px(2.)));
    }
    if let Some(summary) = offline_summary_label(names.len()) {
        strip = strip.child(p.soft_pill(summary));
    }
    strip
}

fn section_theme(g: usize, p: Palette) -> (char, u32, u32) {
    match g {
        0 => ('\u{e706}', p.amber_soft, p.amber),
        1 => ('\u{e823}', p.accent_soft, p.accent),
        _ => ('\u{e945}', p.night_soft, p.night),
    }
}
fn is_warning_line(line: &str) -> bool {
    [
        "失败",
        "无法",
        "不支持",
        "冲突",
        "未找到",
        "备份",
        "尚未",
        "变化",
        "已停止",
        "暂不",
        "请先",
        "重试",
        "异常",
        "未恢复",
        "不符",
        "跳过",
    ]
    .iter()
    .any(|k| line.contains(k))
}
fn is_reading_tile(line: &str) -> bool {
    !is_warning_line(line) && line.contains(" · ")
}
fn render_status_item(line: &str, p: Palette, compact: bool) -> Div {
    if is_warning_line(line) {
        return p.banner(StatusTone::Warn, '\u{e7ba}', line);
    }
    if let Some((head, tail)) = line.rsplit_once(" · ") {
        let (label, value, tag) = if tail == "手动保持" {
            if let Some((name, val)) = head.rsplit_once(" · ") {
                (name, val, Some(("手动保持", p.amber_soft, p.amber)))
            } else {
                (head, tail, None)
            }
        } else if tail == "离线" {
            (head, "离线", None)
        } else {
            (head, tail, None)
        };
        let chip = p.metric_chip(label, value, tag);
        if compact {
            return chip.min_w(px(136.));
        }
        return chip;
    }
    if line.contains("已恢复") {
        return p.banner(StatusTone::Ok, '\u{e73e}', line);
    }
    p.hint(line)
}
fn col_box() -> Div {
    col().flex_1().min_w(px(200.)).gap(px(6.))
}

#[cfg(test)]
mod tests {
    use super::{Editor, Reconciled, Rules, View};

    #[test]
    fn device_suffix_survives_model_truncation() {
        for id in ["a83f", "B927"] {
            let label = format!("DELL · UltraSharp U2723QE · {id}");
            assert_eq!(
                super::screen_name(&label),
                ("DELL · UltraSharp U2723QE", Some(id))
            );
        }
        assert_eq!(super::screen_name("内置屏幕"), ("内置屏幕", None));
    }
    #[test]
    fn screen_pairing_uses_full_identity_and_rejects_ambiguity() {
        use crate::refresh::Monitor;
        let screens = vec![("screen-11119fa8".into(), "内置屏幕 · 9fa8".into())];
        let mut monitors = vec![Monitor {
            key: "screen-22229fa8-1920x1080-1".into(),
            ..Default::default()
        }];
        assert_eq!(
            super::matching_monitor(&screens, &screens[0].1, &monitors),
            None
        );
        monitors.push(Monitor {
            key: "screen-11119fa8-1920x1080-1".into(),
            ..Default::default()
        });
        assert_eq!(
            super::matching_monitor(&screens, &screens[0].1, &monitors),
            Some(1)
        );
        monitors.push(monitors[1].clone());
        assert_eq!(
            super::matching_monitor(&screens, &screens[0].1, &monitors),
            None
        );
    }

    #[test]
    fn shared_timestamp_requires_a_complete_snapshot() {
        assert_eq!(super::common_reading_time([Some(30); 3]), Some(30));
        assert_eq!(super::common_reading_time([None, Some(30), Some(30)]), None);
        assert_eq!(
            super::common_reading_time([Some(30), Some(31), Some(30)]),
            None
        );
    }

    #[test]
    fn reconnect_only_cancels_removal_of_saved_non_offline_profiles() {
        let mut view = View::default();
        let saved = [33, 25, 22, 15];
        for id in ["returning", "unreadable", "absent", "edited"] {
            view.cfg.power.screens.insert(id.into(), saved);
        }
        for id in ["returning", "edited", "new"] {
            view.power.screens.push((id.into(), id.into()));
        }
        view.power.unreadable.insert("unreadable".into());
        let mut draft = Rules::default();
        draft.screens.insert("edited".into(), [52; 4]);
        let mut editor = Editor::default();
        // Before discovery finishes, keep pending removals intact.
        assert_eq!(
            editor.reconcile_screens(&mut draft, &view),
            Reconciled::None
        );
        assert_eq!(draft.screens.len(), 1);
        view.power.screens_scanned = true;
        // Restoring an online screen while an unrelated screen is unreadable still reports Reconnected.
        draft.screens.insert("unreadable".into(), saved);
        assert_eq!(
            editor.reconcile_screens(&mut draft, &view),
            Reconciled::Reconnected
        );
        assert_eq!(draft.screens["returning"], saved);
        draft.screens.remove("unreadable");
        assert_eq!(
            editor.reconcile_screens(&mut draft, &view),
            Reconciled::Uncertain
        );
        assert_eq!(draft.screens["unreadable"], saved);
        assert_eq!(draft.screens["edited"], [52; 4]);
        assert!(!draft.screens.contains_key("absent"));
        assert_eq!(draft.screens.len(), 3);
        assert_eq!(
            editor.reconcile_screens(&mut draft, &view),
            Reconciled::None
        );
        view.power.incomplete = true;
        assert_eq!(
            editor.reconcile_screens(&mut draft, &view),
            Reconciled::Uncertain
        );
        assert_eq!(draft.screens["absent"], saved);
    }

    #[test]
    fn activity_filter_lists_only_populated_and_active_categories() {
        use crate::activity::{Change, Source, Target};
        use std::collections::VecDeque;

        let mut rows = VecDeque::new();
        assert!(super::visible_activity_categories(&rows, 0).is_empty());
        assert_eq!(super::visible_activity_categories(&rows, 3), vec![3]);
        rows.push_back(Change {
            at: 1,
            target: Target::App,
            before: 0,
            after: 1,
            source: Source::Schedule,
            failed: false,
        });
        assert_eq!(super::visible_activity_categories(&rows, 0), vec![1]);
        rows.push_back(Change {
            at: 2,
            target: Target::Refresh(1),
            before: 60_000,
            after: 120_000,
            source: Source::Manual,
            failed: false,
        });
        assert_eq!(super::visible_activity_categories(&rows, 0), vec![1, 5]);
        assert_eq!(super::visible_activity_categories(&rows, 2), vec![1, 2, 5]);
    }

    #[test]
    fn supplies_differ_detects_matching_and_diverging_profiles() {
        use crate::power::Mode;
        let mut r = Rules::default();
        let avail = [[false; 3]; 2];
        assert!(super::supplies_differ(&r, 0, &avail, &[]));
        r.brightness = [70, 40, 70, 40];
        assert!(!super::supplies_differ(&r, 0, &avail, &[]));
        r.unified = false;
        r.screens.insert("scr-1".into(), [70, 40, 50, 40]);
        assert!(super::supplies_differ(&r, 0, &avail, &[]));

        r.seconds = [[600, 300, 600, 300]; 3];
        assert!(!super::supplies_differ(&r, 1, &avail, &[]));
        r.seconds[0][2] = 120;
        assert!(super::supplies_differ(&r, 1, &avail, &[]));
        let unavail = [[true, false, false], [false, false, false]];
        assert!(!super::supplies_differ(&r, 1, &unavail, &[]));

        r.modes = [
            Mode::Balanced,
            Mode::Efficiency,
            Mode::Balanced,
            Mode::Efficiency,
        ];
        assert!(!super::supplies_differ(&r, 2, &avail, &[]));
        r.modes[2] = Mode::Performance;
        assert!(super::supplies_differ(&r, 2, &avail, &[]));
    }

    #[test]
    fn standby_duration_units_and_offline_strip_summary_format_cleanly() {
        assert_eq!(super::format_duration_unit(0, false, false, false), "永不");
        assert_eq!(super::format_duration_unit(0, true, false, false), "自适应");
        assert_eq!(
            super::format_duration_unit(600, false, false, false),
            "分钟"
        );
        assert_eq!(
            super::format_duration_unit(3600, false, false, false),
            "分 (1h)"
        );
        assert_eq!(
            super::format_duration_unit(5400, false, false, false),
            "分 (1h30m)"
        );
        assert_eq!(
            super::format_duration_unit(7200, false, false, false),
            "分 (2h)"
        );
        assert_eq!(
            super::format_duration_unit(600, false, true, false),
            "不可用"
        );
        assert_eq!(super::format_duration_unit(600, false, false, true), "无效");
        assert_eq!(super::offline_summary_label(0), None);
        assert_eq!(super::offline_summary_label(4), None);
        assert_eq!(
            super::offline_summary_label(64).as_deref(),
            Some("等共 64 台已断开（可在下方管理）")
        );
    }
}
