use super::*;
use crate::refresh::{Action as Rate, Monitor, Rule, hz};

fn active_rate_slot(mode: u8, current: Option<bool>) -> Option<usize> {
    match mode {
        3 => Some(0),
        1 | 2 => current.map(|day| usize::from(!day)),
        _ => None,
    }
}

fn status_tone(text: &str) -> StatusTone {
    if text.contains("失败") || text.contains("无法") || text.contains("异常") {
        StatusTone::Error
    } else if text.contains("回退")
        || text.contains("超时")
        || text.contains("取消")
        || text.contains("不可用")
        || text.contains("冲突")
        || (text.contains("请") && !text.contains("请求"))
    {
        StatusTone::Warn
    } else {
        StatusTone::Ok
    }
}

fn tab_dot(badge: NavBadge, p: Palette) -> Option<Div> {
    match badge {
        NavBadge::Draft => Some(
            div()
                .flex_none()
                .size(px(5.5))
                .rounded_full()
                .bg(rgb(p.amber)),
        ),
        NavBadge::Alert => Some(
            div()
                .flex_none()
                .size(px(5.5))
                .rounded_full()
                .bg(rgb(p.danger)),
        ),
        NavBadge::Hold => Some(
            div()
                .flex_none()
                .size(px(6.))
                .rounded_full()
                .border_2()
                .border_color(rgb(p.amber)),
        ),
        NavBadge::Active | NavBadge::Update | NavBadge::None => None,
    }
}

