//! Lightweight Win32/GDI Fluent confirmation dialog for parameter trials.
//! Runs without D3D11/GPUI so display mode or refresh-rate transitions cannot
//! disrupt the rollback prompt or leave a broken mode stuck.
use crate::fluent::Palette;
use crate::shell::BackdropState;
use std::{
    cell::RefCell,
    ptr::{null, null_mut},
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::*, Graphics::Gdi::*, System::LibraryLoader::GetModuleHandleW,
    UI::WindowsAndMessaging::*,
};

const TIMER_ID: usize = 1;
const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;
const DWMWA_WINDOW_CORNER_PREFERENCE: u32 = 33;
const DWMWCP_ROUND: u32 = 2;
const TME_LEAVE: u32 = 0x0000_0002;
const WM_MOUSELEAVE_MSG: u32 = 0x02A3;
const WM_DPICHANGED_MSG: u32 = 0x02E0;

const VK_TAB: usize = 0x09;
const VK_RETURN: usize = 0x0D;
const VK_ESCAPE: usize = 0x1B;
const VK_SPACE: usize = 0x20;
const VK_LEFT: usize = 0x25;
const VK_RIGHT: usize = 0x27;

#[repr(C)]
struct TrackMouseEventData {
    cb_size: u32,
    dw_flags: u32,
    hwnd_track: HWND,
    dw_hover_time: u32,
}

#[link(name = "dwmapi")]
unsafe extern "system" {
    fn DwmSetWindowAttribute(
        hwnd: HWND,
        attribute: u32,
        value: *const std::ffi::c_void,
        size: u32,
    ) -> i32;
}

#[link(name = "user32")]
unsafe extern "system" {
    fn TrackMouseEvent(event_track: *mut TrackMouseEventData) -> i32;
    fn SetCapture(hwnd: HWND) -> HWND;
    fn ReleaseCapture() -> i32;
    fn GetCapture() -> HWND;
    fn GetDpiForWindow(hwnd: HWND) -> u32;
    fn AdjustWindowRectExForDpi(
        rect: *mut RECT,
        style: u32,
        menu: i32,
        ex_style: u32,
        dpi: u32,
    ) -> i32;
}

pub(super) fn colorref(rgb_hex: u32) -> u32 {
    ((rgb_hex & 0xff) << 16) | (rgb_hex & 0xff00) | ((rgb_hex >> 16) & 0xff)
}

pub(super) fn remaining_ratio(remaining: Duration, total: Duration) -> f32 {
    let total_ms = total.as_millis() as f32;
    if total_ms <= 0. {
        return 0.;
    }
    (remaining.as_millis() as f32 / total_ms).clamp(0., 1.)
}

fn system_dark() -> bool {
    winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER)
        .open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize")
        .and_then(|k| k.get_value::<u32, _>("AppsUseLightTheme"))
        .map(|v| v == 0)
        .unwrap_or(false)
}

fn preferred_dark() -> bool {
    let appearance = std::fs::read_to_string(crate::dir().join("config.toml"))
        .ok()
        .and_then(|raw| toml::from_str::<crate::core::Config>(&raw).ok())
        .map(|cfg| cfg.appearance)
        .unwrap_or(0);
    match appearance {
        1 => false,
        2 => true,
        _ => system_dark(),
    }
}

fn dialog_palette() -> Palette {
    let high_contrast = crate::native::high();
    Palette::for_backdrop(
        preferred_dark(),
        BackdropState {
            high_contrast,
            mica: false,
            blocked_by_transparency: false,
        },
    )
}

struct State {
    parameter: String,
    from: String,
    to: String,
    total: Duration,
    deadline: Instant,
    palette: Palette,
    scale: f32,
    // 0 = 保留新设置, 1 = 恢复原值 (default safe focus)
    focused: usize,
    hovered: Option<usize>,
    pressed: Option<usize>,
    tracking_leave: bool,
    keep: bool,
    last_secs: u64,
    keep_rect: RECT,
    revert_rect: RECT,
    font_title: HFONT,
    font_value: HFONT,
    font_body: HFONT,
    font_btn: HFONT,
}

impl State {
    fn px(&self, logical: i32) -> i32 {
        ((logical as f32) * self.scale).round() as i32
    }

