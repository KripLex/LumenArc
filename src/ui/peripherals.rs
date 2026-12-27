use super::*;
use crate::peripherals::{Change, Reading, Rule};
use gpui::{Animation, AnimationExt};

fn hz(value: Option<u16>) -> String {
    value.map_or_else(|| "未知".into(), |v| format!("{v} Hz"))
}

fn reading_row(p: Palette, i: usize, j: usize, r: Reading, external_power: bool) -> Div {
    let (iface_icon, source) = if r.other {
        ('\u{e88e}', "已连接")
    } else if r.bluetooth {
        ('\u{e702}', "蓝牙")
    } else if j == 0 {
        ('\u{e88e}', "USB 有线")
    } else {
        ('\u{e704}', "2.4G 接收器")
    };
    let head = row()
        .gap(px(6.))
        .child(
            div()
                .text_color(rgb(p.accent))
                .child(glyph(iface_icon, 14.)),
        )
        .child(
            div()
                .font_weight(FontWeight::MEDIUM)
                .text_size(px(13.))
                .text_color(rgb(p.ink))
                .child(source),
        );
    if r.ambiguous {
        return row()
            .justify_between()
            .gap(px(8.))
            .child(head)
            .child(p.badge(p.amber_soft, p.amber, "多个同型号接口，无法确定设备"));
    }
    let Some(v) = r.percent else {
        return row()
            .justify_between()
            .gap(px(8.))
            .child(head)
            .child(p.muted_badge(if r.flag == Some(true) {
                "充电中"
            } else if r.listening {
                "等待上报"
            } else {
                "暂时无法读取"
            }));
    };
    let tint = if v <= 10 {
        p.danger
    } else if v <= 20 {
        p.amber
    } else {
        p.success
    };
    let charging = r.is_charging(external_power);
    let flag = if charging {
        Some(("充电中", p.amber_soft, p.amber))
    } else if external_power && !r.bluetooth && r.flag == Some(true) {
        Some(("USB 供电", p.accent_soft, p.accent))
    } else {
        None
    };
    let bar = div().w(px(92.));
    let bar = if charging {
        let fill = p.progress_bar_h(v as f32 / 100., p.amber, 6.);
        if p.high_contrast {
            bar.child(fill)
        } else {
            bar.child(
                fill.with_animation(
                    ("charging", i * 2 + j),
                    Animation::new(std::time::Duration::from_millis(1600))
                        .repeat()
                        .with_max_fps(24.),
                    |bar, t| bar.opacity(0.78 + 0.22 * (std::f32::consts::TAU * t).cos()),
                ),
            )
        }
    } else {
        bar.child(p.progress_bar_h(v as f32 / 100., tint, 6.))
    };
    let batt_icon = if charging { '\u{e945}' } else { '\u{e83f}' };
    let mut left = row().gap(px(10.)).child(head).child(
        row()
            .gap(px(6.))
            .child(
                div()
                    .text_color(rgb(if charging { p.amber } else { tint }))
                    .child(glyph(batt_icon, 13.)),
            )
            .child(bar)
            .child(
                div()
                    .font_family("Segoe UI")
                    .font_features(tabular_nums())
                    .text_size(px(13.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(if v <= 20 { tint } else { p.ink }))
                    .child(format!("{v}%")),
            ),
    );
    if let Some((text, bg, fg)) = flag {
        left = left.child(p.badge(bg, fg, text));
    }
    row().justify_between().gap(px(8.)).child(left).child(
        p.hint(format!(
            "{} {}",
            if r.listening {
                "上次上报"
            } else {
                "读取于"
            },
            time(Some(r.at), true)
        ))
        .text_size(px(12.))
        .font_family("Segoe UI")
        .font_features(tabular_nums()),
    )
}

impl Panel {
    pub(super) fn peripheral_save_blocker(&self) -> Option<&'static str> {
        if self
            .peripheral_drafts
            .iter()
            .enumerate()
            .any(|(idx, draft)| {
                let i = idx / 2;
                draft.is_some()
                    && self
                        .v
                        .peripherals
                        .get(i)
                        .is_some_and(|d| d.can_save_slot(i, idx % 2))
                    && self.v.adapters.cards.get(i).is_some_and(|c| c.write)
            })
        {
            return None;
        }
        (!self.missing_drafts.is_empty() || self.peripheral_drafts.iter().any(Option::is_some))
            .then_some("草稿已保留，请恢复对应连接并确认写入权限后保存")
    }
    pub(super) fn peripherals_dirty(&self, cx: &App) -> bool {
        !self.missing_drafts.is_empty()
            || self.peripheral_drafts.iter().any(Option::is_some)
            || self.v.peripherals.iter().enumerate().any(|(i, d)| {
                if !d.configurable() {
                    return false;
                }
                let draft_index = 2 * i + d.slot(i);
                let rule = self
                    .peripheral_drafts
                    .get(draft_index)
                    .copied()
                    .flatten()
                    .unwrap_or(d.rule);
                rule.plan.mode == 2 && !self.peripheral_editors.valid_offsets(&draft_index, cx)
            })
    }

    pub(super) fn validate_peripheral(
        &self,
        i: usize,
        slot: usize,
        cx: &App,
    ) -> Result<Rule, &'static str> {
        let draft_index = 2 * i + slot;
        let Some(&d) = self.v.peripherals.get(i) else {
            return Err("设备列表已变化，请重试");
        };
        let mut rule = self
            .peripheral_drafts
            .get(draft_index)
            .copied()
            .flatten()
            .unwrap_or(d.rule);
        let mode = rule.plan.mode;
        if mode != 1 && rule.plan.times[0] == rule.plan.times[1] {
            rule.plan.times = d.rule.plan.times;
        }
        if mode == 2 && !self.peripheral_editors.valid_offsets(&draft_index, cx) {
            return Err("偏移须为 −120 到 120 之间的整数");
        }
        let pos = self.v.cfg.pos(&self.v.state);
        let sc = schedule(&ZonedDateTime::now(), rule.plan, pos);
        let choices = d.choices(i);
        if mode == 2 && pos.is_none() {
            Err("请先在「位置」页设置坐标")
        } else if mode != 0 && (sc.clash || (mode == 1 && rule.plan.times[0] == rule.plan.times[1]))
        {
            Err("请调整两个切换时间，避免重叠或逆序")
        } else if mode != 0 && !rule.hz.iter().all(|v| choices.contains(v)) {
            Err("请将日夜档位调整为当前连接支持的档位")
        } else {
            Ok(rule)
        }
    }

    pub(super) fn peripheral_page(&self, p: Palette, cx: &mut Context<Self>) -> Div {
        let connected_count = self.v.peripherals.iter().filter(|d| d.connected()).count();
        let pos = self.v.cfg.pos(&self.v.state);
        let now = ZonedDateTime::now();
        let mut page = col().gap(px(12.)).child(
            row()
                .min_h(px(36.))
                .justify_between()
                .gap(px(8.))
                .child(
                    row()
                        .gap(px(8.))
                        .child(if connected_count > 0 {
                            p.dot_badge(
                                p.success_soft,
                                p.success,
                                format!("已连接 {connected_count} 台"),
                            )
                        } else {
                            p.muted_badge("未检测到设备")
                        })
                        .when(self.v.peripherals.iter().any(|d| d.configurable()), |row| {
                            row.child(p.hint("回报率为设备保存的配置值"))
                        }),
                )
                .child(
                    self.btn("刷新设备", Action::Send(Cmd::RefreshPeripherals), cx)
                        .h(px(28.))
                        .px(px(10.)),
                ),
        );
        for (i, (d, meta)) in self
            .v
            .peripherals
            .iter()
            .zip(&self.v.adapters.cards)
            .enumerate()
        {
            let m = &meta.manifest;
            let command = |op| {
                Cmd::Adapter(
                    meta.hash.clone(),
                    crate::peripherals::adapters::Action::Control(op),
                )
            };
            let name = m.device.name.clone();
            let icon = match m.device.category.as_str() {
                "keyboard" => '\u{e765}',
                "mouse" => '\u{e962}',
                "headset" => '\u{e7f6}',
                _ => '\u{e88e}',
            };
            let link = d.link(i);
            let choices = d.choices(i);
            let slot = d.slot(i);
            let draft_index = 2 * i + slot;
            let draft = self.peripheral_drafts.get(draft_index).copied().flatten();
            let rule = draft.unwrap_or(d.rule);
            let mode = rule.plan.mode;
            let offset_invalid = if mode == 2 {
                self.peripheral_editors.invalid_offsets(&draft_index, cx)
            } else {
                [false, false]
            };
            let offset_error = offset_invalid[0] || offset_invalid[1];
            let card_dirty = draft.is_some() || offset_error;
            let state_badge = if !meta.trusted {
                p.muted_badge("待授权")
            } else if d.pending {
                p.muted_badge("核对中…")
            } else if d.failed {
                p.dot_badge(p.danger_soft, p.danger, "调整失败")
            } else if !d.connected() {
                p.muted_badge(if meta.pending {
                    "读取中…"
                } else {
                    "未连接"
                })
            } else if d.armed && !d.plan_ready(i) {
                p.dot_badge(p.amber_soft, p.amber, "计划等待连接")
            } else if d.armed && self.v.state.paused {
                p.dot_badge(p.amber_soft, p.amber, "已暂停")
            } else if d.armed {
                p.dot_badge(p.success_soft, p.success, "计划已启用")
            } else if d.simulated || link.is_some() {
                p.muted_badge("手动控制")
            } else {
                p.muted_badge("只读")
            };
            let right_badges = row()
                .gap(px(6.))
                .when(d.simulated, |r| {
                    r.child(p.badge(p.amber_soft, p.amber, "模拟"))
                })
                .when(!meta.official, |r| {
                    r.child(p.soft_pill(if m.program() {
                        "社区适配"
                    } else {
                        "状态文件"
                    }))
                })
                .child(state_badge);
            let compact_offline = !d.connected()
                && !d.readings.iter().any(|r| r.listening)
                && meta.official
                && meta.error.is_empty();
            let mut card = p
                .card()
                .gap(px(10.))
                .when(compact_offline, |c| c.py(px(12.)))
                .child(
                    section_header()
                        .child(
                            row()
                                .gap(px(8.))
                                .child(p.heading_tinted(icon, name, p.accent_soft, p.accent))
                                .when(card_dirty, |r| {
                                    r.child(
                                        self.undo_btn(
                                            "撤销此项",
                                            Action::PeripheralDraft(draft_index, None),
                                            true,
                                            cx,
                                        )
                                        .h(px(26.))
                                        .px(px(8.))
                                        .text_size(px(12.)),
                                    )
                                }),
                        )
                        .child(right_badges),
                );
            if !meta.official {
                card = self.adapter_actions(
                    card,
                    meta,
                    link.map(|(session, from)| (slot, session, from))
                        .filter(|_| !d.readings[slot].waiting),
                    p,
                    cx,
                )
            } else if !meta.error.is_empty() {
                card = card.child(p.hint(meta.error.clone()).text_color(rgb(p.amber)))
            }
            if !d.connected() && !d.readings.iter().any(|r| r.listening) {
                page = page.child(card);
                continue;
            }
            {
                let mut status_box = p.inset_panel().gap(px(8.));
                let mut shown = 0usize;
                for (j, &r) in d.readings.iter().enumerate() {
                    let has_rates = r.rates.iter().any(Option::is_some);
                    if !r.present && !r.ambiguous && !r.listening && !has_rates {
                        continue;
                    }
                    if shown > 0 {
                        status_box = status_box.child(p.rule());
                    }
                    shown += 1;
                    if r.present || r.ambiguous || r.listening {
                        status_box = status_box.child(reading_row(p, i, j, r, d.external_power));
                    }
                    if has_rates {
                        status_box = status_box.child(
                            row()
                                .gap(px(16.))
                                .child(p.hint("已保存回报率"))
                                .child(p.readout("有线", hz(r.rates[0])))
                                .child(p.readout("2.4G", hz(r.rates[1]))),
                        );
                    }
                }
                card = card.child(status_box);
            }
            if !d.configurable()
                || !meta.write
                || choices.is_empty()
                || d.readings[slot].bluetooth
                || d.readings[slot].other
            {
                page = page.child(card);
                continue;
            }
            if !d.simulated && d.failed {
                card = card.child(p.banner(
                    StatusTone::Error,
                    '\u{e783}',
                    "未能确认调整，自动计划已停止。请检查连接及本机备份，核对档位后再操作。",
                ));
            }
            // Immediate manual polling-rate adjustment.
            if d.readings[slot].waiting {
                card = card.child(p.banner(
                    StatusTone::Warn,
                    '\u{e823}',
                    if !meta.official {
                        "等待适配器确认设备就绪。"
                    } else if d.external_power {
                        "等待键盘唤醒，背光状态稳定后才会切换。"
                    } else {
                        "等待无线状态确认。请移动鼠标后刷新，并保持电量不低于 20%。"
                    },
                ));
            } else if !d.pending && (d.simulated || link.is_some()) {
                let current_rate = link.map(|(_, v)| v).or(d.readings[0].rates[0]);
                let mut manual_left = row().gap(px(8.)).child(
                    div()
                        .font_weight(FontWeight::MEDIUM)
                        .text_size(px(13.5))
                        .text_color(rgb(p.ink))
                        .child("立即调整（Hz）"),
                );
                if let Some((_, end)) = d.hold {
                    manual_left = manual_left
                        .child(p.badge(
                            p.amber_soft,
                            p.amber,
                            format!("临时至 {}", time(Some(end), true)),
                        ))
                        .child(
                            self.btn("恢复此项", Action::Send(command(Change::Restore(slot))), cx)
                                .h(px(24.))
                                .px(px(8.))
                                .text_size(px(12.)),
                        );
                }
                let mut rate_group = p.group().flex_wrap();
                for &v in choices {
                    rate_group = rate_group.child(
                        self.segment_btn(
                            v.to_string(),
                            Action::Send(command(
                                link.map_or(Change::Set(v), |(session, _)| {
                                    Change::Apply(session, v)
                                }),
                            )),
                            current_rate == Some(v),
                            cx,
                        )
                        .text_size(px(12.))
                        .font_family("Segoe UI")
                        .font_features(tabular_nums()),
                    );
                }
                card = card.child(
                    row()
                        .justify_between()
                        .gap(px(8.))
                        .child(manual_left)
                        .child(rate_group),
                );
                if !meta.official {
                    card = card.child(
                        p.hint("档位由适配器声明，写入后自动回读；设备备份由适配器负责。")
                            .text_size(px(12.)),
                    );
                }
            } else if !d.pending {
                card = card.child(p.hint("当前无法写入，已启用的计划会等待设备就绪。"));
            }
            // Schedule header & mode switcher.
            let mut modes = p.group();
            for (m, label) in MODES.iter().enumerate() {
                let mut new = rule;
                new.plan.mode = m as u8;
                modes = modes.child(self.segment_btn(
                    *label,
                    Action::PeripheralDraft(draft_index, Some(new)),
                    mode == m as u8,
                    cx,
                ));
            }
            let scope_hint = if !d.simulated {
                Some(if !meta.official && !d.linked {
                    "按当前连接保存计划"
                } else if !d.linked {
                    if slot == 0 {
                        "仅调整 USB 有线档位，2.4G 配置保持不变"
                    } else {
                        "仅调整 2.4G 档位 · 请唤醒键盘并保持电量不低于 20%"
                    }
                } else if slot == 1 {
                    "通过 2.4G 接收器调整，有线和无线档位同步变化"
                } else {
                    "通过 USB 调整，有线和 2.4G 档位同步变化"
                })
            } else {
                None
            };
            let mut plan_heading = col().gap(px(1.)).child(
                div()
                    .font_weight(FontWeight::MEDIUM)
                    .text_size(px(14.))
                    .text_color(rgb(p.ink))
                    .child(if slot == 0 {
                        "USB 有线计划"
                    } else {
                        "2.4G 无线计划"
                    }),
            );
            if let Some(hint) = scope_hint {
                plan_heading = plan_heading.child(p.hint(hint));
            }
            card = card.child(p.rule()).child(
                row()
                    .gap(px(10.))
                    .justify_between()
                    .child(plan_heading)
                    .child(modes),
            );
            if mode != 0 {
                let mut plan_box = p.inset_panel().gap(px(10.));
                let sc = schedule(&now, rule.plan, pos);
                let time_clash =
                    sc.clash || (mode == 1 && rule.plan.times[0] == rule.plan.times[1]);
                let supported = rule.hz.iter().all(|v| choices.contains(v));
                let valid =
                    !offset_error && !time_clash && supported && (mode != 2 || pos.is_some());
                let saved_rule = d.rule;
                let reader = cx.weak_entity();
                let time_rows = self.peripheral_editors.render_rows(
                    &draft_index,
                    rule.plan,
                    400 + draft_index * 2,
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
                                    .peripheral_drafts
                                    .get(draft_index)
                                    .copied()
                                    .flatten()
                                    .unwrap_or(saved_rule)
                                    .plan
                                    .times[j]
                            })
                            .unwrap_or(saved_rule.plan.times[j])
                    },
                    move |panel, j, next| {
                        let Some(device) = panel.v.peripherals.get(i) else {
                            return;
                        };
                        let Some(slot) = panel.peripheral_drafts.get_mut(draft_index) else {
                            return;
                        };
                        let mut updated = slot.unwrap_or(device.rule);
                        updated.plan.times[j] = next;
                        *slot = Some(updated);
                    },
                );
                for line in time_rows {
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
                plan_box = plan_box.child(p.rule());
                for j in 0..2 {
                    let (sym, tint, soft, period) = if j == 0 {
                        ('\u{e706}', p.amber, p.amber_soft, "白天回报率（Hz）")
                    } else {
                        ('\u{e708}', p.night, p.night_soft, "夜间回报率（Hz）")
                    };
                    let is_now_slot = sc.current == Some(j == 0);
                    let left = row()
                        .gap(px(6.))
                        .child(div().text_color(rgb(tint)).child(glyph(sym, 13.5)))
                        .child(
                            div()
                                .font_weight(FontWeight::MEDIUM)
                                .text_size(px(13.))
                                .text_color(rgb(p.ink))
                                .child(period),
                        )
                        .when(is_now_slot, |r| {
                            r.child(
                                p.badge(soft, tint, "当前")
                                    .px(px(5.5))
                                    .py(px(0.5))
                                    .text_size(px(10.5)),
                            )
                        });
                    let mut rate_choices = p.group().flex_wrap();
                    for &val in choices {
                        let mut new = rule;
                        new.hz[j] = val;
                        rate_choices = rate_choices.child(
                            self.segment_btn(
                                val.to_string(),
                                Action::PeripheralDraft(draft_index, Some(new)),
                                rule.hz[j] == val,
                                cx,
                            )
                            .text_size(px(12.))
                            .font_family("Segoe UI")
                            .font_features(tabular_nums()),
                        );
                    }
                    let mut right = row().gap(px(8.));
                    if !choices.contains(&rule.hz[j]) {
                        right = right.child(p.badge(p.amber_soft, p.amber, "请选择支持档位"));
                    }
                    right = right.child(rate_choices);
                    plan_box = plan_box
                        .child(row().justify_between().gap(px(8.)).child(left).child(right));
                }
                plan_box = plan_box.child(p.rule());
                if offset_error {
                    plan_box = plan_box.child(
                        p.hint("偏移须为 −120 到 120 之间的整数")
                            .text_color(rgb(p.danger)),
                    );
                } else if time_clash {
                    plan_box = plan_box.child(
                        p.hint("请调整两个切换时间，避免重叠或逆序")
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
                } else if self.v.state.paused {
                    plan_box = plan_box.child(p.badge(p.amber_soft, p.amber, "自动计划已暂停"));
                } else if let Some((t, day)) = sc.next {
                    let mut meta =
                        row()
                            .justify_between()
                            .gap(px(8.))
                            .child(p.muted_badge(format!(
                                "下次切换 {} · {} Hz",
                                time(Some(t), true),
                                rule.hz[usize::from(!day)]
                            )));
                    if mode == 2 {
                        meta = meta
                            .child(p.hint("正数延后，负数提前（±120 分钟）").text_size(px(12.)));
                    }
                    plan_box = plan_box.child(meta);
                } else {
                    plan_box = plan_box.child(p.hint("暂无切换"));
                }
                if !supported {
                    plan_box = plan_box.child(
                        p.hint(if meta.official && !d.linked && slot == 1 {
                            "当前计划包含有线专用档位，请接入 USB 或选择不高于 1000 Hz 的档位。"
                        } else {
                            "请将日夜档位调整为当前连接支持的档位。"
                        })
                        .text_color(rgb(p.danger)),
                    );
                }
                if !d.pending && !card_dirty && (d.armed || (valid && link.is_some())) {
                    let (label, c) = if d.armed {
                        ("停用计划", Change::Disable(slot))
                    } else {
                        ("启用此模式计划", Change::Enable(link.unwrap().0))
                    };
                    plan_box = plan_box.child(p.rule()).child(
                        row()
                            .justify_between()
                            .gap(px(8.))
                            .child(p.hint("有线和无线分别保存，重连或重启后自动恢复。"))
                            .child(self.btn(label, Action::Send(command(c)), cx)),
                    );
                }
                card = card.child(plan_box);
            }
            page = page.child(card);
        }
        let list = &self.v.adapters;
        let mut heading = p.card().py(px(12.)).gap(px(6.)).child(
            section_header()
                .child(p.setting_item(
                    '\u{e8f1}',
                    "管理适配器",
                    "放入 device.toml 与适配器后点击刷新，仅授权可信程序",
                ))
                .child(
                    row()
                        .gap(px(8.))
                        .child(self.btn("适配文档", Action::AdapterGuide, cx))
                        .child(self.btn("打开设备目录", Action::AdapterFolder, cx)),
                ),
        );
        if !list.warning.is_empty() {
            heading = heading.child(p.hint(list.warning.clone()).text_color(rgb(p.amber)))
        }
        page = page.child(heading);
        page
    }

    pub(super) fn peripheral_footer(
        &self,
        p: Palette,
        pad: f32,
        message: &str,
        cx: &mut Context<Self>,
    ) -> Div {
        let dirty = self.peripherals_dirty(cx);
        let mut first_error = self.peripheral_save_blocker();
        let mut remaining = self.peripheral_drafts.iter().flatten().count();
        for (i, d) in self.v.peripherals.iter().enumerate() {
            if !d.configurable() {
                continue;
            }
            let slot = d.slot(i);
            if !d.can_save_slot(i, slot) || !self.v.adapters.cards.get(i).is_some_and(|c| c.write) {
                continue;
            }
            let draft_index = 2 * i + slot;
            let draft_present = self
                .peripheral_drafts
                .get(draft_index)
                .copied()
                .flatten()
                .is_some();
            remaining = remaining.saturating_sub(usize::from(draft_present));
            let has_draft = draft_present
                || (d.rule.plan.mode == 2
                    && !self.peripheral_editors.valid_offsets(&draft_index, cx));
            if has_draft && let Err(err) = self.validate_peripheral(i, slot, cx) {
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
        } else if !msg_error && !msg_warn && (remaining > 0 || !self.missing_drafts.is_empty()) {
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
                .child(self.undo_btn("撤销更改", Action::UndoAllPeripherals, dirty, cx))
                .child(
                    self.primary_btn(
                        "保存本页",
                        Action::SaveAllPeripherals,
                        !dirty || invalid,
                        cx,
                    )
                    .when(invalid, |b| b.cursor_not_allowed()),
                ),
        )
    }

    fn adapter_actions(
        &self,
        mut card: Div,
        d: &crate::peripherals::adapters::Card,
        link: Option<(usize, u64, u16)>,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        use crate::peripherals::adapters::Action as Op;
        let m = &d.manifest;
        let a = &m.adapter;
        let dev = &m.device;
        let button = |op| Cmd::Adapter(d.hash.clone(), op);
        let author = if dev.author.is_empty() {
            "未署名"
        } else {
            dev.author.as_str()
        };
        card = card.child(p.hint(format!("{} · {} · {} 秒刷新", dev.id, author, a.interval)));
        if !d.error.is_empty() {
            card = card.child(p.hint(d.error.clone()).text_color(rgb(p.amber)))
        }
        if !m.program() || d.pending {
            return card;
        }
        let mut actions = row().gap(px(8.)).flex_wrap();
        if !d.trusted {
            let path = crate::dir().join("devices").join(&d.folder).join(&a.path);
            let mut warning = format!(
                "将以当前用户权限定期运行第三方程序，即使关闭设置窗口也会执行。只读限制仅约束晨昏线发送的命令，无法限制程序本身。请核对来源和整个目录。 \n{}\n{}",
                dev.name,
                path.display()
            );
            if let Some(python) = &a.interpreter {
                warning.push_str(&format!("\n解释器 {python}"))
            }
            warning.push_str(&format!(
                "\n配置指纹 {}",
                d.hash.chars().take(16).collect::<String>()
            ));
            actions =
                actions.child(self.btn("允许运行", Action::Review(warning, button(Op::Run)), cx))
        } else {
            if m.capabilities.polling_rate_write {
                if d.write {
                    actions =
                        actions.child(self.btn("改为只读", Action::Send(button(Op::ReadOnly)), cx));
                } else {
                    actions = actions.child(self.btn(
                        "允许写入",
                        Action::Review(
                            format!(
                                "允许 {} 调整设备回报率。第三方适配器负责设备备份和恢复，晨昏线会检查返回值并重新读取。请先核实设备和档位。",
                                dev.name
                            ),
                            button(Op::AllowWrite),
                        ),
                        cx,
                    ));
                }
            }
            actions = actions.child(self.btn("撤销授权", Action::Send(button(Op::Revoke)), cx));
        }
        if d.write
            && m.capabilities.restore
            && let Some((slot, session, from)) = link
        {
            actions = actions.child(self.btn(
                "恢复原值",
                Action::Review(
                    format!(
                        "由 {} 的适配器恢复 {} 备份（当前 {} Hz）并停用自动计划。",
                        dev.name,
                        if slot == 0 { "USB" } else { "2.4G" },
                        from
                    ),
                    button(Op::RestoreChecked(slot, session, from)),
                ),
                cx,
            ));
        }
        card.child(actions)
    }
}
