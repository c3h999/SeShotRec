//! Recording visual overlays excluded from screen capture (`WDA_EXCLUDEFROMCAPTURE`):
//! 1. `RecordingFrame`: click-through 2px border framing the active recording region.
//! 2. `RecordingControlBar`: draggable Studio Graphite floating bar with timer, audio icons,
//!    Pause/Resume, Stop, and Cancel.

use crate::platform::work_area_for_region;
use ssr_core::region::CaptureRegion;
use ssr_core::settings::to_wide_null;
use ssr_ui::d2d::D2dContext;
use ssr_ui::iconoir::{IconCache, IconName};
use ssr_ui::theme;
use ssr_ui::widgets::{
    draw_button_smooth, draw_divider_v, draw_panel_surface, draw_text, fill_rounded_rect,
    stroke_rounded_rect, ButtonStyle, SmoothTracker, UiRect,
};
use ssr_ui::win32_window::{
    dip_to_px, exclude_from_capture, module_handle, px_to_dip, register_window_class, window_dpi,
    LayeredSurface, VsyncPacer,
};
use std::time::Instant;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{D2D_POINT_2F, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::{ID2D1RenderTarget, D2D1_ELLIPSE};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetCursorPos, GetWindowLongPtrW, GetWindowRect,
    LoadCursorW, PostMessageW, SetCursor, SetWindowLongPtrW, SetWindowPos, ShowWindow,
    GWLP_USERDATA, IDC_HAND, IDC_SIZEALL, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER,
    SW_SHOWNOACTIVATE, WM_CAPTURECHANGED, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_NCDESTROY,
    WM_SETCURSOR, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT, WS_POPUP,
};

pub const WM_REC_ACTION: u32 = 0x8000 + 20;
pub const REC_ACTION_PAUSE_RESUME: usize = 1;
pub const REC_ACTION_STOP: usize = 2;
pub const REC_ACTION_CANCEL: usize = 3;

const FRAME_CLASS: &str = "SeShotRec_RecordingFrame";
const BAR_CLASS: &str = "SeShotRec_RecordingControlBar";
const WM_BAR_VSYNC: u32 = 0x8000 + 63;

// ============================================================
// 1. Click-through Recording Frame
// ============================================================

pub struct RecordingFrame {
    hwnd: HWND,
    surface: LayeredSurface,
    width_dip: f32,
    height_dip: f32,
    pos_px: POINT,
}

impl RecordingFrame {
    pub fn show(region_px: CaptureRegion) -> Option<Self> {
        let _ = register_window_class(FRAME_CLASS, Some(frame_wnd_proc));
        let ctx = D2dContext::new().ok()?;

        // Expand 4px around the recording region so the frame never encroaches on captured pixels
        const PAD_PX: i32 = 4;
        let x = region_px.x - PAD_PX;
        let y = region_px.y - PAD_PX;
        let w = region_px.width + PAD_PX * 2;
        let h = region_px.height + PAD_PX * 2;

        let cls = to_wide_null(FRAME_CLASS);
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_LAYERED
                    | WS_EX_TRANSPARENT
                    | WS_EX_TOPMOST
                    | WS_EX_TOOLWINDOW
                    | WS_EX_NOACTIVATE,
                PCWSTR(cls.as_ptr()),
                PCWSTR::null(),
                WS_POPUP,
                x,
                y,
                w,
                h,
                None,
                None,
                module_handle(),
                None,
            )
            .ok()?
        };

        exclude_from_capture(hwnd);
        let dpi = window_dpi(hwnd);
        let surface = LayeredSurface::new(&ctx, w, h, dpi).ok()?;

        let mut frame = Self {
            hwnd,
            surface,
            width_dip: px_to_dip(w, dpi),
            height_dip: px_to_dip(h, dpi),
            pos_px: POINT { x, y },
        };
        frame.set_paused(false);
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
        Some(frame)
    }

    pub fn set_paused(&mut self, paused: bool) {
        let color = if paused {
            theme::PAUSE_AMBER
        } else {
            theme::RECORD_ROSE
        };
        let rect = D2D_RECT_F {
            left: 1.5,
            top: 1.5,
            right: (self.width_dip - 1.5).max(2.0),
            bottom: (self.height_dip - 1.5).max(2.0),
        };
        let _ = self.surface.draw_and_present(self.hwnd, Some(self.pos_px), |dc_rt| {
            let rt: ID2D1RenderTarget = dc_rt.clone().into();
            unsafe {
                rt.Clear(Some(&theme::TRANSPARENT));
                if let Ok(brush) = rt.CreateSolidColorBrush(&color, None) {
                    rt.DrawRectangle(&rect, &brush, 2.0, None);
                }
            }
        });
    }
}