    fn remaining(&self) -> Duration {
        self.deadline.saturating_duration_since(Instant::now())
    }

    fn remaining_secs(&self) -> u64 {
        self.remaining().as_millis().div_ceil(1000) as u64
    }

    fn hit_button(&self, x: i32, y: i32) -> Option<usize> {
        let inside = |r: RECT| x >= r.left && x < r.right && y >= r.top && y < r.bottom;
        if inside(self.keep_rect) {
            Some(0)
        } else if inside(self.revert_rect) {
            Some(1)
        } else {
            None
        }
    }

    fn make_font(&self, px_height: i32, weight: i32, face: &str) -> HFONT {
        let name = crate::wide(face);
        unsafe {
            CreateFontW(
                -self.px(px_height),
                0,
                0,
                0,
                weight,
                0,
                0,
                0,
                DEFAULT_CHARSET as u32,
                OUT_DEFAULT_PRECIS as u32,
                CLIP_DEFAULT_PRECIS as u32,
                CLEARTYPE_QUALITY as u32,
                (DEFAULT_PITCH | FF_SWISS) as u32,
                name.as_ptr(),
            )
        }
    }

    fn create_fonts(&mut self) {
        self.font_title = self.make_font(18, FW_SEMIBOLD as i32, "Microsoft YaHei UI");
        self.font_value = self.make_font(20, FW_SEMIBOLD as i32, "Segoe UI");
        self.font_body = self.make_font(13, FW_NORMAL as i32, "Microsoft YaHei UI");
        self.font_btn = self.make_font(13, FW_MEDIUM as i32, "Microsoft YaHei UI");
    }

    fn destroy_fonts(&mut self) {
        for f in [
            &mut self.font_title,
            &mut self.font_value,
            &mut self.font_body,
            &mut self.font_btn,
        ] {
            if !f.is_null() {
                unsafe { DeleteObject((*f).cast()) };
                *f = null_mut();
            }
        }
    }
}

impl Drop for State {
    fn drop(&mut self) {
        self.destroy_fonts();
    }
}

struct StateGuard(*mut RefCell<State>);
impl Drop for StateGuard {
    fn drop(&mut self) {
        // Safety: `_hwnd_guard` is declared after `StateGuard`, so the window
        // is already destroyed and `WM_NCDESTROY` has cleared `GWLP_USERDATA`.
        unsafe {
            drop(Box::from_raw(self.0));
        }
    }
}

struct HwndGuard(HWND);
impl Drop for HwndGuard {
    fn drop(&mut self) {
        unsafe {
            if !self.0.is_null() && IsWindow(self.0) != 0 {
                DestroyWindow(self.0);
            }
        }
    }
}

unsafe fn fill_round_rect(
    dc: HDC,
    r: RECT,
    radius: i32,
    fill_rgb: u32,
    border_rgb: u32,
    border_width: i32,
) {
    let brush = CreateSolidBrush(colorref(fill_rgb));
    let pen = CreatePen(PS_SOLID, border_width, colorref(border_rgb));
    let old_brush = SelectObject(dc, brush.cast());
    let old_pen = SelectObject(dc, pen.cast());
    RoundRect(dc, r.left, r.top, r.right, r.bottom, radius, radius);
    SelectObject(dc, old_brush);
    SelectObject(dc, old_pen);
    DeleteObject(brush.cast());
    DeleteObject(pen.cast());
}

unsafe fn draw_text(dc: HDC, text: &str, mut rect: RECT, font: HFONT, rgb_hex: u32, flags: u32) {
    let wide = crate::wide(text);
    let old_font = SelectObject(dc, font.cast());
    SetTextColor(dc, colorref(rgb_hex));
    DrawTextW(dc, wide.as_ptr(), -1, &mut rect, flags);
    SelectObject(dc, old_font);
}

