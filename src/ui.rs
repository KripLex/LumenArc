mod editors;
mod peripherals;
mod power_page;
mod refresh;
mod safety;
mod test_layout;
use power_page::Edit;
mod previews;
mod support;
use crate::diagnostics::Event as SampleEvent;
use crate::fluent::*;
use crate::{
    core::{Config, Plan, schedule},
    ipc::{Cmd, View, call},
};
use editors::{Coordinates, Editors, sync_theme};
use gpui::{prelude::*, *};
use gpui_component::{FocusTrapElement, scroll::ScrollableElement, tooltip::Tooltip};
use jiff::{Timestamp, ZonedDateTime, tz::TimeZone};
use std::time::Duration;
use support::{Confirm, Transfer};
pub fn title() -> &'static str {
    if crate::sandbox() {
        static TITLE: std::sync::OnceLock<String> = std::sync::OnceLock::new();
        TITLE.get_or_init(|| format!("晨昏线 · LumenArc（隔离测试）{}", crate::instance()))
    } else {
        "晨昏线 · LumenArc"
    }
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
enum Page {
    Overview = 0,
    Colors = 1,
    Location = 2,
    Diagnostics = 3,
    Settings = 4,
    // ID 5 remains reserved for legacy combined power samples.
    Brightness = 6,
    Standby = 7,
    Power = 8,
    Peripherals = 9,
}
impl Page {
    const ORDER: [Self; 9] = [
        Self::Overview,
        Self::Colors,
        Self::Brightness,
        Self::Standby,
        Self::Power,
        Self::Peripherals,
        Self::Location,
        Self::Diagnostics,
        Self::Settings,
    ];
    const DEVICES: [Self; 3] = [Self::Brightness, Self::Standby, Self::Power];
    fn group(self) -> Option<usize> {
        Self::DEVICES.iter().position(|p| *p == self)
    }
    fn monitors(self) -> bool {
        self == Self::Overview || self.group().is_some()
    }
    fn section(n: usize) -> Self {
        if n == crate::UPDATE_SECTION {
            return Self::Settings;
        }
        *Self::ORDER[1..6].get(n).unwrap_or(&Self::Overview)
    }
    fn title(self) -> &'static str {
        match self {
            Self::Overview => "概览",
            Self::Colors => "颜色模式",
            Self::Location => "位置",
            Self::Diagnostics => "诊断",
            Self::Settings => "设置",
            Self::Peripherals => "外接设备",
            _ => crate::power::GROUPS[self.group().unwrap()],
        }
    }
}
const MODES: [&str; 3] = ["手动", "固定时间", "日出日落"];

// Draw the small mark directly. A single bitmap would allocate GPUI's
// full color texture atlas in every settings process.
fn brand(side: f32) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        |b, _, w, _| {
            let s = b.size.width;
            let pos = |x: f32, y: f32| b.origin + point(s * x, s * y);
            let gradient = |a, b| {
                linear_gradient(
                    145.,
                    linear_color_stop(rgb(a), 0.),
                    linear_color_stop(rgb(b), 1.),
                )
            };
            let disk = |x, y, d| Bounds::new(pos(x, y), size(s * d, s * d));
            let light = rgb(0xfffbe1);
            w.paint_quad(
                fill(disk(0.0175, 0.0175, 0.965), gradient(0xffed87, 0xff6e19))
                    .corner_radii(s * 0.5),
            );
            w.paint_quad(fill(disk(0.225, 0.27, 0.23), light).corner_radii(s * 0.12));
            // Normalized intersections of the globe and the two edges of
            // the luminous arc in build.rs, slightly wider for 22–27 px.
            for (a, z, r, c) in [
                (
                    pos(0.85375, 0.17187),
                    pos(0.30503, 0.94135),
                    0.805,
                    Background::from(light),
                ),
                (
                    pos(0.88170, 0.20486),
                    pos(0.34532, 0.95703),
                    0.765,
                    gradient(0x6579ff, 0x17135e),
                ),
            ] {
                let mut lens = PathBuilder::fill();
                lens.move_to(a);
                lens.arc_to(point(s * 0.4825, s * 0.4825), px(0.), false, true, z);
                lens.arc_to(point(s * r, s * r), px(0.), false, true, a);
                lens.close();
                if let Ok(path) = lens.build() {
                    w.paint_path(path, c)
                }
            }
            let mut stars = PathBuilder::fill();
            for (x, y, r) in [
                (0.715, 0.595, 0.094),
                (0.565, 0.78, 0.042),
                (0.845, 0.42, 0.032),
            ] {
                let center = pos(x, y);
                stars.move_to(pos(x, y - r));
                for p in [
                    pos(x + r * 0.82, y),
                    pos(x, y + r),
                    pos(x - r * 0.82, y),
                    pos(x, y - r),
                ] {
                    stars.curve_to(p, center);
                }
                stars.close();
            }
            if let Ok(path) = stars.build() {
                w.paint_path(path, rgb(0xf4faff))
            }
        },
    )
    .size(px(side))
    .flex_none()
}

