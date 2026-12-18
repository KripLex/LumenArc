//! Windows 11 Fluent 2 surfaces and shared components across all five pages.
use crate::core::Schedule;
use chrono::{DateTime, Local, Timelike};
use gpui::{prelude::*, *};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum StatusTone {
    Ok,
    Warn,
    Error,
}

#[derive(Clone, Copy)]
pub struct Palette {
    pub is_dark: bool,
    pub shell: u32,
    pub page: u32,
    pub surface: u32,
    pub surface_alt: u32,
    pub stroke: u32,
    pub stroke_subtle: u32,
    pub ink: u32,
    pub muted: u32,
    pub control: u32,
    pub hover: u32,
    pub selected: u32,
    pub accent: u32,
    pub accent_soft: u32,
    pub on_accent: u32,
    pub pressed: u32,
    pub track: u32,
    pub danger: u32,
    pub danger_soft: u32,
    pub success: u32,
    pub success_soft: u32,
    pub amber: u32,
    pub amber_soft: u32,
    pub night: u32,
    pub night_soft: u32,
    pub shadow_card: u32,
    pub shadow_control: u32,
}

impl Palette {
    pub fn new(dark: bool) -> Self {
        if dark {
            Self {
                is_dark: true,
                shell: 0x1c1d21,
                page: 0x222328,
                surface: 0x2b2d34,
                surface_alt: 0x24262c,
                stroke: 0x3a3d47,
                stroke_subtle: 0x333640,
                ink: 0xf4f6fa,
                muted: 0xa3aab8,
                control: 0x363943,
                hover: 0x404450,
                selected: 0x313643,
                accent: 0x60cdff,
                accent_soft: 0x60cdff22,
                on_accent: 0x002436,
                pressed: 0x4cb8eb,
                track: 0x1e2026,
                danger: 0xff99a4,
                danger_soft: 0xff99a41e,
                success: 0x6ccb8d,
                success_soft: 0x6ccb8d1c,
                amber: 0xffcd70,
                amber_soft: 0xffcd701f,
                night: 0x8ea4e6,
                night_soft: 0x8ea4e622,
                shadow_card: 0x00000030,
                shadow_control: 0x00000028,
            }
        } else {
            Self {
                is_dark: false,
                shell: 0xedf2f8,
                page: 0xf6f8fc,
                surface: 0xffffff,
                surface_alt: 0xf3f6fa,
                stroke: 0xe1e6ee,
                stroke_subtle: 0xedf0f5,
                ink: 0x181b20,
                muted: 0x5b6472,
                control: 0xffffff,
                hover: 0xeaf0f7,
                selected: 0xe2ebf6,
                accent: 0x0067c0,
                accent_soft: 0x0067c016,
                on_accent: 0xffffff,
                pressed: 0x0056a3,
                track: 0xe8edf4,
                danger: 0xc42b1c,
                danger_soft: 0xc42b1c14,
                success: 0x0f7b40,
                success_soft: 0x0f7b4016,
                amber: 0xb25e02,
                amber_soft: 0xf59e0b1c,
                night: 0x4a63a8,
                night_soft: 0x4a63a818,
                shadow_card: 0x0f172a0b,
                shadow_control: 0x0f172a0d,
            }
        }
    }

    pub fn card_shadow(self) -> Vec<BoxShadow> {
        vec![BoxShadow {
            color: rgba(self.shadow_card).into(),
            offset: point(px(0.), px(1.)),
            blur_radius: px(3.),
            spread_radius: px(0.),
            inset: false,
        }]
    }

    pub fn control_shadow(self) -> Vec<BoxShadow> {
        vec![BoxShadow {
            color: rgba(self.shadow_control).into(),
            offset: point(px(0.), px(1.)),
            blur_radius: px(2.),
            spread_radius: px(0.),
            inset: false,
        }]
    }

    pub fn card(self) -> Div {
        col()
            .flex_none()
            .p(px(16.))
            .gap(px(12.))
            .bg(rgb(self.surface))
            .rounded(px(10.))
            .border_1()
            .border_color(rgb(self.stroke))
            .shadow(self.card_shadow())
    }

    pub fn hint(self, text: impl Into<String>) -> Div {
        div()
            .text_size(px(13.))
            .text_color(rgb(self.muted))
            .child(text.into())
    }

