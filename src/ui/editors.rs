use super::*;
use crate::fields::{clock, coordinate, minutes, offset, pair};
use gpui_component::{
    Disableable, Theme, ThemeMode, ThemeRegistry,
    button::Button,
    input::{Input, InputEvent, InputState, NumberInput},
    popover::Popover,
    scroll::ScrollableElement,
    time_field::{TimeField, TimeFieldEvent, TimeFieldState},
};

use std::collections::BTreeMap;

impl Edits {
    fn paste_coordinates(&mut self, item: &ClipboardItem) -> Option<[String; 2]> {
        let values = pair(&item.text()?)?;
        // InputState::set_value suppresses InputEvent::Change. Invalidate
        // any pending permission or Locate reply just as typing would.
        self.coords += 1;
        Some(values)
    }
}

#[derive(Clone)]
pub(super) struct ClockState {
    scrolls: [ScrollHandle; 2],
    trigger: FocusHandle,
    scope: FocusHandle,
    columns: [FocusHandle; 2],
}
impl ClockState {
    pub(super) fn focused_trigger(&self, window: &Window, cx: &App) -> Option<WeakFocusHandle> {
        self.scope
            .contains_focused(window, cx)
            .then(|| self.trigger.downgrade())
    }
    pub(super) fn new(cx: &App) -> Self {
        Self {
            scrolls: Default::default(),
            trigger: cx.focus_handle().tab_stop(true),
            scope: cx.focus_handle(),
            columns: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
        }
    }
}

pub(super) struct Editors {
    times: [Entity<TimeFieldState>; 4],
    // Both columns must keep their offset through focus and value redraws.
    pub(super) clocks: [ClockState; 4],
    offsets: [Entity<InputState>; 4],
}
pub(super) struct Coordinates {
    coordinates: [Entity<InputState>; 2],
}

pub(super) struct PlanFields<K: Ord + Clone> {
    times: BTreeMap<(K, usize), Entity<TimeFieldState>>,
    pub(super) clocks: BTreeMap<(K, usize), ClockState>,
    offsets: BTreeMap<(K, usize), Entity<InputState>>,
}

impl<K: Ord + Clone> Default for PlanFields<K> {
    fn default() -> Self {
        Self {
            times: BTreeMap::new(),
            clocks: BTreeMap::new(),
            offsets: BTreeMap::new(),
        }
    }
}

