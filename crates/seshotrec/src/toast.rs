use crate::platform::{
    copy_file_to_clipboard, open_path_in_shell, primary_work_area, reveal_file_in_explorer,
};
use ssr_core::settings::to_wide_null;
use ssr_ui::d2d::D2dContext;
use ssr_ui::iconoir::{IconCache, IconName};
use ssr_ui::theme;
use ssr_ui::widgets::{
    draw_button_smooth, draw_panel_surface, draw_text, fill_rounded_rect, stroke_rounded_rect,
    ButtonStyle, SmoothTracker, UiRect,
};
use ssr_ui::win32_window::{
    dip_to_px, exclude_from_capture, module_handle, px_to_dip, register_window_class, window_dpi,
    LayeredSurface, VsyncPacer,
};
use std::cell::RefCell;
use std::path::PathBuf;
use std::time::Instant;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Direct2D::ID2D1RenderTarget;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetWindowLongPtrW, KillTimer,
    SetWindowLongPtrW, SetTimer, ShowWindow, GWLP_USERDATA, SW_SHOWNOACTIVATE, WM_DESTROY,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_NCDESTROY, WM_TIMER,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

const TOAST_CLASS: &str = "SeShotRec_ResultToastWindow";
const TIMER_AUTO_CLOSE: usize = 1;
const WM_TOAST_VSYNC: u32 = 0x8000 + 62;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastKind {
    Success,
    Video,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum ToastHit {
    Close,
    Copy,
    Folder,
    Open,
}

struct ToastState {
    ctx: D2dContext,
    icons: IconCache,
    surface: LayeredSurface,
    kind: ToastKind,
    title: String,
    subtitle: String,
    file_path: Option<PathBuf>,
    copied_feedback: bool,
    panel_rect: UiRect,
    close_rect: UiRect,
    copy_rect: UiRect,
    folder_rect: UiRect,
    open_rect: UiRect,
    hovered: Option<ToastHit>,
    pressed: Option<ToastHit>,
    smooth: SmoothTracker<ToastHit>,
    mouse_inside: bool,
    target_pos: POINT,
    anim_start: Instant,
    closing_start: Option<Instant>,
    last_tick: Instant,
    pacer: Option<VsyncPacer>,
}

thread_local! {
    static ACTIVE_TOAST: RefCell<Option<HWND>> = const { RefCell::new(None) };
}

pub fn close_active_toast() {
    ACTIVE_TOAST.with(|c| {
        if let Some(h) = c.borrow_mut().take() {
            unsafe {
                let _ = DestroyWindow(h);
            }
        }
    });
}

pub fn show_toast(kind: ToastKind, title: &str, subtitle: &str, file_path: Option<PathBuf>) {
    close_active_toast();
    let _ = register_window_class(TOAST_CLASS, Some(toast_wnd_proc));

    let Ok(ctx) = D2dContext::new() else {
        return;
    };

    let has_actions = file_path.is_some();
    let pad = 12.0f32;
    let panel_w = 372.0f32;
    let panel_h = if has_actions { 108.0 } else { 68.0 };
    let total_w = panel_w + pad * 2.0;
    let total_h = panel_h + pad * 2.0;

    let panel_rect = UiRect::new(pad, pad, panel_w, panel_h);
    let close_rect = UiRect::new(panel_rect.right() - 12.0 - 26.0, panel_rect.y + 12.0, 26.0, 26.0);

    let btn_y = panel_rect.bottom() - 12.0 - 30.0;
    let open_rect = UiRect::new(panel_rect.right() - 14.0 - 94.0, btn_y, 94.0, 30.0);
    let folder_rect = UiRect::new(open_rect.x - 6.0 - 80.0, btn_y, 80.0, 30.0);
    let copy_rect = UiRect::new(folder_rect.x - 6.0 - 108.0, btn_y, 108.0, 30.0);

    let cls = to_wide_null(TOAST_CLASS);
    let hwnd = match unsafe {
        CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            PCWSTR(cls.as_ptr()),
            PCWSTR::null(),
            WS_POPUP,
            0,
            0,
            10,
            10,
            None,
            None,
            module_handle(),
            None,
        )
    } {
        Ok(h) => h,
        Err(_) => return,
    };

    exclude_from_capture(hwnd);
    let dpi = window_dpi(hwnd);
    let w_px = dip_to_px(total_w, dpi);
    let h_px = dip_to_px(total_h, dpi);

    let Ok(surface) = LayeredSurface::new(&ctx, w_px, h_px, dpi) else {
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
        return;
    };

    let wa = primary_work_area();
    let margin = dip_to_px(10.0, dpi);
    let x_px = wa.right - w_px - margin;
    let y_px = wa.bottom - h_px - margin;

    let state = Box::new(ToastState {
        ctx,
        icons: IconCache::new(),
        surface,
        kind,
        title: title.to_string(),
        subtitle: subtitle.to_string(),
        file_path,
        copied_feedback: false,
        panel_rect,
        close_rect,
        copy_rect,
        folder_rect,
        open_rect,
        hovered: None,
        pressed: None,
        smooth: SmoothTracker::new(),
        mouse_inside: false,
        target_pos: POINT { x: x_px, y: y_px },
        anim_start: Instant::now(),
        closing_start: None,
        last_tick: Instant::now(),
        pacer: Some(VsyncPacer::start(hwnd, WM_TOAST_VSYNC)),
    });

    let ptr = Box::into_raw(state);
    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, ptr as isize);
        render_toast(hwnd, &mut *ptr, 0.008);
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        SetTimer(hwnd, TIMER_AUTO_CLOSE, 5500, None);
    }

    ACTIVE_TOAST.with(|c| {
        *c.borrow_mut() = Some(hwnd);
    });
}