unsafe fn paint(hwnd: HWND, st: &mut State) {
    let mut ps = PAINTSTRUCT::default();
    let hdc = BeginPaint(hwnd, &mut ps);
    let mut client = RECT::default();
    GetClientRect(hwnd, &mut client);
    let w = (client.right - client.left).max(1);
    let h = (client.bottom - client.top).max(1);

    let mem_dc = CreateCompatibleDC(hdc);
    let bmp = CreateCompatibleBitmap(hdc, w, h);
    let old_bmp = SelectObject(mem_dc, bmp.cast());
    SetBkMode(mem_dc, TRANSPARENT as i32);

    let p = st.palette;
    let bg = CreateSolidBrush(colorref(p.surface));
    FillRect(mem_dc, &client, bg);
    DeleteObject(bg.cast());

    let pad = st.px(22);
    let remaining = st.remaining();
    let secs = remaining.as_millis().div_ceil(1000) as u64;
    let urgent = secs <= 5;
    let badge_w = st.px(52);
    let badge_h = st.px(24);
    let badge_rect = RECT {
        left: w - pad - badge_w,
        top: st.px(21),
        right: w - pad,
        bottom: st.px(21) + badge_h,
    };
    let title_rect = RECT {
        left: pad,
        top: st.px(18),
        right: badge_rect.left - st.px(10),
        bottom: st.px(48),
    };
    draw_text(
        mem_dc,
        &format!("保留新的{}？", st.parameter),
        title_rect,
        st.font_title,
        p.ink,
        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
    );
    fill_round_rect(
        mem_dc,
        badge_rect,
        badge_h,
        p.surface_alt,
        if urgent { p.amber } else { p.stroke },
        1,
    );
    draw_text(
        mem_dc,
        &format!("{secs} 秒"),
        badge_rect,
        st.font_btn,
        if urgent { p.amber } else { p.accent },
        DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
    );

    let card_rect = RECT {
        left: pad,
        top: st.px(54),
        right: w - pad,
        bottom: st.px(112),
    };
    fill_round_rect(
        mem_dc,
        card_rect,
        st.px(16),
        p.surface_alt,
        p.stroke_subtle,
        1,
    );
    let mid_x = (card_rect.left + card_rect.right) / 2;
    let arrow_half = st.px(22);
    let cap_top = card_rect.top + st.px(6);
    let cap_bottom = card_rect.top + st.px(22);
    let val_top = card_rect.top + st.px(20);
    let from_cap_rect = RECT {
        left: card_rect.left + st.px(12),
        top: cap_top,
        right: mid_x - arrow_half,
        bottom: cap_bottom,
    };
    let to_cap_rect = RECT {
        left: mid_x + arrow_half,
        top: cap_top,
        right: card_rect.right - st.px(12),
        bottom: cap_bottom,
    };
    draw_text(
        mem_dc,
        "原设置",
        from_cap_rect,
        st.font_body,
        p.muted,
        DT_RIGHT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
    );
    draw_text(
        mem_dc,
        "试用新值",
        to_cap_rect,
        st.font_body,
        if urgent { p.amber } else { p.muted },
        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
    );
    let from_rect = RECT {
        left: card_rect.left + st.px(12),
        top: val_top,
        right: mid_x - arrow_half,
        bottom: card_rect.bottom - st.px(4),
    };
    let arrow_rect = RECT {
        left: mid_x - arrow_half,
        top: val_top,
        right: mid_x + arrow_half,
        bottom: card_rect.bottom - st.px(4),
    };
    let to_rect = RECT {
        left: mid_x + arrow_half,
        top: val_top,
        right: card_rect.right - st.px(12),
        bottom: card_rect.bottom - st.px(4),
    };
    draw_text(
        mem_dc,
        &st.from,
        from_rect,
        st.font_value,
        p.muted,
        DT_RIGHT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
    );
    draw_text(
        mem_dc,
        "→",
        arrow_rect,
        st.font_value,
        p.muted,
        DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
    );
    draw_text(
        mem_dc,
        &st.to,
        to_rect,
        st.font_value,
        if urgent { p.amber } else { p.accent },
        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
    );

    let hint_rect = RECT {
        left: pad,
        top: st.px(120),
        right: w - pad,
        bottom: st.px(144),
    };
    draw_text(
        mem_dc,
        &format!("{secs} 秒后自动恢复（{}）· 按 Esc 立即恢复", st.from),
        hint_rect,
        st.font_body,
        if urgent { p.amber } else { p.muted },
        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
    );

    let bar_h = st.px(7).max(4);
    let bar_rect = RECT {
        left: pad,
        top: st.px(150),
        right: w - pad,
        bottom: st.px(150) + bar_h,
    };
    fill_round_rect(mem_dc, bar_rect, bar_h, p.track, p.track, 1);
    let ratio = remaining_ratio(remaining, st.total);
    let fill_w = (((bar_rect.right - bar_rect.left) as f32) * ratio).round() as i32;
    if fill_w >= 2 {
        let fill_rect = RECT {
            left: bar_rect.left,
            top: bar_rect.top,
            right: (bar_rect.left + fill_w).min(bar_rect.right),
            bottom: bar_rect.bottom,
        };
        let fill_color = if urgent { p.amber } else { p.accent };
        fill_round_rect(
            mem_dc,
            fill_rect,
            bar_h.min(fill_w),
            fill_color,
            fill_color,
            1,
        );
    }

    let rule_y = st.px(174);
    let rule_rect = RECT {
        left: pad,
        top: rule_y,
        right: w - pad,
        bottom: rule_y + 1,
    };
    let rule_brush = CreateSolidBrush(colorref(p.stroke_subtle));
    FillRect(mem_dc, &rule_rect, rule_brush);
    DeleteObject(rule_brush.cast());

    let btn_w = st.px(112);
    let btn_h = st.px(34);
    let btn_gap = st.px(10);
    let btn_top = st.px(190);
    st.revert_rect = RECT {
        left: w - pad - btn_w,
        top: btn_top,
        right: w - pad,
        bottom: btn_top + btn_h,
    };
    st.keep_rect = RECT {
        left: st.revert_rect.left - btn_gap - btn_w,
        top: btn_top,
        right: st.revert_rect.left - btn_gap,
        bottom: btn_top + btn_h,
    };

    for (idx, (rect, label, primary)) in [
        (st.keep_rect, "保留新设置", false),
        (st.revert_rect, "恢复原值", true),
    ]
    .into_iter()
    .enumerate()
    {
        let hovered = st.hovered == Some(idx);
        let pressed = st.pressed == Some(idx);
        let focused = st.focused == idx;
        let fill = if primary {
            if pressed {
                p.pressed_deep
            } else if hovered {
                p.pressed
            } else {
                p.accent
            }
        } else if pressed {
            p.control_active
        } else if hovered {
            p.hover
        } else {
            p.control
        };
        let border = if focused {
            if primary || p.high_contrast {
                p.ink
            } else {
                p.accent
            }
        } else if primary {
            fill
        } else {
            p.stroke
        };
        let fg = if primary { p.on_accent } else { p.ink };
        fill_round_rect(
            mem_dc,
            rect,
            st.px(12),
            fill,
            border,
            if focused { st.px(2).max(2) } else { 1 },
        );
        draw_text(
            mem_dc,
            label,
            rect,
            st.font_btn,
            fg,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
    }

    BitBlt(hdc, 0, 0, w, h, mem_dc, 0, 0, SRCCOPY);
    SelectObject(mem_dc, old_bmp);
    DeleteObject(bmp.cast());
    DeleteDC(mem_dc);
    EndPaint(hwnd, &ps);
}

fn decode_point(l: isize) -> (i32, i32) {
    let x = (l & 0xffff) as i16 as i32;
    let y = ((l >> 16) & 0xffff) as i16 as i32;
    (x, y)
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, w: usize, l: isize) -> isize {
    if msg == WM_NCCREATE {
        if l != 0 {
            let cs = &*(l as *const CREATESTRUCTW);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize);
        }
        return DefWindowProcW(hwnd, msg, w, l);
    }
    if msg == WM_NCDESTROY {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        return DefWindowProcW(hwnd, msg, w, l);
    }
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<State>;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, w, l);
    }
    // Access `State` only via short, non-overlapping `RefCell` borrows that
    // are dropped before any Win32 API capable of synchronously re-entering `wnd_proc`.
    let cell = &*ptr;
    match msg {
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            if let Ok(mut st) = cell.try_borrow_mut() {
                paint(hwnd, &mut st);
                0
            } else {
                DefWindowProcW(hwnd, msg, w, l)
            }
        }
        WM_TIMER if w == TIMER_ID => {
            let action = if let Ok(mut st) = cell.try_borrow_mut() {
                if Instant::now() >= st.deadline {
                    st.keep = false;
                    Some(None)
                } else {
                    let secs = st.remaining_secs();
                    if secs != st.last_secs {
                        st.last_secs = secs;
                        Some(Some(secs))
                    } else {
                        None
                    }
                }
            } else {
                None
            };
            match action {
                Some(None) => {
                    DestroyWindow(hwnd);
                    return 0;
                }
                Some(Some(secs)) => {
                    SetWindowTextW(
                        hwnd,
                        crate::wide(&format!("晨昏线 · {secs} 秒后恢复原值")).as_ptr(),
                    );
                }
                None => {}
            }
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_MOUSEMOVE => {
            let need_track = cell.try_borrow().is_ok_and(|st| !st.tracking_leave);
            if need_track {
                let mut tme = TrackMouseEventData {
                    cb_size: size_of::<TrackMouseEventData>() as u32,
                    dw_flags: TME_LEAVE,
                    hwnd_track: hwnd,
                    dw_hover_time: 0,
                };
                if TrackMouseEvent(&raw mut tme) != 0
                    && let Ok(mut st) = cell.try_borrow_mut()
                {
                    st.tracking_leave = true;
                }
            }
            let (x, y) = decode_point(l);
            let changed = if let Ok(mut st) = cell.try_borrow_mut() {
                let next = st.hit_button(x, y);
                if next != st.hovered {
                    st.hovered = next;
                    true
                } else {
                    false
                }
            } else {
                false
            };
            if changed {
                InvalidateRect(hwnd, null(), 0);
            }
            0
        }
        v if v == WM_MOUSELEAVE_MSG => {
            let changed = if let Ok(mut st) = cell.try_borrow_mut() {
                st.tracking_leave = false;
                st.hovered.take().is_some()
            } else {
                false
            };
            if changed {
                InvalidateRect(hwnd, null(), 0);
            }
            0
        }
        WM_SETCURSOR => {
            if (l & 0xffff) as u32 == HTCLIENT {
                let mut pt = POINT::default();
                let over_button = GetCursorPos(&mut pt) != 0
                    && ScreenToClient(hwnd, &mut pt) != 0
                    && cell
                        .try_borrow()
                        .is_ok_and(|st| st.hit_button(pt.x, pt.y).is_some());
                if over_button {
                    SetCursor(LoadCursorW(null_mut(), IDC_HAND));
                    return 1;
                }
            }
            DefWindowProcW(hwnd, msg, w, l)
        }
        WM_LBUTTONDOWN => {
            let (x, y) = decode_point(l);
            let pressed = if let Ok(mut st) = cell.try_borrow_mut() {
                st.pressed = st.hit_button(x, y);
                if let Some(idx) = st.pressed {
                    st.focused = idx;
                    true
                } else {
                    false
                }
            } else {
                false
            };
            if pressed {
                SetCapture(hwnd);
                InvalidateRect(hwnd, null(), 0);
            }
            0
        }
        WM_LBUTTONUP => {
            let (x, y) = decode_point(l);
            let clicked = if let Ok(mut st) = cell.try_borrow_mut() {
                let hit = st.hit_button(x, y);
                let clicked = st.pressed.take().filter(|&p| Some(p) == hit);
                if let Some(idx) = clicked {
                    st.keep = idx == 0 && Instant::now() < st.deadline;
                }
                clicked.is_some()
            } else {
                false
            };
            if GetCapture() == hwnd {
                ReleaseCapture();
            }
            if clicked {
                DestroyWindow(hwnd);
            } else {
                InvalidateRect(hwnd, null(), 0);
            }
            0
        }
        WM_CAPTURECHANGED => {
            let changed = cell
                .try_borrow_mut()
                .is_ok_and(|mut st| st.pressed.take().is_some());
            if changed {
                InvalidateRect(hwnd, null(), 0);
            }
            0
        }
        v if v == WM_DPICHANGED_MSG => {
            let new_dpi = ((w & 0xffff) as u32).max(96);
            if let Ok(mut st) = cell.try_borrow_mut() {
                st.scale = new_dpi as f32 / 96.0;
                st.destroy_fonts();
                st.create_fonts();
            }
            if l != 0 {
                let suggested = &*(l as *const RECT);
                SetWindowPos(
                    hwnd,
                    null_mut(),
                    suggested.left,
                    suggested.top,
                    suggested.right - suggested.left,
                    suggested.bottom - suggested.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
            InvalidateRect(hwnd, null(), 1);
            0
        }
        WM_KEYDOWN => match w {
            VK_ESCAPE => {
                if let Ok(mut st) = cell.try_borrow_mut() {
                    st.keep = false;
                }
                DestroyWindow(hwnd);
                0
            }
            VK_TAB | VK_LEFT | VK_RIGHT => {
                if let Ok(mut st) = cell.try_borrow_mut() {
                    st.focused = 1 - st.focused;
                }
                InvalidateRect(hwnd, null(), 0);
                0
            }
            VK_RETURN | VK_SPACE => {
                if let Ok(mut st) = cell.try_borrow_mut() {
                    st.keep = st.focused == 0 && Instant::now() < st.deadline;
                }
                DestroyWindow(hwnd);
                0
            }
            _ => DefWindowProcW(hwnd, msg, w, l),
        },
        WM_CLOSE => {
            if let Ok(mut st) = cell.try_borrow_mut() {
                st.keep = false;
            }
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            KillTimer(hwnd, TIMER_ID);
            if let Ok(mut st) = cell.try_borrow_mut() {
                st.destroy_fonts();
            }
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, w, l),
    }
}

fn outer_size(dpi: u32, style: u32, ex_style: u32) -> Option<(i32, i32)> {
    let scale = dpi as f32 / 96.;
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: (430. * scale).round() as i32,
        bottom: (244. * scale).round() as i32,
    };
    (unsafe { AdjustWindowRectExForDpi(&mut rect, style, 0, ex_style, dpi) } != 0)
        .then_some((rect.right - rect.left, rect.bottom - rect.top))
}