impl<K: Ord + Clone + 'static> PlanFields<K> {
    pub(super) fn focused(&self, w: &Window, cx: &App) -> bool {
        self.times
            .values()
            .any(|f| f.focus_handle(cx).is_focused(w))
            || self
                .offsets
                .values()
                .any(|f| f.focus_handle(cx).is_focused(w))
    }

    pub(super) fn clear_key(&mut self, key: &K) {
        self.clocks.retain(|(k, _), _| k != key);
        self.times.retain(|(k, _), _| k != key);
        self.offsets.retain(|(k, _), _| k != key);
    }

    pub(super) fn clear(&mut self) {
        self.clocks.clear();
        self.times.clear();
        self.offsets.clear();
    }

    pub(super) fn valid_offsets(&self, key: &K, cx: &App) -> bool {
        self.invalid_offsets(key, cx) == [false, false]
    }

    pub(super) fn invalid_offsets(&self, key: &K, cx: &App) -> [bool; 2] {
        std::array::from_fn(|j| {
            self.offsets
                .get(&(key.clone(), j))
                .is_some_and(|f| offset(&f.read(cx).value()).is_none())
        })
    }

    pub(super) fn prepare_key<FT, FO>(
        &mut self,
        key: K,
        plan: Plan,
        w: &mut Window,
        cx: &mut Context<Panel>,
        on_time: FT,
        on_offset: FO,
    ) where
        FT: Fn(&mut Panel, usize, i32) + Clone + 'static,
        FO: Fn(&mut Panel, usize, Option<i32>) + Clone + 'static,
    {
        for j in 0..2 {
            self.clocks
                .entry((key.clone(), j))
                .or_insert_with(|| ClockState::new(cx));
            self.times.entry((key.clone(), j)).or_insert_with(|| {
                let state = cx.new(|cx| {
                    let mut f = TimeFieldState::new(w, cx);
                    f.set_time(clock(plan.times[j]), w, cx);
                    f
                });
                let on_time = on_time.clone();
                cx.subscribe(&state, move |panel, _, e: &TimeFieldEvent, cx| {
                    let TimeFieldEvent::Change(t) = e;
                    on_time(panel, j, minutes(*t));
                    panel.note.clear();
                    cx.notify();
                })
                .detach();
                state
            });
            self.offsets.entry((key.clone(), j)).or_insert_with(|| {
                let state = cx.new(|cx| {
                    InputState::new(w, cx)
                        .step(1.)
                        .min(-120.)
                        .max(120.)
                        .default_value(plan.offsets[j].to_string())
                });
                let on_offset = on_offset.clone();
                cx.subscribe(&state, move |panel, f, e: &InputEvent, cx| {
                    if matches!(e, InputEvent::Change) {
                        let parsed = offset(&f.read(cx).value());
                        on_offset(panel, j, parsed);
                        panel.note.clear();
                        cx.notify();
                    }
                })
                .detach();
                state
            });
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_rows<FR, FW>(
        &self,
        key: &K,
        plan: Plan,
        popover_base_id: usize,
        solar_preview: Option<&crate::core::Schedule>,
        time_clash: bool,
        offset_invalid: [bool; 2],
        p: Palette,
        busy: bool,
        owner: WeakEntity<Panel>,
        read_time: FR,
        write_time: FW,
    ) -> Vec<Div>
    where
        FR: Fn(&App, usize) -> i32 + Clone + 'static,
        FW: Fn(&mut Panel, usize, i32) + Clone + 'static,
    {
        let fixed = plan.mode == 1;
        let any_offset_error = offset_invalid[0] || offset_invalid[1];
        let mut rows = Vec::with_capacity(2);
        for j in 0..2 {
            let (sym, tint) = if j == 0 {
                ('\u{e706}', p.amber)
            } else {
                ('\u{e708}', p.night)
            };
            let label = if fixed {
                ["白天开始", "夜间开始"][j]
            } else {
                ["日出偏移", "日落偏移"][j]
            };
            let mut left = row()
                .gap(px(6.))
                .child(div().text_color(rgb(tint)).child(glyph(sym, 14.)))
                .child(
                    div()
                        .font_weight(FontWeight::MEDIUM)
                        .text_size(px(13.5))
                        .child(label),
                );
            if !fixed {
                let bad = any_offset_error || solar_preview.is_none_or(|sc| sc.clash);
                let preview_text = format!(
                    "今日 {}",
                    if bad {
                        "—".into()
                    } else {
                        time(solar_preview.and_then(|sc| sc.today[j]), false)
                    }
                );
                left = left.child(if bad {
                    p.muted_badge(preview_text)
                } else if j == 0 {
                    p.badge(p.amber_soft, p.amber, preview_text)
                } else {
                    p.badge(p.night_soft, p.night, preview_text)
                });
            }
            let controls = if fixed {
                let state = &self.times[&(key.clone(), j)];
                let read_time = read_time.clone();
                let write_time = write_time.clone();
                let owner = owner.clone();
                let state_entity = state.clone();
                let mut picker_row = row().gap(px(6.)).child(
                    TimeField::new(state)
                        .w(px(84.))
                        .disabled(busy)
                        .invalid(time_clash),
                );
                if let Some(clocks) = self.clocks.get(&(key.clone(), j)) {
                    let picker = clock_popover(
                        ClockOptions {
                            id: popover_base_id + j,
                            value: plan.times[j],
                            p,
                            busy,
                            compact: false,
                        },
                        clocks.clone(),
                        move |cx| read_time(cx, j),
                        move |next, w, cx| {
                            let _ = owner.update(cx, |panel, cx| {
                                write_time(panel, j, next);
                                state_entity.update(cx, |s, cx| s.set_time(clock(next), w, cx));
                                panel.note.clear();
                                cx.notify();
                            });
                        },
                    );
                    picker_row = picker_row.child(picker);
                }
                picker_row
            } else {
                row()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex()
                            .w(px(128.))
                            .rounded(px(6.))
                            .border_1()
                            .border_color(if offset_invalid[j] {
                                Hsla::from(rgb(p.danger))
                            } else {
                                rgba(0).into()
                            })
                            .child(
                                NumberInput::new(&self.offsets[&(key.clone(), j)])
                                    .disabled(busy)
                                    .accessibility_label(["日出偏移", "日落偏移"][j]),
                            ),
                    )
                    .child(p.hint("分钟"))
            };
            rows.push(
                row()
                    .justify_between()
                    .gap(px(8.))
                    .child(left)
                    .child(controls),
            );
        }
        rows
    }
}