fn ensure_toast_pacer(hwnd: HWND, st: &mut ToastState) {
    if st.pacer.is_none() {
        st.last_tick = Instant::now();
        st.pacer = Some(VsyncPacer::start(hwnd, WM_TOAST_VSYNC));
    }
}

fn render_toast(hwnd: HWND, st: &mut ToastState, dt: f32) -> bool {
    let hover_active = st.smooth.step(st.hovered, st.pressed, dt);
    let (eased, anim_busy) = if let Some(cs) = st.closing_start {
        let ct = (cs.elapsed().as_secs_f32() / 0.16).clamp(0.0, 1.0);
        if ct >= 1.0 {
            st.pacer = None;
            return true;
        }
        (1.0 - ct * ct, true)
    } else {
        let raw_t = (st.anim_start.elapsed().as_secs_f32() / 0.20).clamp(0.0, 1.0);
        (1.0 - (1.0 - raw_t).powi(3), raw_t < 1.0)
    };

    if !anim_busy && !hover_active {
        st.pacer = None;
    }

    let slide_px = ((1.0 - eased) * dip_to_px(14.0, st.surface.dpi) as f32).round() as i32;
    let pos = Some(POINT {
        x: st.target_pos.x,
        y: st.target_pos.y + slide_px,
    });
    let alpha = (eased * 255.0).round().clamp(1.0, 255.0) as u8;

    let panel = st.panel_rect;
    let close_rect = st.close_rect;
    let copy_rect = st.copy_rect;
    let folder_rect = st.folder_rect;
    let open_rect = st.open_rect;
    let kind = st.kind;
    let has_actions = st.file_path.is_some();
    let copied = st.copied_feedback;
    let smooth = &st.smooth;
    let title = &st.title;
    let subtitle = &st.subtitle;
    let ctx = &st.ctx;
    let icons = &mut st.icons;

    let _ = st.surface.draw_and_present_alpha(hwnd, pos, alpha, |dc_rt| {
        let rt: ID2D1RenderTarget = dc_rt.clone().into();
        unsafe {
            rt.Clear(Some(&theme::TRANSPARENT));
        }
        draw_panel_surface(&rt, panel, theme::RADIUS_PANEL, true);

        // Icon badge (matches v1.0.5 ResultToastWindow 1-to-1)
        let badge = UiRect::new(panel.x + 14.0, panel.y + 14.0, 38.0, 38.0);
        let (badge_bg, badge_border, badge_fg, badge_icon) = match kind {
            ToastKind::Success => (
                theme::SUCCESS_SUBTLE_BG,
                theme::SUCCESS_SUBTLE_BORDER,
                theme::SUCCESS_TEXT,
                IconName::Check,
            ),
            ToastKind::Video => (
                theme::RECORD_SUBTLE_BG,
                theme::RECORD_SUBTLE_BORDER,
                theme::RECORD_TEXT,
                IconName::MediaVideo,
            ),
            ToastKind::Error => (
                theme::RECORD_SUBTLE_BG,
                theme::RECORD_SUBTLE_BORDER,
                theme::RECORD_TEXT,
                IconName::WarningCircle,
            ),
        };
        fill_rounded_rect(&rt, badge, 10.0, badge_bg);
        stroke_rounded_rect(&rt, badge, 10.0, badge_border, 1.0);
        icons.draw(
            &rt,
            ctx,
            badge_icon,
            badge.x + 10.0,
            badge.y + 10.0,
            18.0,
            badge_fg,
            1.75,
        );

        // Title & Subtitle
        let text_x = badge.right() + 12.0;
        let text_w = (close_rect.x - text_x - 8.0).max(40.0);
        draw_text(
            &rt,
            ctx,
            UiRect::new(text_x, panel.y + 13.0, text_w, 20.0),
            title,
            &ctx.font_13_semi,
            theme::TEXT_PRIMARY,
            false,
            false,
        );
        draw_text(
            &rt,
            ctx,
            UiRect::new(text_x, panel.y + 34.0, text_w, 18.0),
            subtitle,
            &ctx.font_12,
            theme::TEXT_MUTED,
            false,
            false,
        );

        // Close button
        let ch = smooth.hover_t(ToastHit::Close);
        let cp = smooth.press_t(ToastHit::Close);
        draw_button_smooth(
            &rt, ctx, icons, close_rect, Some(IconName::Xmark), "",
            if ch > 0.05 || cp > 0.05 { ButtonStyle::DangerSubtle } else { ButtonStyle::Ghost },
            ch, cp, true, false,
        );

        if has_actions {
            draw_button_smooth(
                &rt, ctx, icons, copy_rect,
                Some(if copied { IconName::Check } else { IconName::Copy }),
                if copied { "Скопировано" } else { "Копировать" },
                if copied { ButtonStyle::AudioActive } else { ButtonStyle::Secondary },
                smooth.hover_t(ToastHit::Copy), smooth.press_t(ToastHit::Copy), true, false,
            );
            draw_button_smooth(
                &rt, ctx, icons, folder_rect,
                Some(IconName::Folder), "Папка", ButtonStyle::Secondary,
                smooth.hover_t(ToastHit::Folder), smooth.press_t(ToastHit::Folder), true, false,
            );
            draw_button_smooth(
                &rt, ctx, icons, open_rect,
                Some(IconName::OpenNewWindow), "Открыть", ButtonStyle::PrimarySatin,
                smooth.hover_t(ToastHit::Open), smooth.press_t(ToastHit::Open), true, false,
            );
        }
    });
    false
}