// Use the same DirectWrite font set as GPUI, without a collection refresh
// when the optional family isn't installed. GPUI falls back to regular
// Segoe UI for the missing family, even for a semibold request.
fn wordmark_font() -> (&'static str, FontWeight) {
    use windows::Win32::Graphics::DirectWrite::*;
    static FONT: std::sync::OnceLock<(&str, FontWeight)> = std::sync::OnceLock::new();
    *FONT.get_or_init(|| {
        let available = || -> windows::core::Result<bool> {
            // SAFETY: The shared factory and COM interfaces stay on the UI
            // thread. Only a static family name and weight are cached.
            unsafe {
                let factory: IDWriteFactory5 = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
                let mut fonts = None;
                factory.GetSystemFontCollection(false, &mut fonts, false)?;
                let Some(fonts) = fonts else { return Ok(false) };
                let matched = fonts.GetFontSet()?.GetMatchingFonts(
                    windows::core::w!("Segoe UI Variable"),
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    DWRITE_FONT_STRETCH_NORMAL,
                    DWRITE_FONT_STYLE_NORMAL,
                )?;
                Ok(matched.GetFontCount() > 0)
            }
        };
        if available().unwrap_or(true) {
            ("Segoe UI Variable", FontWeight::SEMIBOLD)
        } else {
            ("Segoe UI", FontWeight::NORMAL)
        }
    })
}
#[derive(Clone)]
enum Action {
    AdapterFolder,
    AdapterGuide,
    Update,
    OpenLink(&'static str),
    BrowserDownload,
    PeripheralDraft(usize, Option<crate::peripherals::Rule>),
    SaveAllPeripherals,
    UndoAllPeripherals,
    DisplayTab(bool),
    SafetyDelay(u8),
    SafetyDetails,
    ToggleShortcuts,
    SafetyRestore(usize),
    Review(String, Cmd),
    LowSetting(bool),
    RateDraft(String, Option<crate::refresh::Rule>),
    SaveRate(String),
    SaveAllRates,
    UndoAllRates,
    Power(Edit),
    Sampling,
    Transfer(Transfer),
    Accept,
    Cancel,
    Erase,
    Connect,
    ToggleAutomation(bool),
    Page(Page),
    History(usize),
    ActivityFilter(u8),
    CopyAppPlan,
    ResetCoords,
    DismissNote,
    Send(Cmd),
    Mode(usize, u8),
    Reset,
    Coords,
    Geo,
    Logs,
    AutoStart,
    Appearance(u8),
    Apply,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum ButtonStyle {
    Standard,
    Primary,
    Warning,
    Danger,
    Segment,
    Toggle,
    Ghost,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum NavBadge {
    None,
    Draft,
    Alert,
    Hold,
    Active,
    Update,
}
pub(super) fn badge_tooltip(badge: NavBadge) -> Option<&'static str> {
    match badge {
        NavBadge::None => None,
        NavBadge::Draft => Some("有未保存的更改"),
        NavBadge::Alert => Some("存在异常或待处理项"),
        NavBadge::Hold => Some("存在临时手动保持"),
        NavBadge::Active => Some("自动计划运行中"),
        NavBadge::Update => Some("发现新版本可更新"),
    }
}
#[derive(Default, Clone, Copy)]
struct Edits {
    plans: u64,
    coords: u64,
}

// Retain the intent across both IPC timeouts. The current page can be
// different by the time a receipt is delivered.
#[derive(Clone, Copy)]
enum SaveEffect {
    Plans,
    Coordinates,
    Locate,
    Import,
    Other,
}
impl SaveEffect {
    fn for_command(command: &Cmd, page: Page) -> Self {
        match command {
            Cmd::Import(_) => Self::Import,
            Cmd::Locate => Self::Locate,
            Cmd::Save(_) if page == Page::Colors => Self::Plans,
            Cmd::Save(_) if page == Page::Location => Self::Coordinates,
            _ => Self::Other,
        }
    }
}
struct Pending {
    id: crate::ipc::OperationId,
    effect: SaveEffect,
    edits: Edits,
}
struct Panel {
    loading: bool,
    poll_task: Option<Task<()>>,
    sampling_task: Option<Task<()>>,
    save_queue: std::collections::VecDeque<Cmd>,
    peripheral_keys: Vec<String>,
    missing_drafts: std::collections::BTreeMap<String, [Option<crate::peripherals::Rule>; 2]>,
    peripheral_drafts: Vec<Option<crate::peripherals::Rule>>,
    rates_tab: bool,
    safety_details: bool,
    shortcuts_open: bool,
    rate_drafts: std::collections::BTreeMap<String, crate::refresh::Rule>,
    rate_editors: editors::PlanFields<String>,
    peripheral_editors: editors::PlanFields<usize>,
    energy: power_page::Editor,
    v: View,
    draft: Config,
    reset_plan_fields: [bool; 2],
    page: Page,
    journal: crate::activity::Journal,
    history_limit: usize,
    activity_filter: u8,
    focus: FocusHandle,
    nav_focus: [FocusHandle; 9],
    id_counts: std::cell::RefCell<std::collections::HashMap<u64, u32>>,
    scroll: ScrollHandle,
    nav_scroll: ScrollHandle,
    confirm_scroll: ScrollHandle,
    revision: u64,
    permission_epoch: u64,
    pending: Option<Pending>,
    edits: Edits,
    busy: bool,
    scanning: Option<(ScanKind, u64)>,
    connected: bool,
    confirm: Option<Confirm>,
    confirm_shown: bool,
    modal_scope: FocusHandle,
    return_focus: Option<WeakFocusHandle>,
    samples: crate::diagnostics::Recorder,
    sampling_gate: std::sync::Arc<crate::diagnostics::UiCapture>,
    opened: std::time::Instant,
    editors: Option<Box<Editors>>,
    coords: Option<Coordinates>,
    previews: previews::Previews,
    note: String,
    download: Option<crate::updates::install::Progress>,
    failed_update: Option<String>,
    dark: bool,
    mica: bool,
    high_contrast: bool,
    backdrop: crate::shell::BackdropState,
    compact: bool,
}
fn time(t: Option<i64>, date: bool) -> String {
    t.and_then(|t| {
        Timestamp::from_second(t)
            .ok()
            .map(|ts| ts.to_zoned_datetime(TimeZone::system()))
    })
    .map(|local| {
        local
            .strftime(if date { "%m/%d %H:%M" } else { "%H:%M" })
            .to_string()
    })
    .unwrap_or("—".into())
}
fn fresh_power_page(stamp_ms: u64, now_ms: i64) -> bool {
    stamp_ms > 0 && now_ms.abs_diff(stamp_ms as i64) < 5_000
}
fn needs_refresh(
    connected: bool,
    host: Option<isize>,
    received: Option<isize>,
    new_minute: bool,
) -> bool {
    !connected || host.is_none() || host != received || new_minute
}
fn host_changed(previous: &View, current: &View) -> bool {
    let pid = |rev: Option<isize>| rev.map(|r| (r as i64) >> 32);
    previous.started != current.started || pid(previous.host_revision) != pid(current.host_revision)
}
fn should_rescan_power(previous: &View, current: &View, connected: bool, reconnect: bool) -> bool {
    // An enabled brightness plan reads screens without subscribing the page
    // to display notifications or discovering the other two groups.
    !current.power_scan_requested
        && (reconnect
            || !connected
            || previous.power_scan_requested
            || host_changed(previous, current))
}
fn automation_status(paused: bool, high: bool) -> (&'static str, StatusTone) {
    if paused {
        ("自动切换已暂停", StatusTone::Warn)
    } else if high {
        ("高对比度下仅暂停主题切换", StatusTone::Warn)
    } else {
        ("后台运行中", StatusTone::Ok)
    }
}
fn power_destination(group: usize) -> Action {
    if group == 0 {
        Action::DisplayTab(false)
    } else {
        Action::Page(Page::DEVICES[group])
    }
}
fn issue_destination(v: &View, sample_failed: bool) -> Option<Action> {
    if v.errors.iter().any(Option::is_some) {
        Some(Action::Page(Page::Colors))
    } else if let Some(g) = v
        .power
        .faults
        .iter()
        .zip(v.cfg.power.enabled)
        .position(|(&fault, enabled)| fault && enabled)
    {
        Some(power_destination(g))
    } else if v.display.storage_error || v.display.monitors.iter().any(|m| !m.fault.is_empty()) {
        Some(Action::DisplayTab(true))
    } else if v.peripherals.iter().any(|d| d.failed) {
        Some(Action::Page(Page::Peripherals))
    } else if v.activity_error
        || v.storage_error
        || !v.tray
        || !v.watching
        || v.sample_error
        || sample_failed
    {
        Some(Action::Page(Page::Diagnostics))
    } else {
        None
    }
}
fn header_status_action(
    connected: bool,
    loading: bool,
    pending_power: Option<usize>,
    issue: Option<Action>,
    paused: bool,
) -> Option<(Action, &'static str)> {
    if loading && !connected {
        None
    } else if !connected {
        Some((Action::Connect, "点击重新连接后台"))
    } else if let Some(group) = pending_power {
        Some((power_destination(group), "点击前往处理待恢复项"))
    } else if let Some(destination) = issue {
        Some((destination, "点击前往对应页面检查"))
    } else if paused {
        Some((Action::ToggleAutomation(false), "点击恢复自动化计划"))
    } else {
        None
    }
}
fn countdown(target: Option<(i64, bool)>, now: i64) -> Option<String> {
    let (at, to_light) = target?;
    let mins = (at - now).max(0) / 60;
    if mins <= 0 {
        return None;
    }
    let event = if to_light { "日出" } else { "日落" };
    let h = mins / 60;
    let m = mins % 60;
    Some(if h > 0 && m > 0 {
        format!("距{event} {h} 小时 {m} 分")
    } else if h > 0 {
        format!("距{event} {h} 小时")
    } else {
        format!("距{event} {m} 分钟")
    })
}
fn is_warning_message(msg: &str) -> bool {
    msg.contains("待确认")
        || msg.contains("正在重试")
        || msg.contains("变化")
        || (msg.contains("请") && !msg.contains("请求"))
}
fn is_error_message(msg: &str) -> bool {
    msg.contains("失败")
        || msg.contains("无法")
        || msg.contains("中断")
        || msg.contains("损坏")
        || msg.contains("冲突")
        || msg.contains("超过")
}
fn color(v: bool) -> &'static str {
    if v { "浅色" } else { "深色" }
}
// Drop invalid hidden controls on a mode change. Keep the visible draft
// identical to the rule that validation will submit.
fn normalize_hidden(plan: &mut Plan, saved: Plan, offsets_valid: bool) -> bool {
    let clash = plan.mode != 1 && plan.times[0] == plan.times[1];
    if clash {
        plan.times = saved.times;
    }
    clash || (plan.mode != 2 && !offsets_valid)
}
fn shortcut_page(key: &str) -> Option<Page> {
    key.parse::<usize>()
        .ok()
        .and_then(|n| n.checked_sub(1))
        .and_then(|n| Page::ORDER.get(n).copied())
}
fn modal_accept_default(confirm: &Confirm) -> bool {
    matches!(confirm, Confirm::Import(_) | Confirm::Update(..))
}
fn modal_button_style(is_accept: bool, confirm: &Confirm) -> ButtonStyle {
    if !is_accept {
        return ButtonStyle::Standard;
    }
    match confirm {
        Confirm::Import(_) | Confirm::Update(..) => ButtonStyle::Primary,
        Confirm::Safety(..) | Confirm::Power(..) => ButtonStyle::Warning,
        Confirm::Close | Confirm::Exit | Confirm::Clear => ButtonStyle::Danger,
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ScanKind {
    Power,
    EnsurePower,
    Peripherals,
    Display,
    Safety,
    Check,
    Dashboard,
}
fn scan_kind(c: &Cmd) -> Option<ScanKind> {
    Some(match c {
        Cmd::ScanPower => ScanKind::Power,
        Cmd::EnsurePowerScan => ScanKind::EnsurePower,
        Cmd::RefreshPeripherals => ScanKind::Peripherals,
        Cmd::Display(crate::refresh::Action::Scan) => ScanKind::Display,
        Cmd::ReviewSafety => ScanKind::Safety,
        Cmd::Check => ScanKind::Check,
        Cmd::OpenDashboard => ScanKind::Dashboard,
        _ => return None,
    })
}
fn duplicate_scan(active: Option<(ScanKind, u64)>, action: &Action) -> bool {
    let Some((kind, _)) = active else {
        return false;
    };
    match action {
        Action::Connect => kind == ScanKind::Check,
        Action::Send(cmd) => scan_kind(cmd) == Some(kind),
        _ => false,
    }
}
fn nav_child_index(order_idx: usize) -> Option<usize> {
    match order_idx {
        0 => Some(0),
        1..=5 => Some(order_idx + 1),
        6..=7 => Some(order_idx + 2),
        _ => None,
    }
}
fn action_fingerprint(a: &Action, style: ButtonStyle, text: &str) -> u64 {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut h = DefaultHasher::new();
    std::mem::discriminant(a).hash(&mut h);
    // Toggles and stateful disclosure buttons change label text when clicked;
    // omit text from their fingerprint so keyboard focus stays on the control.
    let label_varies = style == ButtonStyle::Toggle
        || matches!(
            a,
            Action::SafetyDetails | Action::ToggleShortcuts | Action::ToggleAutomation(_)
        );
    if !label_varies {
        text.hash(&mut h);
    }
    match a {
        Action::PeripheralDraft(idx, rule) => {
            idx.hash(&mut h);
            rule.is_some().hash(&mut h);
        }
        Action::DisplayTab(tab) => tab.hash(&mut h),
        Action::SafetyDelay(sec) => sec.hash(&mut h),
        Action::SafetyRestore(g) => g.hash(&mut h),
        Action::Review(detail, _) => detail.hash(&mut h),
        Action::LowSetting(manual) => manual.hash(&mut h),
        Action::RateDraft(key, rule) => {
            key.hash(&mut h);
            rule.is_some().hash(&mut h);
        }
        Action::SaveRate(key) => key.hash(&mut h),
        Action::Power(edit) => {
            std::mem::discriminant(edit).hash(&mut h);
            match edit {
                Edit::Source(i) => i.hash(&mut h),
                Edit::Schedule(m) => m.hash(&mut h),
                Edit::Forget(id) => id.hash(&mut h),
                Edit::Mode(j, n) => {
                    j.hash(&mut h);
                    n.hash(&mut h);
                }
                _ => {}
            }
        }
        Action::Transfer(op) => std::mem::discriminant(op).hash(&mut h),
        Action::Page(p) => (*p as u8).hash(&mut h),
        Action::History(limit) => limit.hash(&mut h),
        Action::ActivityFilter(cat) => cat.hash(&mut h),
        Action::Mode(i, m) => {
            i.hash(&mut h);
            m.hash(&mut h);
        }
        Action::Appearance(v) => v.hash(&mut h),
        Action::OpenLink(url) => url.hash(&mut h),
        Action::Send(cmd) => {
            std::mem::discriminant(cmd).hash(&mut h);
            match cmd {
                Cmd::Paint(i, light) => {
                    i.hash(&mut h);
                    light.hash(&mut h);
                }
                Cmd::Restore(i) | Cmd::Retry(i) => i.hash(&mut h),
                Cmd::StepBrightness(id, _, inc) => {
                    id.hash(&mut h);
                    inc.hash(&mut h);
                }
                Cmd::TestLow(id, _, pct) => {
                    id.hash(&mut h);
                    pct.hash(&mut h);
                }
                Cmd::Display(op) => {
                    std::mem::discriminant(op).hash(&mut h);
                    match op {
                        crate::refresh::Action::Apply(k, _, v) => {
                            k.hash(&mut h);
                            v.hash(&mut h);
                        }
                        crate::refresh::Action::Resume(k)
                        | crate::refresh::Action::Restore(k)
                        | crate::refresh::Action::Forget(k)
                        | crate::refresh::Action::Save(k, _) => k.hash(&mut h),
                        crate::refresh::Action::RestoreChecked(k, _, v) => {
                            k.hash(&mut h);
                            v.hash(&mut h);
                        }
                        _ => {}
                    }
                }
                Cmd::Adapter(hash, op) => {
                    hash.hash(&mut h);
                    std::mem::discriminant(op).hash(&mut h);
                    if let crate::peripherals::adapters::Action::Control(ch) = op {
                        std::mem::discriminant(ch).hash(&mut h);
                        match ch {
                            crate::peripherals::Change::Set(v)
                            | crate::peripherals::Change::Apply(_, v) => v.hash(&mut h),
                            crate::peripherals::Change::Disable(slot)
                            | crate::peripherals::Change::Restore(slot) => slot.hash(&mut h),
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
        }
        _ => {}
    }
    h.finish()
}
fn action_icon(
    a: &Action,
    safety_details: bool,
    shortcuts_open: bool,
    p: Palette,
) -> Option<(char, Option<u32>)> {
    match a {
        Action::Send(Cmd::Paint(_, true)) => Some(('\u{e706}', Some(p.amber))),
        Action::Send(Cmd::Paint(_, false)) => Some(('\u{e708}', Some(p.night))),
        Action::ToggleAutomation(true) | Action::Send(Cmd::Pause) => Some(('\u{e769}', None)),
        Action::ToggleAutomation(false)
        | Action::Send(
            Cmd::Resume
            | Cmd::Restore(_)
            | Cmd::Display(crate::refresh::Action::Resume(_) | crate::refresh::Action::Restore(_))
            | Cmd::Peripheral(_, crate::peripherals::Change::Restore(_)),
        )
        | Action::Power(Edit::Restore)
        | Action::SafetyRestore(_)
        | Action::Review(_, Cmd::Display(crate::refresh::Action::Restore(_))) => {
            Some(('\u{e895}', None))
        }
        Action::Power(Edit::Source(0)) => Some(('\u{e945}', None)),
        Action::Power(Edit::Source(1)) => Some(('\u{e850}', None)),
        Action::Power(Edit::Mode(_, 0)) => Some(('\u{ec0a}', None)),
        Action::Power(Edit::Mode(_, 1)) => Some(('\u{e945}', None)),
        Action::Power(Edit::Mode(_, 2)) => Some(('\u{ec4a}', None)),
        Action::Power(Edit::CopySupply) | Action::CopyAppPlan => Some(('\u{e8c8}', None)),
        Action::Reset
        | Action::ResetCoords
        | Action::Power(Edit::Undo)
        | Action::RateDraft(_, None)
        | Action::UndoAllRates
        | Action::PeripheralDraft(_, None)
        | Action::UndoAllPeripherals => Some(('\u{e7a7}', None)),
        Action::DismissNote => Some(('\u{e711}', None)),
        Action::Logs => Some(('\u{e838}', None)),
        Action::Apply
        | Action::Power(Edit::Save)
        | Action::SaveRate(_)
        | Action::SaveAllRates
        | Action::SaveAllPeripherals => Some(('\u{e74e}', None)),
        Action::SafetyDetails => Some((
            if safety_details {
                '\u{e70e}'
            } else {
                '\u{e70d}'
            },
            None,
        )),
        Action::ToggleShortcuts => Some((
            if shortcuts_open {
                '\u{e70e}'
            } else {
                '\u{e70d}'
            },
            None,
        )),
        Action::Send(Cmd::Quit) => Some(('\u{e7e8}', Some(p.danger))),
        Action::Geo => Some(('\u{e81d}', Some(p.accent))),
        Action::Page(Page::Location) => Some(('\u{e707}', Some(p.accent))),
        Action::Page(
            Page::Colors | Page::Brightness | Page::Standby | Page::Power | Page::Peripherals,
        ) => Some(('\u{e76c}', None)),
        Action::Connect
        | Action::Send(
            Cmd::ScanPower | Cmd::RefreshPeripherals | Cmd::Display(crate::refresh::Action::Scan),
        ) => Some(('\u{e72c}', None)),
        Action::Send(Cmd::Clear) => Some(('\u{e74d}', None)),
        Action::Erase => Some(('\u{e74d}', Some(p.danger))),
        Action::Transfer(Transfer::Export | Transfer::Report | Transfer::Logs) => {
            Some(('\u{ede1}', None))
        }
        Action::Transfer(Transfer::Import) => Some(('\u{e8b5}', None)),
        _ => None,
    }
}
impl Drop for Panel {
    fn drop(&mut self) {
        if self.v.cfg.sampling {
            // A quick close can beat the background executor to the first sample.
            let _ = self.sampling_gate.initial();
        }
        self.sampling_gate.cancel();
        self.sampling_task = None;
        if self.v.cfg.sampling {
            self.samples
                .event("ui", self.page as u8, SampleEvent::UiClose, None);
            crate::notify_ui_closed();
        }
        crate::background::log(&format!(
            "管理窗口关闭，存续 {} ms",
            self.opened.elapsed().as_millis()
        ));
    }
}
pub(super) struct FooterStatus<'a> {
    pub dot_color: u32,
    pub text: &'a str,
    pub text_tone: Option<u32>,
    pub show_kbd: bool,
}
impl Panel {
    // Startup can finish via the initial request, a poll, or the upgrade dashboard scan.
    fn accept_view(&mut self, v: View, cx: &mut Context<Self>) {
        let first = self.v.started == 0;
        let changed = self.v.cfg.sampling != v.cfg.sampling;
        self.v = v;
        self.sync_peripheral_keys();
        if self.v.started != 0 && (first || changed) {
            self.sync_sampling(first, cx);
        }
    }

    fn sync_peripheral_keys(&mut self) {
        let keys: Vec<_> = self
            .v
            .adapters
            .cards
            .iter()
            .map(|d| d.hash.clone())
            .collect();
        if keys != self.peripheral_keys {
            let old = std::mem::replace(&mut self.peripheral_keys, keys);
            for (j, id) in old.into_iter().enumerate() {
                if 2 * j + 1 >= self.peripheral_drafts.len() {
                    break;
                }
                let pair = [
                    self.peripheral_drafts[2 * j],
                    self.peripheral_drafts[2 * j + 1],
                ];
                if pair.iter().any(Option::is_some) {
                    self.missing_drafts.insert(id, pair);
                }
            }
            self.peripheral_drafts.fill(None);
            for (i, id) in self.peripheral_keys.iter().enumerate() {
                if 2 * i + 1 >= self.peripheral_drafts.len() {
                    break;
                }
                if let Some(pair) = self.missing_drafts.remove(id) {
                    self.peripheral_drafts[2 * i..2 * i + 2].copy_from_slice(&pair)
                }
            }
            self.peripheral_editors.clear();
        }
    }

    fn sync_sampling(&mut self, first: bool, cx: &mut Context<Self>) {
        // Disarm any previously running background capture before replacing the task.
        self.sampling_gate.cancel();
        self.sampling_task = None;
        let now = jiff::Timestamp::now().as_second();
        if !self.v.cfg.sampling {
            self.samples.record(false, now, "ui", self.page as u8);
            return;
        }
        self.samples.mark_attempted(now);
        let initial_event = if first {
            SampleEvent::UiOpen
        } else {
            SampleEvent::Enabled
        };
        let initial_page = if first { 0 } else { self.page as u8 };
        let gate = std::sync::Arc::new(crate::diagnostics::UiCapture::new(
            initial_page,
            initial_event,
        ));
        self.sampling_gate = gate.clone();
        self.sampling_task = Some(cx.spawn(async move |this, cx| {
            let initial_gate = gate.clone();
            let sample = cx
                .background_executor()
                .spawn(async move { initial_gate.initial() })
                .await;
            if !gate.active.load(std::sync::atomic::Ordering::Acquire) {
                return;
            }
            if this
                .update(cx, |s, cx| {
                    if !s.v.cfg.sampling {
                        return;
                    }
                    let failed = s.samples.failed;
                    s.samples.apply_sample(sample);
                    if failed != s.samples.failed {
                        cx.notify();
                    }
                })
                .is_err()
            {
                return;
            }
            let mut ready = first;
            loop {
                let delay = if ready {
                    Duration::from_millis(500)
                } else {
                    Duration::from_secs(300)
                };
                cx.background_executor().timer(delay).await;
                if !gate.active.load(std::sync::atomic::Ordering::Acquire) {
                    break;
                }
                let next = this
                    .read_with(cx, |s, _| {
                        s.v.cfg.sampling.then_some((
                            s.page as u8,
                            if ready {
                                SampleEvent::UiReady
                            } else {
                                SampleEvent::Periodic
                            },
                        ))
                    })
                    .ok();
                let Some(maybe) = next else {
                    break;
                };
                if let Some((page, event)) = maybe {
                    let step_gate = gate.clone();
                    let sample = cx
                        .background_executor()
                        .spawn(async move {
                            crate::diagnostics::capture_if_active(
                                "ui",
                                page,
                                event,
                                &step_gate.active,
                            )
                        })
                        .await;
                    if !gate.active.load(std::sync::atomic::Ordering::Acquire) {
                        break;
                    }
                    if this
                        .update(cx, |s, cx| {
                            if !s.v.cfg.sampling {
                                return;
                            }
                            let failed = s.samples.failed;
                            s.samples.mark_attempted(jiff::Timestamp::now().as_second());
                            s.samples.apply_sample(sample);
                            if failed != s.samples.failed {
                                cx.notify();
                            }
                        })
                        .is_err()
                    {
                        break;
                    }
                }
                ready = false;
            }
        }));
    }

    fn refresh_backdrop(&mut self) -> bool {
        let next = crate::shell::backdrop_state();
        if self.backdrop != next {
            self.backdrop = next;
            true
        } else {
            false
        }
    }
    fn saved(&mut self, effect: SaveEffect, submitted: Edits, cfg: &Config) {
        match effect {
            SaveEffect::Plans => {
                if submitted.plans == self.edits.plans {
                    self.draft.plans = cfg.plans;
                }
                self.note = "计划已保存".into();
            }
            SaveEffect::Coordinates => self.note = "手动坐标已保存".into(),
            SaveEffect::Locate | SaveEffect::Import => {
                if submitted.coords == self.edits.coords {
                    self.coords = None;
                }
                if matches!(effect, SaveEffect::Import) {
                    if submitted.plans == self.edits.plans {
                        self.editors = None;
                        self.draft = cfg.clone();
                        self.energy = Default::default();
                    }
                    self.note = "已导入配置".into();
                }
            }
            _ => {}
        }
    }
    fn reconnected(&mut self, v: &View) {
        if self
            .pending
            .as_ref()
            .is_some_and(|p| v.verifying_rate == Some(p.id))
        {
            self.note = "正在核对显示模式，请等待刷新率保存结果".into();
            return;
        }
        if self
            .pending
            .as_ref()
            .is_some_and(|p| v.verifying_removal == Some(p.id))
        {
            self.note = "正在核对待移除的屏幕，请等待保存结果".into();
            return;
        }
        self.note = match self.pending.take() {
            Some(pending) => match &v.receipt {
                Some(r) if r.id == pending.id && !r.message.is_empty() => {
                    if crate::ipc::config_saved(&r.message) {
                        self.saved(pending.effect, pending.edits, &v.cfg);
                    }
                    format!("上次操作结果 · {}", r.message)
                }
                Some(r) if r.id == pending.id => "上次操作已处理，请核对当前状态".into(),
                _ => "上次操作结果无法确认，请核对当前设置后再操作".into(),
            },
            None => "已恢复后台连接".into(),
        };
    }
    // Both the reconnect button and the background poll can deliver the
    // first real configuration. Keep even a partially typed coordinate pair.
    fn initialize_draft(&mut self, view: &View, cx: &App) {
        let cfg = &view.cfg;
        // A restore can complete after an IPC timeout or while this panel
        // is disconnected. Refresh clean sections without losing other drafts.
        if self.v.started != 0 {
            // Compare with the previous baseline before installing the new snapshot.
            for i in 0..2 {
                let old = self.v.cfg.plans[i];
                if old != cfg.plans[i]
                    && self.draft.plans[i] == old
                    && (old.mode != 2
                        || self.editors.as_ref().is_none_or(|e| e.valid_offsets(i, cx)))
                {
                    self.draft.plans[i] = cfg.plans[i];
                    self.reset_plan_fields[i] = true;
                }
            }
            if cfg.manual != self.v.cfg.manual
                && self
                    .coords
                    .as_ref()
                    .is_some_and(|c| !c.dirty(self.v.cfg.manual, cx))
            {
                self.coords = None;
            }
            for group in 0..3 {
                if cfg.power.changed(&self.v.cfg.power, group) && !self.power_dirty(group, cx) {
                    self.draft.power.copy_group(&cfg.power, group);
                    self.energy.clear(group);
                }
            }
            match self.energy.reconcile_screens(&mut self.draft.power, view) {
                power_page::Reconciled::None => {}
                power_page::Reconciled::Reconnected => {
                    self.note = "屏幕已重新连接，已取消移除并保留原配置".into();
                }
                power_page::Reconciled::Uncertain => {
                    self.note = "部分屏幕状态未确认，已取消移除并保留原配置".into();
                }
            }
        } else {
            self.energy = Default::default();
            self.draft = cfg.clone();
            self.editors = None;
            if !self.coords.as_ref().is_some_and(|c| c.dirty(None, cx)) {
                self.coords = None;
            }
        }
    }
    // Page navigation initializes the controls lazily on render; callers must
    // handle `None` safely if an action arrives before the next render pass.
    fn editors(&self) -> Option<&Editors> {
        self.editors.as_deref()
    }
    fn coords(&self) -> Option<&Coordinates> {
        self.coords.as_ref()
    }
    fn follow_tray(&mut self, v: &View) {
        if self.journal.error
            || self.v.activity_revision != v.activity_revision
            || host_changed(&self.v, v)
        {
            let loaded = crate::activity::Journal::load();
            if loaded.error {
                self.journal.error = true;
            } else {
                self.journal = loaded;
            }
        }
        if self.v.power_page != v.power_page
            && v.power_page != 0
            && (self.v.started != 0
                || fresh_power_page(v.power_page, jiff::Timestamp::now().as_millisecond()))
        {
            self.page = Page::section(v.section);
            self.sync_nav_scroll();
            if self.page == Page::Settings {
                self.scroll.scroll_to_bottom()
            } else {
                self.scroll.set_offset(point(px(0.), px(0.)));
            }
        }
    }
    // Keep exactly one refresh timer. On entering the power page or submitting
    // a scan, replace the previous slow timer with an early revision check.
    fn watch_host(&mut self, cx: &mut Context<Self>, fast: bool, first_revision: Option<isize>) {
        self.poll_task = Some(cx.spawn(async move |this, cx| {
            let mut minute = jiff::Timestamp::now().as_second() / 60;
            let mut seen = first_revision;
            let mut first = fast;
            loop {
                let fast_poll = this
                    .read_with(cx, |s, _| {
                        let wants_fast = s.page.group().is_some()
                            || s.page == Page::Peripherals
                            || s.page == Page::Overview
                            || (s.page == Page::Settings && s.safety_details)
                            || s.v.display.busy
                            || s.v.peripherals.iter().any(|d| d.pending);
                        wants_fast && (s.connected || crate::host_revision().is_some())
                    })
                    .unwrap_or(false);
                let interval = if first {
                    first = false;
                    Duration::from_millis(350)
                } else if fast_poll {
                    Duration::from_millis(500)
                } else {
                    Duration::from_secs(5)
                };
                cx.background_executor().timer(interval).await;
                let host = crate::host_revision();
                // Observe the revision more frequently during device discovery, without a pipe
                // connection and new worker for each idle refresh.
                let Ok((revision, busy, scanning, connected, received)) =
                    this.read_with(cx, |s, _| {
                        (
                            s.revision,
                            s.busy,
                            s.scanning,
                            s.connected,
                            s.v.host_revision,
                        )
                    })
                else {
                    break;
                };
                if busy
                    || scanning.is_some()
                    || !needs_refresh(
                        connected,
                        host,
                        received.or(seen),
                        jiff::Timestamp::now().as_second() / 60 != minute,
                    )
                {
                    continue;
                }
                let result = cx
                    .background_executor()
                    .spawn(async { call(Cmd::Get) })
                    .await;
                if this
                    .update(cx, |s, cx| {
                        if revision != s.revision {
                            return;
                        }
                        if let Ok(v) = result {
                            seen = host;
                            let now = jiff::Timestamp::now().as_second() / 60;
                            let backdrop_changed = s.refresh_backdrop();
                            if s.connected
                                && !s.journal.error
                                && v == s.v
                                && minute == now
                                && !backdrop_changed
                            {
                                return;
                            }
                            // Subscribe the page on the new host without losing drafts.
                            let rescan = should_rescan_power(&s.v, &v, s.connected, false);
                            if !s.connected || s.pending.is_some() {
                                s.reconnected(&v)
                            }
                            s.initialize_draft(&v, cx);
                            s.follow_tray(&v);
                            s.connected = true;
                            minute = now;
                            s.accept_view(v, cx);
                            if rescan && s.page.monitors() {
                                s.send(Cmd::EnsurePowerScan, cx);
                            }
                            cx.notify()
                        } else {
                            s.revision += 1;
                            s.permission_epoch += 1;
                            s.connected = false;
                            // The cached host may have exited. Keep the pending
                            // receipt, but allow reconnect and local close.
                            s.v.verifying_removal = None;
                            s.v.verifying_rate = None;
                            s.note = if s.pending.is_some() {
                                "后台连接中断，操作结果待确认。请重连核对，勿重复提交。"
                            } else {
                                "后台连接中断，草稿仍保留"
                            }
                            .into();
                            cx.notify()
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        }));
    }
    fn send_batch(&mut self, commands: Vec<Cmd>, cx: &mut Context<Self>) {
        let mut iter = commands.into_iter();
        if let Some(first) = iter.next() {
            self.save_queue.extend(iter);
            self.send(first, cx);
        }
    }
    fn begin_exclusive(&mut self) {
        self.busy = true;
        self.scanning = None;
        self.permission_epoch += 1;
        self.revision += 1;
    }
    fn send_scan(&mut self, c: Cmd, kind: ScanKind, cx: &mut Context<Self>) {
        if self.scanning.is_some_and(|(active, _)| active == kind) || self.busy {
            return;
        }
        let reconnect = matches!(c, Cmd::Check);
        let scans = matches!(c, Cmd::ScanPower | Cmd::EnsurePowerScan);
        let probe = scans
            || matches!(
                c,
                Cmd::Display(_) | Cmd::RefreshPeripherals | Cmd::ReviewSafety
            );
        self.revision += 1;
        let scan = (kind, self.revision);
        self.scanning = Some(scan);
        cx.spawn(async move |this, cx| {
            let result = cx.background_executor().spawn(async move { call(c) }).await;
            let _ = this.update(cx, |s, cx| {
                if s.scanning != Some(scan) {
                    return;
                }
                // Dispatch already invalidated older polls. Preserve newer permission requests.
                s.scanning = None;
                match result {
                    Ok(v) => {
                        let rescan =
                            !scans && should_rescan_power(&s.v, &v, s.connected, reconnect);
                        s.refresh_backdrop();
                        s.initialize_draft(&v, cx);
                        if (!s.connected && reconnect) || s.pending.is_some() {
                            s.reconnected(&v);
                        } else if reconnect && v.msg.is_empty() && s.revision == scan.1 {
                            s.note = "已连接后台".into();
                        }
                        s.connected = true;
                        s.follow_tray(&v);
                        s.accept_view(v, cx);
                        if rescan && s.page.monitors() {
                            s.send(Cmd::EnsurePowerScan, cx);
                        } else if probe {
                            s.watch_host(cx, true, None);
                        }
                    }
                    Err(_) => {
                        s.permission_epoch += 1;
                        s.connected = false;
                        s.v.verifying_removal = None;
                        s.v.verifying_rate = None;
                        s.note = if s.pending.is_some() {
                            "后台连接中断，操作结果待确认。请重连核对，勿重复提交。"
                        } else {
                            "后台未响应，草稿仍保留"
                        }
                        .into();
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn send(&mut self, c: Cmd, cx: &mut Context<Self>) {
        if let Some(kind) = scan_kind(&c)
            && self.save_queue.is_empty()
        {
            self.send_scan(c, kind, cx);
            return;
        }
        let effect = SaveEffect::for_command(&c, self.page);
        let c = match c {
            Cmd::Save(cfg) => Cmd::SaveChecked(cfg, None, self.v.config_revision),
            other => other,
        };
        let submitted_device = match &c {
            Cmd::Adapter(
                hash,
                crate::peripherals::adapters::Action::Control(crate::peripherals::Change::Plan(
                    slot,
                    rule,
                )),
            ) => Some((hash.clone(), *slot, *rule)),
            _ => None,
        };
        let edits = self.edits;
        let quit = matches!(c, Cmd::Quit);
        let scans = matches!(c, Cmd::ScanPower | Cmd::EnsurePowerScan);
        let probe = scans
            || matches!(
                c,
                Cmd::RestoreChecked(..)
                    | Cmd::StepBrightness(..)
                    | Cmd::Display(_)
                    | Cmd::RefreshPeripherals
                    | Cmd::Adapter(..)
                    | Cmd::Peripheral(..)
                    | Cmd::ReviewSafety
            )
            || self.page.group().is_some()
                && matches!(c, Cmd::SaveChecked(..) | Cmd::SaveScreens(..));
        let reconnect = matches!(c, Cmd::Check);
        self.begin_exclusive();
        cx.spawn(async move |this, cx| {
            let result = cx.background_executor().spawn(async move { call(c) }).await;
            let _ = this.update(cx, |s, cx| {
                s.busy = false;
                s.revision += 1;
                match result {
                    Ok(v) => {
                        let rescan = !quit
                            && !scans
                            && should_rescan_power(&s.v, &v, s.connected, reconnect);
                        s.refresh_backdrop();
                        s.initialize_draft(&v, cx);
                        if !quit && !s.connected && (reconnect || s.pending.is_some()) {
                            s.reconnected(&v);
                        } else if reconnect && v.msg.is_empty() {
                            s.note = "已连接后台".into()
                        }
                        s.connected = true;
                        if crate::ipc::config_saved(&v.msg) {
                            s.saved(effect, edits, &v.cfg);
                        }
                        s.follow_tray(&v);
                        s.accept_view(v, cx);
                        // A transport receipt can also contain a business rejection.
                        if !s.save_queue.is_empty()
                            && submitted_device.is_some_and(|(hash, slot, rule)| {
                                !s.v.adapters
                                    .cards
                                    .iter()
                                    .zip(&s.v.peripherals)
                                    .enumerate()
                                    .any(|(i, (card, device))| {
                                        card.hash == hash
                                            && device.slot(i) == slot
                                            && device.rule == rule
                                    })
                            })
                        {
                            s.save_queue.clear();
                            s.note = format!("保存已停止，请核对剩余草稿 · {}", s.v.msg);
                        }
                        if let Some(next) = (!quit).then(|| s.save_queue.pop_front()).flatten() {
                            s.send(next, cx);
                        } else if rescan && s.page.monitors() {
                            s.send(Cmd::EnsurePowerScan, cx);
                        } else if probe {
                            s.watch_host(cx, true, None);
                        }
                        if quit
                            && !matches!(
                                s.v.msg.as_str(),
                                "外部设备写入中，请稍后退出"
                                    | crate::ipc::RATE_SAVE_BUSY
                                    | crate::ipc::RESTRICTION_BUSY
                            )
                        {
                            cx.quit()
                        }
                    }
                    Err(err) => {
                        s.save_queue.clear();
                        s.permission_epoch += 1;
                        s.connected = false;
                        s.v.verifying_removal = None;
                        s.v.verifying_rate = None;
                        if let Some(e) = err.downcast_ref::<crate::ipc::Unconfirmed>() {
                            s.pending = Some(Pending {
                                id: e.0,
                                effect,
                                edits,
                            });
                        }
                        s.note = if s.pending.is_some() {
                            "命令已发送，结果待确认。重连后请核对，勿重复提交。"
                        } else if quit {
                            "退出结果待确认，请检查托盘状态"
                        } else {
                            "后台未响应，草稿仍保留"
                        }
                        .into()
                    }
                }
                cx.notify()
            });
        })
        .detach();
    }
    fn update_allowed(&mut self, cx: &mut Context<Self>) -> bool {
        if self.dirty(cx) || self.pending.is_some() || self.v.storage_error || !self.connected {
            self.note = "请先连接后台、保存或撤销更改，并处理存储错误".into();
            return false;
        }
        true
    }
    fn install_update(&mut self, v: String, kind: String, cx: &mut Context<Self>) {
        self.begin_exclusive();
        self.failed_update = None;
        let version = v.clone();
        cx.spawn(async move |this, cx| {
            let (tx, rx) = async_channel::unbounded::<crate::updates::install::Progress>();
            let task = cx.background_executor().spawn(async move {
                crate::updates::install::begin(&v, &kind, |text| {
                    let _ = tx.try_send(text);
                })
            });
            while let Ok(note) = rx.recv().await {
                let _ = this.update(cx, |s, cx| {
                    s.download = Some(note);
                    cx.notify()
                });
            }
            let result = task.await;
            let _ = this.update(cx, |s, cx| match result {
                Ok(()) => cx.quit(),
                Err(e) => {
                    s.busy = false;
                    s.download = None;
                    s.failed_update = Some(version);
                    s.note = format!("更新未完成 · {e}");
                    cx.notify()
                }
            });
        })
        .detach();
    }
    fn act(&mut self, a: Action, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.v.verifying_save() {
            return;
        }
        if duplicate_scan(self.scanning, &a) {
            return;
        }
        if self.confirm.is_some() && !matches!(a, Action::Cancel | Action::Accept) {
            return;
        }
        if !self.connected
            && !matches!(
                a,
                Action::Connect
                    | Action::Cancel
                    | Action::Accept
                    | Action::Page(_)
                    | Action::History(_)
                    | Action::ActivityFilter(_)
                    | Action::ToggleShortcuts
                    | Action::DismissNote
                    | Action::OpenLink(_)
                    | Action::BrowserDownload
                    | Action::AdapterFolder
                    | Action::AdapterGuide
                    | Action::Logs
                    | Action::Transfer(Transfer::Report | Transfer::Logs)
            )
        {
            self.note = "请先重新连接后台".into();
            cx.notify();
            return;
        }
        self.note.clear();
        match a {
            Action::SafetyRestore(g) => {
                if self.power_dirty(g, cx) {
                    self.note = "请先保存或撤销对应页面的更改".into()
                } else if !self.v.power.originals[g].is_empty() {
                    self.confirm = Some(Confirm::Power(
                        g,
                        self.v.power.revision[g],
                        self.v.power.originals[g].clone(),
                    ))
                }
            }
            Action::SafetyDelay(seconds) => self.send(
                Cmd::Safety(crate::safety::Settings {
                    seconds,
                    ..self.v.safety
                }),
                cx,
            ),
            Action::SafetyDetails => {
                self.safety_details = !self.safety_details;
                if self.safety_details {
                    self.send(Cmd::ReviewSafety, cx)
                }
            }
            Action::ToggleShortcuts => {
                self.shortcuts_open = !self.shortcuts_open;
            }
            Action::Review(text, cmd) => self.confirm = Some(Confirm::Safety(text, Box::new(cmd))),
            Action::LowSetting(manual) => {
                let mut policy = self.v.safety;
                let setting = if manual {
                    &mut policy.confirm_low
                } else {
                    &mut policy.verified_only
                };
                *setting = !*setting;
                if *setting {
                    self.send(Cmd::Safety(policy), cx)
                } else {
                    let text = if manual {
                        "关闭后，手动调到 10% 或更低亮度将直接生效。屏幕可能过暗，无法看清操作。"
                    } else {
                        "关闭后，自动计划遇到未验证的极低亮度时会试用一次。超时或拒绝后将回退，需手动重新验证。"
                    };
                    self.confirm = Some(Confirm::Safety(text.into(), Box::new(Cmd::Safety(policy))))
                }
            }
            Action::DisplayTab(tab) => {
                self.page = Page::Brightness;
                self.rates_tab = tab;
                self.sync_nav_scroll();
                self.scroll.set_offset(point(px(0.), px(0.)));
                if tab {
                    self.send(Cmd::Display(crate::refresh::Action::Scan), cx)
                } else {
                    self.send(Cmd::ScanPower, cx)
                }
            }
            Action::RateDraft(key, rule) => {
                if let Some(mut r) = rule {
                    if let Some(m) = self.v.display.monitors.iter().find(|m| m.key == key)
                        && normalize_hidden(
                            &mut r.plan,
                            m.rule.plan,
                            self.rate_editors.valid_offsets(&key, cx),
                        )
                    {
                        self.rate_editors.clear_key(&key);
                    }
                    self.rate_drafts.insert(key, r);
                } else {
                    self.rate_drafts.remove(&key);
                    self.rate_editors.clear_key(&key);
                }
            }
            Action::UndoAllRates => {
                if self.refresh_dirty(cx) {
                    self.rate_drafts.clear();
                    self.rate_editors.clear();
                    self.note = "已撤销未保存的刷新率更改".into();
                }
            }
            Action::SaveRate(key) => {
                let Some(m) = self.v.display.monitors.iter().find(|m| m.key == key) else {
                    return;
                };
                match self.validate_rate_monitor(m, cx) {
                    Ok(r) => self.send(Cmd::Display(crate::refresh::Action::Save(key, r)), cx),
                    Err(msg) => self.note = msg.into(),
                }
            }
            Action::SaveAllRates => {
                if let Some(msg) = self.rate_save_blocker() {
                    self.note = msg.into();
                    cx.notify();
                    return;
                }
                let mut rules = std::collections::BTreeMap::new();
                for m in &self.v.display.monitors {
                    if !m.can_edit_plan(self.rate_drafts.get(&m.key).unwrap_or(&m.rule)) {
                        continue;
                    }
                    let has_draft = self.rate_drafts.contains_key(&m.key)
                        || (m.rule.plan.mode == 2 && !self.rate_editors.valid_offsets(&m.key, cx));
                    if !has_draft {
                        continue;
                    }
                    match self.validate_rate_monitor(m, cx) {
                        Ok(r) => {
                            rules.insert(m.key.clone(), r);
                        }
                        Err(msg) => {
                            self.note = msg.into();
                            cx.notify();
                            return;
                        }
                    }
                }
                if !rules.is_empty() {
                    self.send(Cmd::Display(crate::refresh::Action::SaveAll(rules)), cx);
                }
            }
            Action::PeripheralDraft(i, mut r) => {
                if let Some(rule) = &mut r
                    && let Some(d) = self.v.peripherals.get(i / 2)
                    && normalize_hidden(
                        &mut rule.plan,
                        d.rule.plan,
                        self.peripheral_editors.valid_offsets(&i, cx),
                    )
                {
                    self.peripheral_editors.clear_key(&i);
                }
                if let Some(slot) = self.peripheral_drafts.get_mut(i) {
                    *slot = r;
                }
                if r.is_none() {
                    self.peripheral_editors.clear_key(&i);
                }
            }
            Action::UndoAllPeripherals => {
                if self.peripherals_dirty(cx) {
                    self.missing_drafts.clear();
                    self.peripheral_drafts.fill(None);
                    self.peripheral_editors.clear();
                    self.note = "已撤销未保存的外设更改".into();
                }
            }
            Action::SaveAllPeripherals => {
                if let Some(msg) = self.peripheral_save_blocker() {
                    self.note = msg.into();
                    cx.notify();
                    return;
                }
                let mut cmds = Vec::new();
                for (i, d) in self.v.peripherals.iter().enumerate() {
                    if !d.configurable() {
                        continue;
                    }
                    let slot = d.slot(i);
                    if !d.can_save_slot(i, slot)
                        || !self.v.adapters.cards.get(i).is_some_and(|c| c.write)
                    {
                        continue;
                    }
                    let draft_index = 2 * i + slot;
                    let has_draft = self
                        .peripheral_drafts
                        .get(draft_index)
                        .copied()
                        .flatten()
                        .is_some()
                        || (d.rule.plan.mode == 2
                            && !self.peripheral_editors.valid_offsets(&draft_index, cx));
                    if !has_draft {
                        continue;
                    }
                    match self.validate_peripheral(i, slot, cx) {
                        Ok(rule) => cmds.push(Cmd::Adapter(
                            self.v.adapters.cards[i].hash.clone(),
                            crate::peripherals::adapters::Action::Control(
                                crate::peripherals::Change::Plan(slot, rule),
                            ),
                        )),
                        Err(msg) => {
                            self.note = msg.into();
                            cx.notify();
                            return;
                        }
                    }
                }
                if !cmds.is_empty() {
                    self.send_batch(cmds, cx);
                }
            }
            Action::Power(a) => self.edit_power(a, cx),
            Action::ActivityFilter(cat) => {
                self.activity_filter = cat;
                self.history_limit = 8;
            }
            Action::CopyAppPlan => {
                let source = self.draft.plans[0];
                self.draft.plans[1] = source;
                self.edits.plans += 1;
                if let Some(editors) = &self.editors {
                    editors.reset_fixed(1, &source, w, cx);
                    editors.reset_offsets(1, &source, w, cx);
                }
                self.note = "已将应用计划复制到 Windows 界面".into();
            }
            Action::ResetCoords => {
                if let Some(coords) = &self.coords {
                    coords.reset(self.v.cfg.manual, w, cx);
                    self.edits.coords += 1;
                }
                self.note = "已还原手动坐标输入".into();
            }
            Action::DismissNote => {}
            Action::Sampling => {
                let mut cfg = self.v.cfg.clone();
                cfg.sampling = !cfg.sampling;
                self.send(Cmd::Save(cfg), cx);
            }
            Action::Transfer(op) => self.transfer(op, cx),
            Action::ToggleAutomation(pause) => {
                self.send(if pause { Cmd::Pause } else { Cmd::Resume }, cx)
            }
            Action::Connect => {
                if crate::host_revision().is_none() {
                    cx.spawn(async move |this, cx| {
                        cx.background_executor()
                            .spawn(async { crate::spawn("--background") })
                            .await;
                        let _ = this.update(cx, |s, cx| {
                            s.send(Cmd::Check, cx);
                            cx.notify();
                        });
                    })
                    .detach();
                } else {
                    self.send(Cmd::Check, cx);
                }
            }
            Action::Cancel => {
                self.confirm = None;
            }
            Action::Erase => self.confirm = Some(Confirm::Clear),
            Action::Update => {
                if self.update_allowed(cx)
                    && let Some(v) = self.v.updates.available()
                {
                    match crate::updates::install::channel() {
                        Ok(kind) => {
                            self.confirm = Some(Confirm::Update(v.to_string(), kind.into()))
                        }
                        Err(e) => self.note = e.to_string(),
                    }
                }
            }
            Action::Accept => match self.confirm.take() {
                Some(Confirm::Update(v, kind)) => {
                    if self.update_allowed(cx) {
                        self.install_update(v, kind, cx)
                    }
                }
                Some(Confirm::Safety(_, cmd)) => self.send(*cmd, cx),
                Some(Confirm::Power(g, revision, _)) => {
                    self.send(Cmd::RestoreChecked(g, revision), cx)
                }
                Some(Confirm::Close) => w.remove_window(),
                Some(Confirm::Exit) => self.send(Cmd::Quit, cx),
                Some(Confirm::Clear) => self.send(Cmd::ClearSamples, cx),
                Some(Confirm::Import(c)) => self.send(Cmd::Import(c), cx),
                None => (),
            },
            Action::Send(Cmd::Quit) if self.dirty(cx) => self.confirm = Some(Confirm::Exit),
            Action::History(limit) => self.history_limit = limit,
            Action::Page(p) => {
                if p == Page::Colors && self.editors.is_none() {
                    self.editors = Some(Box::new(Editors::new(&self.draft, w, cx)));
                } else if p == Page::Location && self.coords.is_none() {
                    self.coords = Some(Coordinates::new(&self.v.cfg, w, cx));
                }
                self.scroll.set_offset(point(px(0.), px(0.)));
                let refresh = p.monitors() && (self.page.group().is_none() || self.page == p);
                self.page = p;
                self.sync_nav_scroll();
                if p == Page::Peripherals && self.connected {
                    self.send(Cmd::RefreshPeripherals, cx)
                } else if p == Page::Brightness && self.rates_tab && self.connected {
                    self.send(Cmd::Display(crate::refresh::Action::Scan), cx)
                } else if p == Page::Overview && self.connected {
                    self.send(Cmd::OpenDashboard, cx)
                } else if refresh && self.connected {
                    self.send(Cmd::ScanPower, cx)
                }
            }
            Action::OpenLink(url) => cx.open_url(url),
            Action::BrowserDownload => {
                if let Some(v) = self.v.updates.available() {
                    match crate::updates::install::channel()
                        .and_then(|kind| crate::updates::install::browser_url(v, kind == "安装版"))
                    {
                        Ok(url) => cx.open_url(&url),
                        Err(_) => cx.open_url(crate::updates::RELEASES),
                    }
                }
            }
            Action::Send(c) => self.send(c, cx),
            Action::Mode(i, m) => {
                self.draft.plans[i].mode = m;
                self.edits.plans += 1;
                let offsets_valid = self
                    .editors
                    .as_ref()
                    .is_none_or(|editor| editor.valid_offsets(i, cx));
                if normalize_hidden(&mut self.draft.plans[i], self.v.cfg.plans[i], offsets_valid)
                    && let Some(editors) = &self.editors
                {
                    editors.reset_fixed(i, &self.draft.plans[i], w, cx);
                    editors.reset_offsets(i, &self.draft.plans[i], w, cx);
                }
            }
            Action::Reset => {
                let plans_dirty = self.draft.plans != self.v.cfg.plans
                    || self.editors.as_ref().is_some_and(|editor| {
                        self.draft
                            .plans
                            .iter()
                            .enumerate()
                            .any(|(i, plan)| plan.mode == 2 && !editor.valid_offsets(i, cx))
                    });
                if !plans_dirty {
                    return;
                }
                self.draft.plans = self.v.cfg.plans;
                self.edits.plans += 1;
                if let Some(editors) = self.editors() {
                    editors.reset_times(&self.draft, w, cx);
                }
                self.note = "已还原到上次保存的计划".into();
            }
            Action::Coords => {
                let Some(coords) = self.coords() else {
                    return;
                };
                match coords.values(cx) {
                    Ok(pos) => {
                        if self.v.cfg.manual != Some(pos) {
                            let mut cfg = self.v.cfg.clone();
                            cfg.manual = Some(pos);
                            self.send(Cmd::Save(cfg), cx)
                        }
                    }
                    Err(err) => self.note = err.into(),
                }
            }
            Action::Geo => {
                use windows::Devices::Geolocation::*;
                // Read-only refreshes can overlap permission requests in either order.
                // A newer request, exclusive operation or disconnect invalidates this one.
                self.revision += 1;
                self.permission_epoch += 1;
                let permission_epoch = self.permission_epoch;
                let coordinates = self.edits.coords;
                let host = self.v.started;
                let manual = self.v.cfg.manual;
                let op = (!crate::sandbox()).then(Geolocator::RequestAccessAsync);
                self.note = "正在请求定位权限…".into();
                cx.spawn(async move |this, cx| {
                    let allowed = match op {
                        Some(Ok(op)) => {
                            op.await.ok().map(|s| s == GeolocationAccessStatus::Allowed)
                        }
                        None if crate::dir().join("mock-permission").exists() => {
                            cx.background_executor().timer(Duration::from_secs(3)).await;
                            Some(true)
                        }
                        _ => None,
                    };
                    let _ = this.update(cx, |s, cx| {
                        if s.permission_epoch != permission_epoch
                            || s.edits.coords != coordinates
                            || s.busy
                            || !s.connected
                            || s.v.started != host
                            || s.v.cfg.manual != manual
                            || s.confirm.is_some()
                        {
                            return;
                        }
                        match allowed {
                            Some(true) => {
                                s.note.clear();
                                s.send(Cmd::Locate, cx)
                            }
                            Some(false) => {
                                s.note = "定位未获授权，请在 Windows 设置中检查权限".into()
                            }
                            None => s.note = "无法请求定位，请手填坐标".into(),
                        }
                        cx.notify()
                    });
                })
                .detach()
            }
            Action::Appearance(value) => {
                let mut c = self.v.cfg.clone();
                c.appearance = value;
                self.send(Cmd::Save(c), cx)
            }
            Action::AutoStart => {
                let mut c = self.v.cfg.clone();
                c.auto = !c.auto;
                self.send(Cmd::Save(c), cx)
            }
            Action::AdapterFolder | Action::AdapterGuide => {
                let guide = matches!(a, Action::AdapterGuide);
                cx.spawn(async move |this, cx| {
                    let result =
                        cx.background_executor()
                            .spawn(async move {
                                crate::peripherals::adapters::open_guide_or_folder(guide)
                            })
                            .await;
                    if let Err(error) = result {
                        let _ = this.update(cx, |panel, cx| {
                            panel.note = error.to_string();
                            cx.notify();
                        });
                    }
                })
                .detach();
            }
            Action::Logs => {
                cx.background_executor()
                    .spawn(async {
                        let _ = std::process::Command::new("explorer.exe")
                            .arg(crate::dir())
                            .spawn();
                    })
                    .detach();
            }
            Action::Apply => {
                let mut cfg = self.v.cfg.clone();
                // A user may leave a conflicting pair behind while switching away
                // from fixed hours. Never persist (or block on) those hidden fields.
                for (i, plan) in self.draft.plans.iter_mut().enumerate() {
                    if plan.mode != 1 && plan.times[0] == plan.times[1] {
                        plan.times = cfg.plans[i].times;
                        if let Some(editors) = &self.editors {
                            editors.reset_fixed(i, plan, w, cx);
                        }
                    }
                }
                cfg.plans = self.draft.plans;
                let valid = cfg.valid()
                    && cfg.plans.iter().enumerate().all(|(i, plan)| {
                        plan.mode != 2
                            || self.editors().is_none_or(|e| e.valid_offsets(i, cx))
                                && !schedule(&ZonedDateTime::now(), *plan, cfg.pos(&self.v.state))
                                    .clash
                    });
                if valid {
                    if cfg.plans != self.v.cfg.plans {
                        self.send(Cmd::Save(cfg), cx)
                    }
                } else {
                    self.note = "请先修正计划中的时间或偏移".into()
                }
            }
        }
        cx.notify()
    }
    fn update_settings(&self, p: Palette, cx: &mut Context<Self>) -> Div {
        let u = &self.v.updates;
        let mut detail = col().gap(px(4.));
        if let Some(tag) = u.available() {
            detail =
                detail.child(p.dot_badge(p.success_soft, p.success, format!("发现新版本 v{tag}")));
        }
        let status = if u.checking {
            "正在检查 GitHub Releases…".to_owned()
        } else if u.failed {
            "检查失败，请检查网络或稍后重试".to_owned()
        } else if u.checked.is_none() {
            "尚未检查更新".to_owned()
        } else if u.available().is_none() {
            format!("已是最新版本 · {}", time(u.checked, true))
        } else {
            format!("上次检查 {}", time(u.checked, true))
        };
        detail = detail.child(
            p.hint(status)
                .when(u.failed && !u.checking, |d| d.text_color(rgb(p.amber))),
        );
        if u.storage_error {
            detail = detail.child(
                p.hint("更新记录未能读取或保存，请检查 updates.json 和目录权限。")
                    .text_color(rgb(p.amber)),
            );
        }
        let mut buttons = row().flex_wrap().gap(px(8.));
        if let Some(tag) = u.available() {
            let retry = self.failed_update.as_deref() == Some(tag);
            if !u.checking {
                buttons = buttons.child(self.primary_btn(
                    if retry {
                        "重新下载"
                    } else {
                        "立即更新"
                    },
                    Action::Update,
                    false,
                    cx,
                ));
            }
            buttons = buttons.child(if retry {
                self.btn("浏览器下载", Action::BrowserDownload, cx)
            } else {
                self.btn("查看新版", Action::OpenLink(crate::updates::RELEASES), cx)
            });
        }
        if !u.checking {
            buttons = buttons.child(self.btn("立即检查", Action::Send(Cmd::CheckUpdate), cx));
        }
        col()
            .gap(px(10.))
            .child(
                row()
                    .justify_between()
                    .gap(px(8.))
                    .child(p.setting_item(
                        '\u{e895}',
                        "自动检查更新",
                        "每天检查 GitHub Releases，确认后下载并重启",
                    ))
                    .child(self.toggle_btn(
                        if u.automatic {
                            "已开启"
                        } else {
                            "已关闭"
                        },
                        Action::Send(Cmd::AutoUpdate(!u.automatic)),
                        u.automatic,
                        cx,
                    )),
            )
            .child(
                p.inset_panel().py(px(9.)).child(
                    row()
                        .justify_between()
                        .flex_wrap()
                        .gap(px(8.))
                        .child(detail)
                        .child(buttons),
                ),
            )
    }
    fn page_index(&self) -> usize {
        Page::ORDER
            .iter()
            .position(|p| *p == self.page)
            .unwrap_or(0)
    }
    fn sync_nav_scroll(&self) {
        if let Some(child_idx) = nav_child_index(self.page_index()) {
            self.nav_scroll.scroll_to_item(child_idx);
        }
    }
    fn focus_current_nav(&self, w: &mut Window, cx: &mut Context<Self>) {
        self.nav_focus[self.page_index()].focus(w, cx);
    }
    fn nav_badge(&self, page: Page, dirty: bool) -> NavBadge {
        if dirty {
            return NavBadge::Draft;
        }
        let v = &self.v;
        match page {
            Page::Settings if v.updates.available().is_some() => NavBadge::Update,
            Page::Colors => {
                if v.errors.iter().any(Option::is_some)
                    || v.conflict.contains(&true)
                    || (v.cfg.pos(&v.state).is_none() && v.cfg.plans.iter().any(|p| p.mode == 2))
                {
                    NavBadge::Alert
                } else if v.state.holds.iter().any(Option::is_some) {
                    NavBadge::Hold
                } else if !v.state.paused
                    && !self.backdrop.high_contrast
                    && v.cfg.plans.iter().any(|p| p.mode != 0)
                {
                    NavBadge::Active
                } else {
                    NavBadge::None
                }
            }
            Page::Peripherals => {
                if v.peripherals.iter().any(|d| d.failed) {
                    NavBadge::Alert
                } else if v
                    .peripherals
                    .iter()
                    .enumerate()
                    .any(|(i, d)| d.plan_ready(i) && d.hold.is_some())
                {
                    NavBadge::Hold
                } else if !v.state.paused
                    && v.peripherals
                        .iter()
                        .enumerate()
                        .any(|(i, d)| d.plan_ready(i))
                {
                    NavBadge::Active
                } else {
                    NavBadge::None
                }
            }
            Page::Diagnostics => {
                if !self.connected
                    || !v.tray
                    || !v.watching
                    || v.sample_error
                    || self.samples.failed
                    || v.storage_error
                    || v.display.monitors.iter().any(|m| !m.fault.is_empty())
                    || v.peripherals.iter().any(|d| d.failed)
                    || v.activity_error
                {
                    NavBadge::Alert
                } else {
                    NavBadge::None
                }
            }
            _ => {
                if let Some(g) = page.group() {
                    if v.power.pending[g]
                        || (v.power.faults[g] && v.cfg.power.enabled[g])
                        || g == 0
                            && (v.display.storage_error
                                || v.display.monitors.iter().any(|m| !m.fault.is_empty()))
                    {
                        NavBadge::Alert
                    } else if v.power.held[g] || g == 0 && v.display.monitors.iter().any(|m| m.held)
                    {
                        NavBadge::Hold
                    } else if !v.state.paused
                        && (v.cfg.power.enabled[g]
                            || g == 0
                                && v.display
                                    .monitors
                                    .iter()
                                    .any(|m| m.rule.plan.mode != 0 && m.fault.is_empty()))
                    {
                        NavBadge::Active
                    } else {
                        NavBadge::None
                    }
                } else {
                    NavBadge::None
                }
            }
        }
    }
    fn alloc_btn_id(&self, a: &Action, style: ButtonStyle, text: &str) -> (&'static str, usize) {
        let base = action_fingerprint(a, style, text);
        let mut counts = self.id_counts.borrow_mut();
        let seq = counts.entry(base).or_insert(0);
        let occurrence = *seq;
        *seq += 1;
        let combined = base.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ u64::from(occurrence);
        ("btn", combined as usize)
    }
    pub(super) fn sticky_footer(
        &self,
        p: Palette,
        pad: f32,
        status: FooterStatus<'_>,
        buttons: Div,
    ) -> Div {
        let full_text = status.text.to_owned();
        let border_col: Hsla = match status.text_tone {
            Some(c) if c == p.danger => {
                rgba((p.danger << 8) | if p.is_dark { 0x50 } else { 0x3a }).into()
            }
            Some(c) if c == p.amber => {
                rgba((p.amber << 8) | if p.is_dark { 0x48 } else { 0x36 }).into()
            }
            _ => rgb(p.stroke).into(),
        };
        let status_view = div()
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(px(8.))
            .child(
                div()
                    .flex_none()
                    .size(px(7.))
                    .rounded_full()
                    .bg(rgb(status.dot_color)),
            )
            .child(
                div()
                    .id((
                        "footer-status",
                        self.page as usize * 2 + usize::from(self.rates_tab),
                    ))
                    .min_w_0()
                    .truncate()
                    .text_size(px(13.))
                    .text_color(rgb(status.text_tone.unwrap_or(p.muted)))
                    .when(status.text_tone.is_some(), |d| {
                        d.font_weight(FontWeight::MEDIUM)
                    })
                    .child(status.text.to_owned())
                    .tooltip(move |w, cx| Tooltip::new(full_text.clone()).build(w, cx)),
            )
            .when(status.show_kbd && !self.compact, |r| {
                r.child(p.kbd_hint("Ctrl+S"))
            });
        div()
            .flex_none()
            .w_full()
            .px(px(pad))
            .py(px(11.))
            .border_t_1()
            .border_color(border_col)
            .bg(p.card_bg())
            .child(
                div()
                    .w_full()
                    .max_w(px(1020.))
                    .mx_auto()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .child(status_view)
                    .child(buttons.flex_none().flex_nowrap()),
            )
    }
    fn nav_btn(
        &self,
        index: Page,
        text: &'static str,
        on: bool,
        badge: NavBadge,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = Palette::for_backdrop(self.dark, self.backdrop);
        let symbol = match index {
            Page::Overview => '\u{e80f}',
            Page::Colors => '\u{e790}',
            Page::Brightness => '\u{e706}',
            Page::Standby => '\u{e708}',
            Page::Power => '\u{e945}',
            Page::Peripherals => '\u{e765}',
            Page::Location => '\u{e707}',
            Page::Diagnostics => '\u{e9d9}',
            Page::Settings => '\u{e713}',
        };
        let bg = p.nav_bg(on);
        let hover_bg = p.nav_hover_bg(on);
        let active_bg = p.nav_active_bg();
        let border = p.nav_border(on);
        let action = Action::Page(index);
        let hotkey = action.clone();
        let order_idx = Page::ORDER.iter().position(|p| *p == index).unwrap_or(0);
        let mut item = div()
            .id(("nav-btn", index as usize))
            .when(test_layout::enabled(), |d| {
                d.child(test_layout::mark(format!("nav-{}", index.title())))
            })
            .focusable()
            .tab_stop(self.confirm.is_none())
            .track_focus(&self.nav_focus[order_idx])
            .flex()
            .flex_none()
            .items_center()
            .justify_start()
            .h(px(36.))
            .w_full()
            .pl(px(if self.compact { 4. } else { 5. }))
            .pr(px(if self.compact { 6. } else { 10. }))
            .gap(px(if self.compact { 6. } else { 10. }))
            .rounded(px(7.))
            .border_1()
            .border_color(border)
            .bg(bg)
            .when(on, |d| d.shadow(p.control_shadow()))
            .cursor_pointer()
            .hover(move |d| d.bg(hover_bg))
            .active(move |d| d.bg(active_bg))
            .when(on, |d| d.font_weight(FontWeight::SEMIBOLD))
            .child(
                div()
                    .flex_none()
                    .w(px(3.))
                    .h(px(16.))
                    .rounded_full()
                    .when(on, |d| d.bg(rgb(p.accent))),
            )
            .child(
                div()
                    .flex_none()
                    .text_color(rgb(if on { p.accent } else { p.muted }))
                    .child(glyph(symbol, 16.)),
            )
            .child(div().flex_1().min_w_0().whitespace_nowrap().child(text));
        item = match badge {
            NavBadge::Draft => item.child(
                div()
                    .flex_none()
                    .size(px(6.5))
                    .rounded_full()
                    .bg(rgb(p.amber)),
            ),
            NavBadge::Alert => item.child(
                div()
                    .flex_none()
                    .size(px(6.5))
                    .rounded_full()
                    .bg(rgb(p.danger)),
            ),
            NavBadge::Hold => item.child(
                div()
                    .flex_none()
                    .size(px(7.))
                    .rounded_full()
                    .border_2()
                    .border_color(rgb(p.amber)),
            ),
            NavBadge::Active => item.child(
                div()
                    .flex_none()
                    .size(px(5.5))
                    .rounded_full()
                    .bg(rgb(p.success))
                    .opacity(0.85),
            ),
            NavBadge::Update => item.child(if self.compact {
                div()
                    .flex_none()
                    .size(px(6.5))
                    .rounded_full()
                    .bg(rgb(p.accent))
            } else {
                div()
                    .flex_none()
                    .px(px(6.))
                    .py(px(1.))
                    .rounded_full()
                    .bg(rgba(p.accent_soft))
                    .text_size(px(10.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(p.accent))
                    .child("新版")
            }),
            NavBadge::None => item,
        };
        let focus_ring = rgb(if p.high_contrast { p.ink } else { p.accent });
        let nav_tip = badge_tooltip(badge).map(|tip| format!("{tip} · Ctrl+{}", order_idx + 1));
        item.focus_visible(move |d| d.border_color(focus_ring))
            .when_some(nav_tip, |d, tip| {
                d.tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
            })
            .on_key_down(cx.listener(move |s, e: &KeyDownEvent, w, cx| {
                match e.keystroke.key.as_str() {
                    "enter" | "space" => {
                        cx.stop_propagation();
                        s.act(hotkey.clone(), w, cx);
                    }
                    "down" | "up" | "home" | "end" => {
                        cx.stop_propagation();
                        let len = Page::ORDER.len();
                        let target = match e.keystroke.key.as_str() {
                            "down" => (order_idx + 1) % len,
                            "up" => (order_idx + len - 1) % len,
                            "home" => 0,
                            _ => len - 1,
                        };
                        let dest = Page::ORDER[target];
                        s.act(Action::Page(dest), w, cx);
                        if s.page == dest {
                            s.nav_focus[target].focus(w, cx);
                            if let Some(child_idx) = nav_child_index(target) {
                                s.nav_scroll.scroll_to_item(child_idx);
                            }
                        }
                    }
                    _ => {}
                }
            }))
            .on_click(cx.listener(move |s, _, w, cx| s.act(action.clone(), w, cx)))
    }
    pub(super) fn btn(
        &self,
        text: &'static str,
        a: Action,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        self.btn_styled(text, a, ButtonStyle::Standard, false, false, cx)
    }
    pub(super) fn btn_disabled(
        &self,
        text: &'static str,
        a: Action,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        self.btn_styled(text, a, ButtonStyle::Standard, false, disabled, cx)
    }
    pub(super) fn named_btn(
        &self,
        text: impl Into<SharedString>,
        a: Action,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        self.btn_styled(text, a, ButtonStyle::Standard, false, false, cx)
    }
    pub(super) fn primary_btn(
        &self,
        text: impl Into<SharedString>,
        a: Action,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        self.btn_styled(text, a, ButtonStyle::Primary, false, disabled, cx)
    }
    pub(super) fn undo_btn(
        &self,
        text: &'static str,
        a: Action,
        dirty: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        self.btn_styled(text, a, ButtonStyle::Standard, false, !dirty, cx)
    }
    pub(super) fn warning_btn(
        &self,
        text: &'static str,
        a: Action,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        self.btn_styled(text, a, ButtonStyle::Warning, false, false, cx)
    }
    pub(super) fn danger_btn(
        &self,
        text: impl Into<SharedString>,
        a: Action,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        self.btn_styled(text, a, ButtonStyle::Danger, false, false, cx)
    }
    pub(super) fn segment_btn(
        &self,
        text: impl Into<SharedString>,
        a: Action,
        selected: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        self.btn_styled(text, a, ButtonStyle::Segment, selected, false, cx)
    }
    pub(super) fn toggle_btn(
        &self,
        text: &'static str,
        a: Action,
        on: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        self.btn_styled(text, a, ButtonStyle::Toggle, on, false, cx)
    }
    pub(super) fn ghost_btn(
        &self,
        text: &'static str,
        a: Action,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        self.btn_styled(text, a, ButtonStyle::Ghost, false, false, cx)
    }
    pub(super) fn btn_styled(
        &self,
        text: impl Into<SharedString>,
        a: Action,
        style: ButtonStyle,
        selected: bool,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = Palette::for_backdrop(self.dark, self.backdrop);
        let text: SharedString = text.into();
        let id = self.alloc_btn_id(&a, style, &text);
        let primary = style == ButtonStyle::Primary && !disabled;
        let disabled_primary = style == ButtonStyle::Primary && disabled;
        let in_modal = matches!(a, Action::Cancel | Action::Accept);
        let blocked = ((self.busy || self.v.verifying_save()) && !in_modal)
            || (duplicate_scan(self.scanning, &a));
        let inactive = blocked || disabled;
        // GPUI accepts exactly one hover refinement per element.
        let hover: Hsla = if blocked {
            match style {
                ButtonStyle::Toggle | ButtonStyle::Ghost => rgba(0x00000000).into(),
                ButtonStyle::Primary if !disabled => rgb(p.accent).into(),
                ButtonStyle::Primary => rgb(p.surface_alt).into(),
                ButtonStyle::Segment if !selected => p.track_bg(),
                _ => rgb(p.control).into(),
            }
        } else if disabled_primary {
            rgb(p.surface_alt).into()
        } else if disabled {
            if style == ButtonStyle::Ghost {
                rgba(0x00000000).into()
            } else {
                rgb(p.control).into()
            }
        } else {
            match style {
                ButtonStyle::Toggle | ButtonStyle::Ghost => p.inset_bg(),
                ButtonStyle::Segment if selected => rgb(p.control).into(),
                ButtonStyle::Segment => p.segment_hover_bg(),
                ButtonStyle::Primary => rgb(p.pressed).into(),
                ButtonStyle::Danger => rgba(p.danger_soft).into(),
                ButtonStyle::Standard | ButtonStyle::Warning => rgb(p.hover).into(),
            }
        };
        let active: Hsla = if blocked {
            hover
        } else if disabled_primary {
            rgb(p.surface_alt).into()
        } else if disabled {
            if style == ButtonStyle::Ghost {
                rgba(0x00000000).into()
            } else {
                rgb(p.control).into()
            }
        } else {
            match style {
                ButtonStyle::Primary => rgb(p.pressed_deep).into(),
                ButtonStyle::Danger => rgba(p.danger_active).into(),
                ButtonStyle::Toggle | ButtonStyle::Ghost => rgb(p.hover).into(),
                ButtonStyle::Standard | ButtonStyle::Warning | ButtonStyle::Segment => {
                    rgb(p.control_active).into()
                }
            }
        };
        let modal_open = self.confirm.is_some();
        let focus_modal_btn = self.confirm.as_ref().is_some_and(|confirm| {
            if modal_accept_default(confirm) {
                matches!(a, Action::Accept)
            } else {
                matches!(a, Action::Cancel)
            }
        });
        let segment_unselected = style == ButtonStyle::Segment && !selected && !inactive;
        let elevated_control = !inactive
            && !p.high_contrast
            && matches!(
                style,
                ButtonStyle::Standard
                    | ButtonStyle::Primary
                    | ButtonStyle::Warning
                    | ButtonStyle::Danger
            );
        let mut control = div()
            .id(id)
            .when(!disabled, |d| {
                d.focusable()
                    .tab_stop(!modal_open || in_modal)
                    .when(modal_open && focus_modal_btn, |d| {
                        d.track_focus(&self.focus)
                    })
            })
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .gap(px(6.))
            .h(px(32.))
            .px(px(12.))
            .rounded(px(6.))
            .border_1()
            .border_color(rgb(p.stroke))
            .bg(rgb(p.control))
            .when(elevated_control, |d| d.shadow(p.control_shadow()))
            .when(!inactive, |d| d.cursor_pointer())
            .when(blocked, |d| d.opacity(0.6).cursor_default())
            .when(disabled && !disabled_primary && !blocked, |d| {
                d.opacity(0.5).cursor_default()
            })
            .hover(move |d| {
                if segment_unselected {
                    d.bg(hover).text_color(rgb(p.ink))
                } else {
                    d.bg(hover)
                }
            })
            .active(move |d| d.bg(active));
        if test_layout::enabled() {
            let name = match &a {
                Action::Mode(i, m) => format!("mode-{i}-{m}"),
                Action::Send(Cmd::Paint(i, b)) => format!("paint-{i}-{b}"),
                Action::Appearance(i) => format!("theme-{i}"),
                Action::Sampling => "sampling".into(),
                Action::Accept => "accept".into(),
                Action::Cancel => "cancel".into(),
                _ => text.to_string(),
            };
            control = control.child(test_layout::mark(name));
        }
        if style == ButtonStyle::Toggle {
            control = control
                .bg(rgba(0x00000000))
                .border_color(rgba(0x00000000))
                .px(px(6.))
                .gap(px(10.))
                .child(
                    div()
                        .text_size(px(13.))
                        .text_color(rgb(if selected { p.ink } else { p.muted }))
                        .child(text),
                )
                .child(switch(selected, p));
        } else {
            match style {
                ButtonStyle::Segment => {
                    let bg: Hsla = if selected {
                        rgb(p.control).into()
                    } else {
                        rgba(0x00000000).into()
                    };
                    control = control
                        .h(px(28.))
                        .px(px(if self.compact { 9. } else { 13. }))
                        .rounded(px(5.))
                        .bg(bg)
                        .border_color(if selected {
                            Hsla::from(rgb(p.stroke))
                        } else {
                            rgba(0x00000000).into()
                        })
                        .when(selected, |d| {
                            d.text_color(rgb(p.accent))
                                .font_weight(FontWeight::SEMIBOLD)
                                .shadow(p.control_shadow())
                        })
                        .when(!selected, |d| d.text_color(rgb(p.muted)));
                }
                ButtonStyle::Ghost => {
                    control = control
                        .bg(rgba(0x00000000))
                        .border_color(rgba(0x00000000))
                        .text_color(rgb(p.muted));
                }
                ButtonStyle::Primary if disabled => {
                    control = control
                        .bg(rgb(p.surface_alt))
                        .border_color(rgb(p.stroke))
                        .text_color(rgb(p.muted))
                        .cursor_default();
                }
                ButtonStyle::Primary => {
                    control = control
                        .bg(rgb(p.accent))
                        .border_color(rgb(p.accent))
                        .text_color(rgb(p.on_accent))
                        .font_weight(FontWeight::MEDIUM);
                }
                ButtonStyle::Danger => {
                    control = control
                        .text_color(rgb(p.danger))
                        .border_color(rgba((p.danger << 8) | if p.is_dark { 0x45 } else { 0x38 }));
                }
                ButtonStyle::Warning => {
                    control = control
                        .bg(rgba(p.amber_soft))
                        .border_color(rgba((p.amber << 8) | if p.is_dark { 0x45 } else { 0x38 }))
                        .text_color(rgb(p.amber))
                        .font_weight(FontWeight::MEDIUM);
                }
                ButtonStyle::Standard | ButtonStyle::Toggle => {}
            }
            if let Some((code, icon_color)) =
                action_icon(&a, self.safety_details, self.shortcuts_open, p)
            {
                let mut g = glyph(code, 14.);
                if let Some(tint) = icon_color
                    && !primary
                {
                    g = g.text_color(rgb(tint));
                }
                control = control.child(g);
            }
            if !text.is_empty() {
                control = control.child(text);
            }
        }
        let focus_ring = rgb(if p.high_contrast || primary {
            p.ink
        } else {
            p.accent
        });
        let hotkey = a.clone();
        control
            .focus_visible(move |d| d.border_color(focus_ring))
            .when(!inactive, |d| {
                d.on_key_down(cx.listener(move |s, e: &KeyDownEvent, w, cx| {
                    if matches!(e.keystroke.key.as_str(), "enter" | "space") {
                        cx.stop_propagation();
                        s.act(hotkey.clone(), w, cx);
                    }
                }))
                .on_click(cx.listener(move |s, _, w, cx| s.act(a.clone(), w, cx)))
            })
    }
}
impl Render for Panel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.id_counts.borrow_mut().clear();
        for (i, reset) in std::mem::take(&mut self.reset_plan_fields)
            .into_iter()
            .enumerate()
        {
            if reset && let Some(e) = &self.editors {
                e.reset_fixed(i, &self.draft.plans[i], window, cx);
                e.reset_offsets(i, &self.draft.plans[i], window, cx);
            }
        }
        self.compact = window.viewport_size().width < px(850.);
        if self.page == Page::Colors && self.editors.is_none() {
            self.editors = Some(Box::new(Editors::new(&self.draft, window, cx)));
        }
        if self.page == Page::Location && self.coords.is_none() {
            self.coords = Some(Coordinates::new(&self.v.cfg, window, cx));
        }
        if let Some(group) = self.page.group() {
            self.energy.tab = group;
            self.energy
                .prepare(&self.draft.power, &self.v.power.screens, window, cx);
        }
        let monitors: Vec<_> = self
            .v
            .display
            .monitors
            .iter()
            .map(|m| (m.key.clone(), m.rule))
            .collect();
        for (key, saved_rule) in monitors {
            let offset_valid = self.rate_editors.valid_offsets(&key, cx);
            if self.rate_drafts.get(&key) == Some(&saved_rule) && offset_valid {
                self.rate_drafts.remove(&key);
            }
            if self.page == Page::Brightness && self.rates_tab {
                let active_rule = self.rate_drafts.get(&key).copied().unwrap_or(saved_rule);
                let key_t = key.clone();
                let key_o = key.clone();
                self.rate_editors.prepare_key(
                    key,
                    active_rule.plan,
                    window,
                    cx,
                    move |panel, j, val| {
                        let base = panel
                            .rate_drafts
                            .get(&key_t)
                            .copied()
                            .or_else(|| {
                                panel
                                    .v
                                    .display
                                    .monitors
                                    .iter()
                                    .find(|mon| mon.key == key_t)
                                    .map(|mon| mon.rule)
                            })
                            .unwrap_or(saved_rule);
                        let mut updated = base;
                        updated.plan.times[j] = val;
                        panel.rate_drafts.insert(key_t.clone(), updated);
                    },
                    move |panel, j, val| {
                        let base = panel
                            .rate_drafts
                            .get(&key_o)
                            .copied()
                            .or_else(|| {
                                panel
                                    .v
                                    .display
                                    .monitors
                                    .iter()
                                    .find(|mon| mon.key == key_o)
                                    .map(|mon| mon.rule)
                            })
                            .unwrap_or(saved_rule);
                        let mut updated = base;
                        if let Some(n) = val {
                            updated.plan.offsets[j] = n;
                        }
                        panel.rate_drafts.insert(key_o.clone(), updated);
                    },
                );
            }
        }
        self.sync_peripheral_keys();

        let peripherals: Vec<_> = self
            .v
            .peripherals
            .iter()
            .enumerate()
            .filter_map(|(i, d)| {
                let draft_index = 2 * i + d.slot(i);
                (draft_index < self.peripheral_drafts.len()).then_some((
                    i,
                    draft_index,
                    d.rule,
                    d.configurable(),
                ))
            })
            .collect();
        for (i, draft_index, saved_rule, configurable) in peripherals {
            let offset_valid = self.peripheral_editors.valid_offsets(&draft_index, cx);
            if self.peripheral_drafts[draft_index] == Some(saved_rule) && offset_valid {
                self.peripheral_drafts[draft_index] = None;
            }
            if self.page == Page::Peripherals && configurable {
                let active_rule = self.peripheral_drafts[draft_index].unwrap_or(saved_rule);
                self.peripheral_editors.prepare_key(
                    draft_index,
                    active_rule.plan,
                    window,
                    cx,
                    move |panel, j, val| {
                        let Some(device) = panel.v.peripherals.get(i) else {
                            return;
                        };
                        let Some(slot) = panel.peripheral_drafts.get_mut(draft_index) else {
                            return;
                        };
                        let mut updated = slot.unwrap_or(device.rule);
                        updated.plan.times[j] = val;
                        *slot = Some(updated);
                    },
                    move |panel, j, val| {
                        let Some(device) = panel.v.peripherals.get(i) else {
                            return;
                        };
                        let Some(slot) = panel.peripheral_drafts.get_mut(draft_index) else {
                            return;
                        };
                        let mut updated = slot.unwrap_or(device.rule);
                        if let Some(n) = val {
                            updated.plan.offsets[j] = n;
                        }
                        *slot = Some(updated);
                    },
                );
            }
        }
        let v = &self.v;
        let cfg = &v.cfg;
        let now = ZonedDateTime::now();
        let dark = cfg.appearance == 2 || cfg.appearance == 0 && !v.actual[0];
        let high = self.backdrop.high_contrast;
        if self.dark != dark || self.high_contrast != high {
            sync_theme(dark, self.backdrop, cx);
            if self.dark != dark {
                crate::shell::sync_titlebar(window, dark);
            }
            self.dark = dark;
            self.high_contrast = high;
        }
        // Cached from window settings notifications and host refreshes so
        // ordinary frames do not reopen registry keys or query Win32 SPI.
        let mica = self.backdrop.mica;
        if self.mica != mica {
            self.mica = mica;
            window.set_background_appearance(if mica {
                WindowBackgroundAppearance::MicaBackdrop
            } else {
                WindowBackgroundAppearance::Opaque
            });
            crate::shell::apply_mica(window, mica);
        }
        let p = Palette::for_backdrop(self.dark, self.backdrop);
        let pad = if self.compact { 16. } else { 28. };
        let has_confirm = self.confirm.is_some();
        if has_confirm {
            if !self.confirm_shown {
                // A modal unmounts the clock popup. Its retained column handles
                // outlive the popup, so remember the trigger instead.
                self.return_focus = self
                    .editors
                    .iter()
                    .flat_map(|e| &e.clocks)
                    .chain(self.energy.clocks.values())
                    .chain(self.rate_editors.clocks.values())
                    .chain(self.peripheral_editors.clocks.values())
                    .find_map(|clock| clock.focused_trigger(window, cx))
                    .or_else(|| window.focused(cx).map(|f| f.downgrade()));
                self.confirm_scroll.set_offset(point(px(0.), px(0.)));
            }
            if !self.confirm_shown
                || (!self.focus.is_focused(window) && window.focused(cx).is_none())
            {
                self.focus.focus(window, cx)
            }
        } else if self.confirm_shown {
            // Disabled controls can be absent from the modal frame's focus tree.
            // Check the restored page after its controls have been painted.
            let previous = self.return_focus.take();
            let fallback = self.nav_focus[self.page_index()].clone();
            window.defer(cx, move |window, cx| {
                previous
                    .and_then(|f| f.upgrade())
                    .filter(|f| f.is_rendered(window))
                    .unwrap_or(fallback)
                    .focus(window, cx);
            });
        }
        self.confirm_shown = has_confirm;
        let (family, weight) = wordmark_font();
        let brand_label = col().gap(px(0.)).child(
            div()
                .font_family(family)
                .font_weight(weight)
                .text_size(px(if self.compact { 16. } else { 19. }))
                .child("LumenArc"),
        );
        let brand_label = if self.compact {
            brand_label
        } else {
            brand_label.child(
                div()
                    .text_size(px(11.))
                    .text_color(rgb(p.muted))
                    .child("晨昏线"),
            )
        };
        let mut sidebar_links = div()
            .id("sidebar-links")
            .flex()
            .flex_col()
            .gap(px(4.))
            .flex_1()
            .min_h_0()
            .track_scroll(&self.nav_scroll)
            .overflow_y_scroll();
        let plans_dirty = self.draft.plans != self.v.cfg.plans
            || self.editors.as_ref().is_some_and(|editor| {
                self.draft
                    .plans
                    .iter()
                    .enumerate()
                    .any(|(i, plan)| plan.mode == 2 && !editor.valid_offsets(i, cx))
            });

        let coords_dirty = self
            .coords
            .as_ref()
            .is_some_and(|coords| coords.dirty(self.v.cfg.manual, cx));
        let mut settings_badge = NavBadge::None;
        for i in Page::ORDER {
            let name = i.title();
            let dirty = match i {
                Page::Brightness => self.power_dirty(0, cx) || self.refresh_dirty(cx),
                Page::Peripherals => self.peripherals_dirty(cx),
                Page::Colors => plans_dirty,
                Page::Location => coords_dirty,
                _ => i.group().is_some_and(|g| self.power_dirty(g, cx)),
            };
            let badge = self.nav_badge(i, dirty);
            if i == Page::Settings {
                settings_badge = badge;
                continue;
            }
            if i == Page::Colors {
                sidebar_links = sidebar_links.child(if self.compact {
                    div().flex_none().h(px(1.)).mx(px(8.)).bg(rgb(p.stroke))
                } else {
                    p.section_label("自动化")
                });
            } else if i == Page::Location {
                sidebar_links = sidebar_links.child(if self.compact {
                    div().flex_none().h(px(1.)).mx(px(8.)).bg(rgb(p.stroke))
                } else {
                    p.section_label("系统")
                });
            }
            sidebar_links = sidebar_links.child(self.nav_btn(i, name, self.page == i, badge, cx));
        }
        let paused = v.state.paused;
        let pause_btn = if paused {
            self.warning_btn("恢复自动化", Action::ToggleAutomation(false), cx)
        } else {
            self.btn("暂停自动化", Action::ToggleAutomation(true), cx)
        };
        let nav_footer = col()
            .flex_none()
            .gap(px(4.))
            .child(pause_btn)
            .when(
                !paused
                    && (v.state.holds.iter().any(Option::is_some)
                        || v.power.held.contains(&true)
                        || v.display.monitors.iter().any(|m| m.held)
                        || v.peripherals
                            .iter()
                            .enumerate()
                            .any(|(i, d)| d.plan_ready(i) && d.hold.is_some())),
                |n| {
                    n.child(
                        self.btn("恢复全部计划", Action::Send(Cmd::Resume), cx)
                            .tooltip(|w, cx| {
                                Tooltip::new("清除所有模块的临时手动保持，立即按计划运行")
                                    .build(w, cx)
                            }),
                    )
                },
            )
            .child(div().w_full().h(px(1.)).my(px(4.)).bg(rgb(p.stroke)))
            .child(self.nav_btn(
                Page::Settings,
                Page::Settings.title(),
                self.page == Page::Settings,
                settings_badge,
                cx,
            ));
        let nav = col()
            .id("sidebar")
            .w(px(if self.compact { 142. } else { 188. }))
            .h_full()
            .flex_none()
            .p(px(10.))
            .pt(px(20.))
            .pb(px(12.))
            .gap(px(4.))
            .child(
                row()
                    .flex_none()
                    .px(px(if self.compact { 4. } else { 10. }))
                    .mb(px(14.))
                    .gap(px(if self.compact { 7. } else { 10. }))
                    .child(brand(if self.compact { 22. } else { 28. }))
                    .child(brand_label),
            )
            .child(sidebar_links.vertical_scrollbar(&self.nav_scroll))
            .child(nav_footer);
        let pending_power = v.power.pending.iter().position(|&pending| pending);
        let issue = issue_destination(v, self.samples.failed);
        let (state, tone) = if self.loading && !self.connected {
            ("正在读取…", StatusTone::Warn)
        } else if !self.connected {
            ("后台未连接", StatusTone::Error)
        } else if pending_power.is_some() {
            ("原始设置待恢复", StatusTone::Warn)
        } else if issue.is_some() {
            ("需要检查", StatusTone::Warn)
        } else {
            automation_status(v.state.paused, high)
        };
        let mut header_status = row().gap(px(8.));
        if self.busy || v.verifying_save() {
            header_status = header_status.child(p.muted_badge("处理中…"));
        } else if self.scanning.is_some() {
            header_status = header_status.child(p.muted_badge("刷新中…"));
        }
        let status_pill = p.status(state, tone);
        let status_action = header_status_action(
            self.connected,
            self.loading,
            pending_power,
            issue,
            v.state.paused,
        );
        if let Some((action, tip)) = status_action {
            let (hover_bg, fg) = match tone {
                StatusTone::Ok => (rgba(p.success_soft), p.success),
                StatusTone::Warn => (rgba(p.amber_soft), p.amber),
                StatusTone::Error => (rgba(p.danger_soft), p.danger),
            };
            let blocked = self.busy || v.verifying_save();
            let focus_ring = rgb(if p.high_contrast { p.ink } else { fg });
            let key_action = action.clone();
            header_status = header_status.child(
                status_pill
                    .id("header-status-pill")
                    .when(test_layout::enabled(), |d| {
                        d.child(test_layout::mark("status"))
                    })
                    .when(!blocked, |d| {
                        d.focusable()
                            .tab_stop(self.confirm.is_none())
                            .cursor_pointer()
                            .hover(move |d| d.bg(hover_bg).opacity(0.9))
                            .focus_visible(move |d| d.border_color(focus_ring))
                    })
                    .when(blocked, |d| d.opacity(0.6).cursor_default())
                    .tooltip(move |w, cx| Tooltip::new(tip).build(w, cx))
                    .child(div().text_color(rgb(fg)).child(glyph('\u{e76c}', 10.)))
                    .when(!blocked, |d| {
                        d.on_key_down(cx.listener(move |s, e: &KeyDownEvent, w, cx| {
                            if matches!(e.keystroke.key.as_str(), "enter" | "space") {
                                cx.stop_propagation();
                                s.act(key_action.clone(), w, cx);
                            }
                        }))
                        .on_click(cx.listener(move |s, _, w, cx| s.act(action.clone(), w, cx)))
                    }),
            );
        } else {
            header_status = header_status.child(status_pill);
        }
        let mut body = col()
            .w_full()
            .max_w(px(1020.))
            .mx_auto()
            .px(px(pad))
            .pt(px(20.))
            .pb(px(20.))
            .gap(px(12.))
            .child(
                row()
                    .justify_between()
                    .mb(px(2.))
                    .child(
                        div()
                            .text_size(px(26.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(self.page.title()),
                    )
                    .child(header_status),
            );
        if !self.connected && !self.loading {
            body = body.child(
                p.card()
                    .border_color(rgba((p.danger << 8) | if p.is_dark { 0x44 } else { 0x35 }))
                    .child(
                        row()
                            .justify_between()
                            .child(
                                div()
                                    .flex()
                                    .flex_1()
                                    .min_w_0()
                                    .items_center()
                                    .gap(px(10.))
                                    .child(p.icon_badge('\u{e7ba}', p.danger_soft, p.danger))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .child("无法连接后台，当前显示上次读取的状态。"),
                                    ),
                            )
                            .child(self.primary_btn("重新连接", Action::Connect, false, cx)),
                    ),
            );
        }
        for (g, pending) in v.power.pending.iter().enumerate() {
            if *pending {
                let mut alert = p.banner(
                    StatusTone::Warn,
                    '\u{e7ba}',
                    format!(
                        "「{}」原始设置尚未恢复完成，请重新检测并重试恢复。",
                        crate::power::GROUPS[g]
                    ),
                );
                if self.page != Page::DEVICES[g] || (g == 0 && self.rates_tab) {
                    alert = alert.child(self.btn("前往处理", power_destination(g), cx));
                }
                body = body.child(alert);
            }
        }
        if v.storage_error {
            body = body.child(p.banner(
                StatusTone::Warn,
                '\u{e7ba}',
                "文件读写异常，请检查数据目录权限。",
            ));
        }
        for (i, error) in v.errors.iter().enumerate() {
            if let Some(error) = error
                && self.page == Page::Colors
            {
                body = body.child(
                    p.banner(StatusTone::Error, '\u{e783}', error.clone())
                        .child(self.btn("重试", Action::Send(Cmd::Retry(i)), cx)),
                )
            }
        }
        let pos = cfg.pos(&v.state);
        let mut invalid_plan = false;
        let mut power_solar_clash = false;
        if self.page == Page::Overview {
            let sc = self.previews.get(
                &now,
                Plan {
                    mode: 2,
                    ..Default::default()
                },
                pos,
            );
            let mut date_row = row().gap(px(8.)).child(
                p.hint(now.strftime("%Y 年 %-m 月 %-d 日").to_string())
                    .font_features(tabular_nums()),
            );
            if let Some(is_day) = sc.current {
                date_row = date_row.child(if is_day {
                    p.badge(p.amber_soft, p.amber, "白昼时段")
                } else {
                    p.badge(p.night_soft, p.night, "夜间时段")
                });
            }
            let mut time_row = div()
                .flex()
                .items_baseline()
                .flex_wrap()
                .gap(px(10.))
                .child(
                    div()
                        .font_family("Segoe UI")
                        .font_features(tabular_nums())
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(32.))
                        .line_height(px(36.))
                        .child(now.strftime("%H:%M").to_string()),
                );
            if sc.current.is_some()
                && let Some(left) = countdown(sc.next, now.timestamp().as_second())
            {
                let countdown_view = row()
                    .gap(px(4.))
                    .child(
                        div()
                            .text_color(rgb(p.accent))
                            .child(glyph('\u{e823}', 12.)),
                    )
                    .child(p.hint(left).font_features(tabular_nums()));
                if self.compact {
                    time_row = time_row.child(countdown_view);
                } else {
                    date_row = date_row.child(countdown_view);
                }
            }
            if !self.compact
                && let Some(span) = daylight_duration(&sc)
            {
                time_row = time_row.child(p.soft_pill(span));
            }
            let clock = col().gap(px(4.)).child(date_row).child(time_row);
            let mut header = row().justify_between().child(clock);
            if pos.is_some() {
                let next_is_sunrise = sc.next.map(|(_, to_light)| to_light);
                let mut times = row().gap(px(if self.compact { 8. } else { 12. }));
                for (j, (code, label, bg, tint)) in [
                    ('\u{e706}', "日出", p.amber_soft, p.amber),
                    ('\u{e708}', "日落", p.night_soft, p.night),
                ]
                .into_iter()
                .enumerate()
                {
                    let upcoming = next_is_sunrise == Some(j == 0);
                    let border_col: Hsla = if upcoming {
                        rgba((tint << 8) | if p.is_dark { 0x62 } else { 0x4a }).into()
                    } else {
                        p.inset_border()
                    };
                    let tile_bg: Hsla = if upcoming && !p.high_contrast {
                        rgba((tint << 8) | if p.is_dark { 0x16 } else { 0x0e }).into()
                    } else {
                        p.inset_bg()
                    };
                    times = times.child(
                        row()
                            .min_w(px(if self.compact { 108. } else { 132. }))
                            .px(px(if self.compact { 10. } else { 12. }))
                            .py(px(8.))
                            .gap(px(9.))
                            .rounded(px(8.))
                            .bg(tile_bg)
                            .border_1()
                            .border_color(border_col)
                            .child(p.icon_badge(code, bg, tint))
                            .child(
                                col()
                                    .gap(px(0.))
                                    .child(
                                        row()
                                            .gap(px(5.))
                                            .child(
                                                div()
                                                    .text_size(px(11.5))
                                                    .text_color(rgb(p.muted))
                                                    .child(label),
                                            )
                                            .when(upcoming && !self.compact, |r| {
                                                r.child(
                                                    div()
                                                        .px(px(5.))
                                                        .py(px(0.5))
                                                        .rounded_full()
                                                        .bg(rgba(bg))
                                                        .text_size(px(10.))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(rgb(tint))
                                                        .child("下一次"),
                                                )
                                            }),
                                    )
                                    .child(
                                        div()
                                            .font_family("Segoe UI")
                                            .font_features(tabular_nums())
                                            .text_size(px(18.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(time(sc.today[j], false)),
                                    ),
                            ),
                    );
                }
                header = header.child(times)
            } else {
                header = header.child(
                    row()
                        .gap(px(10.))
                        .px(px(12.))
                        .py(px(8.))
                        .rounded(px(8.))
                        .bg(p.inset_bg())
                        .border_1()
                        .border_color(p.inset_border())
                        .child(p.hint("设置位置后显示今日日出和日落"))
                        .child(self.btn("设置位置", Action::Page(Page::Location), cx)),
                )
            }
            body = body
                .child(
                    p.card()
                        .gap(px(8.))
                        .child(header)
                        .when(pos.is_some(), |c| c.child(daylight(&sc, &now, p))),
                )
                .child(self.power_overview(p, cx))
                .child(self.activity_card(p, cx));
        } else if self.page == Page::Peripherals {
            body = body.child(self.peripheral_page(p, cx));
        } else if self.page == Page::Colors {
            let all_light = (0..2).all(|i| v.color_reading(i) == Some(true));
            let all_dark = (0..2).all(|i| v.color_reading(i) == Some(false));
            body = body.child(
                row()
                    .min_h(px(34.))
                    .justify_between()
                    .gap(px(8.))
                    .child(p.hint("分别安排应用与 Windows 界面浅深色"))
                    .child(
                        row()
                            .gap(px(6.))
                            .child(
                                self.btn("全部浅色", Action::Send(Cmd::Paint(2, true)), cx)
                                    .h(px(28.))
                                    .px(px(10.))
                                    .text_size(px(12.5))
                                    .tooltip(|w, cx| {
                                        Tooltip::new("立即将应用与 Windows 界面均切换为浅色")
                                            .build(w, cx)
                                    })
                                    .when(all_light, |b| {
                                        b.bg(rgba(p.amber_soft))
                                            .border_color(rgb(p.amber))
                                            .text_color(rgb(p.amber))
                                            .font_weight(FontWeight::SEMIBOLD)
                                    }),
                            )
                            .child(
                                self.btn("全部深色", Action::Send(Cmd::Paint(2, false)), cx)
                                    .h(px(28.))
                                    .px(px(10.))
                                    .text_size(px(12.5))
                                    .tooltip(|w, cx| {
                                        Tooltip::new("立即将应用与 Windows 界面均切换为深色")
                                            .build(w, cx)
                                    })
                                    .when(all_dark, |b| {
                                        b.bg(rgba(p.night_soft))
                                            .border_color(rgb(p.night))
                                            .text_color(rgb(p.night))
                                            .font_weight(FontWeight::SEMIBOLD)
                                    }),
                            ),
                    ),
            );
            for i in 0..2 {
                let plan = self.draft.plans[i];
                let sc = self.previews.get(&now, plan, pos);
                let offset_error =
                    plan.mode == 2 && self.editors().is_some_and(|e| !e.valid_offsets(i, cx));
                let invalid =
                    plan.mode == 1 && plan.times[0] == plan.times[1] || sc.clash || offset_error;
                invalid_plan |= invalid;
                let mut detail = if plan.mode == 1 && plan.times[0] == plan.times[1] {
                    "浅色和深色时刻必须不同".into()
                } else if offset_error {
                    "偏移须为 −120 到 120 之间的整数".into()
                } else if sc.clash {
                    "偏移使事件重叠或逆序，请调整".into()
                } else if plan.mode == 0 {
                    "手动控制".into()
                } else if pos.is_none() && plan.mode == 2 {
                    "缺少位置，日出日落计划已暂停".into()
                } else if let Some((t, b)) = sc.next {
                    format!("下次 {} 切换为{}", time(Some(t), true), color(b))
                } else {
                    "暂无切换".into()
                };
                let held = v.state.holds[i].filter(|_| !invalid && plan == cfg.plans[i]);
                if let Some((_, t)) = held {
                    detail = format!("临时覆盖至 {}", time(Some(t), true))
                }
                let (icon, name) = [('\u{e71d}', "应用"), ('\u{e7f4}', "Windows 界面")][i];
                let mut modes = p.group();
                for (j, label) in MODES.iter().enumerate() {
                    modes = modes.child(self.segment_btn(
                        *label,
                        Action::Mode(i, j as u8),
                        plan.mode == j as u8,
                        cx,
                    ));
                }
                let card_dirty = self.draft.plans[i] != cfg.plans[i] || offset_error;
                let can_copy = i == 1 && self.draft.plans[1] != self.draft.plans[0];
                let mut card = p.card().gap(px(10.)).child(
                    section_header()
                        .child(
                            row()
                                .gap(px(8.))
                                .child(p.heading_tinted(icon, name, p.accent_soft, p.accent))
                                .when(v.color_reading(i).is_none(), |r| {
                                    r.child(p.badge(p.danger_soft, p.danger, "读取失败"))
                                })
                                .when(card_dirty, |r| {
                                    r.child(p.badge(p.amber_soft, p.amber, "未保存"))
                                })
                                .when(can_copy, |r| {
                                    r.child(
                                        self.btn("同应用计划", Action::CopyAppPlan, cx)
                                            .h(px(26.))
                                            .px(px(8.))
                                            .text_size(px(12.))
                                            .tooltip(|w, cx| {
                                                Tooltip::new("复制上方应用的切换模式与时间配置")
                                                    .build(w, cx)
                                            }),
                                    )
                                }),
                        )
                        .child(modes),
                );
                let missing_pos = !invalid && pos.is_none() && plan.mode == 2;
                let description = if held.is_some() {
                    p.badge(p.amber_soft, p.amber, detail)
                } else {
                    let (desc_icon, desc_tint) = if invalid {
                        ('\u{e783}', p.danger)
                    } else if missing_pos {
                        ('\u{e7ba}', p.amber)
                    } else if plan.mode == 0 {
                        ('\u{e70f}', p.muted)
                    } else {
                        ('\u{e823}', p.accent)
                    };
                    row()
                        .gap(px(6.))
                        .child(
                            div()
                                .text_color(rgb(desc_tint))
                                .child(glyph(desc_icon, 13.)),
                        )
                        .child(
                            p.hint(detail)
                                .font_features(tabular_nums())
                                .when(invalid, |d| d.text_color(rgb(p.danger)))
                                .when(missing_pos, |d| d.text_color(rgb(p.amber))),
                        )
                };
                if plan.mode != 0 {
                    let mut panel_box = p.inset_panel().gap(px(9.));
                    for j in 0..2 {
                        if j > 0 {
                            panel_box = panel_box.child(p.rule());
                        }
                        let fixed = plan.mode == 1;
                        let label = if fixed {
                            format!("切换为{}", color(j == 0))
                        } else {
                            ["日出偏移", "日落偏移"][j].into()
                        };
                        let (sym, tint) = if j == 0 {
                            ('\u{e706}', p.amber)
                        } else {
                            ('\u{e708}', p.night)
                        };
                        let mut left = row()
                            .gap(px(8.))
                            .child(div().text_color(rgb(tint)).child(glyph(sym, 15.)))
                            .child(
                                div()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_size(px(13.5))
                                    .child(label),
                            );
                        let index = i * 2 + j;
                        let form_disabled = self.busy || has_confirm;
                        let controls = if fixed {
                            self.editors()
                                .map_or_else(div, |e| e.time(index, invalid, p, form_disabled, cx))
                        } else {
                            let preview = format!(
                                "今日 {}",
                                if invalid {
                                    "—".into()
                                } else {
                                    time(sc.today[j], false)
                                }
                            );
                            let preview_badge = if invalid {
                                p.muted_badge(preview)
                            } else if j == 0 {
                                p.badge(p.amber_soft, p.amber, preview)
                            } else {
                                p.badge(p.night_soft, p.night, preview)
                            };
                            left = left.child(preview_badge);
                            row()
                                .gap(px(8.))
                                .child(self.editors().map_or_else(div, |e| {
                                    e.offset(index, !e.offset_valid(index, cx), p, form_disabled)
                                }))
                                .child(p.hint("分钟"))
                        };
                        panel_box =
                            panel_box.child(row().justify_between().child(left).child(controls));
                    }
                    if plan.mode == 1 || pos.is_some() {
                        panel_box = panel_box
                            .child(p.rule())
                            .child(schedule_strip(&sc, &now, invalid, "浅色", "深色", p));
                    }
                    if plan.mode == 2 && pos.is_some() && !invalid {
                        panel_box = panel_box.child(
                            p.hint("正数延后，负数提前 · 范围 −120 至 120 分钟")
                                .text_size(px(12.)),
                        );
                    }
                    if plan.mode == 2 && pos.is_none() {
                        panel_box = panel_box.child(p.rule()).child(
                            row()
                                .justify_between()
                                .child(
                                    p.hint("尚未设置位置，配置坐标后自动按日出日落切换")
                                        .text_color(rgb(p.amber)),
                                )
                                .child(self.btn("设置位置", Action::Page(Page::Location), cx)),
                        );
                    }
                    card = card.child(panel_box);
                } else {
                    card = card.child(p.rule());
                }
                {
                    let actual = v.color_reading(i);
                    let picker = p
                        .group()
                        .child(self.segment_btn(
                            "浅色",
                            Action::Send(Cmd::Paint(i, true)),
                            actual == Some(true),
                            cx,
                        ))
                        .child(self.segment_btn(
                            "深色",
                            Action::Send(Cmd::Paint(i, false)),
                            actual == Some(false),
                            cx,
                        ));
                    let mut controls = row()
                        .gap(px(8.))
                        .when(!self.compact, |r| {
                            r.child(p.hint("当前").text_size(px(12.)))
                        })
                        .child(picker);
                    if held.is_some() {
                        controls =
                            controls.child(self.btn("恢复此项", Action::Send(Cmd::Restore(i)), cx))
                    }
                    card = card.child(
                        row()
                            .flex_wrap()
                            .gap(px(8.))
                            .justify_between()
                            .child(description)
                            .child(controls),
                    );
                }
                body = body.child(card)
            }
        } else if self.page.group().is_some() {
            if self.page == Page::Brightness && self.rates_tab {
                body = self.refresh_page(body, p, cx);
            } else {
                let plan = self.draft.power.plans[self.energy.tab()];
                let solar_preview =
                    (plan.mode == 2 && pos.is_some()).then(|| self.previews.get(&now, plan, pos));
                power_solar_clash = self.draft.power.enabled[self.energy.tab()]
                    && solar_preview.as_ref().is_some_and(|s| s.clash);
                body = self.power_page(body, solar_preview, p, cx);
            }
        } else if self.page == Page::Location {
            let status = if cfg.manual.is_some() {
                "已使用手动位置"
            } else if v.state.status.is_empty() {
                "尚未请求权限"
            } else {
                &v.state.status
            };
            let source_badge = if cfg.manual.is_some() {
                p.badge(p.accent_soft, p.accent, "手动坐标")
            } else if !v.state.geo && v.state.cache.is_some() {
                p.badge(p.amber_soft, p.amber, "仅使用定位缓存")
            } else if v.state.cache.is_some() {
                p.badge(p.success_soft, p.success, "Windows 定位")
            } else {
                p.muted_badge("未设置")
            };
            let coords_display = if let Some(x) = pos {
                let current_solar = self.previews.get(
                    &now,
                    Plan {
                        mode: 2,
                        ..Default::default()
                    },
                    Some(x),
                );
                let lat_label = if x[0] > 0. {
                    "纬度 · 北纬"
                } else if x[0] < 0. {
                    "纬度 · 南纬"
                } else {
                    "纬度"
                };
                let lon_label = if x[1] > 0. {
                    "经度 · 东经"
                } else if x[1] < 0. {
                    "经度 · 西经"
                } else {
                    "经度"
                };
                let mut tiles = row()
                    .gap(px(10.))
                    .child(p.stat_tile(lat_label, format!("{}°", x[0])))
                    .child(p.stat_tile(lon_label, format!("{}°", x[1])))
                    .child(p.tinted_stat_tile(
                        '\u{e706}',
                        p.amber,
                        "今日日出",
                        time(current_solar.today[0], false),
                    ))
                    .child(p.tinted_stat_tile(
                        '\u{e708}',
                        p.night,
                        "今日日落",
                        time(current_solar.today[1], false),
                    ));
                if !self.compact
                    && let Some(span) = daylight_duration(&current_solar)
                {
                    tiles = tiles.child(p.tinted_stat_tile(
                        '\u{e823}',
                        p.accent,
                        "白昼时长",
                        span.strip_prefix("昼长 ").unwrap_or(&span).to_owned(),
                    ));
                }
                tiles
            } else {
                row()
                    .px(px(12.))
                    .py(px(10.))
                    .rounded(px(7.))
                    .bg(p.inset_bg())
                    .border_1()
                    .border_color(p.inset_border())
                    .child(p.hint("暂无位置 · 请使用 Windows 定位或在下方手动输入坐标"))
            };
            let status_meta = if let Some((_, at)) = v.state.cache {
                format!("{status} · 上次定位 {}", time(Some(at), true))
            } else {
                status.to_string()
            };
            body = body.child(
                p.card()
                    .child(
                        section_header()
                            .child(p.heading_tinted(
                                '\u{e707}',
                                "当前位置",
                                p.accent_soft,
                                p.accent,
                            ))
                            .child(source_badge),
                    )
                    .child(coords_display)
                    .child(p.rule())
                    .child(
                        row()
                            .justify_between()
                            .gap(px(8.))
                            .child(p.hint(status_meta))
                            .child(
                                row()
                                    .gap(px(8.))
                                    .child(self.btn("使用 Windows 定位", Action::Geo, cx))
                                    .child(self.btn("清除缓存", Action::Send(Cmd::Clear), cx)),
                            ),
                    ),
            );
            let (fields, values) = match self.coords() {
                Some(coords) => (
                    coords.coordinates(p, self.busy || has_confirm, cx),
                    coords.values(cx),
                ),
                None => (div(), Err("坐标输入框正在初始化")),
            };
            let apply = self
                .primary_btn(
                    "使用手动坐标",
                    Action::Coords,
                    !(values.is_ok() && coords_dirty),
                    cx,
                )
                .when(values.is_err(), |button| button.cursor_not_allowed());
            let mut left_actions = row().gap(px(8.)).child(apply);
            if coords_dirty {
                left_actions = left_actions.child(self.btn("还原", Action::ResetCoords, cx));
                if values.is_ok() && !self.compact {
                    left_actions = left_actions.child(p.kbd_hint("Ctrl+S"));
                }
            }
            let mut actions = row().justify_between().child(left_actions);
            if (coords_dirty || pos.is_none())
                && let Ok(location) = values
            {
                let solar = self.previews.get(
                    &now,
                    Plan {
                        mode: 2,
                        ..Default::default()
                    },
                    Some(location),
                );
                let mut preview = row()
                    .gap(px(8.))
                    .px(px(10.))
                    .py(px(5.))
                    .rounded(px(7.))
                    .bg(p.inset_bg())
                    .border_1()
                    .border_color(p.inset_border())
                    .child(p.hint("预览"))
                    .child(div().text_color(rgb(p.amber)).child(glyph('\u{e706}', 14.)))
                    .child(
                        div()
                            .font_family("Segoe UI")
                            .font_features(tabular_nums())
                            .text_size(px(13.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(time(solar.today[0], false)),
                    )
                    .child(div().text_color(rgb(p.night)).child(glyph('\u{e708}', 14.)))
                    .child(
                        div()
                            .font_family("Segoe UI")
                            .font_features(tabular_nums())
                            .text_size(px(13.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(time(solar.today[1], false)),
                    );
                if !self.compact
                    && let Some(span) = daylight_duration(&solar)
                {
                    preview = preview.child(p.soft_pill(span));
                }
                actions = actions.child(preview);
            }
            body = body
                .child(
                    p.card()
                        .gap(px(10.))
                        .child(
                            section_header()
                                .child(p.heading_tinted(
                                    '\u{e70f}',
                                    "手动坐标",
                                    p.accent_soft,
                                    p.accent,
                                ))
                                .when(coords_dirty, |r| {
                                    r.child(p.badge(p.amber_soft, p.amber, "未保存"))
                                }),
                        )
                        .child(p.hint("南纬、西经填负数，可在任一框粘贴“纬度, 经度”。"))
                        .child(fields)
                        .child(actions),
                )
                .child(
                    p.hint("清除缓存会停用自动定位并取消正在进行的定位请求，手动坐标不受影响。"),
                );
        } else if self.page == Page::Diagnostics {
            body = self.diagnostics(body, p, cx);
        } else {
            let mut themes = p.group();
            for (i, label) in ["跟随应用", "浅色", "深色"].iter().enumerate() {
                themes = themes.child(self.segment_btn(
                    *label,
                    Action::Appearance(i as u8),
                    cfg.appearance == i as u8,
                    cx,
                ));
            }
            let mut startup = row().gap(px(8.)).child(self.toggle_btn(
                if cfg.auto { "已开启" } else { "已关闭" },
                Action::AutoStart,
                cfg.auto,
                cx,
            ));
            if cfg.auto != v.startup {
                startup =
                    startup.child(self.btn("修复自启路径", Action::Send(Cmd::RepairStartup), cx))
            }
            let appearance = section_header()
                .child(
                    row()
                        .gap(px(10.))
                        .child(p.icon_badge('\u{e790}', p.accent_soft, p.accent))
                        .child(
                            col()
                                .gap(px(1.))
                                .child(
                                    row()
                                        .gap(px(8.))
                                        .child(
                                            div()
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_size(px(14.5))
                                                .child("界面外观"),
                                        )
                                        .when(self.mica, |r| {
                                            r.child(p.badge(p.accent_soft, p.accent, "Mica"))
                                        })
                                        .when(
                                            !self.mica && self.backdrop.blocked_by_transparency,
                                            |r| r.child(p.soft_pill("系统透明未开启")),
                                        ),
                                )
                                .child(p.hint("管理界面的浅色或深色主题").text_size(px(12.5))),
                        ),
                )
                .child(themes);
            let login = section_header()
                .child(p.setting_item(
                    '\u{e7e8}',
                    "登录时自动启动",
                    "启动后驻留托盘，点击托盘图标打开面板",
                ))
                .child(startup);
            let backup = section_header()
                .child(p.setting_item(
                    '\u{e8b7}',
                    "配置备份",
                    "导出或导入计划、外观与手动坐标（保留本机自启设置）",
                ))
                .child(
                    row()
                        .gap(px(8.))
                        .child(self.btn("导出配置", Action::Transfer(Transfer::Export), cx))
                        .child(self.btn("导入配置", Action::Transfer(Transfer::Import), cx)),
                );
            let logs = section_header()
                .child(p.setting_item('\u{e838}', "运行日志", "查看本机日志目录或导出合并日志文件"))
                .child(
                    row()
                        .gap(px(8.))
                        .child(self.btn("打开目录", Action::Logs, cx))
                        .child(self.btn("导出日志", Action::Transfer(Transfer::Logs), cx)),
                );
            let about = section_header()
                .child(
                    row().gap(px(10.)).child(brand(26.)).child(
                        col()
                            .gap(px(1.))
                            .child(
                                row()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_size(px(15.5))
                                            .child("晨昏线 · LumenArc"),
                                    )
                                    .child(p.soft_pill(concat!(
                                        "v",
                                        env!("CARGO_PKG_VERSION"),
                                        " · x64"
                                    ))),
                            )
                            .child(
                                p.hint("Windows 11 浅深色、显示电源与外设自动化")
                                    .text_size(px(12.5)),
                            ),
                    ),
                )
                .child(self.btn("GitHub 仓库", Action::OpenLink(crate::updates::REPO), cx));
            let shortcut_item = |keys: &'static str, desc: &'static str| {
                row()
                    .min_w(px(172.))
                    .gap(px(7.))
                    .child(p.kbd_hint(keys))
                    .child(p.hint(desc).text_size(px(12.5)))
            };
            let shortcuts = row()
                .flex_wrap()
                .gap_x(px(16.))
                .gap_y(px(8.))
                .px(px(12.))
                .py(px(10.))
                .rounded(px(8.))
                .bg(p.inset_bg())
                .border_1()
                .border_color(p.inset_border())
                .child(shortcut_item("Ctrl+1–9", "按侧栏切页"))
                .child(shortcut_item("Ctrl+Tab", "循环切页"))
                .child(shortcut_item("Ctrl+S", "保存当前页"))
                .child(shortcut_item("Ctrl+Z", "撤销草稿"))
                .child(shortcut_item("F5", "刷新读数"))
                .child(shortcut_item("Alt+1–3", "切换设备页"))
                .child(shortcut_item("Alt+←/→", "亮度 / 刷新率"))
                .child(shortcut_item("F1", "快捷键速查"))
                .child(shortcut_item("Esc", "取消 / 关闭"));
            let mut about_card = p
                .card()
                .gap(px(11.))
                .child(about)
                .child(p.rule())
                .child(self.update_settings(p, cx))
                .child(p.rule())
                .child(
                    row()
                        .justify_between()
                        .gap(px(8.))
                        .child(self.btn(
                            if self.shortcuts_open {
                                "收起快捷键"
                            } else {
                                "快捷键"
                            },
                            Action::ToggleShortcuts,
                            cx,
                        ))
                        .child(self.danger_btn("退出晨昏线", Action::Send(Cmd::Quit), cx)),
                );
            if self.shortcuts_open {
                about_card = about_card.child(shortcuts);
            }
            body = body
                .child(
                    p.card()
                        .gap(px(11.))
                        .child(appearance)
                        .child(p.rule())
                        .child(login)
                        .child(p.rule())
                        .child(backup)
                        .child(p.rule())
                        .child(logs),
                )
                .child(self.safety_card(p, cx))
                .child(about_card);
        }
        let message = if v.msg == crate::ipc::STATE_PENDING
            || v.msg.starts_with(crate::ipc::BACKUP_FALLBACK)
        {
            v.msg.as_str()
        } else if !self.note.is_empty() {
            self.note.as_str()
        } else if matches!(v.msg.as_str(), "已保存" | "已请求刷新设备") {
            ""
        } else {
            v.msg.as_str()
        };
        let mut content = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .bg(p.page_bg())
            .border_l_1()
            .when(p.mica, |d| d.border_t_1().rounded_tl(px(8.)))
            .border_color(if p.mica {
                rgba(if p.is_dark { 0xffffff14 } else { 0x0f172a12 }).into()
            } else {
                Hsla::from(rgb(p.stroke))
            })
            .child(
                div()
                    .id("content")
                    .flex_1()
                    .min_h_0()
                    .track_scroll(&self.scroll)
                    .overflow_y_scroll()
                    .child(body)
                    .vertical_scrollbar(&self.scroll),
            );
        let power_footer =
            self.page.group().is_some() && !(self.page == Page::Brightness && self.rates_tab);
        let refresh_footer = self.page == Page::Brightness && self.rates_tab;
        let peripheral_footer = self.page == Page::Peripherals
            && (self.v.peripherals.iter().any(|d| d.configurable()) || self.peripherals_dirty(cx));
        let has_sticky_footer =
            self.page == Page::Colors || power_footer || refresh_footer || peripheral_footer;
        if power_footer {
            content = content.child(self.power_footer(p, pad, power_solar_clash, message, cx));
        } else if refresh_footer {
            content = content.child(self.refresh_footer(p, pad, message, cx));
        } else if peripheral_footer {
            content = content.child(self.peripheral_footer(p, pad, message, cx));
        }
        if let Some(download) = &self.download {
            content = content.child(
                div()
                    .flex_none()
                    .w_full()
                    .px(px(pad))
                    .py(px(12.))
                    .border_t_1()
                    .border_color(rgb(p.stroke))
                    .bg(p.card_bg())
                    .child(
                        col()
                            .w_full()
                            .max_w(px(1020.))
                            .mx_auto()
                            .gap(px(8.))
                            .child(
                                row()
                                    .justify_between()
                                    .gap(px(8.))
                                    .child(
                                        row()
                                            .gap(px(8.))
                                            .child(
                                                div()
                                                    .text_color(rgb(p.accent))
                                                    .child(glyph('\u{e896}', 15.)),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(13.5))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(rgb(p.ink))
                                                    .child(download.text.clone()),
                                            ),
                                    )
                                    .when_some(download.fraction, |r, fraction| {
                                        r.child(
                                            p.badge(
                                                p.accent_soft,
                                                p.accent,
                                                format!("{:.0}%", (fraction.clamp(0., 1.) * 100.)),
                                            )
                                            .font_family("Segoe UI"),
                                        )
                                    }),
                            )
                            .when_some(download.fraction, |col_el, fraction| {
                                col_el.child(p.progress_bar_h(fraction, p.accent, 6.))
                            }),
                    ),
            );
        } else if !has_sticky_footer && !message.is_empty() {
            let (icon, tone_color, emphasize) = if is_error_message(message) {
                ('\u{e783}', p.danger, true)
            } else if is_warning_message(message) {
                ('\u{e7ba}', p.amber, true)
            } else if message.contains("已保存")
                || message.contains("已导出")
                || message.contains("已导入")
                || message.contains("已恢复")
                || message.contains("已连接")
                || message.contains("已修复")
                || message.contains("已清除")
                || message.contains("已还原")
            {
                ('\u{e73e}', p.success, false)
            } else {
                ('\u{e946}', p.accent, false)
            };
            let dismissible = !self.note.is_empty()
                && v.msg != crate::ipc::STATE_PENDING
                && !v.msg.starts_with(crate::ipc::BACKUP_FALLBACK);
            let toast_bg: Hsla = if emphasize {
                if tone_color == p.danger {
                    rgba(p.danger_soft).into()
                } else {
                    rgba(p.amber_soft).into()
                }
            } else {
                p.card_bg()
            };
            content = content.child(
                div()
                    .flex_none()
                    .w_full()
                    .px(px(pad))
                    .py(px(9.))
                    .border_t_1()
                    .border_color(if emphasize {
                        rgba((tone_color << 8) | if p.is_dark { 0x45 } else { 0x32 }).into()
                    } else {
                        Hsla::from(rgb(p.stroke))
                    })
                    .bg(toast_bg)
                    .child(
                        div()
                            .w_full()
                            .max_w(px(1020.))
                            .mx_auto()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.))
                            .child(
                                div()
                                    .flex()
                                    .flex_1()
                                    .min_w_0()
                                    .items_center()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .flex_none()
                                            .text_color(rgb(tone_color))
                                            .child(glyph(icon, 14.)),
                                    )
                                    .child(p.hint(message.to_owned()).flex_1().min_w_0().when(
                                        emphasize,
                                        |d| {
                                            d.text_color(rgb(tone_color))
                                                .font_weight(FontWeight::MEDIUM)
                                        },
                                    )),
                            )
                            .when(dismissible, |r| {
                                r.child(
                                    self.ghost_btn("", Action::DismissNote, cx)
                                        .h(px(26.))
                                        .px(px(6.))
                                        .tooltip(|w, cx| Tooltip::new("关闭提示").build(w, cx)),
                                )
                            }),
                    ),
            );
        }
        if self.page == Page::Colors {
            let dirty = plans_dirty;
            let msg_error = !message.is_empty() && is_error_message(message);
            let msg_warn = !message.is_empty() && !msg_error && is_warning_message(message);
            let dot_color = if invalid_plan || msg_error {
                p.danger
            } else if msg_warn || dirty {
                p.amber
            } else {
                p.success
            };
            let status = if invalid_plan {
                "请修正时间或偏移"
            } else if !message.is_empty() {
                message
            } else if dirty {
                "有未保存的更改"
            } else {
                "已保存"
            };
            let text_tone = if invalid_plan || msg_error {
                Some(p.danger)
            } else if msg_warn || dirty {
                Some(p.amber)
            } else {
                None
            };
            let save = self
                .primary_btn("保存计划", Action::Apply, invalid_plan || !dirty, cx)
                .when(invalid_plan, |button| button.cursor_not_allowed());
            let reset = self.undo_btn("还原", Action::Reset, dirty, cx);
            content = content.child(self.sticky_footer(
                p,
                pad,
                FooterStatus {
                    dot_color,
                    text: status,
                    text_tone,
                    show_kbd: !invalid_plan && dirty,
                },
                row().gap(px(8.)).child(reset).child(save),
            ));
        }
        let mut root = div()
            .relative()
            .on_key_down(cx.listener(|s, e: &KeyDownEvent, w, cx| {
                let key = e.keystroke.key.as_str();
                let ctrl = e.keystroke.modifiers.control && !e.keystroke.modifiers.alt;
                let input_focused = s.energy.focused(w, cx)
                    || s.rate_editors.focused(w, cx)
                    || s.peripheral_editors.focused(w, cx)
                    || s.editors
                        .as_ref()
                        .is_some_and(|editors| editors.focused(w, cx))
                    || s.coords
                        .as_ref()
                        .is_some_and(|coords| coords.focused(w, cx));
                if key == "escape" {
                    if s.confirm.is_some() {
                        s.act(Action::Cancel, w, cx)
                    } else if input_focused {
                        s.focus_current_nav(w, cx)
                    } else if s.allow_close(false, cx) {
                        w.remove_window()
                    }
                } else if s.confirm.is_none() && ctrl && key == "s" {
                    cx.stop_propagation();
                    match s.page {
                        Page::Colors => s.act(Action::Apply, w, cx),
                        Page::Location => s.act(Action::Coords, w, cx),
                        Page::Brightness if s.rates_tab => s.act(Action::SaveAllRates, w, cx),
                        Page::Peripherals => s.act(Action::SaveAllPeripherals, w, cx),
                        page if page.group().is_some() => s.act(Action::Power(Edit::Save), w, cx),
                        _ => {}
                    }
                } else if s.confirm.is_none() && ctrl && key == "z" && !input_focused {
                    cx.stop_propagation();
                    match s.page {
                        Page::Colors => s.act(Action::Reset, w, cx),
                        Page::Location
                            if s.coords
                                .as_ref()
                                .is_some_and(|c| c.dirty(s.v.cfg.manual, cx)) =>
                        {
                            s.act(Action::ResetCoords, w, cx)
                        }
                        Page::Brightness if s.rates_tab => s.act(Action::UndoAllRates, w, cx),
                        Page::Peripherals => s.act(Action::UndoAllPeripherals, w, cx),
                        page if page.group().is_some() => s.act(Action::Power(Edit::Undo), w, cx),
                        _ => {}
                    }
                } else if s.confirm.is_none() && !input_focused && key == "f1" {
                    cx.stop_propagation();
                    if s.page != Page::Settings {
                        s.act(Action::Page(Page::Settings), w, cx);
                        s.shortcuts_open = true;
                        s.scroll.scroll_to_bottom();
                        cx.notify();
                    } else {
                        s.act(Action::ToggleShortcuts, w, cx);
                        if s.shortcuts_open {
                            s.scroll.scroll_to_bottom();
                        }
                    }
                } else if s.confirm.is_none() && (key == "f5" || (ctrl && key == "r")) {
                    cx.stop_propagation();
                    if s.page == Page::Peripherals {
                        s.act(Action::Send(Cmd::RefreshPeripherals), w, cx)
                    } else if s.page == Page::Brightness && s.rates_tab {
                        s.act(
                            Action::Send(Cmd::Display(crate::refresh::Action::Scan)),
                            w,
                            cx,
                        )
                    } else if s.page == Page::Settings && s.safety_details {
                        s.act(Action::Send(Cmd::ReviewSafety), w, cx)
                    } else if s.page.monitors() {
                        s.act(Action::Send(Cmd::ScanPower), w, cx)
                    } else {
                        s.act(Action::Connect, w, cx)
                    }
                } else if s.confirm.is_none() && ctrl && key == "tab" {
                    cx.stop_propagation();
                    let cur = Page::ORDER.iter().position(|p| *p == s.page).unwrap_or(0);
                    let len = Page::ORDER.len();
                    let next = if e.keystroke.modifiers.shift {
                        Page::ORDER[(cur + len - 1) % len]
                    } else {
                        Page::ORDER[(cur + 1) % len]
                    };
                    s.act(Action::Page(next), w, cx);
                } else if s.confirm.is_none()
                    && s.page == Page::Brightness
                    && e.keystroke.modifiers.alt
                    && !e.keystroke.modifiers.control
                    && !input_focused
                    && matches!(key, "left" | "right")
                {
                    cx.stop_propagation();
                    let next = key == "right";
                    if s.rates_tab != next {
                        s.act(Action::DisplayTab(next), w, cx);
                    }
                } else if s.confirm.is_none()
                    && s.page.group().is_some()
                    && e.keystroke.modifiers.alt
                    && !e.keystroke.modifiers.control
                {
                    let tab = match key {
                        "1" => Some(0),
                        "2" => Some(1),
                        "3" => Some(2),
                        _ => None,
                    };
                    if let Some(tab) = tab {
                        cx.stop_propagation();
                        s.act(Action::Page(Page::DEVICES[tab]), w, cx);
                    }
                } else if s.confirm.is_none()
                    && ctrl
                    && let Some(page) = shortcut_page(key)
                {
                    cx.stop_propagation();
                    s.act(Action::Page(page), w, cx);
                }
            }))
            .size_full()
            .flex()
            .font_family("Microsoft YaHei UI")
            .text_size(px(14.))
            .text_color(rgb(p.ink))
            .bg(p.shell_bg())
            .when(test_layout::enabled(), |d| d.child(test_layout::frame()))
            .child(nav)
            .child(content);
        if let Some(question) = &self.confirm {
            root = root.child(
                self.question(question, p, cx)
                    .focus_trap("confirm-scope", &self.modal_scope),
            );
        }
        root.into_any_element()
    }
}
pub fn run() {
    crate::background::log("管理进程启动");
    let first_revision = crate::host_revision();
    let updating = std::env::args_os()
        .nth(1)
        .is_some_and(|s| s == "--update-ui");
    let initial = std::thread::spawn(move || {
        if updating {
            return Ok(View::default());
        }
        if crate::sandbox() && crate::dir().join("mock-first-disconnect").exists() {
            anyhow::bail!("测试首次连接失败");
        }
        call(Cmd::OpenDashboard)
    });
    let platform =
        gpui_windows::WindowsPlatform::new(false).expect("failed to initialize Windows platform");
    Application::with_platform(std::rc::Rc::new(platform))
        .with_assets(gpui_kit_assets::Assets)
        .run(move |cx| {
            editors::init_kit(cx);
            let pending_initial = !initial.is_finished();
            let (mut v, initial) = if pending_initial {
                (View::default(), Some(initial))
            } else {
                (
                    initial.join().ok().and_then(Result::ok).unwrap_or_default(),
                    None,
                )
            };
            let connected = v.started != 0;
            if !connected {
                if !updating && !pending_initial {
                    crate::background::log("设置界面无法连接后台");
                }
                v.cfg.sampling = false;
                v.actual = [true; 2];
            }
            let dark = v.cfg.appearance == 2 || v.cfg.appearance == 0 && !v.actual[0];
            let backdrop = crate::shell::backdrop_state();
            let mica = backdrop.mica;
            let high_contrast = backdrop.high_contrast;
            sync_theme(dark, backdrop, cx);
            cx.on_window_closed(|cx, _| cx.quit()).detach();
            let (bounds, min_size, display_id) = support::initial_bounds(cx);
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    window_min_size: Some(min_size),
                    window_background: if mica {
                        WindowBackgroundAppearance::MicaBackdrop
                    } else {
                        WindowBackgroundAppearance::Opaque
                    },
                    display_id,
                    ..Default::default()
                },
                move |w, cx| {
                    w.set_window_title(title());
                    crate::shell::attach(w, dark, mica);
                    let view = cx.new(|cx: &mut Context<Panel>| {
                        let focus = cx.focus_handle().tab_stop(true);
                        let nav_focus = std::array::from_fn(|_| cx.focus_handle().tab_stop(true));
                        let panel = cx.weak_entity();
                        if let Some(settings) = crate::shell::watch_settings(w) {
                            cx.spawn(async move |this, cx| {
                                while settings.recv().await.is_ok() {
                                    if this
                                        .update(cx, |s, cx| {
                                            if s.refresh_backdrop() {
                                                cx.notify();
                                            }
                                        })
                                        .is_err()
                                    {
                                        break;
                                    }
                                }
                            })
                            .detach();
                        }
                        let titlebar_panel = panel.clone();
                        w.observe_window_appearance(move |w, cx| {
                            let _ = titlebar_panel.update(cx, |s, cx| {
                                crate::shell::sync_titlebar(w, s.dark);
                                if s.refresh_backdrop() {
                                    cx.notify();
                                }
                            });
                        })
                        .detach();
                        let opened = std::time::Instant::now();
                        crate::background::log("管理窗口打开");
                        w.on_window_should_close(cx, move |w, cx| {
                            let quit = crate::shell::take_quit(w);
                            panel
                                .update(cx, |s, cx| s.allow_close(quit, cx))
                                .unwrap_or(true)
                        });
                        if updating {
                            cx.spawn(async move |this, cx| {
                                cx.background_executor()
                                    .timer(Duration::from_millis(500))
                                    .await;
                                cx.background_executor()
                                    .spawn(async {
                                        crate::updates::install::gate();
                                    })
                                    .await;
                                let _ = this.update(cx, |s, cx| {
                                    s.busy = false;
                                    s.note = "更新成功".into();
                                    s.send(Cmd::OpenDashboard, cx);
                                });
                            })
                            .detach();
                        }
                        let page = if fresh_power_page(
                            v.power_page,
                            jiff::Timestamp::now().as_millisecond(),
                        ) {
                            Page::section(v.section)
                        } else {
                            Page::Overview
                        };
                        let scroll = ScrollHandle::new();
                        if page == Page::Settings {
                            scroll.scroll_to_bottom();
                        }
                        let initial_nav = Page::ORDER.iter().position(|p| *p == page).unwrap_or(0);
                        w.focus(&nav_focus[initial_nav], cx);
                        let mut panel = Panel {
                            loading: false,
                            poll_task: None,
                            sampling_task: None,
                            save_queue: Default::default(),
                            draft: v.cfg.clone(),
                            reset_plan_fields: [false; 2],
                            editors: None,
                            coords: None,
                            previews: Default::default(),
                            page,
                            journal: crate::activity::Journal::load(),
                            history_limit: 8,
                            activity_filter: 0,
                            rates_tab: false,
                            safety_details: false,
                            shortcuts_open: false,
                            rate_drafts: Default::default(),
                            rate_editors: Default::default(),
                            peripheral_keys: Vec::new(),
                            missing_drafts: Default::default(),
                            peripheral_editors: Default::default(),
                            peripheral_drafts: vec![None; crate::peripherals::LIMIT * 2],
                            energy: Default::default(),
                            v,
                            focus,
                            nav_focus,
                            id_counts: Default::default(),
                            scroll,
                            nav_scroll: ScrollHandle::new(),
                            confirm_scroll: ScrollHandle::new(),
                            revision: 0,
                            permission_epoch: 0,
                            pending: None,
                            edits: Edits::default(),
                            busy: updating,
                            scanning: None,
                            connected,
                            confirm: None,
                            confirm_shown: false,
                            modal_scope: cx.focus_handle(),
                            return_focus: None,
                            samples: Default::default(),
                            sampling_gate: Default::default(),
                            opened,
                            download: None,
                            failed_update: None,
                            note: if updating {
                                String::new()
                            } else {
                                crate::updates::install::last_result()
                            },
                            dark,
                            mica,
                            high_contrast,
                            backdrop,
                            compact: false,
                        };
                        if connected {
                            panel.sync_sampling(true, cx);
                        }
                        if let Some(initial) = initial.filter(|_| !updating) {
                            panel.loading = true;
                            cx.spawn(async move |this, cx| {
                                let result = cx
                                    .background_executor()
                                    .spawn(async move { initial.join().ok().and_then(Result::ok) })
                                    .await;
                                let _ = this.update(cx, |s, cx| {
                                    s.loading = false;
                                    if s.revision == 0
                                        && !s.connected
                                        && !s.busy
                                        && s.scanning.is_none()
                                        && let Some(v) = result
                                    {
                                        s.initialize_draft(&v, cx);
                                        s.follow_tray(&v);
                                        s.connected = true;
                                        s.accept_view(v, cx);
                                    }
                                    cx.notify()
                                });
                            })
                            .detach();
                        }
                        panel.watch_host(cx, false, first_revision);
                        panel
                    });
                    cx.new(|cx| gpui_component::Root::new(view, w, cx))
                },
            )
            .detach_and_log_err(cx);
            cx.activate(true);
        });
    crate::background::log("管理进程正常退出");
}

#[cfg(test)]
mod status_tests {
    use super::{
        ButtonStyle, Config, Confirm, NavBadge, Page, View, automation_status, badge_tooltip,
        countdown, fresh_power_page, host_changed, is_error_message, is_warning_message,
        modal_accept_default, modal_button_style, needs_refresh, shortcut_page,
        should_rescan_power,
    };
    #[test]
    fn message_tone_distinguishes_requests_from_warnings() {
        assert!(!is_warning_message("已请求刷新设备"));
        assert!(!is_warning_message("正在请求定位权限…"));
        assert!(is_warning_message("请先设置位置"));
        assert!(is_warning_message("操作结果待确认"));
        assert!(is_error_message("配置写入失败"));
        assert!(!is_error_message("已保存"));
    }
    #[test]
    fn fresh_power_page_rejects_zero_and_stale_timestamps() {
        assert!(!fresh_power_page(0, 10_000));
        assert!(fresh_power_page(10_000, 10_000));
        assert!(fresh_power_page(10_000, 14_999));
        assert!(!fresh_power_page(10_000, 15_000));
        assert!(!fresh_power_page(10_000, 10_000 + 3_600_000));
    }
    #[test]
    fn countdown_formats_hours_and_minutes() {
        assert_eq!(
            countdown(Some((1000 + 3 * 3600 + 15 * 60, false)), 1000).as_deref(),
            Some("距日落 3 小时 15 分")
        );
        assert_eq!(
            countdown(Some((1000 + 2 * 3600, true)), 1000).as_deref(),
            Some("距日出 2 小时")
        );
        assert_eq!(
            countdown(Some((1000 + 42 * 60, true)), 1000).as_deref(),
            Some("距日出 42 分钟")
        );
        assert_eq!(countdown(Some((1000, true)), 1000), None);
        assert_eq!(countdown(None, 1000), None);
    }
    #[test]
    fn only_current_connected_views_can_skip_a_poll() {
        assert!(!needs_refresh(true, Some(7), Some(7), false));
        assert!(needs_refresh(true, Some(8), Some(7), false));
        assert!(needs_refresh(true, Some(7), Some(7), true));
        assert!(needs_refresh(false, Some(7), Some(7), false));
        assert!(needs_refresh(true, None, None, false));
        assert!(needs_refresh(true, Some(7), None, false));
    }
    #[test]
    fn high_contrast_hint_is_scoped_to_theme_and_pause_takes_priority() {
        assert_eq!(automation_status(false, true).0, "高对比度下仅暂停主题切换");
        assert_eq!(automation_status(true, true).0, "自动切换已暂停");
        assert_eq!(automation_status(false, false).0, "后台运行中");
    }
    #[test]
    fn power_rescan_detects_back_to_back_host_restarts_without_poll_loops() {
        let rev = |pid: i64, seq: i64| Some(((pid << 32) | seq) as isize);
        let mut prev = View {
            started: 100,
            host_revision: rev(10, 1),
            ..Default::default()
        };
        let mut curr = View {
            started: 100,
            host_revision: rev(10, 2),
            ..Default::default()
        };
        assert!(!host_changed(&prev, &curr));
        assert!(!should_rescan_power(&prev, &curr, true, false));
        assert!(should_rescan_power(&prev, &curr, false, false));
        assert!(should_rescan_power(&prev, &curr, true, true));

        // Second host restart before first scan finished, even within the same second.
        curr.host_revision = rev(20, 1);
        assert!(host_changed(&prev, &curr));
        assert!(should_rescan_power(&prev, &curr, true, false));

        // A brightness-only read does not establish page discovery.
        curr.power.screens_scanned = true;
        assert!(should_rescan_power(&prev, &curr, true, false));
        curr.power_scan_requested = true;
        assert!(!should_rescan_power(&prev, &curr, true, true));

        // Returning to unscanned from a previously scanned view triggers rescan.
        prev.power_scan_requested = true;
        curr.power_scan_requested = false;
        curr.host_revision = rev(10, 3);
        assert!(should_rescan_power(&prev, &curr, true, false));
    }
    #[test]
    fn switching_modes_resets_only_invalid_hidden_fields() {
        let saved = crate::core::Config::default().plans[0];
        let mut draft = saved;
        draft.times = [420, 420];
        draft.mode = 1;
        assert!(!super::normalize_hidden(&mut draft, saved, true));
        draft.mode = 3;
        assert!(super::normalize_hidden(&mut draft, saved, true));
        assert_eq!(draft.times, saved.times);
        draft.mode = 2;
        assert!(!super::normalize_hidden(&mut draft, saved, false));
        draft.mode = 0;
        assert!(super::normalize_hidden(&mut draft, saved, false));
    }
    #[test]
    fn ctrl_digit_shortcuts_follow_sidebar_order() {
        for (idx, expected) in Page::ORDER.into_iter().enumerate() {
            assert_eq!(shortcut_page(&(idx + 1).to_string()), Some(expected));
        }
        assert_eq!(shortcut_page("6"), Some(Page::Peripherals));
        assert_eq!(shortcut_page("9"), Some(Page::Settings));
        assert_eq!(shortcut_page("0"), None);
        assert_eq!(shortcut_page("10"), None);
    }
    #[test]
    fn update_modal_and_button_use_primary_semantics() {
        let update = Confirm::Update("0.10.2".into(), "便携版".into());
        let import = Confirm::Import(Config::default());
        assert!(modal_accept_default(&update));
        assert!(modal_accept_default(&import));
        assert_eq!(modal_button_style(true, &update), ButtonStyle::Primary);
        assert_eq!(modal_button_style(false, &update), ButtonStyle::Standard);
        assert_eq!(modal_button_style(true, &import), ButtonStyle::Primary);
        assert_eq!(modal_button_style(false, &import), ButtonStyle::Standard);
        for caution in [
            Confirm::Safety("check".into(), Box::new(crate::ipc::Cmd::Get)),
            Confirm::Power(0, 1, vec![]),
        ] {
            assert!(!modal_accept_default(&caution));
            assert_eq!(modal_button_style(true, &caution), ButtonStyle::Warning);
            assert_eq!(modal_button_style(false, &caution), ButtonStyle::Standard);
        }
        for danger in [Confirm::Close, Confirm::Exit, Confirm::Clear] {
            assert!(!modal_accept_default(&danger));
            assert_eq!(modal_button_style(true, &danger), ButtonStyle::Danger);
            assert_eq!(modal_button_style(false, &danger), ButtonStyle::Standard);
        }
    }
    #[test]
    fn stable_button_fingerprints_and_read_only_classification() {
        use super::{
            Action, ButtonStyle, ScanKind, action_fingerprint, duplicate_scan, nav_child_index,
            scan_kind,
        };
        use crate::ipc::Cmd;
        assert_ne!(
            action_fingerprint(&Action::Apply, ButtonStyle::Primary, "保存计划"),
            action_fingerprint(&Action::Reset, ButtonStyle::Standard, "还原")
        );
        assert_eq!(
            action_fingerprint(&Action::Mode(0, 1), ButtonStyle::Segment, "固定时间"),
            action_fingerprint(&Action::Mode(0, 1), ButtonStyle::Segment, "固定时间")
        );
        assert_ne!(
            action_fingerprint(&Action::Mode(0, 1), ButtonStyle::Segment, "固定时间"),
            action_fingerprint(&Action::Mode(1, 1), ButtonStyle::Segment, "固定时间")
        );
        // Toggle buttons and disclosure toggles keep stable IDs when their label flips.
        assert_eq!(
            action_fingerprint(&Action::AutoStart, ButtonStyle::Toggle, "已开启"),
            action_fingerprint(&Action::AutoStart, ButtonStyle::Toggle, "已关闭")
        );
        assert_eq!(
            action_fingerprint(
                &Action::Send(Cmd::AutoUpdate(true)),
                ButtonStyle::Toggle,
                "已关闭"
            ),
            action_fingerprint(
                &Action::Send(Cmd::AutoUpdate(false)),
                ButtonStyle::Toggle,
                "已开启"
            )
        );
        assert_eq!(
            action_fingerprint(
                &Action::SafetyDetails,
                ButtonStyle::Standard,
                "查看已验证参数"
            ),
            action_fingerprint(
                &Action::SafetyDetails,
                ButtonStyle::Standard,
                "收起验证记录"
            )
        );
        // Draft rate/peripheral buttons keep stable IDs when sibling draft fields mutate.
        let r1 = crate::refresh::Rule::default();
        let mut r2 = r1;
        r2.rates[0][1] = 60_000;
        assert_eq!(
            action_fingerprint(
                &Action::RateDraft("mon-1".into(), Some(r1)),
                ButtonStyle::Segment,
                "120 Hz"
            ),
            action_fingerprint(
                &Action::RateDraft("mon-1".into(), Some(r2)),
                ButtonStyle::Segment,
                "120 Hz"
            )
        );
        assert_eq!(
            action_fingerprint(
                &Action::ToggleAutomation(true),
                ButtonStyle::Standard,
                "暂停自动化"
            ),
            action_fingerprint(
                &Action::ToggleAutomation(false),
                ButtonStyle::Warning,
                "恢复自动化"
            )
        );
        assert_ne!(
            action_fingerprint(
                &Action::ToggleAutomation(false),
                ButtonStyle::Warning,
                "恢复自动化"
            ),
            action_fingerprint(
                &Action::Send(Cmd::Resume),
                ButtonStyle::Standard,
                "恢复全部计划"
            )
        );
        let active = Some((ScanKind::Display, 5));
        assert!(duplicate_scan(
            active,
            &Action::Send(Cmd::Display(crate::refresh::Action::Scan))
        ));
        assert!(!duplicate_scan(
            active,
            &Action::Send(Cmd::RefreshPeripherals)
        ));
        assert!(!duplicate_scan(active, &Action::Send(Cmd::ScanPower)));
        assert_eq!(scan_kind(&Cmd::Pause), None);
        assert_eq!(scan_kind(&Cmd::Quit), None);
        assert_eq!(nav_child_index(0), Some(0));
        assert_eq!(nav_child_index(1), Some(2));
        assert_eq!(nav_child_index(6), Some(8));
        assert_eq!(nav_child_index(8), None);
    }
    #[test]
    fn nav_badges_provide_distinct_tooltips_including_update() {
        assert_eq!(badge_tooltip(NavBadge::None), None);
        assert!(badge_tooltip(NavBadge::Draft).is_some());
        assert!(badge_tooltip(NavBadge::Alert).is_some());
        assert!(badge_tooltip(NavBadge::Hold).is_some());
        assert!(badge_tooltip(NavBadge::Active).is_some());
        assert_ne!(
            badge_tooltip(NavBadge::Update),
            badge_tooltip(NavBadge::Active)
        );
    }
    #[test]
    fn warnings_select_the_affected_page_and_display_tab() {
        use super::{Action, View, header_status_action, issue_destination};
        let mut v = View {
            tray: true,
            watching: true,
            ..View::default()
        };
        assert!(issue_destination(&v, false).is_none());
        assert!(matches!(
            issue_destination(&v, true),
            Some(Action::Page(Page::Diagnostics))
        ));
        v.display.storage_error = true;
        assert!(matches!(
            issue_destination(&v, false),
            Some(Action::DisplayTab(true))
        ));
        assert!(matches!(
            header_status_action(true, false, Some(0), issue_destination(&v, false), true),
            Some((Action::DisplayTab(false), _))
        ));
        v.cfg.power.enabled = [true; 3];
        for (i, dest) in Page::DEVICES.into_iter().enumerate() {
            v.power.faults = [false; 3];
            v.power.faults[i] = true;
            let action = issue_destination(&v, false);
            if i == 0 {
                assert!(matches!(action, Some(Action::DisplayTab(false))))
            } else {
                assert!(matches!(action,Some(Action::Page(p)) if p==dest))
            }
        }
        v.errors[0] = Some("写入失败".into());
        assert!(matches!(
            issue_destination(&v, false),
            Some(Action::Page(Page::Colors))
        ));
    }
    #[test]
    fn header_status_action_routes_actionable_states() {
        use super::{Action, ButtonStyle, action_fingerprint, header_status_action};
        assert!(header_status_action(false, true, None, None, false).is_none());
        assert!(matches!(
            header_status_action(false, false, None, None, false),
            Some((Action::Connect, _))
        ));
        assert!(matches!(
            header_status_action(true, false, Some(1), Some(Action::Page(Page::Colors)), true),
            Some((Action::Page(Page::Standby), _))
        ));
        assert!(matches!(
            header_status_action(
                true,
                false,
                None,
                Some(Action::Page(Page::Diagnostics)),
                true
            ),
            Some((Action::Page(Page::Diagnostics), _))
        ));
        assert!(matches!(
            header_status_action(true, false, None, None, true),
            Some((Action::ToggleAutomation(false), _))
        ));
        assert!(header_status_action(true, false, None, None, false).is_none());
        assert_eq!(
            action_fingerprint(&Action::ToggleShortcuts, ButtonStyle::Standard, "快捷键"),
            action_fingerprint(
                &Action::ToggleShortcuts,
                ButtonStyle::Standard,
                "收起快捷键"
            )
        );
    }
}