pub(super) fn show(parameter: &str, from: String, to: String, seconds: u8) -> bool {
    let total = Duration::from_secs(seconds.into());
    if total.is_zero() {
        return false;
    }
    let palette = dialog_palette();
    let deadline = Instant::now() + total;
    let mut state = Box::new(State {
        parameter: parameter.to_owned(),
        from,
        to,
        total,
        deadline,
        palette,
        scale: 1.0,
        focused: 1,
        hovered: None,
        pressed: None,
        tracking_leave: false,
        keep: false,
        last_secs: u64::from(seconds),
        keep_rect: RECT::default(),
        revert_rect: RECT::default(),
        font_title: null_mut(),
        font_value: null_mut(),
        font_body: null_mut(),
        font_btn: null_mut(),
    });
    unsafe {
        let screen_dc = GetDC(null_mut());
        let dpi = if !screen_dc.is_null() {
            let d = GetDeviceCaps(screen_dc, LOGPIXELSX as i32);
            ReleaseDC(null_mut(), screen_dc);
            d.max(96)
        } else {
            96
        };
        state.scale = dpi as f32 / 96.0;
        state.create_fonts();

        let hinstance = GetModuleHandleW(null());
        let class_name = crate::wide(&format!("LumenArc.SafetyConfirm.{}", std::process::id()));
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wnd_proc),
            hInstance: hinstance,
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            lpszClassName: class_name.as_ptr(),
            ..Default::default()
        };
        RegisterClassW(&wc);

        let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU;
        let ex_style = WS_EX_TOPMOST | WS_EX_DLGMODALFRAME;
        let Some((width, height)) = outer_size(dpi as u32, style, ex_style) else {
            state.destroy_fonts();
            return false;
        };

        let mut area = RECT::default();
        let mut cursor = POINT::default();
        let got_monitor = GetCursorPos(&mut cursor) != 0 && {
            let monitor = MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST);
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if !monitor.is_null() && GetMonitorInfoW(monitor, &mut info) != 0 {
                area = info.rcWork;
                true
            } else {
                false
            }
        };
        if !got_monitor && SystemParametersInfoW(SPI_GETWORKAREA, 0, (&raw mut area).cast(), 0) == 0
        {
            area.right = GetSystemMetrics(SM_CXSCREEN);
            area.bottom = GetSystemMetrics(SM_CYSCREEN);
        }
        let x = area.left + ((area.right - area.left) - width) / 2;
        let y = area.top + ((area.bottom - area.top) - height) / 2;

        let title = crate::wide(&format!("晨昏线 · {seconds} 秒后恢复原值"));
        let dark_val: i32 = i32::from(state.palette.is_dark);
        let state_guard = StateGuard(Box::into_raw(Box::new(RefCell::new(*state))));
        let hwnd = CreateWindowExW(
            ex_style,
            class_name.as_ptr(),
            title.as_ptr(),
            style,
            x,
            y,
            width,
            height,
            null_mut(),
            null_mut(),
            hinstance,
            state_guard.0.cast::<std::ffi::c_void>(),
        );
        if hwnd.is_null() {
            return false;
        }
        let _hwnd_guard = HwndGuard(hwnd);
        // Sync to the target monitor's per-monitor DPI when it differs from primary.
        let win_dpi = GetDpiForWindow(hwnd);
        if win_dpi >= 96 && win_dpi != dpi as u32 {
            {
                let mut st = (&*state_guard.0).borrow_mut();
                st.scale = win_dpi as f32 / 96.0;
                st.destroy_fonts();
                st.create_fonts();
            }
            let Some((sw, sh)) = outer_size(win_dpi, style, ex_style) else {
                return false;
            };
            let sx = area.left + ((area.right - area.left) - sw) / 2;
            let sy = area.top + ((area.bottom - area.top) - sh) / 2;
            SetWindowPos(
                hwnd,
                null_mut(),
                sx,
                sy,
                sw,
                sh,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
        for (kind, small) in [(ICON_SMALL, true), (ICON_BIG, false)] {
            SendMessageW(
                hwnd,
                WM_SETICON,
                kind as usize,
                crate::shell::app_icon(small) as isize,
            );
        }
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&raw const dark_val).cast(),
            size_of::<i32>() as u32,
        );
        let corner = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            (&raw const corner).cast(),
            size_of::<u32>() as u32,
        );

        ShowWindow(hwnd, SW_SHOWNORMAL);
        SetForegroundWindow(hwnd);
        // The window timer only drives repaint. Bound every wait and check
        // the deadline between messages even when WM_TIMER is starved.
        let timer = SetTimer(hwnd, TIMER_ID, 33, None);
        if !pump_until(deadline, timer) {
            return false;
        }
        {
            let st = (&*state_guard.0).borrow();
            st.keep && Instant::now() < st.deadline
        }
    }
}