pub(super) fn init_kit(cx: &mut App) {
    // Kit 0.13 compares the default monospace face to a deliberately
    // missing face. DirectWrite then refreshes the font collection for
    // each missing fallback. LumenArc has no code views, so name a face.
    let mut theme = Theme::default();
    theme.mono_font_family = "Cascadia Mono".into();
    cx.set_global(theme);
    gpui_component::init(cx);
    gpui_component::set_locale("zh-CN");
    // With a preinstalled theme, Kit leaves the two preset slots to us.
    let registry = ThemeRegistry::global(cx);
    let light = registry.default_light_theme().clone();
    let dark = registry.default_dark_theme().clone();
    let theme = Theme::global_mut(cx);
    theme.light_theme = light;
    theme.dark_theme = dark;
    Theme::change(ThemeMode::Light, None, cx);
}

pub(super) fn sync_theme(dark: bool, backdrop: crate::shell::BackdropState, cx: &mut App) {
    let mode = if dark {
        ThemeMode::Dark
    } else {
        ThemeMode::Light
    };
    if Theme::global(cx).mode != mode {
        Theme::change(mode, None, cx)
    }
    let p = Palette::for_backdrop(dark, backdrop);
    Theme::update(cx, |theme| {
        theme.radius = px(6.);
        theme.font_family = "Microsoft YaHei UI".into();
        theme.background = rgb(p.control).into();
        theme.foreground = rgb(p.ink).into();
        theme.popover = rgb(p.surface).into();
        theme.popover_foreground = rgb(p.ink).into();
        theme.border = rgb(p.stroke).into();
        theme.input = rgb(if backdrop.high_contrast {
            p.stroke
        } else if dark {
            0x4b4f5d
        } else {
            0xcad2df
        })
        .into();
        theme.muted = rgb(p.surface_alt).into();
        theme.muted_foreground = rgb(p.muted).into();
        theme.accent = rgb(p.hover).into();
        theme.accent_foreground = rgb(p.ink).into();
        theme.secondary = rgb(p.control).into();
        theme.secondary_hover = rgb(p.hover).into();
        theme.secondary_active = rgb(p.control_active).into();
        theme.secondary_foreground = rgb(p.ink).into();
        theme.button = rgb(p.control).into();
        theme.button_hover = rgb(p.hover).into();
        theme.button_active = rgb(p.control_active).into();
        theme.button_foreground = rgb(p.ink).into();
        theme.primary = rgb(p.accent).into();
        theme.primary_hover = rgb(p.pressed).into();
        theme.primary_foreground = rgb(p.on_accent).into();
        theme.danger = rgb(p.danger).into();
        theme.danger_foreground = rgb(p.on_accent).into();
        theme.slider_bar = rgb(p.accent).into();
        theme.slider_thumb = rgb(if dark { 0xf4f6fa } else { 0xffffff }).into();
        theme.caret = rgb(p.accent).into();
        theme.ring = rgb(p.accent).into();
        theme.selection = rgba(if dark { 0x60cdff4d } else { 0x0067c02b }).into();
        theme.scrollbar_thumb = rgba(if dark { 0xffffff2e } else { 0x0f172a24 }).into();
        theme.scrollbar_thumb_hover = rgba(if dark { 0xffffff4a } else { 0x0f172a3e }).into();
    });
}

