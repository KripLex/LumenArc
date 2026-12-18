use super::*;
use crate::fields::{clock, coordinate, minutes, offset, pair};
use gpui_kit::component::{
    Disableable, Theme, ThemeMode, ThemeRegistry,
    button::Button,
    input::{Input, InputEvent, InputState, NumberInput},
    popover::Popover,
    scroll::ScrollableElement,
    time_field::{TimeField, TimeFieldEvent, TimeFieldState},
};

impl Edits {
    fn paste_coordinates(&mut self, item: &ClipboardItem) -> Option<[String; 2]> {
        let values = pair(&item.text()?)?;
        // InputState::set_value suppresses InputEvent::Change. Invalidate
        // any pending permission or Locate reply just as typing would.
        self.coords += 1;
        Some(values)
    }
}

pub(super) struct Editors {
    times: [Entity<TimeFieldState>; 4],
    // Both columns must keep their offset through focus and value redraws.
    scrolls: [[ScrollHandle; 2]; 4],
    offsets: [Entity<InputState>; 4],
}
pub(super) struct Coordinates {
    coordinates: [Entity<InputState>; 2],
}

pub(super) fn init_kit(cx: &mut App) {
    // Kit 0.13 compares the default monospace face to a deliberately
    // missing face. DirectWrite then refreshes the font collection for
    // each missing fallback. LumenArc has no code views, so name a face.
    let mut theme = Theme::default();
    theme.mono_font_family = "Cascadia Mono".into();
    cx.set_global(theme);
    gpui_kit::init(cx);
    gpui_kit::component::set_locale("zh-CN");
    // With a preinstalled theme, Kit leaves the two preset slots to us.
    let registry = ThemeRegistry::global(cx);
    let light = registry.default_light_theme().clone();
    let dark = registry.default_dark_theme().clone();
    let theme = Theme::global_mut(cx);
    theme.light_theme = light;
    theme.dark_theme = dark;
    Theme::change(ThemeMode::Light, None, cx);
}

pub(super) fn sync_theme(dark: bool, cx: &mut App) {
    let mode = if dark {
        ThemeMode::Dark
    } else {
        ThemeMode::Light
    };
    if Theme::global(cx).mode != mode {
        Theme::change(mode, None, cx)
    }
    let theme = Theme::global_mut(cx);
    let p = Palette::new(dark);
    theme.radius = px(6.);
    theme.font_family = "Microsoft YaHei UI".into();
    theme.ring = rgb(p.accent).into();
    theme.input = rgb(if dark { 0x555966 } else { 0xc5cdd9 }).into();
    theme.selection = rgba(if dark { 0x60cdff4d } else { 0x0067c02b }).into();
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
    pub(super) fn reset_times(&self, cfg: &Config, w: &mut Window, cx: &mut App) {
        for (i, plan) in cfg.plans.iter().enumerate() {
            self.reset_fixed(i, plan, w, cx)
        }
        for n in 0..4 {
            let plan = cfg.plans[n / 2];
            self.offsets[n].update(cx, |f, cx| {
                f.set_value(plan.offsets[n % 2].to_string(), w, cx)
            });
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
            scrolls: Default::default(),
        }
    }
    pub(super) fn valid_offsets(&self, i: usize, cx: &App) -> bool {
        (0..2).all(|j| offset(&self.offsets[2 * i + j].read(cx).value()).is_some())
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
                        s.coords().coordinates[1].focus_handle(cx).focus(w, cx)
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
                            for (field, value) in s.coords().coordinates.iter().zip(values) {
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
impl Editors {
    pub(super) fn offset(&self, index: usize, busy: bool) -> Div {
        let label = [
            "应用日出偏移",
            "应用日落偏移",
            "系统日出偏移",
            "系统日落偏移",
        ][index];
        div().flex().w(px(130.)).child(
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
        let owner = cx.weak_entity();
        let scrolls = self.scrolls[index].clone();
        let initial = minutes(state.read(cx).time());
        let handles = scrolls.clone();
        let picker = Popover::new(("clock-menu", index))
            .trigger(
                Button::new(("clock-button", index))
                    .disabled(busy)
                    .tooltip("选择小时和分钟")
                    .child(glyph('\u{e823}', 16.)),
            )
            .on_open_change(move |open, _, _| {
                if *open {
                    for (handle, n) in handles.iter().zip([initial / 60, initial % 60]) {
                        handle.scroll_to_top_of_item((n - 2).max(0) as usize);
                    }
                }
            })
            .content(move |_, _, cx| {
                let value = owner
                    .upgrade()
                    .map(|s| s.read(cx).draft.plans[index / 2].times[index % 2])
                    .unwrap_or(initial);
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
                    let mut list = div()
                        .id(("digits", part))
                        .w(px(68.))
                        .h(px(150.))
                        .overflow_y_scroll()
                        .track_scroll(scroll);
                    for n in 0..if part == 0 { 24 } else { 60 } {
                        let selected = if part == 0 {
                            value / 60 == n
                        } else {
                            value % 60 == n
                        };
                        let owner = owner.clone();
                        list = list.child(
                            div()
                                .id(n as usize)
                                .flex()
                                .items_center()
                                .justify_center()
                                .w_full()
                                .h(px(30.))
                                .cursor_pointer()
                                .rounded(px(5.))
                                .text_color(rgb(p.ink))
                                .hover(move |d| {
                                    d.bg(rgb(if selected { p.pressed } else { p.hover }))
                                })
                                .when(selected, |d| {
                                    d.bg(rgb(p.accent))
                                        .text_color(rgb(p.on_accent))
                                        .font_weight(FontWeight::SEMIBOLD)
                                })
                                .child(format!("{n:02}"))
                                .on_click(cx.listener(move |popup, _, w, cx| {
                                    let _ = owner.update(cx, |panel, cx| {
                                        panel.edits.plans += 1;
                                        let t = &mut panel.draft.plans[index / 2].times[index % 2];
                                        *t = if part == 0 {
                                            n * 60 + *t % 60
                                        } else {
                                            *t / 60 * 60 + n
                                        };
                                        let chosen = clock(*t);
                                        panel.editors().times[index]
                                            .update(cx, |state, cx| state.set_time(chosen, w, cx));
                                        panel.note.clear();
                                        cx.notify()
                                    });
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
                lists
            });
        row()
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
    use super::Edits;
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
}