impl Panel {
    pub(super) fn rate_save_blocker(&self) -> Option<&'static str> {
        if self.rate_drafts.is_empty() {
            return None;
        }
        self.rate_drafts
            .iter()
            .all(|(key, r)| {
                !self
                    .v
                    .display
                    .monitors
                    .iter()
                    .any(|m| &m.key == key && m.can_edit_plan(r))
            })
            .then_some("请重连有草稿的显示器并恢复分辨率和方向，或撤销本页更改")
    }
    pub(super) fn refresh_dirty(&self, cx: &App) -> bool {
        !self.rate_drafts.is_empty()
            || self.v.display.monitors.iter().any(|m| {
                let r = self.rate_drafts.get(&m.key).copied().unwrap_or(m.rule);
                r.plan.mode == 2 && !self.rate_editors.valid_offsets(&m.key, cx)
            })
    }

    pub(super) fn validate_rate_monitor(
        &self,
        m: &Monitor,
        cx: &App,
    ) -> Result<Rule, &'static str> {
        let mut r = self.rate_drafts.get(&m.key).copied().unwrap_or(m.rule);
        let mode = r.plan.mode;
        if mode != 1 && r.plan.times[0] == r.plan.times[1] {
            r.plan.times = m.rule.plan.times;
        }
        let pos = self.v.cfg.pos(&self.v.state);
        if mode == 2 && !self.rate_editors.valid_offsets(&m.key, cx) {
            return Err("偏移须为 −120 到 120 之间的整数");
        }
        let clash = mode == 2 && schedule(&ZonedDateTime::now(), r.plan, pos).clash;
        if mode == 2 && pos.is_none() {
            Err("请先在「位置」页设置坐标")
        } else if (mode == 1 && r.plan.times[0] == r.plan.times[1]) || clash {
            Err("请将两个切换时间错开，避免重叠或逆序")
        } else if !m.allowed(&r) {
            Err("请选择已确认的刷新率档位")
        } else {
            Ok(r)
        }
    }

    pub(super) fn display_tabs(&self, p: Palette, cx: &mut Context<Self>) -> Div {
        let v = &self.v;
        let bright_badge = if self.power_dirty(0, cx) {
            NavBadge::Draft
        } else if v.power.pending[0] || (v.power.faults[0] && v.cfg.power.enabled[0]) {
            NavBadge::Alert
        } else if v.power.held[0] {
            NavBadge::Hold
        } else {
            NavBadge::None
        };
        let refresh_badge = if self.refresh_dirty(cx) {
            NavBadge::Draft
        } else if v.display.storage_error || v.display.monitors.iter().any(|m| !m.fault.is_empty())
        {
            NavBadge::Alert
        } else if v.display.monitors.iter().any(|m| m.held) {
            NavBadge::Hold
        } else {
            NavBadge::None
        };
        let bright_tip = badge_tooltip(bright_badge).map(|tip| format!("{tip} · Alt+←"));
        let refresh_tip = badge_tooltip(refresh_badge).map(|tip| format!("{tip} · Alt+→"));
        let bright = self
            .segment_btn("屏幕亮度", Action::DisplayTab(false), !self.rates_tab, cx)
            .when_some(tab_dot(bright_badge, p), |b, dot| b.child(dot))
            .when_some(bright_tip, |b, tip| {
                b.tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
            });
        let refresh = self
            .segment_btn("屏幕刷新率", Action::DisplayTab(true), self.rates_tab, cx)
            .when_some(tab_dot(refresh_badge, p), |b, dot| b.child(dot))
            .when_some(refresh_tip, |b, tip| {
                b.tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
            });
        p.group().child(bright).child(refresh)
    }

    pub(super) fn refresh_page(&self, mut body: Div, p: Palette, cx: &mut Context<Self>) -> Div {
        let v = &self.v.display;
        let send = |a| Action::Send(Cmd::Display(a));
        let mut right_bar = row().gap(px(8.));
        if v.busy {
            right_bar = right_bar.child(p.muted_badge("正在检测…"));
        }
        right_bar = right_bar.child(self.power_source_badge(p)).child(
            self.named_btn("重新检测", send(Rate::Scan), cx)
                .h(px(28.))
                .px(px(10.)),
        );
        let mut left_bar = row().gap(px(8.)).child(self.display_tabs(p, cx));
        if !self.compact && v.monitors.len() > 1 {
            left_bar = left_bar.child(p.soft_pill(format!("{} 台显示器", v.monitors.len())));
        }
        body = body.child(
            row()
                .min_h(px(36.))
                .justify_between()
                .child(left_bar)
                .child(right_bar),
        );
        if !v.status.is_empty() {
            let tone = status_tone(&v.status);
            let icon = match tone {
                StatusTone::Error => '\u{e783}',
                StatusTone::Warn => '\u{e7ba}',
                StatusTone::Ok => '\u{e73e}',
            };
            body = body.child(p.banner(tone, icon, v.status.clone()));
        }
        if v.monitors.is_empty() {
            let mut empty = p.card().gap(px(10.)).child(
                section_header()
                    .child(p.heading_tinted(
                        '\u{e7f4}',
                        if v.busy {
                            "正在检测显示器…"
                        } else {
                            "未检测到可识别的显示器"
                        },
                        p.accent_soft,
                        p.accent,
                    ))
                    .when(!v.busy, |r| {
                        r.child(self.named_btn("重新检测", send(Rate::Scan), cx))
                    }),
            );
            empty = empty.child(p.inset_panel().child(p.hint(if v.busy {
                "正在读取当前连接的显示器和受支持的刷新率列表，请稍候。"
            } else {
                "未检测到可识别的显示器。请检查显示连接后点击「重新检测」。"
            })));
            return body.child(empty);
        }
        let pos = self.v.cfg.pos(&self.v.state);
        let active_ac = self.v.display.ac.or(self.v.power.ac);
        let now = ZonedDateTime::now();
        let has_unverified = v
            .monitors
            .iter()
            .any(|m| m.options.iter().any(|opt| !m.verified.contains(opt)));
        if has_unverified {
            body = body.child(
                p.hint(format!(
                    "带 ✓ 为已验证档位；首次试用新档位时，{} 秒内未确认将自动回退。",
                    self.v.safety.seconds
                ))
                .text_size(px(12.5)),
            );
        }
        for (monitor_idx, m) in v.monitors.iter().enumerate() {
            let key = &m.key;
            let draft = self.rate_drafts.get(key);
            let r = draft.copied().unwrap_or(m.rule);
            let mode = r.plan.mode;
            let offset_invalid = if mode == 2 {
                self.rate_editors.invalid_offsets(key, cx)
            } else {
                [false, false]
            };
            let offset_error = offset_invalid[0] || offset_invalid[1];
            let card_dirty = draft.is_some() || offset_error;
            let edit_rule = |rule| Action::RateDraft(key.clone(), Some(rule));
            let state_badge = if !m.reason.is_empty() {
                p.muted_badge("不支持")
            } else if v.storage_error || !m.fault.is_empty() {
                p.dot_badge(p.danger_soft, p.danger, "需检查")
            } else if m.held {
                p.dot_badge(p.amber_soft, p.amber, "临时调整")
            } else if m.rule.plan.mode != 0 && self.v.state.paused {
                p.dot_badge(p.amber_soft, p.amber, "已暂停")
            } else if m.rule.plan.mode != 0 {
                p.dot_badge(p.success_soft, p.success, "计划已启用")
            } else {
                p.muted_badge("手动")
            };
            let mut header_right = row().gap(px(6.));
            if m.held && m.reason.is_empty() {
                header_right = header_right.child(
                    self.named_btn("恢复计划", send(Rate::Resume(key.clone())), cx)
                        .h(px(26.))
                        .px(px(9.))
                        .text_size(px(12.)),
                );
            }
            if let Some(orig) = m.original {
                header_right = header_right.child(
                    self.btn_styled(
                        format!("恢复 {}", hz(orig)),
                        Action::Review(
                            format!(
                                "将 {} 从 {} 恢复到 {}，并停用该屏幕的刷新率计划。",
                                m.label,
                                hz(m.mhz),
                                hz(orig)
                            ),
                            Cmd::Display(Rate::RestoreChecked(key.clone(), m.mhz, orig)),
                        ),
                        ButtonStyle::Standard,
                        false,
                        !m.can_restore(orig),
                        cx,
                    )
                    .h(px(26.))
                    .px(px(9.))
                    .text_size(px(12.)),
                );
            }
            header_right = header_right.child(
                p.badge(p.accent_soft, p.accent, hz(m.mhz))
                    .font_family("Segoe UI")
                    .font_weight(FontWeight::SEMIBOLD),
            );
            let mut card = p.card().gap(px(10.)).child(
                section_header()
                    .child(
                        row()
                            .gap(px(8.))
                            .child(p.icon_badge('\u{e7f4}', p.accent_soft, p.accent))
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_size(px(15.5))
                                    .child(m.label.clone()),
                            )
                            .child(state_badge)
                            .when(card_dirty, |r| {
                                r.child(
                                    self.undo_btn(
                                        "撤销此项",
                                        Action::RateDraft(key.clone(), None),
                                        true,
                                        cx,
                                    )
                                    .h(px(26.))
                                    .px(px(8.))
                                    .text_size(px(12.)),
                                )
                            }),
                    )
                    .child(header_right),
            );
            if !m.reason.is_empty() {
                let mut notice = p.banner(StatusTone::Warn, '\u{e7ba}', m.reason.clone());
                if m.rule.plan.mode != 0 {
                    let mut manual = m.rule;
                    manual.plan.mode = 0;
                    notice = notice.child(self.btn(
                        "停用计划",
                        send(Rate::Save(key.clone(), manual)),
                        cx,
                    ));
                }
                body = body.child(card.child(notice));
                continue;
            }
            if let Some(orig) = m.original.filter(|&rate| !m.can_restore(rate)) {
                card = card.child(p.banner(
                    StatusTone::Warn,
                    '\u{e7ba}',
                    format!(
                        "当前模式不支持原刷新率 {}，请在 Windows 中恢复显示模式后重新检测。",
                        hz(orig)
                    ),
                ));
            }
            if !m.fault.is_empty() {
                let mut fault_banner = p.banner(StatusTone::Error, '\u{e783}', m.fault.clone());
                if !card_dirty && self.validate_rate_monitor(m, cx).is_ok() {
                    fault_banner = fault_banner.child(self.named_btn(
                        "重新应用",
                        Action::SaveRate(key.clone()),
                        cx,
                    ));
                }
                card = card.child(fault_banner);
            }
            // Immediate manual adjustment row (flat, single-line).
            let mut rate_group = p.group();
            for &value in &m.options {
                let label = if m.verified.contains(&value) {
                    format!("{} ✓", hz(value))
                } else {
                    hz(value)
                };
                rate_group = rate_group.child(
                    self.segment_btn(
                        label,
                        send(Rate::Apply(key.clone(), m.mhz, value)),
                        value == m.mhz,
                        cx,
                    )
                    .font_family("Segoe UI")
                    .font_features(tabular_nums()),
                );
            }
            card = card.child(p.rule()).child(
                row()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        div()
                            .font_weight(FontWeight::MEDIUM)
                            .text_size(px(13.5))
                            .text_color(rgb(p.ink))
                            .child("立即调整"),
                    )
                    .child(rate_group),
            );
            // Automated schedule mode header.
            let mut modes = p.group();
            for (n, label) in [
                (0, "手动"),
                (3, "供电状态"),
                (1, "固定时间"),
                (2, "日出日落"),
            ] {
                let mut new = r;
                new.plan.mode = n;
                modes = modes.child(self.segment_btn(label, edit_rule(new), mode == n, cx));
            }
            card = card.child(p.rule()).child(
                row()
                    .gap(px(8.))
                    .justify_between()
                    .child(
                        div()
                            .font_weight(FontWeight::MEDIUM)
                            .text_size(px(14.))
                            .text_color(rgb(p.ink))
                            .child("刷新率计划"),
                    )
                    .child(modes),
            );
            if mode != 0 {
                let mut plan_box = p.inset_panel().gap(px(10.));
                let mut active_period = None;
                if mode == 1 || mode == 2 {
                    let fixed = mode == 1;
                    let sc = schedule(&now, r.plan, pos);
                    let time_clash = sc.clash || (fixed && r.plan.times[0] == r.plan.times[1]);
                    if !time_clash && !offset_error {
                        active_period = sc.current;
                    }
                    let k_read = key.clone();
                    let k_write = key.clone();
                    let fallback_rule = m.rule;
                    let reader = cx.weak_entity();
                    let rows = self.rate_editors.render_rows(
                        key,
                        r.plan,
                        200 + monitor_idx * 2,
                        (mode == 2 && pos.is_some()).then_some(&sc),
                        time_clash,
                        offset_invalid,
                        p,
                        self.busy || self.confirm.is_some(),
                        cx.weak_entity(),
                        move |cx, j| {
                            reader
                                .upgrade()
                                .map(|s| {
                                    s.read(cx)
                                        .rate_drafts
                                        .get(&k_read)
                                        .copied()
                                        .unwrap_or(fallback_rule)
                                        .plan
                                        .times[j]
                                })
                                .unwrap_or(fallback_rule.plan.times[j])
                        },
                        move |panel, j, next| {
                            let base = panel
                                .rate_drafts
                                .get(&k_write)
                                .copied()
                                .or_else(|| {
                                    panel
                                        .v
                                        .display
                                        .monitors
                                        .iter()
                                        .find(|mon| mon.key == k_write)
                                        .map(|mon| mon.rule)
                                })
                                .unwrap_or(fallback_rule);
                            let mut updated = base;
                            updated.plan.times[j] = next;
                            panel.rate_drafts.insert(k_write.clone(), updated);
                        },
                    );
                    for line in rows {
                        plan_box = plan_box.child(line);
                    }
                    if mode == 1 || pos.is_some() {
                        plan_box = plan_box.child(schedule_strip(
                            &sc,
                            &now,
                            time_clash || offset_error,
                            "白天",
                            "夜间",
                            p,
                        ));
                    }
                    if offset_error {
                        plan_box = plan_box.child(
                            p.hint("偏移须为 −120 到 120 之间的整数")
                                .text_color(rgb(p.danger)),
                        );
                    } else if mode == 2 && pos.is_none() {
                        plan_box = plan_box.child(
                            row()
                                .justify_between()
                                .child(
                                    p.hint("尚未设置位置，配置坐标后按日出日落自动切换")
                                        .text_color(rgb(p.amber)),
                                )
                                .child(self.btn("设置位置", Action::Page(Page::Location), cx)),
                        );
                    } else if time_clash {
                        plan_box = plan_box.child(
                            p.hint("请将两个切换时间错开，避免重叠或逆序")
                                .text_color(rgb(p.danger)),
                        );
                    } else if let Some((t, _)) = sc.next {
                        let mut meta = row()
                            .justify_between()
                            .gap(px(8.))
                            .child(p.muted_badge(format!("下次切换 {}", time(Some(t), true))));
                        if mode == 2 {
                            meta = meta.child(
                                p.hint("正数延后，负数提前（±120 分钟）").text_size(px(12.)),
                            );
                        }
                        plan_box = plan_box.child(meta);
                    }
                    plan_box = plan_box.child(p.rule());
                } else if mode == 3 {
                    plan_box = plan_box.child(
                        p.hint("只在供电状态改变时切换，接入屏幕或启动时按当前供电状态应用。"),
                    );
                }
                if mode != 3 && r.rates[0] != r.rates[1] {
                    let mut synced = r;
                    synced.rates[1] = synced.rates[0];
                    plan_box = plan_box.child(
                        row()
                            .justify_between()
                            .gap(px(8.))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(p.muted))
                                    .child("目标刷新率"),
                            )
                            .child(
                                self.named_btn("复制插电到电池", edit_rule(synced), cx)
                                    .h(px(24.))
                                    .px(px(8.))
                                    .text_size(px(12.)),
                            ),
                    );
                }
                let active_slot = active_rate_slot(mode, active_period);
                for s in 0..2 {
                    let (supply_icon, supply_tint, supply_soft, supply_name) = if s == 0 {
                        ('\u{e945}', p.accent, p.accent_soft, "插电")
                    } else {
                        ('\u{e850}', p.amber, p.amber_soft, "电池")
                    };
                    let is_active_supply = active_ac == Some(s == 0);
                    let mut supply_block = col()
                        .gap(px(8.))
                        .px(px(8.))
                        .py(px(6.))
                        .rounded(px(7.))
                        .when(is_active_supply, |d| {
                            d.bg(p.card_bg()).border_1().border_color(rgba(
                                (supply_tint << 8) | if p.is_dark { 0x45 } else { 0x30 },
                            ))
                        });
                    for j in 0..if mode == 3 { 1 } else { 2 } {
                        let mut left = row()
                            .gap(px(6.))
                            .child(
                                div()
                                    .text_color(rgb(supply_tint))
                                    .child(glyph(supply_icon, 13.5)),
                            )
                            .child(
                                div()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_size(px(13.))
                                    .text_color(rgb(p.ink))
                                    .child(supply_name),
                            );
                        if mode != 3 {
                            let (sym, tint, period) = if j == 0 {
                                ('\u{e706}', p.amber, "白天")
                            } else {
                                ('\u{e708}', p.night, "夜间")
                            };
                            left = left
                                .child(p.hint("·"))
                                .child(div().text_color(rgb(tint)).child(glyph(sym, 13.)))
                                .child(p.hint(period));
                        }
                        if is_active_supply && active_slot == Some(j) {
                            left = left.child(
                                p.badge(supply_soft, supply_tint, "当前")
                                    .px(px(6.))
                                    .py(px(0.5))
                                    .text_size(px(10.5)),
                            );
                        }
                        let mut choices = p.group();
                        for &val in &m.verified {
                            let mut new = r;
                            new.rates[s][j] = val;
                            choices = choices.child(
                                self.segment_btn(hz(val), edit_rule(new), val == r.rates[s][j], cx)
                                    .font_family("Segoe UI")
                                    .font_features(tabular_nums()),
                            );
                        }
                        let mut right = row().gap(px(8.));
                        if !m.verified.contains(&r.rates[s][j]) {
                            right = right.child(p.badge(p.amber_soft, p.amber, "请选择已确认档位"));
                        }
                        right = right.child(choices);
                        supply_block = supply_block
                            .child(row().justify_between().gap(px(8.)).child(left).child(right));
                    }
                    plan_box = plan_box.child(supply_block);
                }
                card = card.child(plan_box);
            }
            body = body.child(card);
        }
        body
    }

    pub(super) fn refresh_footer(
        &self,
        p: Palette,
        pad: f32,
        message: &str,
        cx: &mut Context<Self>,
    ) -> Div {
        let dirty = self.refresh_dirty(cx);
        let mut first_error = self.rate_save_blocker();
        let mut remaining = self.rate_drafts.len();
        for m in &self.v.display.monitors {
            if !m.can_edit_plan(self.rate_drafts.get(&m.key).unwrap_or(&m.rule)) {
                continue;
            }
            remaining -= usize::from(self.rate_drafts.contains_key(&m.key));
            let has_draft = self.rate_drafts.contains_key(&m.key)
                || (m.rule.plan.mode == 2 && !self.rate_editors.valid_offsets(&m.key, cx));
            if has_draft && let Err(err) = self.validate_rate_monitor(m, cx) {
                first_error = Some(err);
                break;
            }
        }
        let invalid = first_error.is_some();
        let needs_location = first_error == Some("请先在「位置」页设置坐标");
        let msg_error = !message.is_empty() && is_error_message(message);
        let msg_warn = !message.is_empty() && !msg_error && is_warning_message(message);
        let dot_color = if (invalid && !needs_location) || msg_error {
            p.danger
        } else if needs_location || msg_warn || dirty {
            p.amber
        } else {
            p.success
        };
        let status_text = if let Some(err) = first_error {
            err
        } else if !msg_error && !msg_warn && (remaining > 0) {
            "仅保存当前可用的计划，其余草稿将保留"
        } else if !message.is_empty() {
            message
        } else if dirty {
            "有未保存的更改"
        } else {
            "已保存"
        };
        let text_tone = if (invalid && !needs_location) || msg_error {
            Some(p.danger)
        } else if needs_location || msg_warn || dirty {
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
                show_kbd: !invalid && dirty,
            },
            row()
                .gap(px(8.))
                .child(self.undo_btn("撤销更改", Action::UndoAllRates, dirty, cx))
                .child(
                    self.primary_btn("保存本页", Action::SaveAllRates, !dirty || invalid, cx)
                        .when(invalid, |b| b.cursor_not_allowed()),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{StatusTone, active_rate_slot, status_tone};

    #[test]
    fn only_supply_mode_has_a_current_slot_without_a_period() {
        assert_eq!(active_rate_slot(0, None), None);
        assert_eq!(active_rate_slot(3, None), Some(0));
        for mode in [1, 2] {
            assert_eq!(active_rate_slot(mode, None), None);
            assert_eq!(active_rate_slot(mode, Some(true)), Some(0));
            assert_eq!(active_rate_slot(mode, Some(false)), Some(1));
        }
    }

    #[test]
    fn status_tone_classifies_refresh_messages() {
        assert!(matches!(status_tone("切换失败，请重试"), StatusTone::Error));
        assert!(matches!(status_tone("无法读取显示模式"), StatusTone::Error));
        assert!(matches!(
            status_tone("超时未确认，已自动回退"),
            StatusTone::Warn
        ));
        assert!(matches!(status_tone("已切换到 120 Hz"), StatusTone::Ok));
    }
}
