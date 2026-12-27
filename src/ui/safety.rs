use super::*;
use crate::{
    refresh::{Action as Rate, hz},
    safety,
};

impl Panel {
    pub(super) fn safety_card(&self, p: Palette, cx: &mut Context<Self>) -> Div {
        let settings = self.v.safety;
        let mut delays = p.group();
        for seconds in safety::DELAYS {
            delays = delays.child(
                self.segment_btn(
                    format!("{seconds} 秒"),
                    Action::SafetyDelay(seconds),
                    seconds == settings.seconds,
                    cx,
                )
                .font_family("Segoe UI")
                .font_features(tabular_nums()),
            );
        }
        let mut card = p
            .card()
            .gap(px(11.))
            .child(
                section_header()
                    .child(p.heading_tinted('\u{ea18}', "调节安全", p.accent_soft, p.accent))
                    .child(self.btn(
                        if self.safety_details {
                            "收起验证记录"
                        } else {
                            "查看已验证参数"
                        },
                        Action::SafetyDetails,
                        cx,
                    )),
            )
            .child(p.rule())
            .child(
                row()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        col()
                            .gap(px(1.))
                            .child(
                                div()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_size(px(13.5))
                                    .text_color(rgb(p.ink))
                                    .child("自动回退倒计时"),
                            )
                            .child(
                                p.hint("试用新刷新率或极低亮度超时未确认时恢复原值")
                                    .text_size(px(12.5)),
                            ),
                    )
                    .child(delays),
            )
            .child(p.rule())
            .child(
                row()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        col()
                            .gap(px(1.))
                            .child(
                                div()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_size(px(13.5))
                                    .text_color(rgb(p.ink))
                                    .child("极低亮度手动确认（≤10%）"),
                            )
                            .child(p.hint("手动首次试用极低亮度前需要确认").text_size(px(12.5))),
                    )
                    .child(self.toggle_btn(
                        if settings.confirm_low {
                            "已开启"
                        } else {
                            "已关闭"
                        },
                        Action::LowSetting(true),
                        settings.confirm_low,
                        cx,
                    )),
            )
            .child(p.rule())
            .child(
                row()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        col()
                            .gap(px(1.))
                            .child(
                                div()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_size(px(13.5))
                                    .text_color(rgb(p.ink))
                                    .child("极低亮度自动计划限制"),
                            )
                            .child(
                                p.hint("自动计划仅使用已验证档位，未验证档位需先试用")
                                    .text_size(px(12.5)),
                            ),
                    )
                    .child(self.toggle_btn(
                        if settings.verified_only {
                            "已开启"
                        } else {
                            "已关闭"
                        },
                        Action::LowSetting(false),
                        settings.verified_only,
                        cx,
                    )),
            );
        if !self.safety_details {
            return card;
        }

        // Verified screen parameters panel.
        let power = &self.v.power;
        let mut screens_panel = p.inset_panel().gap(px(9.)).child(
            row()
                .gap(px(6.))
                .child(
                    div()
                        .text_color(rgb(p.accent))
                        .child(glyph('\u{e7f4}', 14.)),
                )
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(13.5))
                        .text_color(rgb(p.ink))
                        .child("已连接屏幕验证记录"),
                ),
        );
        let mut screen_rows = 0usize;
        for (id, label) in &power.screens {
            let Some(values) = power.verified_low.get(id).filter(|v| !v.is_empty()) else {
                continue;
            };
            if screen_rows > 0 {
                screens_panel = screens_panel.child(p.rule());
            }
            screen_rows += 1;
            let mut pills = row().gap(px(6.)).child(
                div()
                    .font_weight(FontWeight::MEDIUM)
                    .text_size(px(13.))
                    .child(format!("{label} · 极低亮度")),
            );
            for v in values {
                pills = pills.child(
                    p.badge(p.success_soft, p.success, format!("{v}%"))
                        .font_family("Segoe UI"),
                );
            }
            screens_panel = screens_panel.child(
                row()
                    .justify_between()
                    .gap(px(8.))
                    .child(pills)
                    .child(
                        self.btn(
                            "重置亮度验证",
                            Action::Review(
                                format!(
                                    "将清除 {label} 的极低亮度验证记录，保留当前档位。不会删除原值备份。"
                                ),
                                Cmd::ForgetLow(id.clone(), power.discovery),
                            ),
                            cx,
                        )
                        .h(px(26.))
                        .px(px(9.))
                        .text_size(px(12.5)),
                    ),
            );
        }
        for m in &self.v.display.monitors {
            if screen_rows > 0 {
                screens_panel = screens_panel.child(p.rule());
            }
            screen_rows += 1;
            let mut pills = row().gap(px(6.)).child(
                div()
                    .font_weight(FontWeight::MEDIUM)
                    .text_size(px(13.))
                    .child(format!("{} · 刷新率", m.label)),
            );
            if m.verified.is_empty() {
                pills = pills.child(p.muted_badge("暂无已验证档位"));
            } else {
                for &v in &m.verified {
                    pills = pills.child(
                        p.badge(p.success_soft, p.success, hz(v))
                            .font_family("Segoe UI"),
                    );
                }
            }
            let mut line = row().justify_between().gap(px(8.)).child(pills);
            if m.verified.len() > 1 {
                line = line.child(
                    self.btn(
                        "重置刷新率验证",
                        Action::Review(
                            format!(
                                "将仅保留 {} 的当前刷新率 {}，暂停该屏的刷新率计划。重新验证后请保存计划。",
                                m.label,
                                hz(m.mhz)
                            ),
                            Cmd::Display(Rate::Forget(m.key.clone())),
                        ),
                        cx,
                    )
                    .h(px(26.))
                    .px(px(9.))
                    .text_size(px(12.5)),
                );
            }
            screens_panel = screens_panel.child(line);
        }
        if screen_rows == 0 {
            screens_panel = screens_panel.child(p.hint(if self.v.display.busy {
                "正在读取屏幕验证记录…"
            } else {
                "暂无可识别屏幕"
            }));
        }
        card = card.child(screens_panel);

        // Restore original settings panel.
        let mut restore_buttons = row().gap(px(8.));
        let mut any = false;
        for (g, label) in ["屏幕亮度", "待机设置", "电源模式"].into_iter().enumerate() {
            if !power.originals[g].is_empty() {
                any = true;
                restore_buttons =
                    restore_buttons.child(self.btn(label, Action::SafetyRestore(g), cx));
            }
        }
        for m in &self.v.display.monitors {
            if let Some(original) = m.original {
                any = true;
                let detail = format!(
                    "将 {} 从 {} 恢复到 {}，并停用该屏幕的刷新率计划。",
                    m.label,
                    hz(m.mhz),
                    hz(original)
                );
                restore_buttons = restore_buttons.child(self.named_btn(
                    format!("{} · {}", m.label, hz(original)),
                    Action::Review(
                        detail,
                        Cmd::Display(Rate::RestoreChecked(m.key.clone(), m.mhz, original)),
                    ),
                    cx,
                ));
            }
        }
        if any {
            card = card.child(
                p.inset_panel()
                    .gap(px(8.))
                    .child(
                        row()
                            .gap(px(6.))
                            .child(
                                div()
                                    .text_color(rgb(p.accent))
                                    .child(glyph('\u{e895}', 14.)),
                            )
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_size(px(13.5))
                                    .text_color(rgb(p.ink))
                                    .child("恢复原始设置"),
                            ),
                    )
                    .child(restore_buttons),
            );
        }

        // Built-in verified peripheral rates panel.
        let mut peripheral_panel = p.inset_panel().gap(px(8.)).child(
            row()
                .gap(px(6.))
                .child(
                    div()
                        .text_color(rgb(p.accent))
                        .child(glyph('\u{e765}', 14.)),
                )
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(13.5))
                        .text_color(rgb(p.ink))
                        .child("外接设备 · 内置实测档位"),
                ),
        );
        for (i, (label, rates)) in self
            .v
            .adapters
            .cards
            .iter()
            .filter(|d| d.official)
            .flat_map(|d| {
                [0, 1].map(|slot| {
                    (
                        format!("{} · {}", d.manifest.device.name, ["USB", "2.4G"][slot]),
                        d.manifest.rates(slot),
                    )
                })
            })
            .enumerate()
        {
            if i > 0 {
                peripheral_panel = peripheral_panel.child(p.rule());
            }
            let mut rate_pills = row().gap(px(5.));
            for &rate in rates {
                rate_pills = rate_pills.child(
                    p.muted_badge(format!("{rate} Hz"))
                        .font_family("Segoe UI")
                        .px(px(7.))
                        .py(px(2.))
                        .text_size(px(11.5)),
                );
            }
            peripheral_panel = peripheral_panel.child(
                row()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        div()
                            .font_weight(FontWeight::MEDIUM)
                            .text_size(px(13.))
                            .text_color(rgb(p.ink))
                            .child(label),
                    )
                    .child(rate_pills),
            );
        }
        peripheral_panel = peripheral_panel.child(p.rule()).child(
            p.hint("仅在对应型号、连接方式和协议检查通过后免确认；外设配置仍逐次备份、回读。"),
        );
        card.child(peripheral_panel)
    }
}