impl Drop for RecordingFrame {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

unsafe extern "system" fn frame_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

// ============================================================
// 2. Draggable Recording Control Bar
// ============================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum BarHit {
    PauseResume,
    Stop,
    Cancel,
}

struct BarState {
    owner_hwnd: HWND,
    ctx: D2dContext,
    icons: IconCache,
    surface: LayeredSurface,

    elapsed_secs: u64,
    paused: bool,
    resolution_text: String,
    sys_audio: bool,
    mic_audio: bool,

    panel_rect: UiRect,
    pause_rect: UiRect,
    stop_rect: UiRect,
    cancel_rect: UiRect,

    hovered: Option<BarHit>,
    pressed: Option<BarHit>,
    smooth: SmoothTracker<BarHit>,
    last_tick: Instant,
    pacer: Option<VsyncPacer>,
    tracking_mouse: bool,
    dragging: bool,
    drag_offset: POINT,
}

pub struct RecordingControlBar {
    hwnd: HWND,
}

impl RecordingControlBar {
    pub fn show(
        owner_hwnd: HWND,
        region_px: CaptureRegion,
        sys_audio: bool,
        mic_audio: bool,
    ) -> Option<Self> {
        let _ = register_window_class(BAR_CLASS, Some(bar_wnd_proc));
        let ctx = D2dContext::new().ok()?;

        let pad = 12.0f32;
        let panel_w = 524.0f32;
        let panel_h = 46.0f32;
        let total_w = panel_w + pad * 2.0;
        let total_h = panel_h + pad * 2.0;

        let panel_rect = UiRect::new(pad, pad, panel_w, panel_h);
        let btn_y = panel_rect.y + 7.0;
        let cancel_rect = UiRect::new(panel_rect.right() - 8.0 - 84.0, btn_y, 84.0, 32.0);
        let stop_rect = UiRect::new(cancel_rect.x - 6.0 - 78.0, btn_y, 78.0, 32.0);
        let pause_rect = UiRect::new(stop_rect.x - 6.0 - 114.0, btn_y, 114.0, 32.0);

        let cls = to_wide_null(BAR_CLASS);
        let hwnd = unsafe {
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
            .ok()?
        };

        exclude_from_capture(hwnd);
        let dpi = window_dpi(hwnd);
        let w_px = dip_to_px(total_w, dpi);
        let h_px = dip_to_px(total_h, dpi);
        let surface = LayeredSurface::new(&ctx, w_px, h_px, dpi).ok()?;

        // Place bar neatly below or above the recorded region on the same monitor
        let wa = work_area_for_region(region_px);
        let center_x = region_px.x + (region_px.width - w_px) / 2;
        let x_px = center_x.clamp(wa.left + 8, (wa.right - w_px - 8).max(wa.left + 8));
        let mut y_px = region_px.bottom() + dip_to_px(8.0, dpi);
        if y_px + h_px > wa.bottom {
            y_px = region_px.y - h_px - dip_to_px(8.0, dpi);
        }
        if y_px < wa.top {
            y_px = wa.bottom - h_px - dip_to_px(12.0, dpi);
        }

        let state = Box::new(BarState {
            owner_hwnd,
            ctx,
            icons: IconCache::new(),
            surface,
            elapsed_secs: 0,
            paused: false,
            resolution_text: format!("{}×{}", region_px.width, region_px.height),
            sys_audio,
            mic_audio,
            panel_rect,
            pause_rect,
            stop_rect,
            cancel_rect,
            hovered: None,
            pressed: None,
            smooth: SmoothTracker::new(),
            last_tick: Instant::now(),
            pacer: None,
            tracking_mouse: false,
            dragging: false,
            drag_offset: POINT::default(),
        });

        let ptr = Box::into_raw(state);
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, ptr as isize);
            render_bar(hwnd, &mut *ptr, Some(POINT { x: x_px, y: y_px }), 0.008);
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }

        Some(Self { hwnd })
    }

    pub fn update(&self, elapsed_secs: u64, paused: bool) {
        unsafe {
            let ptr = GetWindowLongPtrW(self.hwnd, GWLP_USERDATA) as *mut BarState;
            if !ptr.is_null() {
                let st = &mut *ptr;
                if st.elapsed_secs != elapsed_secs || st.paused != paused {
                    st.elapsed_secs = elapsed_secs;
                    st.paused = paused;
                    render_bar(self.hwnd, st, None, 0.0);
                }
            }
        }
    }
}