// Returns true only after WM_QUIT. The caller separately checks explicit consent.
fn pump_until(deadline: Instant, timer: usize) -> bool {
    if timer == 0 {
        return false;
    }
    unsafe {
        let mut msg = MSG::default();
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            if PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                if msg.message == WM_QUIT {
                    return true;
                }
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            } else {
                // Windows can signal a timeout before the monotonic deadline.
                // Recheck the clock on timeout, but fail closed on wait errors.
                match MsgWaitForMultipleObjectsEx(
                    0,
                    null(),
                    left.as_millis().max(1) as u32,
                    QS_ALLINPUT,
                    MWMO_INPUTAVAILABLE,
                ) {
                    WAIT_OBJECT_0 | WAIT_TIMEOUT => continue,
                    _ => return false,
                }
            }
        }
    }
}

#[cfg(test)]
#[test]
fn timer_failure_and_missing_messages_cancel_without_user_input() {
    std::thread::spawn(|| {
        let start = Instant::now();
        assert!(!pump_until(start + Duration::from_secs(10), 0));
        assert!(start.elapsed() < Duration::from_secs(1));
        let deadline = Instant::now() + Duration::from_millis(20);
        assert!(!pump_until(deadline, 1));
        assert!(Instant::now() >= deadline - Duration::from_millis(2));
    })
    .join()
    .unwrap();
}

#[test]
fn trial_window_scales_client_and_caption_together() {
    let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU;
    let ex = WS_EX_TOPMOST | WS_EX_DLGMODALFRAME;
    let mut last_frame = 0;
    for dpi in [96, 144, 192, 288] {
        let (w, h) = outer_size(dpi, style, ex).unwrap();
        assert!(w >= 430 * dpi as i32 / 96);
        let frame = h - 244 * dpi as i32 / 96;
        assert!(frame > last_frame);
        last_frame = frame;
    }
}
