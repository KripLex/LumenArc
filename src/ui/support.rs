use super::*;
use crate::diagnostics;
use std::path::PathBuf;

#[derive(Clone, Copy)]
pub(super) enum Transfer {
    Import,
    Export,
    Logs,
    Report,
}
pub(super) enum Confirm {
    Update(String, String),
    Power(usize, u64, Vec<String>),
    Safety(String, Box<Cmd>),
    Close,
    Exit,
    Import(Config),
    Clear,
}

fn fit(available: Size<Pixels>) -> (Size<Pixels>, Size<Pixels>) {
    let room = size(
        (available.width - px(24.)).max(px(400.)),
        (available.height - px(56.)).max(px(320.)),
    );
    (
        size(room.width.min(px(920.)), room.height.min(px(640.))),
        size(room.width.min(px(680.)), room.height.min(px(480.))),
    )
}
pub(super) fn initial_bounds(cx: &App) -> (Bounds<Pixels>, Size<Pixels>, Option<DisplayId>) {
    use windows_sys::Win32::{
        Foundation::POINT,
        Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromPoint},
        UI::WindowsAndMessaging::GetCursorPos,
    };
    let mut pt = POINT::default();
    // GPUI Windows maps DisplayId to HMONITOR. Keep tests independent of the pointer.
    let display = if !crate::sandbox() && unsafe { GetCursorPos(&mut pt) } != 0 {
        let monitor = unsafe { MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST) };
        cx.displays()
            .into_iter()
            .find(|d| u64::from(d.id()) == monitor as u64)
    } else {
        None
    }
    .or_else(|| cx.primary_display());
    if let Some(display) = display {
        let area = display.visible_bounds();
        let (chosen, min) = fit(area.size);
        (
            Bounds::centered_at(area.center(), chosen),
            min,
            Some(display.id()),
        )
    } else {
        (
            Bounds::centered(None, size(px(920.), px(640.)), cx),
            size(px(680.), px(480.)),
            None,
        )
    }
}