fn hit_test(st: &ToastState, x: f32, y: f32) -> Option<ToastHit> {
    if st.close_rect.contains(x, y) {
        return Some(ToastHit::Close);
    }
    if st.file_path.is_some() {
        if st.copy_rect.contains(x, y) {
            return Some(ToastHit::Copy);
        }
        if st.folder_rect.contains(x, y) {
            return Some(ToastHit::Folder);
        }
        if st.open_rect.contains(x, y) {
            return Some(ToastHit::Open);
        }
    }
    None
}

unsafe extern "system" fn toast_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut ToastState;
    if !ptr.is_null() {
        if msg == WM_NCDESTROY {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            drop(Box::from_raw(ptr));
            return LRESULT(0);
        }

        let mut destroy_win = false;
        let mut handled: Option<LRESULT> = None;

        {
            let st = &mut *ptr;
            match msg {
                WM_TOAST_VSYNC => {
                    let now = Instant::now();
                    let dt = (now - st.last_tick).as_secs_f32().clamp(0.001, 0.05);
                    st.last_tick = now;
                    destroy_win = render_toast(hwnd, st, dt);
                    handled = Some(LRESULT(0));
                }
                WM_TIMER => {
                    if wparam.0 == TIMER_AUTO_CLOSE
                        && !st.mouse_inside
                        && st.closing_start.is_none()
                    {
                        let _ = KillTimer(hwnd, TIMER_AUTO_CLOSE);
                        st.closing_start = Some(Instant::now());
                        ensure_toast_pacer(hwnd, st);
                    }
                    handled = Some(LRESULT(0));
                }
                WM_MOUSEMOVE => {
                    if !st.mouse_inside {
                        st.mouse_inside = true;
                        st.closing_start = None;
                        let _ = KillTimer(hwnd, TIMER_AUTO_CLOSE);
                        let mut tme = TRACKMOUSEEVENT {
                            cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                            dwFlags: TME_LEAVE,
                            hwndTrack: hwnd,
                            dwHoverTime: 0,
                        };
                        let _ = TrackMouseEvent(&mut tme);
                    }
                    let x = px_to_dip((lparam.0 & 0xFFFF) as i16 as i32, st.surface.dpi);
                    let y = px_to_dip(((lparam.0 >> 16) & 0xFFFF) as i16 as i32, st.surface.dpi);
                    let h = hit_test(st, x, y);
                    if h != st.hovered {
                        st.hovered = h;
                        ensure_toast_pacer(hwnd, st);
                    }
                    handled = Some(LRESULT(0));
                }
                WM_MOUSELEAVE => {
                    st.mouse_inside = false;
                    st.hovered = None;
                    st.pressed = None;
                    ensure_toast_pacer(hwnd, st);
                    SetTimer(hwnd, TIMER_AUTO_CLOSE, 2800, None);
                    handled = Some(LRESULT(0));
                }
                WM_LBUTTONDOWN => {
                    let x = px_to_dip((lparam.0 & 0xFFFF) as i16 as i32, st.surface.dpi);
                    let y = px_to_dip(((lparam.0 >> 16) & 0xFFFF) as i16 as i32, st.surface.dpi);
                    st.pressed = hit_test(st, x, y);
                    ensure_toast_pacer(hwnd, st);
                    handled = Some(LRESULT(0));
                }
                WM_LBUTTONUP => {
                    let x = px_to_dip((lparam.0 & 0xFFFF) as i16 as i32, st.surface.dpi);
                    let y = px_to_dip(((lparam.0 >> 16) & 0xFFFF) as i16 as i32, st.surface.dpi);
                    let hit = hit_test(st, x, y);
                    if let (Some(p), Some(h)) = (st.pressed.take(), hit) {
                        if p == h {
                            match h {
                                ToastHit::Close => {
                                    st.closing_start = Some(Instant::now());
                                    ensure_toast_pacer(hwnd, st);
                                }
                                ToastHit::Copy => {
                                    if let Some(path) = &st.file_path {
                                        if copy_file_to_clipboard(path).is_ok() {
                                            st.copied_feedback = true;
                                        }
                                    }
                                    ensure_toast_pacer(hwnd, st);
                                }
                                ToastHit::Folder => {
                                    if let Some(path) = &st.file_path {
                                        reveal_file_in_explorer(path);
                                    }
                                    destroy_win = true;
                                }
                                ToastHit::Open => {
                                    if let Some(path) = &st.file_path {
                                        open_path_in_shell(path);
                                    }
                                    destroy_win = true;
                                }
                            }
                        } else {
                            ensure_toast_pacer(hwnd, st);
                        }
                    } else {
                        ensure_toast_pacer(hwnd, st);
                    }
                    handled = Some(LRESULT(0));
                }
                WM_DESTROY => {
                    st.pacer = None;
                    let _ = KillTimer(hwnd, TIMER_AUTO_CLOSE);
                    ACTIVE_TOAST.with(|c| {
                        if *c.borrow() == Some(hwnd) {
                            *c.borrow_mut() = None;
                        }
                    });
                }
                _ => {}
            }
        }

        if destroy_win {
            let _ = DestroyWindow(hwnd);
        }
        if let Some(res) = handled {
            return res;
        }
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}