    pub fn group(self) -> Div {
        row()
            .gap(px(3.))
            .p(px(3.))
            .rounded(px(7.))
            .bg(rgb(self.track))
            .border_1()
            .border_color(rgb(self.stroke_subtle))
    }

    pub fn rule(self) -> Div {
        div().w_full().h(px(1.)).bg(rgb(self.stroke_subtle))
    }

    pub fn badge(self, bg_rgba: u32, fg_rgb: u32, text: impl Into<String>) -> Div {
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(5.))
            .px(px(9.))
            .py(px(3.))
            .rounded_full()
            .bg(rgba(bg_rgba))
            .text_size(px(12.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(rgb(fg_rgb))
            .child(text.into())
    }

    pub fn muted_badge(self, text: impl Into<String>) -> Div {
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(5.))
            .px(px(9.))
            .py(px(3.))
            .rounded_full()
            .bg(rgb(self.surface_alt))
            .border_1()
            .border_color(rgb(self.stroke_subtle))
            .text_size(px(12.))
            .text_color(rgb(self.muted))
            .child(text.into())
    }

    pub fn status(self, text: &'static str, tone: StatusTone) -> Div {
        let (dot, bg, fg) = match tone {
            StatusTone::Ok => (self.success, self.success_soft, self.success),
            StatusTone::Warn => (self.amber, self.amber_soft, self.amber),
            StatusTone::Error => (self.danger, self.danger_soft, self.danger),
        };
        row()
            .flex_none()
            .gap(px(7.))
            .px(px(11.))
            .py(px(5.))
            .rounded_full()
            .bg(rgba(bg))
            .border_1()
            .border_color(rgba((fg << 8) | if self.is_dark { 0x36 } else { 0x26 }))
            .child(div().size(px(7.)).rounded_full().bg(rgb(dot)))
            .child(
                div()
                    .text_size(px(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(fg))
                    .child(text),
            )
    }

    pub fn icon_badge(self, code: char, bg_rgba: u32, fg_rgb: u32) -> Div {
        div()
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .size(px(30.))
            .rounded(px(7.))
            .bg(rgba(bg_rgba))
            .text_color(rgb(fg_rgb))
            .child(glyph(code, 16.))
    }

    pub fn heading_tinted(self, code: char, text: &'static str, bg_rgba: u32, fg_rgb: u32) -> Div {
        row()
            .gap(px(10.))
            .child(self.icon_badge(code, bg_rgba, fg_rgb))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(15.5))
                    .child(text),
            )
    }

    pub fn stat_tile(self, label: &'static str, value: impl Into<String>) -> Div {
        col()
            .flex_1()
            .min_w(px(92.))
            .px(px(11.))
            .py(px(8.))
            .gap(px(3.))
            .rounded(px(7.))
            .bg(rgb(self.surface_alt))
            .border_1()
            .border_color(rgb(self.stroke_subtle))
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(rgb(self.muted))
                    .child(label),
            )
            .child(
                div()
                    .text_size(px(14.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(self.ink))
                    .child(value.into()),
            )
    }
}

pub fn row() -> Div {
    div().flex().items_center().gap(px(10.)).flex_wrap()
}

pub fn col() -> Div {
    div().flex().flex_col().gap(px(12.))
}

pub fn glyph(code: char, sz: f32) -> Div {
    div()
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .size(px(sz + 4.))
        .font_family("Segoe Fluent Icons")
        .font_weight(FontWeight::NORMAL)
        .text_size(px(sz))
        .child(code.to_string())
}

pub fn switch(on: bool, p: Palette) -> Div {
    div()
        .flex()
        .w(px(40.))
        .h(px(20.))
        .items_center()
        .px(px(3.))
        .rounded_full()
        .border_1()
        .border_color(rgb(if on { p.accent } else { p.muted }))
        .bg(rgb(if on { p.accent } else { p.surface_alt }))
        .when(on, |d| d.justify_end())
        .child(
            div()
                .size(px(12.))
                .rounded_full()
                .bg(rgb(if on { p.on_accent } else { p.muted })),
        )
}