impl Editors {
    pub(super) fn focused(&self, w: &Window, cx: &App) -> bool {
        self.times.iter().any(|f| f.focus_handle(cx).is_focused(w))
            || self
                .offsets
                .iter()
                .any(|f| f.focus_handle(cx).is_focused(w))
    }
    pub(super) fn reset_fixed(&self, i: usize, plan: &Plan, w: &mut Window, cx: &mut App) {
        for (j, &value) in plan.times.iter().enumerate() {
            self.times[i * 2 + j].update(cx, |f, cx| f.set_time(clock(value), w, cx));
        }
    }
    pub(super) fn reset_offsets(&self, i: usize, plan: &Plan, w: &mut Window, cx: &mut App) {
        for (j, &value) in plan.offsets.iter().enumerate() {
            self.offsets[i * 2 + j].update(cx, |f, cx| f.set_value(value.to_string(), w, cx));
        }
    }
    pub(super) fn reset_times(&self, cfg: &Config, w: &mut Window, cx: &mut App) {
        for (i, plan) in cfg.plans.iter().enumerate() {
            self.reset_fixed(i, plan, w, cx);
            self.reset_offsets(i, plan, w, cx);
        }
    }
    pub(super) fn new(cfg: &Config, w: &mut Window, cx: &mut Context<Panel>) -> Self {
        let times = std::array::from_fn(|index| {
            let state = cx.new(|cx| {
                let mut state = TimeFieldState::new(w, cx);
                state.set_time(clock(cfg.plans[index / 2].times[index % 2]), w, cx);
                state
            });
            cx.subscribe(&state, move |panel, _, event: &TimeFieldEvent, cx| {
                let TimeFieldEvent::Change(t) = event;
                panel.edits.plans += 1;
                panel.draft.plans[index / 2].times[index % 2] = minutes(*t);
                panel.note.clear();
                cx.notify()
            })
            .detach();
            state
        });
        let offsets = std::array::from_fn(|index| {
            let state = cx.new(|cx| {
                InputState::new(w, cx)
                    .step(1.)
                    .min(-120.)
                    .max(120.)
                    .default_value(cfg.plans[index / 2].offsets[index % 2].to_string())
            });
            cx.subscribe(&state, move |panel, state, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    panel.edits.plans += 1;
                    if let Some(n) = offset(&state.read(cx).value()) {
                        panel.draft.plans[index / 2].offsets[index % 2] = n;
                    }
                    panel.note.clear();
                    cx.notify()
                }
            })
            .detach();
            state
        });
        Self {
            times,
            offsets,
            clocks: std::array::from_fn(|_| ClockState::new(cx)),
        }
    }
    pub(super) fn valid_offsets(&self, i: usize, cx: &App) -> bool {
        (0..2).all(|j| self.offset_valid(2 * i + j, cx))
    }
    pub(super) fn offset_valid(&self, index: usize, cx: &App) -> bool {
        offset(&self.offsets[index].read(cx).value()).is_some()
    }
}

impl Coordinates {
    pub(super) fn dirty(&self, saved: Option<[f64; 2]>, cx: &App) -> bool {
        if self
            .coordinates
            .iter()
            .all(|f| f.read(cx).value().is_empty())
        {
            return saved.is_some();
        }
        !self.values(cx).is_ok_and(|values| Some(values) == saved)
    }
    pub(super) fn focused(&self, w: &Window, cx: &App) -> bool {
        self.coordinates
            .iter()
            .any(|f| f.focus_handle(cx).is_focused(w))
    }
    pub(super) fn reset(&self, saved: Option<[f64; 2]>, w: &mut Window, cx: &mut App) {
        for (i, field) in self.coordinates.iter().enumerate() {
            let text = saved.map(|v| v[i].to_string()).unwrap_or_default();
            field.update(cx, |f, cx| f.set_value(text, w, cx));
        }
    }
    pub(super) fn new(cfg: &Config, w: &mut Window, cx: &mut Context<Panel>) -> Self {
        let coordinates = std::array::from_fn(|i| {
            let field = cx.new(|cx| {
                InputState::new(w, cx)
                    .placeholder(["例 31.2304", "例 121.4737"][i])
                    .default_value(cfg.manual.map(|v| v[i].to_string()).unwrap_or_default())
            });
            cx.subscribe_in(
                &field,
                w,
                move |s, _, event: &InputEvent, w, cx| match event {
                    InputEvent::Change => {
                        s.edits.coords += 1;
                        s.note.clear();
                        cx.notify();
                    }
                    InputEvent::PressEnter { .. } if i == 0 => {
                        if let Some(coords) = s.coords() {
                            coords.coordinates[1].focus_handle(cx).focus(w, cx)
                        }
                    }
                    InputEvent::PressEnter { .. } => s.act(Action::Coords, w, cx),
                    _ => (),
                },
            )
            .detach();
            field
        });
        Self { coordinates }
    }