impl Drop for RecordingControlBar {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

fn ensure_bar_pacer(hwnd: HWND, st: &mut BarState) {
    if st.pacer.is_none() {
        st.last_tick = Instant::now();
        st.pacer = Some(VsyncPacer::start(hwnd, WM_BAR_VSYNC));
    }
}

fn render_bar(hwnd: HWND, st: &mut BarState, pos: Option<POINT>, dt: f32) {
    if dt > 0.0 {
        let active = st.smooth.step(st.hovered, st.pressed, dt);
        if !active {
            st.pacer = None;
        }
    }
    let panel = st.panel_rect;
    let pause_rect = st.pause_rect;
    let stop_rect = st.stop_rect;
    let cancel_rect = st.cancel_rect;
    let paused = st.paused;
    let mins = st.elapsed_secs / 60;
    let secs = st.elapsed_secs % 60;
    let timer_str = format!("{mins:02}:{secs:02}");
    let res_text = &st.resolution_text;
    let sys_audio = st.sys_audio;
    let mic_audio = st.mic_audio;
    let smooth = &st.smooth;
    let ctx = &st.ctx;
    let icons = &mut st.icons;

    let _ = st.surface.draw_and_present(hwnd, pos, |dc_rt| {
        let rt: ID2D1RenderTarget = dc_rt.clone().into();
        unsafe {
            rt.Clear(Some(&theme::TRANSPARENT));
        }
        draw_panel_surface(&rt, panel, theme::RADIUS_PANEL, true);

        // Drag grip
        icons.draw(
            &rt,
            ctx,
            IconName::MoreVert,
            panel.x + 6.0,
            panel.y + (panel.h - 15.0) * 0.5,
            15.0,
            theme::TEXT_MUTED,
            1.65,
        );

        // Status pill (recording / paused)
        let pill = UiRect::new(panel.x + 24.0, panel.y + 8.0, 74.0, 30.0);
        let (p_bg, p_br, dot_c) = if paused {
            (theme::PAUSE_SUBTLE_BG, theme::PAUSE_SUBTLE_BORDER, theme::PAUSE_AMBER)
        } else {
            (theme::RECORD_SUBTLE_BG, theme::RECORD_SUBTLE_BORDER, theme::RECORD_ROSE)
        };
        fill_rounded_rect(&rt, pill, 8.0, p_bg);
        stroke_rounded_rect(&rt, pill, 8.0, p_br, 1.0);
        unsafe {
            if let Ok(b) = rt.CreateSolidColorBrush(&dot_c, None) {
                rt.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: D2D_POINT_2F {
                            x: pill.x + 13.0,
                            y: pill.y + pill.h * 0.5,
                        },
                        radiusX: 4.0,
                        radiusY: 4.0,
                    },
                    &b,
                );
            }
        }
        draw_text(
            &rt,
            ctx,
            UiRect::new(pill.x + 23.0, pill.y, pill.w - 26.0, pill.h),
            &timer_str,
            &ctx.font_mono_12,
            theme::TEXT_PRIMARY,
            false,
            false,
        );

        // Resolution + audio icons (spaced cleanly before divider at pause_rect.x - 10)
        let res_rect = UiRect::new(pill.right() + 8.0, panel.y, 72.0, panel.h);
        draw_text(
            &rt,
            ctx,
            res_rect,
            res_text,
            &ctx.font_11,
            theme::TEXT_MUTED,
            false,
            false,
        );

        let mut ax = res_rect.right() + 4.0;
        let ay = panel.y + (panel.h - 14.0) * 0.5;
        if sys_audio {
            icons.draw(&rt, ctx, IconName::SoundHigh, ax, ay, 14.0, theme::SUCCESS_TEXT, 1.65);
            ax += 18.0;
        }
        if mic_audio {
            icons.draw(&rt, ctx, IconName::Microphone, ax, ay, 14.0, theme::SUCCESS_TEXT, 1.65);
        }
        if !sys_audio && !mic_audio {
            icons.draw(&rt, ctx, IconName::SoundOff, ax, ay, 14.0, theme::TEXT_MUTED, 1.65);
        }

        draw_divider_v(&rt, pause_rect.x - 9.0, panel.y + 11.0, panel.bottom() - 11.0);

        // Pause / Resume button
        draw_button_smooth(
            &rt, ctx, icons, pause_rect,
            Some(if paused { IconName::Play } else { IconName::Pause }),
            if paused { "Продолжить" } else { "Пауза" },
            if paused { ButtonStyle::PauseAmber } else { ButtonStyle::Secondary },
            smooth.hover_t(BarHit::PauseResume),
            smooth.press_t(BarHit::PauseResume),
            true, false,
        );

        // Stop button (filled white square icon matching v1.0.5 recording-and-tray.png 1-to-1)
        draw_button_smooth(
            &rt, ctx, icons, stop_rect, None, "",
            ButtonStyle::RecordDanger,
            smooth.hover_t(BarHit::Stop),
            smooth.press_t(BarHit::Stop),
            true, false,
        );
        fill_rounded_rect(
            &rt,
            UiRect::new(stop_rect.x + 14.0, stop_rect.y + (stop_rect.h - 10.0) * 0.5, 10.0, 10.0),
            2.0,
            theme::WHITE,
        );
        draw_text(
            &rt, ctx,
            UiRect::new(stop_rect.x + 31.0, stop_rect.y, stop_rect.w - 36.0, stop_rect.h),
            "Стоп", &ctx.font_12_semi, theme::WHITE, false, false,
        );

        // Cancel button
        let ch = smooth.hover_t(BarHit::Cancel);
        let cp = smooth.press_t(BarHit::Cancel);
        draw_button_smooth(
            &rt, ctx, icons, cancel_rect, Some(IconName::Trash), "Отмена",
            if ch > 0.05 || cp > 0.05 { ButtonStyle::DangerSubtle } else { ButtonStyle::Ghost },
            ch, cp, true, false,
        );
    });
}