fn format_unsaved_scope(pages: &[&'static str]) -> String {
    match pages {
        [] => String::new(),
        [only] => format!("「{only}」有未保存草稿，"),
        [a, b] => format!("「{a}」「{b}」有未保存草稿，"),
        [a, b, rest @ ..] => format!("「{a}」「{b}」等 {} 项有未保存草稿，", rest.len() + 2),
    }
}

fn format_uptime(started: i64, now: i64) -> Option<String> {
    if started <= 0 || now < started {
        return None;
    }
    let mins = (now - started) / 60;
    if mins < 1 {
        return Some("已运行 <1 分钟".into());
    }
    let days = mins / 1440;
    let hours = (mins % 1440) / 60;
    let rem_mins = mins % 60;
    Some(if days > 0 && hours > 0 {
        format!("已运行 {days} 天 {hours} 小时")
    } else if days > 0 {
        format!("已运行 {days} 天")
    } else if hours > 0 && rem_mins > 0 {
        format!("已运行 {hours} 小时 {rem_mins} 分")
    } else if hours > 0 {
        format!("已运行 {hours} 小时")
    } else {
        format!("已运行 {rem_mins} 分钟")
    })
}

impl Panel {
    pub(super) fn dirty_pages(&self, cx: &App) -> Vec<&'static str> {
        let mut names = Vec::new();
        let plans_dirty = self.draft.plans != self.v.cfg.plans
            || self.editors.as_ref().is_some_and(|editor| {
                self.draft
                    .plans
                    .iter()
                    .enumerate()
                    .any(|(i, p)| p.mode == 2 && !editor.valid_offsets(i, cx))
            });
        if plans_dirty {
            names.push("颜色模式");
        }
        if self.power_dirty(0, cx) {
            names.push("屏幕亮度");
        }
        if self.refresh_dirty(cx) {
            names.push("屏幕刷新率");
        }
        if self.power_dirty(1, cx) {
            names.push("待机设置");
        }
        if self.power_dirty(2, cx) {
            names.push("电源模式");
        }
        if self.peripherals_dirty(cx) {
            names.push("外接设备");
        }
        if self
            .coords
            .as_ref()
            .is_some_and(|coords| coords.dirty(self.v.cfg.manual, cx))
        {
            names.push("位置");
        }
        names
    }
    pub(super) fn dirty(&self, cx: &App) -> bool {
        !self.dirty_pages(cx).is_empty()
    }
    pub(super) fn allow_close(&mut self, quit: bool, cx: &mut Context<Self>) -> bool {
        if self.busy || self.v.verifying_save() {
            self.note = "操作进行中，请稍后关闭".into();
            cx.notify();
            return false;
        }
        if self.dirty(cx) {
            self.confirm = Some(if quit { Confirm::Exit } else { Confirm::Close });
            cx.notify();
            return false;
        }
        if quit {
            self.send(Cmd::Quit, cx);
            return false;
        }
        true
    }
    pub(super) fn question(
        &self,
        question: &Confirm,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let (icon, bg, fg, title, text, action) = match question {
            Confirm::Safety(details, _) => (
                '\u{e7ba}',
                p.amber_soft,
                p.amber,
                "确认更改？",
                details.clone(),
                "确认执行",
            ),
            Confirm::Power(g, _, items) => (
                '\u{e895}',
                p.accent_soft,
                p.accent,
                "恢复原始设置？",
                format!(
                    "将停用「{}」自动调节，保留规则。无法恢复的项目可稍后重试。\n{}",
                    if *g == 0 {
                        "屏幕亮度"
                    } else {
                        crate::power::GROUPS[*g]
                    },
                    items.join("\n")
                ),
                "恢复并停用",
            ),
            Confirm::Close => {
                let scope = format_unsaved_scope(&self.dirty_pages(cx));
                (
                    '\u{e7ba}',
                    p.amber_soft,
                    p.amber,
                    "有未保存的更改",
                    if self.pending.is_some() {
                        format!("{scope}关闭将丢弃草稿。已发送的操作仍可能生效，请重连核对。")
                    } else if !self.connected {
                        format!("{scope}后台连接中断，关闭将丢弃未保存的草稿。")
                    } else {
                        format!("{scope}关闭将丢弃草稿，后台仍执行已保存计划。")
                    },
                    "放弃并关闭",
                )
            }
            Confirm::Exit => {
                let scope = format_unsaved_scope(&self.dirty_pages(cx));
                (
                    '\u{e7e8}',
                    p.danger_soft,
                    p.danger,
                    "退出晨昏线？",
                    format!("{scope}退出后草稿将丢失，后台计划也将停止。"),
                    "放弃并退出",
                )
            }
            Confirm::Clear => (
                '\u{e74d}',
                p.danger_soft,
                p.danger,
                "清除本机采样？",
                "将永久删除性能采样文件。配置与运行日志会保留。".to_owned(),
                "确认清除",
            ),
            Confirm::Update(v, kind) => (
                '\u{e895}',
                p.accent_soft,
                p.accent,
                "下载并重启晨昏线？",
                format!(
                    "将更新{kind}至 {v}。下载后会校验 SHA-256，等待设备操作结束，然后自动重启。若替换或启动检查失败，将尝试恢复旧版。当前版本未数字签名。"
                ),
                "确认更新",
            ),
            Confirm::Import(cfg) => (
                '\u{e8b5}',
                p.accent_soft,
                p.accent,
                "应用导入的配置？",
                format!(
                    "应用使用{}，Windows 界面使用{}。将替换当前配置和草稿，包括显示与电源计划。启用的规则会修改系统设置。本机调节安全、刷新率和外设验证记录保持不变。保留原配置备份。{}",
                    MODES[cfg.plans[0].mode as usize],
                    MODES[cfg.plans[1].mode as usize],
                    if cfg
                        .power
                        .seconds
                        .iter()
                        .flatten()
                        .any(|v| crate::safety::short_timeout(*v))
                    {
                        "\n导入的待机设置含 1 分钟时限，请注意快速关屏、睡眠或休眠。"
                    } else {
                        ""
                    }
                ),
                "确认导入",
            ),
        };
        let destructive = !modal_accept_default(question);
        let power_items = match question {
            Confirm::Power(_, _, items) => Some(items),
            _ => None,
        };
        let details = if let Some(items) = power_items {
            let mut list = col().gap(px(5.));
            for item in items {
                list = list.child(
                    row()
                        .gap(px(7.))
                        .child(div().size(px(5.)).rounded_full().bg(rgb(p.accent)))
                        .child(
                            div()
                                .text_size(px(13.))
                                .text_color(rgb(p.ink))
                                .child(item.clone()),
                        ),
                );
            }
            col()
                .gap(px(10.))
                .child(
                    div()
                        .text_size(px(13.5))
                        .text_color(rgb(p.muted))
                        .child(text.lines().next().unwrap_or_default().to_owned()),
                )
                .child(
                    div()
                        .id("confirm-details")
                        .max_h(px(150.))
                        .track_scroll(&self.confirm_scroll)
                        .overflow_y_scroll()
                        .px(px(12.))
                        .py(px(10.))
                        .rounded(px(8.))
                        .bg(p.inset_bg())
                        .border_1()
                        .border_color(p.inset_border())
                        .child(list)
                        .vertical_scrollbar(&self.confirm_scroll),
                )
                .into_any_element()
        } else {
            div()
                .id("confirm-details")
                .max_h(px(180.))
                .track_scroll(&self.confirm_scroll)
                .overflow_y_scroll()
                .text_size(px(13.5))
                .line_height(relative(1.5))
                .text_color(rgb(p.muted))
                .child(text)
                .vertical_scrollbar(&self.confirm_scroll)
                .into_any_element()
        };
        div()
            .id("confirm-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgba(if p.is_dark { 0x090a0ecc } else { 0x0f172a52 }))
            .font_family("Microsoft YaHei UI")
            .text_size(px(14.))
            .text_color(rgb(p.ink))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|s, _, w, cx| s.act(Action::Cancel, w, cx)),
            )
            .on_key_down(cx.listener(move |s, e: &KeyDownEvent, w, cx| {
                if e.keystroke.key == "escape" {
                    cx.stop_propagation();
                    s.act(Action::Cancel, w, cx)
                } else if !destructive && e.keystroke.key == "enter" {
                    cx.stop_propagation();
                    s.act(Action::Accept, w, cx)
                }
            }))
            .child(
                p.card()
                    .w(px(430.))
                    .max_w(relative(0.92))
                    .p(px(24.))
                    .gap(px(16.))
                    .rounded(px(12.))
                    .bg(rgb(p.surface))
                    .border_color(rgb(p.stroke))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .shadow(vec![
                        BoxShadow {
                            color: rgba(if p.is_dark { 0x0000007a } else { 0x0f172a24 }).into(),
                            offset: point(px(0.), px(12.)),
                            blur_radius: px(32.),
                            spread_radius: px(0.),
                            inset: false,
                        },
                        BoxShadow {
                            color: rgba(if p.is_dark { 0x00000044 } else { 0x0f172a12 }).into(),
                            offset: point(px(0.), px(2.)),
                            blur_radius: px(6.),
                            spread_radius: px(0.),
                            inset: false,
                        },
                    ])
                    .child(
                        row().gap(px(12.)).child(p.icon_badge(icon, bg, fg)).child(
                            div()
                                .text_size(px(18.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(title),
                        ),
                    )
                    .child(details)
                    .child(p.rule())
                    .child(
                        row()
                            .justify_between()
                            .gap(px(8.))
                            .child(
                                row()
                                    .gap(px(5.))
                                    .child(p.kbd_hint("Esc"))
                                    .child(p.hint("取消").text_size(px(12.))),
                            )
                            .child(
                                row()
                                    .gap(px(8.))
                                    .child(self.btn_styled(
                                        "取消",
                                        Action::Cancel,
                                        modal_button_style(false, question),
                                        false,
                                        false,
                                        cx,
                                    ))
                                    .child(self.btn_styled(
                                        action,
                                        Action::Accept,
                                        modal_button_style(true, question),
                                        false,
                                        false,
                                        cx,
                                    )),
                            ),
                    ),
            )
    }
    pub(super) fn diagnostics(&self, mut body: Div, p: Palette, cx: &mut Context<Self>) -> Div {
        let v = &self.v;
        let (status, icon_bg, icon_fg) = if !self.connected {
            ("连接中断", p.danger_soft, p.danger)
        } else if !v.watching {
            ("颜色监听中断，已启用定期检查", p.amber_soft, p.amber)
        } else if !v.tray {
            ("托盘注册失败，正在重试", p.amber_soft, p.amber)
        } else {
            ("后台已连接", p.success_soft, p.success)
        };
        let actions = row()
            .gap(px(8.))
            .child(self.btn_styled(
                "刷新状态",
                Action::Connect,
                if self.connected {
                    ButtonStyle::Standard
                } else {
                    ButtonStyle::Primary
                },
                false,
                false,
                cx,
            ))
            .child(self.btn("导出诊断", Action::Transfer(Transfer::Report), cx));
        let health_pill = |id: usize,
                           label: &'static str,
                           ok: bool,
                           dest: Option<Action>,
                           cx: &mut Context<Self>| {
            let (bg, fg) = if ok {
                (p.success_soft, p.success)
            } else {
                (p.amber_soft, p.amber)
            };
            let pill = row()
                .flex_none()
                .gap(px(6.))
                .px(px(9.))
                .py(px(3.))
                .rounded_full()
                .bg(rgba(bg))
                .child(div().size(px(6.)).rounded_full().bg(rgb(fg)))
                .child(
                    div()
                        .text_size(px(12.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(fg))
                        .child(label),
                );
            if let Some(action) = dest.filter(|_| !ok) {
                let blocked = self.busy || self.v.verifying_save();
                let focus_ring = rgb(if p.high_contrast { p.ink } else { fg });
                let key_action = action.clone();
                pill.id(("diag-health", id))
                    .border_1()
                    .border_color(rgba((fg << 8) | if p.is_dark { 0x42 } else { 0x30 }))
                    .when(!blocked, |d| {
                        d.focusable()
                            .tab_stop(self.confirm.is_none())
                            .cursor_pointer()
                            .hover(move |d| d.opacity(0.88))
                            .focus_visible(move |d| d.border_color(focus_ring))
                    })
                    .when(blocked, |d| d.opacity(0.6).cursor_default())
                    .tooltip(|w, cx| Tooltip::new("点击前往对应页面检查").build(w, cx))
                    .child(div().text_color(rgb(fg)).child(glyph('\u{e76c}', 9.5)))
                    .when(!blocked, |d| {
                        d.on_key_down(cx.listener(move |s, e: &KeyDownEvent, w, cx| {
                            if matches!(e.keystroke.key.as_str(), "enter" | "space") {
                                cx.stop_propagation();
                                s.act(key_action.clone(), w, cx);
                            }
                        }))
                        .on_click(cx.listener(move |s, _, w, cx| s.act(action.clone(), w, cx)))
                    })
                    .into_any_element()
            } else {
                pill.into_any_element()
            }
        };
        let mut health_row = row()
            .gap(px(8.))
            .child(health_pill(
                0,
                if v.watching {
                    "颜色监听正常"
                } else {
                    "颜色监听重连中"
                },
                v.watching,
                Some(Action::Page(Page::Colors)),
                cx,
            ))
            .child(health_pill(
                1,
                if v.tray {
                    "托盘正常"
                } else {
                    "托盘不可用"
                },
                v.tray,
                None,
                cx,
            ));
        if v.cfg.power.enabled.contains(&true) {
            let faulting_group = v.power.pending.iter().position(|&p| p).or_else(|| {
                v.power
                    .faults
                    .iter()
                    .zip(v.cfg.power.enabled)
                    .position(|(&fault, enabled)| fault && enabled)
            });
            let power_ok = faulting_group.is_none();
            health_row = health_row.child(health_pill(
                2,
                if power_ok {
                    "显示与电源正常"
                } else {
                    "显示与电源需检查"
                },
                power_ok,
                faulting_group.map(power_destination),
                cx,
            ));
        }
        if v.display
            .monitors
            .iter()
            .any(|m| m.rule.plan.mode != 0 || !m.fault.is_empty())
        {
            let refresh_ok =
                !v.display.storage_error && v.display.monitors.iter().all(|m| m.fault.is_empty());
            health_row = health_row.child(health_pill(
                3,
                if refresh_ok {
                    "刷新率正常"
                } else {
                    "刷新率需检查"
                },
                refresh_ok,
                Some(Action::DisplayTab(true)),
                cx,
            ));
        }
        if v.peripherals.iter().any(|d| d.armed || d.failed) {
            let periph_ok = v.peripherals.iter().all(|d| !d.failed);
            health_row = health_row.child(health_pill(
                4,
                if periph_ok {
                    "外接设备正常"
                } else {
                    "外接设备需检查"
                },
                periph_ok,
                Some(Action::Page(Page::Peripherals)),
                cx,
            ));
        }
        if v.storage_error || v.activity_error {
            health_row =
                health_row.child(p.dot_badge(p.danger_soft, p.danger, "配置或记录读写异常"));
        }
        let now_sec = Timestamp::now().as_second();
        let uptime = self
            .connected
            .then(|| format_uptime(v.started, now_sec))
            .flatten();
        body = body.child(
            p.card()
                .child(
                    section_header()
                        .child(
                            row()
                                .gap(px(8.))
                                .child(p.heading_tinted('\u{e9d9}', status, icon_bg, icon_fg))
                                .when(v.started > 0, |r| {
                                    r.child(p.soft_pill(format!(
                                        "启动于 {}",
                                        time(Some(v.started), true)
                                    )))
                                })
                                .when_some(uptime, |r, up| r.child(p.soft_pill(up))),
                        )
                        .child(actions),
                )
                .child(health_row),
        );
        let mut targets = div()
            .flex()
            .gap(px(12.))
            .when(self.compact, |d| d.flex_col());
        for (i, name) in ["应用", "Windows 界面"].into_iter().enumerate() {
            let plan = v.cfg.plans[i];
            let last = v.state.switched[i]
                .map(|(light, t, manual)| {
                    format!(
                        "{} · {}{}",
                        time(Some(t), true),
                        color(light),
                        if manual { " (手动)" } else { " (计划)" }
                    )
                })
                .unwrap_or_else(|| "暂无记录".into());
            let reason = if self.backdrop.high_contrast {
                "高对比度下暂停".into()
            } else if v.state.paused {
                "计划已暂停".into()
            } else if plan.mode == 0 {
                "手动控制".into()
            } else if v.conflict[i] {
                "日照偏移冲突，已暂停".into()
            } else if plan.mode == 2 && v.cfg.pos(&v.state).is_none() {
                "等待位置".into()
            } else if let Some((t, light)) = v.next[i] {
                let why = if plan.mode == 1 {
                    "固定"
                } else if light {
                    "日出"
                } else {
                    "日落"
                };
                format!("{} · {} ({})", time(Some(t), true), color(light), why)
            } else {
                "暂无可执行事件".into()
            };
            let mode_label = MODES.get(plan.mode as usize).copied().unwrap_or("未知");
            let mode_badge = if plan.mode == 0 {
                p.muted_badge(mode_label)
            } else {
                p.badge(p.accent_soft, p.accent, mode_label)
            };
            let mut card =
                p.card()
                    .flex_1()
                    .min_w(px(240.))
                    .gap(px(10.))
                    .child(
                        section_header()
                            .child(p.heading_tinted(
                                if i == 0 { '\u{e71d}' } else { '\u{e7f4}' },
                                name,
                                p.accent_soft,
                                p.accent,
                            ))
                            .child(
                                row()
                                    .gap(px(6.))
                                    .child(v.color_reading(i).map_or_else(
                                        || p.muted_badge("未知"),
                                        |b| p.theme_pill(b, ""),
                                    ))
                                    .child(mode_badge),
                            ),
                    )
                    .child(p.rule())
                    .child(
                        row().justify_between().child(p.hint("最近成功切换")).child(
                            div()
                                .font_features(tabular_nums())
                                .text_size(px(13.))
                                .font_weight(FontWeight::MEDIUM)
                                .child(last),
                        ),
                    )
                    .child(
                        row().justify_between().child(p.hint("下次计划")).child(
                            div()
                                .font_features(tabular_nums())
                                .text_size(px(13.))
                                .font_weight(FontWeight::MEDIUM)
                                .child(reason),
                        ),
                    );
            if let Some((_, t)) = v.state.holds[i] {
                card = card.child(p.badge(
                    p.amber_soft,
                    p.amber,
                    format!("临时覆盖至 {}", time(Some(t), true)),
                ));
            }
            targets = targets.child(card);
        }
        body = body.child(targets);
        let sample_err = v.sample_error || self.samples.failed;
        let label = if sample_err {
            let source = match (v.sample_error, self.samples.failed) {
                (true, true) => "后台和管理窗口",
                (true, false) => "后台",
                _ => "管理窗口",
            };
            format!("{source}采样写入失败，请检查目录权限")
        } else if v.cfg.sampling {
            format!(
                "每 5 分钟及关键事件采样 · 最近 {} · 本机轮换约 2 MiB，不含坐标",
                time(v.last_sample, true)
            )
        } else {
            "已暂停采样 · 本机样本不含坐标，不会自动上传。".into()
        };
        let mut sample_controls = row().gap(px(8.));
        if !v.cfg.sampling {
            sample_controls = sample_controls.child(self.danger_btn("清除采样", Action::Erase, cx));
        }
        sample_controls = sample_controls.child(self.toggle_btn(
            if v.cfg.sampling {
                "已开启"
            } else {
                "已关闭"
            },
            Action::Sampling,
            v.cfg.sampling,
            cx,
        ));
        body.child(
            p.card()
                .gap(px(10.))
                .child(
                    section_header()
                        .child(p.heading_tinted(
                            '\u{e9f9}',
                            "本机性能采样",
                            p.accent_soft,
                            p.accent,
                        ))
                        .child(sample_controls),
                )
                .when_some(v.sample.filter(|_| v.cfg.sampling), |card, sample| {
                    let n = |count: Option<u32>| {
                        count.map(|v| v.to_string()).unwrap_or_else(|| "—".into())
                    };
                    card.child(
                        row()
                            .gap(px(8.))
                            .child(
                                col()
                                    .flex_1()
                                    .min_w(px(108.))
                                    .px(px(12.))
                                    .py(px(9.))
                                    .gap(px(3.))
                                    .rounded(px(8.))
                                    .bg(p.inset_bg())
                                    .border_1()
                                    .border_color(rgba(
                                        (p.accent << 8) | if p.is_dark { 0x3b } else { 0x26 },
                                    ))
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .text_color(rgb(p.muted))
                                            .child("后台私有工作集"),
                                    )
                                    .child(
                                        div()
                                            .font_family("Segoe UI")
                                            .font_features(tabular_nums())
                                            .text_size(px(15.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(p.accent))
                                            .child(sample.private_ws.map_or_else(
                                                || "暂不可用".to_owned(),
                                                |bytes| {
                                                    format!("{:.2} MiB", bytes as f64 / 1048576.)
                                                },
                                            )),
                                    ),
                            )
                            .child(p.stat_tile("句柄", sample.handles.to_string()))
                            .child(p.stat_tile("线程", n(sample.threads)))
                            .child(p.stat_tile("USER", n(sample.user)))
                            .child(p.stat_tile("GDI", n(sample.gdi))),
                    )
                })
                .child(
                    p.hint(label)
                        .font_features(tabular_nums())
                        .when(sample_err, |d| d.text_color(rgb(p.danger))),
                ),
        )
    }
    pub(super) fn transfer(&mut self, op: Transfer, cx: &mut Context<Self>) {
        let filename = match op {
            Transfer::Logs => format!(
                "LumenArc-{}.log",
                ZonedDateTime::now().strftime("%Y%m%d-%H%M%S")
            ),
            Transfer::Report => "LumenArc-diagnostics.json".to_owned(),
            _ => "LumenArc-backup.toml".to_owned(),
        };
        let import = matches!(op, Transfer::Import);
        let open = (!crate::sandbox() && import).then(|| {
            cx.prompt_for_paths(PathPromptOptions {
                files: true,
                directories: false,
                multiple: false,
                prompt: Some("选择晨昏线配置".into()),
            })
        });
        // Interactive installer checks use an isolated profile with the real save dialog.
        let native_save = !crate::sandbox() || crate::dir().join("test-native-save").is_file();
        let save = (native_save && !import)
            .then(|| cx.prompt_for_new_path(&crate::dir(), Some(&filename)));
        let view = self.v.clone();
        let connected = self.connected;
        let ui_sample_error = self.samples.failed;
        self.begin_exclusive();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    // Simulate waiting in the native picker during an in-flight refresh.
                    if crate::sandbox() && crate::dir().join("mock-slow-transfer").exists() {
                        std::thread::sleep(Duration::from_millis(2400));
                    }
                    let path: Option<PathBuf> = if let Some(receiver) = open {
                        receiver.await??.and_then(|mut paths| paths.pop())
                    } else if let Some(receiver) = save {
                        receiver.await??
                    } else {
                        Some(crate::dir().join(filename))
                    };
                    let Some(path) = path else { return Ok(None) };
                    let bytes = match op {
                        Transfer::Logs => crate::background::runtime_logs(&crate::dir())?,
                        Transfer::Report => diagnostics::report(&view, connected, ui_sample_error)?,
                        Transfer::Export => toml::to_string_pretty(&view.cfg)?.into_bytes(),
                        Transfer::Import => {
                            return diagnostics::read_config(&path).map(|c| Some(Some(c)));
                        }
                    };
                    diagnostics::export(&path, &bytes)?;
                    Ok::<_, anyhow::Error>(Some(None))
                })
                .await;
            let _ = this.update(cx, |s, cx| {
                s.busy = false;
                s.revision += 1;
                match result {
                    Ok(Some(Some(cfg))) => s.confirm = Some(Confirm::Import(cfg)),
                    Ok(Some(None)) => s.note = "文件已导出".into(),
                    Ok(None) => (),
                    Err(_) if matches!(op, Transfer::Logs) => {
                        s.note = "日志导出失败，请检查日志文件或另选新的保存路径".into()
                    }
                    Err(_) if import => {
                        s.note = "导入失败，请检查 TOML 格式、范围和文件大小".into()
                    }
                    Err(_) => s.note = "导出失败，请使用新文件名并检查写入权限".into(),
                }
                cx.notify()
            });
        })
        .detach();
    }
}
#[cfg(test)]
mod tests {
    use super::{fit, format_unsaved_scope, format_uptime, px, size};
    #[test]
    fn smaller_work_areas_reduce_initial_size_and_minimum() {
        let (s, min) = fit(size(px(650.), px(445.)));
        assert!(s.width < px(650.) && s.height < px(445.));
        assert!(min.width <= s.width && min.height <= s.height);
        assert_eq!(fit(size(px(1920.), px(1080.))).0, size(px(920.), px(640.)));
    }
    #[test]
    fn unsaved_scope_summarizes_dirty_pages_concisely() {
        assert_eq!(format_unsaved_scope(&[]), "");
        assert_eq!(
            format_unsaved_scope(&["颜色模式"]),
            "「颜色模式」有未保存草稿，"
        );
        assert_eq!(
            format_unsaved_scope(&["颜色模式", "屏幕亮度"]),
            "「颜色模式」「屏幕亮度」有未保存草稿，"
        );
        assert_eq!(
            format_unsaved_scope(&["颜色模式", "屏幕亮度", "待机设置"]),
            "「颜色模式」「屏幕亮度」等 3 项有未保存草稿，"
        );
        assert_eq!(format_uptime(0, 100), None);
        assert_eq!(format_uptime(200, 100), None);
        assert_eq!(format_uptime(100, 130).as_deref(), Some("已运行 <1 分钟"));
        assert_eq!(
            format_uptime(100, 100 + 25 * 60).as_deref(),
            Some("已运行 25 分钟")
        );
        assert_eq!(
            format_uptime(100, 100 + 3 * 3600 + 12 * 60).as_deref(),
            Some("已运行 3 小时 12 分")
        );
        assert_eq!(
            format_uptime(100, 100 + 2 * 86400 + 5 * 3600).as_deref(),
            Some("已运行 2 天 5 小时")
        );
    }
}