    pub(super) fn values(&self, cx: &App) -> Result<[f64; 2], &'static str> {
        let read = |i: usize| coordinate(&self.coordinates[i].read(cx).value(), i);
        Ok([read(0)?, read(1)?])
    }
    pub(super) fn coordinates(&self, p: Palette, busy: bool, cx: &Context<Panel>) -> Div {
        let mut fields = row().items_start().gap(px(16.));
        for i in 0..2 {
            let label = ["纬度", "经度"][i];
            let value = self.coordinates[i].read(cx).value();
            let error = coordinate(&value, i).err().filter(|_| !value.is_empty());
            let owner = cx.weak_entity();
            let input = Input::new(&self.coordinates[i])
                .aria_label(label)
                .cleanable(true)
                .disabled(busy)
                .on_paste(move |item, w, cx| {
                    owner
                        .update(cx, |s, cx| {
                            let Some(values) = s.edits.paste_coordinates(item) else {
                                return false;
                            };
                            let Some(coords) = s.coords() else {
                                return false;
                            };
                            for (field, value) in coords.coordinates.iter().zip(values) {
                                field.update(cx, |f, cx| f.set_value(value, w, cx));
                            }
                            s.note = "已填入两项坐标，请核对后保存".into();
                            cx.notify();
                            true
                        })
                        .unwrap_or(false)
                });
            let hint = error.unwrap_or(["−90° 至 90°", "−180° 至 180°"][i]);
            fields = fields.child(
                col()
                    .flex_1()
                    .min_w(px(160.))
                    .gap(px(5.))
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(p.ink))
                            .child(label),
                    )
                    .when(super::test_layout::enabled(), |d| {
                        d.child(super::test_layout::mark(label))
                    })
                    .child(input)
                    .child(
                        p.hint(hint)
                            .when(error.is_some(), |d| d.text_color(rgb(p.danger))),
                    ),
            );
        }
        fields
    }
}
pub(super) struct ClockOptions {
    pub id: usize,
    pub value: i32,
    pub p: Palette,
    pub busy: bool,
    pub compact: bool,
}

pub(super) fn step_clock_part(current: i32, part: usize, delta: i32) -> (i32, i32) {
    let modulus = if part == 0 { 24 } else { 60 };
    let cur_part = if part == 0 {
        current / 60
    } else {
        current % 60
    };
    let stepped = (cur_part + delta).rem_euclid(modulus);
    let next = if part == 0 {
        stepped * 60 + current % 60
    } else {
        current / 60 * 60 + stepped
    };
    (stepped, next)
}

pub(super) fn bound_clock_part(current: i32, part: usize, to_end: bool) -> (i32, i32) {
    let target = if !to_end {
        0
    } else if part == 0 {
        23
    } else {
        59
    };
    let next = if part == 0 {
        target * 60 + current % 60
    } else {
        current / 60 * 60 + target
    };
    (target, next)
}