fn bar_hit_test(st: &BarState, x: f32, y: f32) -> Option<BarHit> {
    if st.pause_rect.contains(x, y) {
        return Some(BarHit::PauseResume);
    }
    if st.stop_rect.contains(x, y) {
        return Some(BarHit::Stop);
    }
    if st.cancel_rect.contains(x, y) {
        return Some(BarHit::Cancel);
    }
    None
}

unsafe extern "system" fn bar_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut BarState;
    if !ptr.is_null() {
        if msg == WM_NCDESTROY {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            drop(Box::from_raw(ptr));
            return LRESULT(0);
        }

        let mut set_capture = false;
        let mut release_capture = false;
        let mut move_to: Option<(i32, i32)> = None;
        let mut post_action: Option<(HWND, usize)> = None;
        let mut handled: Option<LRESULT> = None;

        {
            let st = &mut *ptr;
            match msg {
                WM_BAR_VSYNC => {
                    let now = Instant::now();
                    let dt = (now - st.last_tick).as_secs_f32().clamp(0.001, 0.05);
                    st.last_tick = now;
                    render_bar(hwnd, st, None, dt);
                    handled = Some(LRESULT(0));
                }
                WM_MOUSEMOVE => {
                    if st.dragging {
                        let mut pt = POINT::default();
                        let _ = GetCursorPos(&mut pt);
                        move_to = Some((pt.x - st.drag_offset.x, pt.y - st.drag_offset.y));
                        handled = Some(LRESULT(0));
                    } else {
                        if !st.tracking_mouse {
                            let mut tme = TRACKMOUSEEVENT {
                                cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                                dwFlags: TME_LEAVE,
                                hwndTrack: hwnd,
                                dwHoverTime: 0,
                            };
                            let _ = TrackMouseEvent(&mut tme);
                            st.tracking_mouse = true;
                        }
                        let x = px_to_dip((lparam.0 & 0xFFFF) as i16 as i32, st.surface.dpi);
                        let y =
                            px_to_dip(((lparam.0 >> 16) & 0xFFFF) as i16 as i32, st.surface.dpi);
                        let h = bar_hit_test(st, x, y);
                        if h != st.hovered {
                            st.hovered = h;
                            ensure_bar_pacer(hwnd, st);
                        }
                        handled = Some(LRESULT(0));
                    }
                }
                WM_MOUSELEAVE => {
                    st.tracking_mouse = false;
                    if st.hovered.is_some() || st.pressed.is_some() {
                        st.hovered = None;
                        st.pressed = None;
                        ensure_bar_pacer(hwnd, st);
                    }
                    handled = Some(LRESULT(0));
                }
                WM_LBUTTONDOWN => {
                    let x = px_to_dip((lparam.0 & 0xFFFF) as i16 as i32, st.surface.dpi);
                    let y = px_to_dip(((lparam.0 >> 16) & 0xFFFF) as i16 as i32, st.surface.dpi);
                    if let Some(h) = bar_hit_test(st, x, y) {
                        st.pressed = Some(h);
                        ensure_bar_pacer(hwnd, st);
                    } else if st.panel_rect.contains(x, y) {
                        let mut cur = POINT::default();
                        let mut rc = RECT::default();
                        let _ = GetCursorPos(&mut cur);
                        let _ = GetWindowRect(hwnd, &mut rc);
                        st.dragging = true;
                        st.drag_offset = POINT {
                            x: cur.x - rc.left,
                            y: cur.y - rc.top,
                        };
                        set_capture = true;
                    }
                    handled = Some(LRESULT(0));
                }
                WM_LBUTTONUP => {
                    if st.dragging {
                        st.dragging = false;
                        release_capture = true;
                    } else {
                        let x = px_to_dip((lparam.0 & 0xFFFF) as i16 as i32, st.surface.dpi);
                        let y =
                            px_to_dip(((lparam.0 >> 16) & 0xFFFF) as i16 as i32, st.surface.dpi);
                        let hit = bar_hit_test(st, x, y);
                        if let (Some(p), Some(h)) = (st.pressed.take(), hit) {
                            if p == h {
                                let action = match h {
                                    BarHit::PauseResume => REC_ACTION_PAUSE_RESUME,
                                    BarHit::Stop => REC_ACTION_STOP,
                                    BarHit::Cancel => REC_ACTION_CANCEL,
                                };
                                post_action = Some((st.owner_hwnd, action));
                            }
                        }
                        ensure_bar_pacer(hwnd, st);
                    }
                    handled = Some(LRESULT(0));
                }
                WM_SETCURSOR => {
                    let id = if st.hovered.is_some() { IDC_HAND } else { IDC_SIZEALL };
                    if let Ok(cur) = LoadCursorW(None, id) {
                        SetCursor(cur);
                    }
                    handled = Some(LRESULT(1));
                }
                WM_CAPTURECHANGED => {
                    st.dragging = false;
                    st.pressed = None;
                    handled = Some(LRESULT(0));
                }
                _ => {}
            }
        }

        if let Some((nx, ny)) = move_to {
            let _ = SetWindowPos(hwnd, None, nx, ny, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        }
        if set_capture {
            SetCapture(hwnd);
        }
        if release_capture {
            let _ = ReleaseCapture();
        }
        if let Some((owner, action)) = post_action {
            let _ = PostMessageW(owner, WM_REC_ACTION, WPARAM(action), LPARAM(0));
        }
        if let Some(res) = handled {
            return res;
        }
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}
