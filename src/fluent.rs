//! Windows 11 Fluent 2 surfaces and shared components across all five pages.
use crate::core::Schedule;
use gpui::{prelude::*, *};
use jiff::{Timestamp, ZonedDateTime};
use std::sync::{Arc, OnceLock};

/// Cached OpenType `tnum` feature so live clocks, percentages, rates, and
/// timestamps align cleanly in columns without per-frame allocations.
pub fn tabular_nums() -> FontFeatures {
    static TNUM: OnceLock<FontFeatures> = OnceLock::new();
    TNUM.get_or_init(|| FontFeatures(Arc::new(vec![("tnum".into(), 1)])))
        .clone()
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum StatusTone {
    Ok,
    Warn,
    Error,
}

#[derive(Clone, Copy)]
pub struct Palette {
    pub is_dark: bool,
    pub mica: bool,
    pub high_contrast: bool,
    pub shell: u32,
    pub page: u32,
    pub surface: u32,
    pub surface_alt: u32,
    pub stroke: u32,
    pub stroke_subtle: u32,
    pub ink: u32,
    pub muted: u32,
    pub control: u32,
    pub control_active: u32,
    pub hover: u32,
    pub selected: u32,
    pub accent: u32,
    pub accent_soft: u32,
    pub on_accent: u32,
    pub pressed: u32,
    pub pressed_deep: u32,
    pub track: u32,
    pub danger: u32,
    pub danger_soft: u32,
    pub danger_active: u32,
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
    pub fn for_backdrop(dark: bool, backdrop: crate::shell::BackdropState) -> Self {
        let mica = backdrop.mica;
        let high_contrast = backdrop.high_contrast;
        let mut p = if dark {
            Self {
                is_dark: true,
                mica,
                high_contrast,
                shell: 0x1b1c20,
                page: 0x212227,
                surface: 0x2a2c33,
                surface_alt: 0x23252b,
                stroke: 0x393c46,
                stroke_subtle: 0x32353f,
                ink: 0xf4f6fa,
                muted: 0xa1a8b6,
                control: 0x343741,
                control_active: 0x2a2d36,
                hover: 0x3e424e,
                selected: 0x303440,
                accent: 0x60cdff,
                accent_soft: 0x60cdff24,
                on_accent: 0x002436,
                pressed: 0x4cb8eb,
                pressed_deep: 0x3aa3d6,
                track: 0x1c1e24,
                danger: 0xff99a4,
                danger_soft: 0xff99a420,
                danger_active: 0xff99a434,
                success: 0x6ccb8d,
                success_soft: 0x6ccb8d1e,
                amber: 0xffcd70,
                amber_soft: 0xffcd7022,
                night: 0x8ea4e6,
                night_soft: 0x8ea4e624,
                shadow_card: 0x00000038,
                shadow_control: 0x0000002c,
            }
        } else {
            Self {
                is_dark: false,
                mica,
                high_contrast,
                shell: 0xedf1f7,
                page: 0xf5f7fb,
                surface: 0xffffff,
                surface_alt: 0xf2f5fa,
                stroke: 0xd8e0eb,
                stroke_subtle: 0xe5ebf3,
                ink: 0x181b20,
                muted: 0x566070,
                control: 0xffffff,
                control_active: 0xdce5f2,
                hover: 0xe6edf6,
                selected: 0xffffff,
                accent: 0x0067c0,
                accent_soft: 0x0067c017,
                on_accent: 0xffffff,
                pressed: 0x0056a3,
                pressed_deep: 0x004585,
                track: 0xe6ecf4,
                danger: 0xc42b1c,
                danger_soft: 0xc42b1c14,
                danger_active: 0xc42b1c26,
                success: 0x0f7b40,
                success_soft: 0x0f7b4016,
                amber: 0xb25e02,
                amber_soft: 0xf59e0b1d,
                night: 0x4a63a8,
                night_soft: 0x4a63a81a,
                shadow_card: 0x0f172a12,
                shadow_control: 0x0f172a12,
            }
        };
        if high_contrast {
            if dark {
                p.shell = 0x000000;
                p.page = 0x0a0b0e;
                p.surface = 0x14161b;
                p.surface_alt = 0x0e1014;
                p.stroke = 0x9aa4b8;
                p.stroke_subtle = 0x6f798c;
                p.ink = 0xffffff;
                p.muted = 0xd8dee9;
                p.control = 0x1a1d24;
                p.control_active = 0x242a36;
                p.hover = 0x2c3240;
                p.selected = 0x242a36;
                p.track = 0x0d0f13;
            } else {
                p.shell = 0xf4f6f9;
                p.page = 0xffffff;
                p.surface = 0xffffff;
                p.surface_alt = 0xf1f4f8;
                p.stroke = 0x3f4959;
                p.stroke_subtle = 0x667285;
                p.ink = 0x000000;
                p.muted = 0x2b3340;
                p.control = 0xffffff;
                p.control_active = 0xcbd8eb;
                p.hover = 0xdce5f2;
                p.selected = 0xffffff;
                p.track = 0xe2e7f0;
            }
        }
        p
    }

    pub fn shell_bg(self) -> Hsla {
        if self.mica {
            rgba(if self.is_dark { 0x1b1c204a } else { 0xf3f6fb48 }).into()
        } else {
            rgb(self.shell).into()
        }
    }

    pub fn page_bg(self) -> Hsla {
        if self.mica {
            rgba(if self.is_dark { 0x212228cf } else { 0xf8fafdce }).into()
        } else {
            rgb(self.page).into()
        }
    }

    pub fn nav_bg(self, active: bool) -> Hsla {
        if self.mica {
            if active {
                rgba(if self.is_dark { 0xffffff18 } else { 0xffffffdb }).into()
            } else {
                rgba(0x00000000).into()
            }
        } else {
            rgb(if active { self.selected } else { self.shell }).into()
        }
    }

    pub fn nav_hover_bg(self, active: bool) -> Hsla {
        if self.mica {
            if active {
                self.nav_bg(true)
            } else {
                rgba(if self.is_dark { 0xffffff12 } else { 0x0f172a0d }).into()
            }
        } else {
            rgb(if active { self.selected } else { self.hover }).into()
        }
    }

    pub fn nav_active_bg(self) -> Hsla {
        if self.mica {
            rgba(if self.is_dark { 0xffffff1e } else { 0xffffffec }).into()
        } else {
            rgb(self.selected).into()
        }
    }

    pub fn nav_border(self, active: bool) -> Hsla {
        if self.mica {
            if active {
                rgba(if self.is_dark { 0xffffff18 } else { 0x0f172a12 }).into()
            } else {
                rgba(0x00000000).into()
            }
        } else if active {
            if self.high_contrast {
                rgb(self.stroke).into()
            } else if self.is_dark {
                rgba(0xffffff16).into()
            } else {
                rgb(self.stroke_subtle).into()
            }
        } else {
            rgba(0x00000000).into()
        }
    }

    pub fn card_bg(self) -> Hsla {
        if self.mica {
            rgba(if self.is_dark { 0x2a2c34dc } else { 0xffffffe8 }).into()
        } else {
            rgb(self.surface).into()
        }
    }

    pub fn card_border(self) -> Hsla {
        if self.mica {
            rgba(if self.is_dark { 0xffffff17 } else { 0x0f172a14 }).into()
        } else {
            rgb(self.stroke).into()
        }
    }

    pub fn inset_bg(self) -> Hsla {
        if self.high_contrast {
            rgb(self.surface_alt).into()
        } else if self.mica {
            rgba(if self.is_dark { 0xffffff07 } else { 0x0f172a07 }).into()
        } else {
            rgb(self.surface_alt).into()
        }
    }

    pub fn inset_border(self) -> Hsla {
        if self.high_contrast {
            rgb(self.stroke_subtle).into()
        } else if self.mica {
            rgba(if self.is_dark { 0xffffff0c } else { 0x0f172a0b }).into()
        } else {
            rgba(if self.is_dark { 0xffffff0f } else { 0x0f172a0e }).into()
        }
    }

    pub fn track_bg(self) -> Hsla {
        if self.high_contrast {
            rgb(self.track).into()
        } else if self.mica {
            rgba(if self.is_dark { 0x00000038 } else { 0x0f172a0d }).into()
        } else {
            rgb(self.track).into()
        }
    }

    pub fn segment_hover_bg(self) -> Hsla {
        if self.high_contrast {
            rgb(self.hover).into()
        } else {
            rgba(if self.is_dark { 0xffffff10 } else { 0xffffff9e }).into()
        }
    }

    pub fn card_shadow(self) -> Vec<BoxShadow> {
        if self.high_contrast {
            return Vec::new();
        }
        vec![
            BoxShadow {
                color: rgba(self.shadow_card).into(),
                offset: point(px(0.), px(1.)),
                blur_radius: px(2.),
                spread_radius: px(0.),
                inset: false,
            },
            BoxShadow {
                color: rgba(if self.is_dark { 0x00000024 } else { 0x0f172a0a }).into(),
                offset: point(px(0.), px(4.)),
                blur_radius: px(10.),
                spread_radius: px(0.),
                inset: false,
            },
        ]
    }

    pub fn control_shadow(self) -> Vec<BoxShadow> {
        if self.high_contrast {
            return Vec::new();
        }
        vec![BoxShadow {
            color: rgba(self.shadow_control).into(),
            offset: point(px(0.), px(1.)),
            blur_radius: px(2.5),
            spread_radius: px(0.),
            inset: false,
        }]
    }

    pub fn card(self) -> Div {
        col()
            .flex_none()
            .p(px(16.))
            .gap(px(12.))
            .bg(self.card_bg())
            .rounded(px(10.))
            .border_1()
            .border_color(self.card_border())
            .shadow(self.card_shadow())
    }

    pub fn inset_panel(self) -> Div {
        col()
            .flex_none()
            .px(px(12.))
            .py(px(10.))
            .gap(px(8.))
            .rounded(px(8.))
            .bg(self.inset_bg())
            .border_1()
            .border_color(self.inset_border())
    }

    pub fn banner(self, tone: StatusTone, icon: char, text: impl Into<String>) -> Div {
        let (bg, fg) = match tone {
            StatusTone::Ok => (self.success_soft, self.success),
            StatusTone::Warn => (self.amber_soft, self.amber),
            StatusTone::Error => (self.danger_soft, self.danger),
        };
        row()
            .flex_none()
            .justify_between()
            .px(px(14.))
            .py(px(10.))
            .rounded(px(8.))
            .bg(rgba(bg))
            .border_1()
            .border_color(rgba((fg << 8) | if self.is_dark { 0x3d } else { 0x2c }))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap(px(9.))
                    .child(
                        div()
                            .flex_none()
                            .text_color(rgb(fg))
                            .child(glyph(icon, 15.)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(13.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(fg))
                            .child(text.into()),
                    ),
            )
    }

    pub fn metric_chip(
        self,
        label: impl Into<String>,
        value: impl Into<String>,
        tag: Option<(&'static str, u32, u32)>,
    ) -> Div {
        let mut head = row().justify_between().gap(px(6.)).child(
            div()
                .text_size(px(11.5))
                .text_color(rgb(self.muted))
                .child(label.into()),
        );
        if let Some((tag_text, bg, fg)) = tag {
            head = head.child(
                div()
                    .flex_none()
                    .px(px(6.))
                    .py(px(1.))
                    .rounded_full()
                    .bg(rgba(bg))
                    .text_size(px(10.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(fg))
                    .child(tag_text),
            );
        }
        col()
            .flex_1()
            .min_w(px(148.))
            .px(px(11.))
            .py(px(8.))
            .gap(px(3.))
            .rounded(px(7.))
            .bg(self.inset_bg())
            .border_1()
            .border_color(self.inset_border())
            .child(head)
            .child(
                div()
                    .font_family("Segoe UI")
                    .font_features(tabular_nums())
                    .text_size(px(14.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(self.ink))
                    .child(value.into()),
            )
    }

    pub fn readout(self, label: &str, value: impl Into<String>) -> Div {
        row()
            .gap(px(6.))
            .gap_y(px(2.))
            .text_size(px(13.))
            .text_color(rgb(self.ink))
            .child(self.hint(label))
            .child(
                div()
                    .font_family("Segoe UI")
                    .font_features(tabular_nums())
                    .font_weight(FontWeight::MEDIUM)
                    .child(value.into()),
            )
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
            .bg(self.track_bg())
            .border_1()
            .border_color(self.inset_border())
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
            .py(px(2.))
            .rounded_full()
            .bg(rgba(bg_rgba))
            .border_1()
            .border_color(if self.high_contrast {
                rgb(fg_rgb).into()
            } else {
                Hsla::from(rgba((fg_rgb << 8) | if self.is_dark { 0x30 } else { 0x22 }))
            })
            .font_features(tabular_nums())
            .text_size(px(12.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(rgb(fg_rgb))
            .child(text.into())
    }

    pub fn dot_badge(self, bg_rgba: u32, fg_rgb: u32, text: impl Into<String>) -> Div {
        row()
            .flex_none()
            .gap(px(5.5))
            .px(px(8.5))
            .py(px(1.5))
            .rounded_full()
            .bg(rgba(bg_rgba))
            .border_1()
            .border_color(if self.high_contrast {
                rgb(fg_rgb).into()
            } else {
                Hsla::from(rgba((fg_rgb << 8) | if self.is_dark { 0x30 } else { 0x22 }))
            })
            .child(div().size(px(5.5)).rounded_full().bg(rgb(fg_rgb)))
            .child(
                div()
                    .font_features(tabular_nums())
                    .text_size(px(11.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(fg_rgb))
                    .child(text.into()),
            )
    }

    pub fn kbd_hint(self, text: &'static str) -> Div {
        div()
            .flex_none()
            .px(px(6.5))
            .py(px(2.))
            .rounded(px(5.))
            .bg(rgb(self.surface_alt))
            .border_1()
            .border_b_2()
            .border_color(rgb(self.stroke))
            .font_family("Segoe UI")
            .text_size(px(11.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(rgb(self.muted))
            .child(text)
    }

    pub fn section_label(self, text: &'static str) -> Div {
        div()
            .flex_none()
            .px(px(10.))
            .pt(px(8.))
            .pb(px(2.))
            .text_size(px(11.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(rgb(self.muted))
            .child(text)
    }

    pub fn progress_bar_h(self, ratio: f32, fill_rgb: u32, height: f32) -> Div {
        let clamped = ratio.clamp(0., 1.);
        div()
            .w_full()
            .flex_none()
            .h(px(height))
            .rounded_full()
            .bg(self.track_bg())
            .border_1()
            .border_color(self.inset_border())
            .overflow_hidden()
            .child(
                div()
                    .h_full()
                    .w(relative(clamped))
                    .when(clamped > 0., |d| d.min_w(px(height.min(4.))))
                    .rounded_full()
                    .bg(rgb(fill_rgb)),
            )
    }

    pub fn soft_pill(self, text: impl Into<String>) -> Div {
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(5.))
            .px(px(8.))
            .py(px(1.5))
            .rounded_full()
            .bg(self.inset_bg())
            .border_1()
            .border_color(self.inset_border())
            .font_features(tabular_nums())
            .text_size(px(11.5))
            .text_color(rgb(self.muted))
            .child(text.into())
    }

    pub fn setting_item(self, code: char, title: &'static str, subtitle: &'static str) -> Div {
        row()
            .gap(px(10.))
            .child(self.icon_badge(code, self.accent_soft, self.accent))
            .child(
                col()
                    .gap(px(1.))
                    .child(
                        div()
                            .font_weight(FontWeight::MEDIUM)
                            .text_size(px(14.5))
                            .text_color(rgb(self.ink))
                            .child(title),
                    )
                    .child(self.hint(subtitle).text_size(px(12.5))),
            )
    }

    pub fn muted_badge(self, text: impl Into<String>) -> Div {
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(5.))
            .px(px(9.))
            .py(px(2.))
            .rounded_full()
            .bg(self.inset_bg())
            .border_1()
            .border_color(self.inset_border())
            .font_features(tabular_nums())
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
            .rounded(px(8.))
            .bg(rgba(bg_rgba))
            .when(!self.high_contrast, |d| {
                d.border_1()
                    .border_color(rgba((fg_rgb << 8) | if self.is_dark { 0x2c } else { 0x20 }))
            })
            .text_color(rgb(fg_rgb))
            .child(glyph(code, 16.))
    }

    pub fn heading_tinted(
        self,
        code: char,
        text: impl Into<SharedString>,
        bg_rgba: u32,
        fg_rgb: u32,
    ) -> Div {
        row()
            .gap(px(10.))
            .child(self.icon_badge(code, bg_rgba, fg_rgb))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(15.5))
                    .child(text.into()),
            )
    }

    pub fn theme_pill(self, light: bool, prefix: &str) -> Div {
        let (icon, bg, fg, name) = if light {
            ('\u{e706}', self.amber_soft, self.amber, "浅色")
        } else {
            ('\u{e708}', self.night_soft, self.night, "深色")
        };
        row()
            .flex_none()
            .gap(px(4.))
            .px(px(8.))
            .py(px(2.))
            .rounded_full()
            .bg(rgba(bg))
            .border_1()
            .border_color(if self.high_contrast {
                rgb(fg).into()
            } else {
                Hsla::from(rgba((fg << 8) | if self.is_dark { 0x30 } else { 0x22 }))
            })
            .text_size(px(12.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(rgb(fg))
            .child(glyph(icon, 12.))
            .child(format!("{prefix}{name}"))
    }

    pub fn stat_tile(self, label: &'static str, value: impl Into<String>) -> Div {
        col()
            .flex_1()
            .min_w(px(92.))
            .px(px(12.))
            .py(px(9.))
            .gap(px(3.))
            .rounded(px(8.))
            .bg(self.inset_bg())
            .border_1()
            .border_color(self.inset_border())
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(rgb(self.muted))
                    .child(label),
            )
            .child(
                div()
                    .font_family("Segoe UI")
                    .font_features(tabular_nums())
                    .text_size(px(15.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(self.ink))
                    .child(value.into()),
            )
    }

    pub fn tinted_stat_tile(
        self,
        icon: char,
        tint_rgb: u32,
        label: &'static str,
        value: impl Into<String>,
    ) -> Div {
        col()
            .flex_1()
            .min_w(px(96.))
            .px(px(12.))
            .py(px(9.))
            .gap(px(3.))
            .rounded(px(8.))
            .bg(self.inset_bg())
            .border_1()
            .border_color(self.inset_border())
            .child(
                row()
                    .gap(px(4.))
                    .child(div().text_color(rgb(tint_rgb)).child(glyph(icon, 12.)))
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(rgb(self.muted))
                            .child(label),
                    ),
            )
            .child(
                div()
                    .font_family("Segoe UI")
                    .font_features(tabular_nums())
                    .text_size(px(15.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(self.ink))
                    .child(value.into()),
            )
    }
}

pub fn section_header() -> Div {
    row()
        .w_full()
        .justify_between()
        .gap_x(px(12.))
        .gap_y(px(8.))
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
    let off_thumb = if p.high_contrast {
        p.ink
    } else if p.is_dark {
        0xcbd2df
    } else {
        p.muted
    };
    let thumb = div()
        .size(px(14.))
        .rounded_full()
        .bg(rgb(if on { p.on_accent } else { off_thumb }))
        .when(!p.high_contrast, |d| d.shadow(p.control_shadow()));
    div()
        .flex()
        .w(px(40.))
        .h(px(20.))
        .items_center()
        .px(px(2.5))
        .rounded_full()
        .border_1()
        .border_color(rgb(if on {
            p.accent
        } else if p.high_contrast {
            p.stroke
        } else {
            p.muted
        }))
        .bg(rgb(if on { p.accent } else { p.surface_alt }))
        .when(on, |d| d.justify_end())
        .child(thumb)
}

pub fn daylight_duration(sc: &Schedule) -> Option<String> {
    let (rise, set) = (sc.today[0]?, sc.today[1]?);
    let secs = if set >= rise {
        set - rise
    } else {
        86_400 - (rise - set)
    };
    let mins = (secs / 60).clamp(0, 1440);
    if mins <= 0 {
        return None;
    }
    let h = mins / 60;
    let m = mins % 60;
    Some(if h > 0 && m > 0 {
        format!("昼长 {h} 小时 {m} 分")
    } else if h > 0 {
        format!("昼长 {h} 小时")
    } else {
        format!("昼长 {m} 分钟")
    })
}

pub(crate) fn day_intervals(
    rise: Option<f32>,
    set: Option<f32>,
    current: Option<bool>,
) -> Vec<(f32, f32)> {
    // Each interval is clipped to the local day, including one-event polar transitions.
    match (rise, set) {
        (Some(a), Some(b)) if a > b => vec![(0., b), (a, 1.)],
        (Some(a), Some(b)) => vec![(a, b)],
        (None, Some(b)) => vec![(0., b)],
        (Some(a), None) => vec![(a, 1.)],
        _ if current == Some(true) => vec![(0., 1.)],
        _ => vec![],
    }
}

fn stamp_fraction(now: &ZonedDateTime, stamp: i64) -> f32 {
    let Ok(ts) = Timestamp::from_second(stamp) else {
        return 0.;
    };
    let local = now.time_zone().to_datetime(ts);
    (f32::from(local.hour()) * 3600. + f32::from(local.minute()) * 60. + f32::from(local.second()))
        / 86400.
}

fn paint_day_segment(
    window: &mut Window,
    x0: Pixels,
    width: Pixels,
    y: Pixels,
    h: Pixels,
    r: Pixels,
) {
    if width <= px(0.5) {
        return;
    }
    let rect = Bounds::new(point(x0, y), size(width, h));
    if width <= px(24.) {
        window.paint_quad(
            fill(
                rect,
                linear_gradient(
                    90.,
                    linear_color_stop(rgb(0xf29938), 0.),
                    linear_color_stop(rgb(0xffd56f), 1.),
                ),
            )
            .corner_radii(r),
        );
        return;
    }
    // Paint a dawn -> solar noon -> dusk warm arc using two smoothly joined halves.
    let half = width * 0.5;
    window.paint_quad(
        fill(
            Bounds::new(point(x0, y), size(half + px(1.), h)),
            linear_gradient(
                90.,
                linear_color_stop(rgb(0xee8f34), 0.),
                linear_color_stop(rgb(0xffd870), 1.),
            ),
        )
        .corner_radii(Corners {
            top_left: r,
            bottom_left: r,
            top_right: px(0.),
            bottom_right: px(0.),
        }),
    );
    window.paint_quad(
        fill(
            Bounds::new(point(x0 + half, y), size(half, h)),
            linear_gradient(
                90.,
                linear_color_stop(rgb(0xffd870), 0.),
                linear_color_stop(rgb(0xf0933b), 1.),
            ),
        )
        .corner_radii(Corners {
            top_left: px(0.),
            bottom_left: px(0.),
            top_right: r,
            bottom_right: r,
        }),
    );
}

fn local_hhmm(now: &ZonedDateTime, stamp: Option<i64>) -> Option<String> {
    let ts = Timestamp::from_second(stamp?).ok()?;
    let dt = now.time_zone().to_datetime(ts);
    Some(format!("{:02}:{:02}", dt.hour(), dt.minute()))
}

/// Compact 24-hour visual schedule strip showing day/night split, transition pips,
/// and current time indicator (or conflict highlight).
pub fn schedule_strip(
    sc: &Schedule,
    now: &ZonedDateTime,
    clash: bool,
    day_label: &'static str,
    night_label: &'static str,
    p: Palette,
) -> Div {
    let rise = sc.today[0].map(|t| stamp_fraction(now, t));
    let set = sc.today[1].map(|t| stamp_fraction(now, t));
    let rise_hhmm = (!clash).then(|| local_hhmm(now, sc.today[0])).flatten();
    let set_hhmm = (!clash).then(|| local_hhmm(now, sc.today[1])).flatten();
    let now_frac = stamp_fraction(now, now.timestamp().as_second());
    let intervals = if clash {
        vec![]
    } else {
        day_intervals(rise, set, sc.current)
    };
    let known = !clash && (sc.current.is_some() || rise.is_some() || set.is_some());
    let bar = canvas(
        |_, _, _| (),
        move |b, _, window, _| {
            let start = b.origin.x + px(4.);
            let width = (b.size.width - px(8.)).max(px(1.));
            let track_y = b.origin.y + px(3.);
            let track_h = px(8.);
            let r = px(4.);
            let full = Bounds::new(point(start, track_y), size(width, track_h));
            if clash {
                window.paint_quad(fill(full, rgba(p.danger_soft)).corner_radii(r));
                window.paint_quad(outline(full, rgb(p.danger), BorderStyle::Solid).corner_radii(r));
                return;
            }
            if known {
                let (night_a, night_b) = if p.is_dark {
                    (0x323f6b, 0x4e63a8)
                } else {
                    (0x415691, 0x627cc0)
                };
                window.paint_quad(
                    fill(
                        full,
                        linear_gradient(
                            90.,
                            linear_color_stop(rgb(night_a), 0.),
                            linear_color_stop(rgb(night_b), 1.),
                        ),
                    )
                    .corner_radii(r),
                );
                for (a, z) in &intervals {
                    paint_day_segment(
                        window,
                        start + width * *a,
                        width * (*z - *a),
                        track_y,
                        track_h,
                        r,
                    );
                }
                if !p.high_contrast {
                    // Top specular sheen for glass-like depth.
                    window.paint_quad(
                        fill(
                            Bounds::new(point(start, track_y), size(width, track_h * 0.45)),
                            rgba(0xffffff12),
                        )
                        .corner_radii(Corners {
                            top_left: r,
                            top_right: r,
                            bottom_left: px(0.),
                            bottom_right: px(0.),
                        }),
                    );
                    for (idx, boundary) in [rise, set].into_iter().enumerate() {
                        let Some(boundary) = boundary else { continue };
                        let bx = start + width * boundary;
                        let glow = if idx == 0 { 0xffe49e54 } else { 0xa4bcff54 };
                        let core = if idx == 0 { 0xfff8dc } else { 0xe8efff };
                        window.paint_quad(
                            fill(
                                Bounds::new(point(bx - px(4.), track_y), size(px(8.), px(8.))),
                                rgba(glow),
                            )
                            .corner_radii(px(4.)),
                        );
                        window.paint_quad(
                            fill(
                                Bounds::new(
                                    point(bx - px(1.8), track_y + px(2.2)),
                                    size(px(3.6), px(3.6)),
                                ),
                                rgb(core),
                            )
                            .corner_radii(px(1.8)),
                        );
                    }
                }
            } else {
                window.paint_quad(fill(full, rgb(p.track)).corner_radii(r));
            }
            // Quarter-day reference ticks along the bottom edge.
            for q in [0.25f32, 0.5, 0.75] {
                let qx = start + width * q;
                window.paint_quad(fill(
                    Bounds::new(point(qx, track_y + track_h + px(1.5)), size(px(1.), px(2.))),
                    rgb(p.stroke_subtle),
                ));
            }
            window.paint_quad(
                outline(
                    full,
                    rgba(if p.is_dark { 0xffffff1a } else { 0x0f172a12 }),
                    BorderStyle::Solid,
                )
                .corner_radii(r),
            );
            // Current time marker pip with soft halo.
            let cx = start + width * now_frac;
            let cy = track_y + track_h * 0.5;
            if !p.high_contrast {
                let halo = (p.accent << 8) | if p.is_dark { 0x3c } else { 0x2a };
                window.paint_quad(
                    fill(
                        Bounds::new(point(cx - px(7.), cy - px(7.)), size(px(14.), px(14.))),
                        rgba(halo),
                    )
                    .corner_radii(px(7.)),
                );
            }
            for (rad, col_rgb) in [(5.2, p.surface), (3.4, p.accent)] {
                window.paint_quad(
                    fill(
                        Bounds::new(
                            point(cx - px(rad), cy - px(rad)),
                            size(px(rad * 2.), px(rad * 2.)),
                        ),
                        rgb(col_rgb),
                    )
                    .corner_radii(px(rad)),
                );
            }
        },
    )
    .w_full()
    .h(px(15.));
    let center_legend = if clash {
        row().gap(px(5.)).child(
            div()
                .text_color(rgb(p.danger))
                .font_weight(FontWeight::MEDIUM)
                .child("时段冲突，请调整"),
        )
    } else {
        row()
            .gap(px(12.))
            .child(
                row()
                    .gap(px(4.))
                    .child(div().size(px(6.)).rounded_full().bg(rgb(p.amber)))
                    .child(day_label)
                    .when_some(rise_hhmm, |r, hhmm| {
                        r.child(
                            div()
                                .font_family("Segoe UI")
                                .font_features(tabular_nums())
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(p.ink))
                                .child(hhmm),
                        )
                    }),
            )
            .child(
                row()
                    .gap(px(4.))
                    .child(div().size(px(6.)).rounded_full().bg(rgb(p.night)))
                    .child(night_label)
                    .when_some(set_hhmm, |r, hhmm| {
                        r.child(
                            div()
                                .font_family("Segoe UI")
                                .font_features(tabular_nums())
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(p.ink))
                                .child(hhmm),
                        )
                    }),
            )
    };
    let legend = row()
        .justify_between()
        .px(px(4.))
        .text_size(px(11.))
        .text_color(rgb(p.muted))
        .child(
            div()
                .font_family("Segoe UI")
                .font_features(tabular_nums())
                .child("00:00"),
        )
        .child(center_legend)
        .child(
            div()
                .font_family("Segoe UI")
                .font_features(tabular_nums())
                .child("24:00"),
        );
    col().gap(px(2.)).child(bar).child(legend)
}

pub fn daylight(sc: &Schedule, now: &ZonedDateTime, p: Palette) -> Div {
    let rise = sc.today[0].map(|t| stamp_fraction(now, t));
    let set = sc.today[1].map(|t| stamp_fraction(now, t));
    let now_frac = stamp_fraction(now, now.timestamp().as_second());
    let intervals = day_intervals(rise, set, sc.current);
    let known = sc.current.is_some();
    let bar = canvas(
        |_, _, _| (),
        move |b, _, window, _| {
            let start = b.origin.x + px(10.);
            let width = (b.size.width - px(20.)).max(px(1.));
            let top = b.origin.y;
            let track_y = top + px(8.);
            let track_h = px(12.);
            let segment = |a: f32, z: f32| {
                Bounds::new(
                    point(start + width * a, track_y),
                    size(width * (z - a), track_h),
                )
            };
            if known {
                let (night_a, night_b) = if p.is_dark {
                    (0x2f3c68, 0x5269b0)
                } else {
                    (0x3d518c, 0x627cc0)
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
                    .corner_radii(px(6.)),
                );
            } else {
                window.paint_quad(fill(segment(0., 1.), rgb(p.track)).corner_radii(px(6.)));
            }
            for (a, z) in &intervals {
                paint_day_segment(
                    window,
                    start + width * *a,
                    width * (*z - *a),
                    track_y,
                    track_h,
                    px(6.),
                );
            }
            if known && !p.high_contrast {
                // Subtle top inner highlight for tactile glass-like depth.
                window.paint_quad(
                    fill(
                        Bounds::new(point(start, track_y), size(width, track_h * 0.45)),
                        rgba(0xffffff16),
                    )
                    .corner_radii(Corners {
                        top_left: px(6.),
                        top_right: px(6.),
                        bottom_left: px(0.),
                        bottom_right: px(0.),
                    }),
                );
            }
            // Subtle inlaid rim around the daylight track.
            window.paint_quad(
                outline(
                    segment(0., 1.),
                    rgba(if p.is_dark { 0xffffff1c } else { 0x0f172a14 }),
                    BorderStyle::Solid,
                )
                .corner_radii(px(6.)),
            );
            // Subtle terminator highlights and ruler guide pins at sunrise / sunset boundaries.
            if !p.high_contrast {
                for (idx, boundary) in [rise, set].into_iter().enumerate() {
                    let Some(boundary) = boundary else { continue };
                    let bx = start + width * boundary;
                    let glow = if idx == 0 { 0xffe49e58 } else { 0xa4bcff58 };
                    let core = if idx == 0 { 0xfff8dc } else { 0xe8efff };
                    let guide = if idx == 0 {
                        (p.amber << 8) | if p.is_dark { 0x64 } else { 0x52 }
                    } else {
                        (p.night << 8) | if p.is_dark { 0x68 } else { 0x54 }
                    };
                    window.paint_quad(fill(
                        Bounds::new(point(bx - px(0.5), top + px(21.)), size(px(1.), px(5.))),
                        rgba(guide),
                    ));
                    window.paint_quad(
                        fill(
                            Bounds::new(point(bx - px(6.), track_y), size(px(12.), px(12.))),
                            rgba(glow),
                        )
                        .corner_radii(px(6.)),
                    );
                    window.paint_quad(
                        fill(
                            Bounds::new(
                                point(bx - px(2.5), track_y + px(3.5)),
                                size(px(5.), px(5.)),
                            ),
                            rgb(core),
                        )
                        .corner_radii(px(2.5)),
                    );
                }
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
                    Bounds::new(point(x, top + px(24.)), size(px(1.), px(h))),
                    rgb(col),
                ));
            }
            // Current time indicator with soft halo and subtle pointer to the ruler.
            let cx = start + width * now_frac;
            let cy = top + px(14.);
            let halo = (p.accent << 8) | if p.is_dark { 0x48 } else { 0x34 };
            let pin = (p.accent << 8) | if p.is_dark { 0x90 } else { 0x7a };
            window.paint_quad(fill(
                Bounds::new(point(cx - px(0.75), top + px(21.)), size(px(1.5), px(9.))),
                rgba(pin),
            ));
            if !p.high_contrast {
                window.paint_quad(
                    fill(
                        Bounds::new(point(cx - px(10.5), cy - px(10.5)), size(px(21.), px(21.))),
                        rgba(halo),
                    )
                    .corner_radii(px(10.5)),
                );
            }
            for (r, color) in [(7.2, p.surface), (5.2, p.accent), (2.2, p.surface)] {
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
    .h(px(32.));
    // Position hour labels directly aligned with the 0/6/12/18/24h ruler ticks
    // (track spans px(10.) .. width - px(10.)).
    let hours = div()
        .relative()
        .w_full()
        .h(px(16.))
        .px(px(10.))
        .font_family("Segoe UI")
        .font_features(tabular_nums())
        .text_size(px(11.5))
        .text_color(rgb(p.muted))
        .child(
            div()
                .relative()
                .w_full()
                .h_full()
                .child(div().absolute().left_0().top_0().child("00:00"))
                .child(
                    div()
                        .absolute()
                        .left(relative(0.25))
                        .top_0()
                        .ml(px(-20.))
                        .w(px(40.))
                        .whitespace_nowrap()
                        .flex()
                        .justify_center()
                        .child("06:00"),
                )
                .child(
                    div()
                        .absolute()
                        .left(relative(0.5))
                        .top_0()
                        .ml(px(-20.))
                        .w(px(40.))
                        .whitespace_nowrap()
                        .flex()
                        .justify_center()
                        .child("12:00"),
                )
                .child(
                    div()
                        .absolute()
                        .left(relative(0.75))
                        .top_0()
                        .ml(px(-20.))
                        .w(px(40.))
                        .whitespace_nowrap()
                        .flex()
                        .justify_center()
                        .child("18:00"),
                )
                .child(div().absolute().right_0().top_0().child("24:00")),
        );
    col().gap(px(2.)).child(bar).child(hours)
}

#[cfg(test)]
mod tests {
    use super::{Palette, day_intervals, daylight_duration};
    use crate::{core::Schedule, shell::BackdropState};

    #[test]
    fn day_intervals_cover_normal_wrapped_and_polar_cases() {
        assert_eq!(
            day_intervals(Some(0.25), Some(0.75), Some(true)),
            vec![(0.25, 0.75)]
        );
        assert_eq!(
            day_intervals(Some(0.8), Some(0.2), Some(false)),
            vec![(0., 0.2), (0.8, 1.)]
        );
        assert_eq!(day_intervals(None, Some(0.4), Some(true)), vec![(0., 0.4)]);
        assert_eq!(day_intervals(Some(0.6), None, Some(false)), vec![(0.6, 1.)]);
        assert_eq!(day_intervals(None, None, Some(true)), vec![(0., 1.)]);
        assert_eq!(day_intervals(None, None, Some(false)), vec![]);
    }

    #[test]
    fn daylight_duration_formats_normal_and_wrapped_spans() {
        let mut sc = Schedule::default();
        assert_eq!(daylight_duration(&sc), None);
        sc.today = [Some(6 * 3600 + 47 * 60), Some(16 * 3600 + 55 * 60)];
        assert_eq!(daylight_duration(&sc).as_deref(), Some("昼长 10 小时 8 分"));
        sc.today = [Some(7 * 3600), Some(19 * 3600)];
        assert_eq!(daylight_duration(&sc).as_deref(), Some("昼长 12 小时"));
        sc.today = [Some(100), Some(100 + 45 * 60)];
        assert_eq!(daylight_duration(&sc).as_deref(), Some("昼长 45 分钟"));
        sc.today = [Some(1_766_307_300), Some(1_766_270_880)];
        assert_eq!(
            daylight_duration(&sc).as_deref(),
            Some("昼长 13 小时 53 分")
        );
    }

    #[test]
    fn high_contrast_and_active_palette_tokens_preserve_legibility() {
        for dark in [false, true] {
            let normal = Palette::for_backdrop(
                dark,
                BackdropState {
                    high_contrast: false,
                    mica: false,
                    blocked_by_transparency: false,
                },
            );
            let hc = Palette::for_backdrop(
                dark,
                BackdropState {
                    high_contrast: true,
                    mica: false,
                    blocked_by_transparency: false,
                },
            );
            assert_ne!(normal.pressed_deep, normal.on_accent);
            assert_ne!(normal.pressed_deep, normal.control_active);
            assert_ne!(normal.control_active, normal.control);
            assert_ne!(hc.stroke, normal.stroke);
            assert!(hc.card_shadow().is_empty());
            assert!(hc.control_shadow().is_empty());
        }
    }
}