pub(super) fn clock_popover(
    opts: ClockOptions,
    state: ClockState,
    read_value: impl Fn(&App) -> i32 + 'static,
    on_pick: impl Fn(i32, &mut Window, &mut App) + Clone + 'static,
) -> impl IntoElement {
    let ClockOptions {
        id,
        value: value_now,
        p,
        busy,
        compact,
    } = opts;
    let ClockState {
        scrolls,
        trigger: trigger_focus,
        scope,
        columns: [hours, minutes],
    } = state;
    let handles = scrolls.clone();
    let read_value = std::rc::Rc::new(read_value);
    let trigger = Button::new(("clock-button", id))
        .track_focus(&trigger_focus)
        .disabled(busy)
        .tooltip("选择小时和分钟")
        .when(compact, |b| b.h(px(26.)).px(px(6.)))
        .child(glyph('\u{e823}', if compact { 13.5 } else { 15. }));
    Popover::new(("clock-menu", id))
        .trigger(trigger)
        .track_focus(&hours)
        .when(busy, |popover| popover.open(false))
        .on_open_change(move |open, window, cx| {
            if *open {
                for (handle, n) in handles.iter().zip([value_now / 60, value_now % 60]) {
                    handle.scroll_to_top_of_item((n - 2).max(0) as usize);
                }
            } else {
                trigger_focus.focus(window, cx);
            }
        })
        .content(move |_, _, cx| {
            let value = read_value(cx);
            let hour = value / 60;
            let minute = value % 60;
            let mut quick = row().gap(px(4.));
            for (qi, q) in [0, 15, 30, 45].into_iter().enumerate() {
                let active = minute == q;
                let on_pick_click = on_pick.clone();
                let read_click = read_value.clone();
                let on_pick_key = on_pick.clone();
                let read_key = read_value.clone();
                quick = quick.child(
                    div()
                        .id(("clock-quick", id * 4 + qi))
                        .focusable()
                        .tab_stop(true)
                        .px(px(6.))
                        .py(px(2.))
                        .rounded(px(5.))
                        .border_1()
                        .border_color(rgb(if active { p.accent } else { p.stroke_subtle }))
                        .cursor_pointer()
                        .font_family("Segoe UI")
                        .font_features(tabular_nums())
                        .text_size(px(11.5))
                        .bg(rgb(if active { p.accent } else { p.surface_alt }))
                        .text_color(rgb(if active { p.on_accent } else { p.muted }))
                        .when(active, |d| d.font_weight(FontWeight::SEMIBOLD))
                        .hover(move |d| d.bg(rgb(if active { p.pressed } else { p.hover })))
                        .focus_visible(move |d| {
                            d.border_color(rgb(if p.high_contrast || active {
                                p.ink
                            } else {
                                p.accent
                            }))
                        })
                        .child(format!(":{q:02}"))
                        .on_key_down(cx.listener(move |popup, e: &KeyDownEvent, w, cx| {
                            match e.keystroke.key.as_str() {
                                "enter" | "space" => {
                                    cx.stop_propagation();
                                    let current = read_key(cx);
                                    on_pick_key(current / 60 * 60 + q, w, cx);
                                    popup.dismiss(w, cx);
                                    cx.notify();
                                }
                                "escape" => {
                                    cx.stop_propagation();
                                    popup.dismiss(w, cx);
                                }
                                _ => {}
                            }
                        }))
                        .on_click(cx.listener(move |popup, _, w, cx| {
                            let current = read_click(cx);
                            on_pick_click(current / 60 * 60 + q, w, cx);
                            popup.dismiss(w, cx);
                            cx.notify()
                        })),
                );
            }
            let mut lists = row().items_start().gap(px(8.)).p(px(2.));
            for (part, scroll) in scrolls.iter().enumerate() {
                if part == 1 {
                    lists = lists.child(
                        div()
                            .w(px(1.))
                            .h(px(170.))
                            .mt(px(4.))
                            .bg(rgb(p.stroke_subtle)),
                    );
                }
                let on_pick_key = on_pick.clone();
                let read_key = read_value.clone();
                let scroll_key = scroll.clone();
                let col_focus_ring = rgb(if p.high_contrast { p.ink } else { p.accent });
                // Single focusable listbox per column (roving selection) avoids an
                // 84-stop Tab trap and ensures Enter confirms the current value.
                let other = if part == 0 {
                    minutes.clone()
                } else {
                    hours.clone()
                };
                let mut list = div()
                    .id(("clock-col", id * 2 + part))
                    .track_focus(if part == 0 { &hours } else { &minutes })
                    .w(px(76.))
                    .h(px(154.))
                    .pl(px(3.))
                    .pr(px(11.))
                    .py(px(3.))
                    .rounded(px(7.))
                    .bg(p.inset_bg())
                    .border_1()
                    .border_color(p.inset_border())
                    .focus_visible(move |d| d.border_color(col_focus_ring))
                    .overflow_y_scroll()
                    .track_scroll(scroll)
                    .on_key_down(cx.listener(move |popup, e: &KeyDownEvent, w, cx| {
                        match e.keystroke.key.as_str() {
                            "up" | "down" | "pageup" | "pagedown" => {
                                cx.stop_propagation();
                                let step = match e.keystroke.key.as_str() {
                                    "up" => -1,
                                    "down" => 1,
                                    "pageup" => {
                                        if part == 0 {
                                            -6
                                        } else {
                                            -15
                                        }
                                    }
                                    _ => {
                                        if part == 0 {
                                            6
                                        } else {
                                            15
                                        }
                                    }
                                };
                                let (stepped, next) = step_clock_part(read_key(cx), part, step);
                                on_pick_key(next, w, cx);
                                scroll_key.scroll_to_top_of_item((stepped - 2).max(0) as usize);
                                cx.notify();
                            }
                            "home" | "end" => {
                                cx.stop_propagation();
                                let to_end = e.keystroke.key.as_str() == "end";
                                let (target, next) = bound_clock_part(read_key(cx), part, to_end);
                                on_pick_key(next, w, cx);
                                scroll_key.scroll_to_top_of_item((target - 2).max(0) as usize);
                                cx.notify();
                            }
                            key if (key == "right" && part == 0)
                                || (key == "left" && part == 1) =>
                            {
                                cx.stop_propagation();
                                other.focus(w, cx);
                            }
                            "enter" | "space" => {
                                cx.stop_propagation();
                                if part == 0 {
                                    other.focus(w, cx);
                                } else {
                                    popup.dismiss(w, cx);
                                }
                                cx.notify();
                            }
                            "escape" => {
                                cx.stop_propagation();
                                popup.dismiss(w, cx);
                            }
                            _ => {}
                        }
                    }));
                let modulus = if part == 0 { 24 } else { 60 };
                for n in 0..modulus {
                    let selected = if part == 0 { hour == n } else { minute == n };
                    let on_pick_click = on_pick.clone();
                    let read_click = read_value.clone();
                    list = list.child(
                        div()
                            .id(("clock-digit", (id * 2 + part) * 64 + n as usize))
                            .when(super::test_layout::enabled(), |d| {
                                d.child(super::test_layout::mark(format!("digit-{id}-{part}-{n}")))
                            })
                            .flex()
                            .items_center()
                            .justify_center()
                            .w_full()
                            .h(px(30.))
                            .cursor_pointer()
                            .rounded(px(5.))
                            .font_family("Segoe UI")
                            .font_features(tabular_nums())
                            .text_color(rgb(p.ink))
                            .hover(move |d| d.bg(rgb(if selected { p.pressed } else { p.hover })))
                            .when(selected, |d| {
                                d.bg(rgb(p.accent))
                                    .text_color(rgb(p.on_accent))
                                    .font_weight(FontWeight::SEMIBOLD)
                            })
                            .child(format!("{n:02}"))
                            .on_click(cx.listener(move |popup, _, w, cx| {
                                let current = read_click(cx);
                                let next = if part == 0 {
                                    n * 60 + current % 60
                                } else {
                                    current / 60 * 60 + n
                                };
                                on_pick_click(next, w, cx);
                                if part == 1 {
                                    popup.dismiss(w, cx)
                                }
                                cx.notify()
                            })),
                    );
                }
                lists = lists.child(
                    col()
                        .items_center()
                        .gap(px(5.))
                        .child(
                            div()
                                .text_size(px(12.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(p.muted))
                                .child(["小时", "分钟"][part]),
                        )
                        .child(list.vertical_scrollbar(scroll)),
                )
            }
            col()
                .p(px(2.))
                .gap(px(6.))
                .child(
                    row()
                        .justify_between()
                        .gap(px(12.))
                        .px(px(4.))
                        .child(
                            div()
                                .font_family("Segoe UI")
                                .font_features(tabular_nums())
                                .text_size(px(16.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(p.ink))
                                .child(format!("{hour:02}:{minute:02}")),
                        )
                        .child(quick),
                )
                .child(p.rule())
                .child(lists)
                .child(
                    div()
                        .px(px(4.))
                        .pt(px(2.))
                        .text_size(px(11.))
                        .text_color(rgb(p.muted))
                        .child("↑↓ / Home / End 调整 · ←→ 切列 · Enter 确认"),
                )
                .focus_trap(("clock-trap", id), &scope)
        })
}

impl Editors {
    pub(super) fn offset(&self, index: usize, invalid: bool, p: Palette, busy: bool) -> Div {
        let label = [
            "应用日出偏移",
            "应用日落偏移",
            "系统日出偏移",
            "系统日落偏移",
        ][index];
        div()
            .flex()
            .w(px(130.))
            .rounded(px(6.))
            .border_1()
            .border_color(if invalid {
                Hsla::from(rgb(p.danger))
            } else {
                rgba(0).into()
            })
            .when(super::test_layout::enabled(), |d| {
                d.child(super::test_layout::mark(label))
            })
            .child(
                NumberInput::new(&self.offsets[index])
                    .accessibility_label(label)
                    .disabled(busy),
            )
    }

    pub(super) fn time(
        &self,
        index: usize,
        invalid: bool,
        p: Palette,
        busy: bool,
        cx: &Context<Panel>,
    ) -> Div {
        let state = &self.times[index];
        let initial = minutes(state.read(cx).time());
        let reader = cx.weak_entity();
        let writer = cx.weak_entity();
        let picker = clock_popover(
            ClockOptions {
                id: index,
                value: initial,
                p,
                busy,
                compact: false,
            },
            self.clocks[index].clone(),
            move |cx| {
                reader
                    .upgrade()
                    .map(|s| s.read(cx).draft.plans[index / 2].times[index % 2])
                    .unwrap_or(initial)
            },
            move |next, w, cx| {
                let _ = writer.update(cx, |panel, cx| {
                    panel.edits.plans += 1;
                    panel.draft.plans[index / 2].times[index % 2] = next;
                    let chosen = clock(next);
                    if let Some(editors) = panel.editors() {
                        editors.times[index].update(cx, |state, cx| state.set_time(chosen, w, cx));
                    }
                    panel.note.clear();
                    cx.notify()
                });
            },
        );
        row()
            .when(super::test_layout::enabled(), |d| {
                d.child(super::test_layout::mark(format!("time-{index}")))
            })
            .gap(px(6.))
            .child(
                TimeField::new(state)
                    .w(px(84.))
                    .disabled(busy)
                    .invalid(invalid),
            )
            .child(picker)
    }
}

#[cfg(test)]
mod tests {
    use super::{Edits, step_clock_part};
    use gpui::ClipboardItem;
    #[test]
    fn paste_recognizes_a_pair_and_leaves_single_values_to_the_editor() {
        let paired = ClipboardItem::new_string("−33.8700， 151.2100".into());
        let mut edits = Edits::default();
        let awaiting_permission = edits.coords;
        assert_eq!(
            edits.paste_coordinates(&paired),
            Some(["-33.87".into(), "151.21".into()])
        );
        assert_ne!(edits.coords, awaiting_permission);
        let after_pair = edits.coords;
        let single = ClipboardItem::new_string("-33.8700".into());
        assert_eq!(edits.paste_coordinates(&single), None);
        assert_eq!(edits.coords, after_pair);
    }

    #[test]
    fn clock_stepping_wraps_hours_and_minutes_independently() {
        assert_eq!(step_clock_part(15, 0, -1), (23, 23 * 60 + 15));
        assert_eq!(step_clock_part(23 * 60 + 45, 0, 1), (0, 45));
        assert_eq!(step_clock_part(7 * 60, 1, -1), (59, 7 * 60 + 59));
        assert_eq!(step_clock_part(7 * 60 + 55, 1, 15), (10, 7 * 60 + 10));
        assert_eq!(super::bound_clock_part(14 * 60 + 28, 0, false), (0, 28));
        assert_eq!(
            super::bound_clock_part(14 * 60 + 28, 0, true),
            (23, 23 * 60 + 28)
        );
        assert_eq!(
            super::bound_clock_part(14 * 60 + 28, 1, false),
            (0, 14 * 60)
        );
        assert_eq!(
            super::bound_clock_part(14 * 60 + 28, 1, true),
            (59, 14 * 60 + 59)
        );
    }
}
