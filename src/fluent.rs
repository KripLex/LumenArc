//! Windows 11 settings surfaces, shared by all four pages.
use crate::core::Schedule;
use chrono::{DateTime, Local, Timelike};
use gpui::{prelude::*, *};

#[derive(Clone, Copy)]
pub struct Palette {
    pub shell: u32,
    pub page: u32,
    pub surface: u32,
    pub stroke: u32,
    pub ink: u32,
    pub muted: u32,
    pub control: u32,
    pub hover: u32,
    pub selected: u32,
    pub accent: u32,
    pub on_accent: u32,
    pub pressed: u32,
    pub track: u32,
    pub danger: u32,
    pub amber: u32,
    pub night: u32,
}
impl Palette {
    pub fn new(dark: bool) -> Self {
        if dark {
            Self {
                shell: 0x202020,
                page: 0x272727,
                surface: 0x303030,
                stroke: 0x414141,
                ink: 0xffffff,
                muted: 0xc8c8c8,
                control: 0x393939,
                hover: 0x434343,
                selected: 0x353535,
                accent: 0x60cdff,
                on_accent: 0x002637,
                pressed: 0x48b8eb,
                track: 0x252525,
                danger: 0xffafa5,
                amber: 0xffcd76,
                night: 0x7388c7,
            }
        } else {
            Self {
                shell: 0xeff3f9,
                page: 0xf8f9fc,
                surface: 0xffffff,
                stroke: 0xe2e5e9,
                ink: 0x1b1b1b,
                muted: 0x565b64,
                control: 0xfdfdfd,
                hover: 0xe7edf5,
                selected: 0xdfe7f1,
                accent: 0x0067c0,
                on_accent: 0xffffff,
                pressed: 0x005aab,
                track: 0xedf0f4,
                danger: 0xb42318,
                amber: 0x9e5400,
                night: 0x536aa4,
            }
        }
    }
    pub fn card(self) -> Div {
        col()
            .flex_none()
            .p(px(18.))
            .gap(px(14.))
            .bg(rgb(self.surface))
            .rounded(px(8.))
            .border_1()
            .border_color(rgb(self.stroke))
    }
    pub fn hint(self, text: impl Into<String>) -> Div {
        div()
            .text_size(px(13.))
            .text_color(rgb(self.muted))
            .child(text.into())
    }
    pub fn group(self) -> Div {
        row()
            .gap(px(2.))
            .p(px(3.))
            .rounded(px(6.))
            .bg(rgb(self.track))
    }
    pub fn rule(self) -> Div {
        div().w_full().h(px(1.)).bg(rgb(self.stroke))
    }
    pub fn status(self, text: &'static str, paused: bool) -> Div {
        row()
            .gap(px(8.))
            .child(div().size(px(8.)).rounded_full().bg(rgb(if paused {
                self.amber
            } else if self.ink == 0xffffff {
                0x6ccb8d
            } else {
                0x0f7b40
            })))
            .child(self.hint(text))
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
pub fn heading(code: char, text: &'static str) -> Div {
    row().gap(px(10.)).child(glyph(code, 19.)).child(
        div()
            .font_weight(FontWeight::SEMIBOLD)
            .text_size(px(16.))
            .child(text),
    )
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
        .when(on, |d| d.bg(rgb(p.accent)).justify_end())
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
    let now = now.num_seconds_from_midnight() as f32 / 86400.;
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
            let start = b.origin.x + px(7.);
            let width = b.size.width - px(14.);
            let top = b.origin.y;
            let segment = |a: f32, z: f32| {
                Bounds::new(
                    point(start + width * a, top + px(9.)),
                    size(width * (z - a), px(8.)),
                )
            };
            let base = if known { p.night } else { p.stroke };
            window.paint_quad(fill(segment(0., 1.), rgb(base)).corner_radii(px(4.)));
            for (a, z) in intervals {
                window.paint_quad(
                    fill(
                        segment(a, z),
                        linear_gradient(
                            90.,
                            linear_color_stop(rgb(0xf1aa4c), 0.),
                            linear_color_stop(rgb(0xffcf69), 1.),
                        ),
                    )
                    .corner_radii(px(4.)),
                );
            }
            for n in 0..=24 {
                let x = start + width * (n as f32 / 24.);
                let h = if n % 6 == 0 { 6. } else { 3. };
                window.paint_quad(fill(
                    Bounds::new(point(x, top + px(20.)), size(px(1.), px(h))),
                    rgb(if n % 6 == 0 { p.muted } else { p.stroke }),
                ));
            }
            for (r, color) in [(8., p.surface), (6., p.accent), (3., p.surface)] {
                window.paint_quad(
                    fill(
                        Bounds::new(
                            point(start + width * now - px(r), top + px(13. - r)),
                            size(px(r * 2.), px(r * 2.)),
                        ),
                        rgb(color),
                    )
                    .corner_radii(px(r)),
                );
            }
        },
    )
    .w_full()
    .h(px(28.));
    let mut hours = row()
        .justify_between()
        .text_size(px(12.))
        .text_color(rgb(p.muted));
    for label in ["00:00", "06:00", "12:00", "18:00", "24:00"] {
        hours = hours.child(label)
    }
    col().gap(px(2.)).child(bar).child(hours)
}