pub fn daylight(sc: &Schedule, now: DateTime<Local>, p: Palette) -> Div {
    let fraction = |stamp: i64| {
        DateTime::from_timestamp(stamp, 0)
            .unwrap()
            .with_timezone(&Local)
            .num_seconds_from_midnight() as f32
            / 86400.
    };
    let rise = sc.today[0].map(fraction);
    let set = sc.today[1].map(fraction);
    let now_frac = now.num_seconds_from_midnight() as f32 / 86400.;
    // Each interval is clipped to the local day, including one-event polar transitions.
    let intervals = match (rise, set) {
        (Some(a), Some(b)) if a > b => vec![(0., b), (a, 1.)],
        (Some(a), Some(b)) => vec![(a, b)],
        (None, Some(b)) => vec![(0., b)],
        (Some(a), None) => vec![(a, 1.)],
        _ if sc.current == Some(true) => vec![(0., 1.)],
        _ => vec![],
    };
    let known = sc.current.is_some();
    let bar = canvas(
        |_, _, _| (),
        move |b, _, window, _| {
            let start = b.origin.x + px(9.);
            let width = (b.size.width - px(18.)).max(px(1.));
            let top = b.origin.y;
            let track_y = top + px(9.);
            let track_h = px(10.);
            let segment = |a: f32, z: f32| {
                Bounds::new(
                    point(start + width * a, track_y),
                    size(width * (z - a), track_h),
                )
            };
            if known {
                let (night_a, night_b) = if p.is_dark {
                    (0x3f4e80, 0x5c71b5)
                } else {
                    (0x475d99, 0x627ab8)
                };
                window.paint_quad(
                    fill(
                        segment(0., 1.),
                        linear_gradient(
                            90.,
                            linear_color_stop(rgb(night_a), 0.),
                            linear_color_stop(rgb(night_b), 1.),
                        ),
                    )
                    .corner_radii(px(5.)),
                );
            } else {
                window.paint_quad(fill(segment(0., 1.), rgb(p.track)).corner_radii(px(5.)));
            }
            for (a, z) in &intervals {
                window.paint_quad(
                    fill(
                        segment(*a, *z),
                        linear_gradient(
                            90.,
                            linear_color_stop(rgb(0xf29f3d), 0.),
                            linear_color_stop(rgb(0xffd269), 1.),
                        ),
                    )
                    .corner_radii(px(5.)),
                );
            }
            // Subtle terminator highlights at sunrise / sunset boundaries.
            for boundary in [rise, set].into_iter().flatten() {
                let bx = start + width * boundary;
                window.paint_quad(
                    fill(
                        Bounds::new(point(bx - px(2.5), track_y + px(2.5)), size(px(5.), px(5.))),
                        rgb(0xfff9e2),
                    )
                    .corner_radii(px(2.5)),
                );
            }
            // Ruler ticks below the bar.
            for n in 0..=24 {
                let x = start + width * (n as f32 / 24.);
                let (h, col) = if n % 6 == 0 {
                    (6., p.muted)
                } else if n % 3 == 0 {
                    (4., p.stroke)
                } else {
                    (2.5, p.stroke_subtle)
                };
                window.paint_quad(fill(
                    Bounds::new(point(x, top + px(23.)), size(px(1.), px(h))),
                    rgb(col),
                ));
            }
            // Current time indicator with soft halo.
            let cx = start + width * now_frac;
            let cy = top + px(14.);
            let halo = (p.accent << 8) | if p.is_dark { 0x3b } else { 0x2e };
            window.paint_quad(
                fill(
                    Bounds::new(point(cx - px(9.5), cy - px(9.5)), size(px(19.), px(19.))),
                    rgba(halo),
                )
                .corner_radii(px(9.5)),
            );
            for (r, color) in [(7., p.surface), (5.2, p.accent), (2.4, p.surface)] {
                window.paint_quad(
                    fill(
                        Bounds::new(point(cx - px(r), cy - px(r)), size(px(r * 2.), px(r * 2.))),
                        rgb(color),
                    )
                    .corner_radii(px(r)),
                );
            }
        },
    )
    .w_full()
    .h(px(31.));
    let mut hours = row()
        .justify_between()
        .text_size(px(11.5))
        .text_color(rgb(p.muted));
    for label in ["00:00", "06:00", "12:00", "18:00", "24:00"] {
        hours = hours.child(label)
    }
    col().gap(px(2.)).child(bar).child(hours)
}
