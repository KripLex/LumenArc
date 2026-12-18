use super::*;
use crate::diagnostics;
use std::path::PathBuf;

#[derive(Clone, Copy)]
pub(super) enum Transfer {
    Import,
    Export,
    Report,
}
pub(super) enum Confirm {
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

impl Panel {
    pub(super) fn dirty(&self, cx: &App) -> bool {
        self.draft.plans != self.v.cfg.plans
            || self
                .coords
                .as_ref()
                .is_some_and(|coords| coords.dirty(self.v.cfg.manual, cx))
            || self.editors.as_ref().is_some_and(|editor| {
                self.draft
                    .plans
                    .iter()
                    .enumerate()
                    .any(|(i, p)| p.mode == 2 && !editor.valid_offsets(i, cx))
            })
    }
    pub(super) fn allow_close(&mut self, quit: bool, cx: &mut Context<Self>) -> bool {
        if self.busy {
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
    pub(super) fn question(&self, question: &Confirm, p: Palette, cx: &mut Context<Self>) -> Div {
        let (icon, bg, fg, title, text, action) = match question {
            Confirm::Close => (
                '\u{e7ba}',
                p.amber_soft,
                p.amber,
                "有未保存的更改",
                "关闭窗口会丢弃计划或坐标草稿。后台将继续执行已保存的计划。".to_owned(),
                "放弃并关闭",
            ),
            Confirm::Exit => (
                '\u{e7e8}',
                p.danger_soft,
                p.danger,
                "退出晨昏线？",
                "未保存的更改将丢失，后台计划也将停止。".to_owned(),
                "放弃并退出",
            ),
            Confirm::Clear => (
                '\u{e74d}',
                p.danger_soft,
                p.danger,
                "清除本机采样？",
                "将永久删除性能采样文件。配置与运行日志会保留。".to_owned(),
                "确认清除",
            ),
            Confirm::Import(cfg) => (
                '\u{e8b5}',
                p.accent_soft,
                p.accent,
                "应用导入的配置？",
                format!(
                    "应用使用{}，Windows 界面使用{}。将替换当前配置和草稿，保留原配置备份。",
                    MODES[cfg.plans[0].mode as usize], MODES[cfg.plans[1].mode as usize]
                ),
                "确认导入",
            ),
        };
        let destructive = !matches!(question, Confirm::Import(_));
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgb(p.shell))
            .font_family("Microsoft YaHei UI")
            .text_size(px(14.))
            .text_color(rgb(p.ink))
            .on_key_down(cx.listener(|s, e: &KeyDownEvent, w, cx| {
                if e.keystroke.key == "escape" {
                    s.act(Action::Cancel, w, cx)
                }
            }))
            .child(
                p.card()
                    .w(px(420.))
                    .p(px(24.))
                    .gap(px(16.))
                    .rounded(px(12.))
                    .shadow(vec![BoxShadow {
                        color: rgba(if p.is_dark { 0x00000066 } else { 0x0f172a1c }).into(),
                        offset: point(px(0.), px(8.)),
                        blur_radius: px(24.),
                        spread_radius: px(0.),
                        inset: false,
                    }])
                    .child(
                        row().gap(px(12.)).child(p.icon_badge(icon, bg, fg)).child(
                            div()
                                .text_size(px(18.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(title),
                        ),
                    )
                    .child(
                        div()
                            .text_size(px(13.5))
                            .text_color(rgb(p.muted))
                            .child(text),
                    )
                    .child(p.rule())
                    .child(
                        row()
                            .justify_end()
                            .gap(px(8.))
                            .child(self.btn("取消", Action::Cancel, false, cx))
                            .child(self.btn(action, Action::Accept, destructive, cx)),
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
        let mut actions = row()
            .gap(px(8.))
            .child(self.btn("刷新状态", Action::Connect, false, cx));
        if !v.cfg.sampling {
            actions = actions.child(self.btn("清除采样", Action::Erase, false, cx))
        }
        actions =
            actions.child(self.btn("导出诊断", Action::Transfer(Transfer::Report), false, cx));
        let health_pill = |label: &'static str, ok: bool| {
            let (bg, fg) = if ok {
                (p.success_soft, p.success)
            } else {
                (p.amber_soft, p.amber)
            };
            row()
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
                )
        };
        body = body.child(
            p.card()
                .child(
                    row()
                        .justify_between()
                        .child(p.heading_tinted('\u{e9d9}', status, icon_bg, icon_fg))
                        .child(actions),
                )
                .child(
                    row()
                        .gap(px(8.))
                        .child(p.muted_badge(format!("启动于 {}", time(Some(v.started), true))))
                        .child(health_pill(
                            if v.watching {
                                "颜色监听正常"
                            } else {
                                "颜色监听重连中"
                            },
                            v.watching,
                        ))
                        .child(health_pill(
                            if v.tray {
                                "托盘正常"
                            } else {
                                "托盘不可用"
                            },
                            v.tray,
                        )),
                ),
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
            let reason = if v.high {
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
            let mode_badge = if plan.mode == 0 {
                p.muted_badge(MODES[0])
            } else {
                p.badge(p.accent_soft, p.accent, MODES[plan.mode as usize])
            };
            let mut card = p
                .card()
                .flex_1()
                .min_w(px(240.))
                .gap(px(10.))
                .child(
                    row()
                        .justify_between()
                        .child(p.heading_tinted(
                            if i == 0 { '\u{e71d}' } else { '\u{e7f4}' },
                            name,
                            p.accent_soft,
                            p.accent,
                        ))
                        .child(mode_badge),
                )
                .child(p.rule())
                .child(
                    row().justify_between().child(p.hint("最近成功切换")).child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight::MEDIUM)
                            .child(last),
                    ),
                )
                .child(
                    row().justify_between().child(p.hint("下次计划")).child(
                        div()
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
                "每 5 分钟及关键事件采样，最近一次 {}",
                time(v.last_sample, true)
            )
        } else {
            "已暂停记录，可清除本机样本。".into()
        };
        body.child(
            p.card()
                .gap(px(10.))
                .child(
                    row()
                        .justify_between()
                        .child(p.heading_tinted(
                            '\u{e9f9}',
                            "本机性能采样",
                            p.accent_soft,
                            p.accent,
                        ))
                        .child(self.btn(
                            if v.cfg.sampling {
                                "已开启"
                            } else {
                                "已关闭"
                            },
                            Action::Sampling,
                            v.cfg.sampling,
                            cx,
                        )),
                )
                .when_some(v.sample.filter(|_| v.cfg.sampling), |card, sample| {
                    let n = |count: Option<u32>| {
                        count.map(|v| v.to_string()).unwrap_or_else(|| "—".into())
                    };
                    card.child(
                        row()
                            .gap(px(8.))
                            .child(p.stat_tile(
                                "后台私有工作集",
                                format!("{:.2} MiB", sample.private_ws as f64 / 1048576.),
                            ))
                            .child(p.stat_tile("句柄", sample.handles.to_string()))
                            .child(p.stat_tile("线程", n(sample.threads)))
                            .child(p.stat_tile("USER", n(sample.user)))
                            .child(p.stat_tile("GDI", n(sample.gdi))),
                    )
                })
                .child(
                    p.hint(label)
                        .when(sample_err, |d| d.text_color(rgb(p.danger))),
                )
                .child(p.hint("本机轮换保留约 2 MiB，诊断不含坐标，不会自动上传。")),
        )
    }
    pub(super) fn transfer(&mut self, op: Transfer, cx: &mut Context<Self>) {
        let filename = match op {
            Transfer::Report => "LumenArc-diagnostics.json",
            _ => "LumenArc-backup.toml",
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
        let save = (!crate::sandbox() && !import)
            .then(|| cx.prompt_for_new_path(&crate::dir(), Some(filename)));
        let view = self.v.clone();
        let connected = self.connected;
        let ui_sample_error = self.samples.failed;
        self.busy = true;
        self.revision += 1;
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let path: Option<PathBuf> = if let Some(receiver) = open {
                        receiver.await??.and_then(|mut paths| paths.pop())
                    } else if let Some(receiver) = save {
                        receiver.await??
                    } else {
                        Some(crate::dir().join(filename))
                    };
                    let Some(path) = path else { return Ok(None) };
                    if import {
                        return diagnostics::read_config(&path).map(|c| Some(Some(c)));
                    }
                    let bytes = if matches!(op, Transfer::Report) {
                        diagnostics::report(&view, connected, ui_sample_error)?
                    } else {
                        toml::to_string_pretty(&view.cfg)?.into_bytes()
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
    use super::{fit, px, size};
    #[test]
    fn smaller_work_areas_reduce_initial_size_and_minimum() {
        let (s, min) = fit(size(px(650.), px(445.)));
        assert!(s.width < px(650.) && s.height < px(445.));
        assert!(min.width <= s.width && min.height <= s.height);
        assert_eq!(fit(size(px(1920.), px(1080.))).0, size(px(920.), px(640.)));
    }
}
