//! Studio Graphite modal dialogs matching v1.0.5 (`ConfirmUninstallWindow.xaml` & `UpdateAvailableWindow.xaml`) 1-to-1.

use crate::platform::primary_work_area;
use ssr_core::ffmpeg::{install_ffmpeg, FfmpegProgress};
use ssr_core::paths::default_install_folder;
use ssr_core::settings::to_wide_null;
use ssr_core::updater::{
    apply_in_place_update, download_installer, download_portable_update, launch_installer,
    open_release_page, ReleaseUpdateInfo, SemVer,
};
use ssr_ui::d2d::{
    create_bitmap_from_bgra, decode_png_to_premul_bgra, set_layout_alignment, D2dContext,
};
use ssr_ui::iconoir::{IconCache, IconName};
use ssr_ui::theme;
use ssr_ui::widgets::{
    draw_button_smooth, draw_card, draw_divider_h, draw_icon_badge, draw_progress_bar, draw_text,
    draw_toggle_switch_animated, exp_approach, fill_rounded_rect, stroke_rounded_rect, ButtonStyle,
    SmoothTracker, UiRect,
};
use ssr_ui::win32_window::{
    apply_dark_titlebar, dip_to_px, module_handle, px_to_dip, register_window_class,
    run_vsync_modal_loop, window_dpi,
};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{D2D_POINT_2F, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::{
    ID2D1Bitmap, ID2D1HwndRenderTarget, ID2D1RenderTarget, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, D2D1_DRAW_TEXT_OPTIONS_CLIP,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_PARAGRAPH_ALIGNMENT_NEAR, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_METRICS,
};
use windows::Win32::Graphics::Gdi::{InvalidateRect, ValidateRect};
use windows::Win32::UI::HiDpi::AdjustWindowRectExForDpi;
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture, VK_ESCAPE};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetWindowLongPtrW, PostMessageW,
    SetForegroundWindow, SetWindowLongPtrW, SetWindowPos, ShowWindow, GWLP_USERDATA, SWP_NOZORDER,
    SW_SHOW, WM_CAPTURECHANGED, WM_CLOSE, WM_DESTROY, WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_PAINT, WS_CAPTION, WS_EX_APPWINDOW, WS_SYSMENU,
};

const LOGO_PNG_BYTES: &[u8] = include_bytes!("../../../assets/SeShotRec-logo.png");
const UNINSTALL_DLG_CLASS: &str = "SeShotRec_ConfirmUninstallDlg";
const UPDATE_DLG_CLASS: &str = "SeShotRec_UpdateAvailableDlg";
const FFMPEG_DLG_CLASS: &str = "SeShotRec_InstallFfmpegDlg";
const WM_FFMPEG_PROGRESS: u32 = 0x8000 + 60;
const WM_FFMPEG_DONE: u32 = 0x8000 + 61;

// ============================================================
// 1. Confirm Uninstall Dialog (matches ConfirmUninstallWindow.xaml 1-to-1)
// ============================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum UninstHit {
    ToggleSettings,
    Cancel,
    Confirm,
}

struct UninstState {
    ctx: D2dContext,
    rt: ID2D1HwndRenderTarget,
    icons: IconCache,
    dpi: f32,
    w_dip: f32,
    h_dip: f32,

    remove_settings: bool,
    switch_t: f32,
    toggle_rect: UiRect,
    cancel_rect: UiRect,
    confirm_rect: UiRect,
    hovered: Option<UninstHit>,
    pressed: Option<UninstHit>,
    smooth: SmoothTracker<UninstHit>,
    needs_anim: bool,
    dirty: bool,
    closed: bool,
    result: Option<bool>,
}

pub fn show_confirm_uninstall_dialog() -> Option<bool> {
    let _ = register_window_class(UNINSTALL_DLG_CLASS, Some(uninst_wnd_proc));
    let ctx = D2dContext::new().ok()?;

    let w_dip = 448.0f32;
    let h_dip = 286.0f32;
    let style = WS_CAPTION | WS_SYSMENU;
    let ex_style = WS_EX_APPWINDOW;

    let wa = primary_work_area();
    let title = to_wide_null("Удаление SeShotRec");
    let cls = to_wide_null(UNINSTALL_DLG_CLASS);

    let hwnd = unsafe {
        CreateWindowExW(
            ex_style,
            PCWSTR(cls.as_ptr()),
            PCWSTR(title.as_ptr()),
            style,
            0, 0, 468, 320,
            None, None, module_handle(), None,
        )
        .ok()?
    };

    apply_dark_titlebar(hwnd);
    let dpi = window_dpi(hwnd);
    let cw_px = dip_to_px(w_dip, dpi);
    let ch_px = dip_to_px(h_dip, dpi);

    let mut wr = RECT { left: 0, top: 0, right: cw_px, bottom: ch_px };
    unsafe {
        let _ = AdjustWindowRectExForDpi(&mut wr, style, false, ex_style, dpi as u32);
        let win_w = wr.right - wr.left;
        let win_h = wr.bottom - wr.top;
        let x = wa.left + (wa.right - wa.left - win_w) / 2;
        let y = wa.top + (wa.bottom - wa.top - win_h) / 2;
        let _ = SetWindowPos(hwnd, None, x, y, win_w, win_h, SWP_NOZORDER);
    }

    let rt = ctx.create_hwnd_target(hwnd, cw_px as u32, ch_px as u32, dpi).ok()?;

    let footer_y = h_dip - 62.0;
    let mut state = Box::new(UninstState {
        ctx,
        rt,
        icons: IconCache::new(),
        dpi,
        w_dip,
        h_dip,
        remove_settings: true,
        switch_t: 1.0,
        toggle_rect: UiRect::new(22.0, 140.0, w_dip - 44.0, 62.0),
        cancel_rect: UiRect::new(w_dip - 22.0 - 110.0 - 10.0 - 104.0, footer_y + 14.0, 104.0, 34.0),
        confirm_rect: UiRect::new(w_dip - 22.0 - 110.0, footer_y + 14.0, 110.0, 34.0),
        hovered: None,
        pressed: None,
        smooth: SmoothTracker::new(),
        needs_anim: false,
        dirty: true,
        closed: false,
        result: None,
    });

    let ptr: *mut UninstState = &mut *state;
    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, ptr as isize);
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        let _ = InvalidateRect(hwnd, None, false);

        run_vsync_modal_loop(
            || (*ptr).closed,
            || (*ptr).needs_anim || (*ptr).dirty,
            |dt| {
                let st = &mut *ptr;
                let mut active = st.smooth.step(st.hovered, st.pressed, dt);
                let (ns, sm) = exp_approach(st.switch_t, if st.remove_settings { 1.0 } else { 0.0 }, 22.0, dt, 0.004);
                st.switch_t = ns;
                active |= sm;
                st.needs_anim = active;
                st.render();
                st.dirty = false;
            },
        );
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
    }

    state.result
}

impl UninstState {
    fn hit(&self, x: f32, y: f32) -> Option<UninstHit> {
        if self.toggle_rect.contains(x, y) { return Some(UninstHit::ToggleSettings); }
        if self.cancel_rect.contains(x, y) { return Some(UninstHit::Cancel); }
        if self.confirm_rect.contains(x, y) { return Some(UninstHit::Confirm); }
        None
    }

    fn render(&mut self) {
        let rt: ID2D1RenderTarget = self.rt.clone().into();
        let footer_y = self.h_dip - 62.0;
        unsafe {
            rt.BeginDraw();
            rt.Clear(Some(&theme::CANVAS_BG));

            draw_icon_badge(
                &rt, &self.ctx, &mut self.icons,
                UiRect::new(22.0, 20.0, 40.0, 40.0), 10.0,
                IconName::Trash, 18.0,
                theme::RECORD_SUBTLE_BG, theme::RECORD_SUBTLE_BORDER, theme::RECORD_TEXT,
            );
            draw_text(&rt, &self.ctx, UiRect::new(76.0, 19.0, self.w_dip - 98.0, 22.0), "Удалить SeShotRec?", &self.ctx.font_14_semi, theme::TEXT_PRIMARY, false, false);
            draw_text(&rt, &self.ctx, UiRect::new(76.0, 41.0, self.w_dip - 98.0, 18.0), "Программа, ярлыки и автозапуск будут удалены", &self.ctx.font_12, theme::TEXT_MUTED, false, false);

            draw_text(
                &rt, &self.ctx,
                UiRect::new(22.0, 76.0, self.w_dip - 44.0, 48.0),
                "Все ваши сохранённые скриншоты и записанные видео останутся в своих папках и не будут затронуты.",
                &self.ctx.font_13, theme::TEXT_SECONDARY, false, true,
            );

            // Settings deletion switch card
            draw_card(&rt, self.toggle_rect);
            draw_text(&rt, &self.ctx, UiRect::new(self.toggle_rect.x + 14.0, self.toggle_rect.y + 11.0, self.toggle_rect.w - 76.0, 20.0), "Удалить также файл настроек", &self.ctx.font_13_semi, theme::TEXT_PRIMARY, false, false);
            draw_text(&rt, &self.ctx, UiRect::new(self.toggle_rect.x + 14.0, self.toggle_rect.y + 32.0, self.toggle_rect.w - 76.0, 18.0), "Очистит папку %AppData%\\SeShotRec", &self.ctx.font_12, theme::TEXT_MUTED, false, false);
            draw_toggle_switch_animated(
                &rt,
                UiRect::new(self.toggle_rect.right() - 56.0, self.toggle_rect.y + 16.0, 44.0, 30.0),
                self.switch_t,
                self.hovered == Some(UninstHit::ToggleSettings),
            );

            // Footer (`CardBg`)
            fill_rounded_rect(&rt, UiRect::new(0.0, footer_y, self.w_dip, 62.0), 0.0, theme::CARD_BG);
            draw_divider_h(&rt, 0.0, self.w_dip, footer_y + 0.5);
            draw_button_smooth(&rt, &self.ctx, &mut self.icons, self.cancel_rect, None, "Отмена", ButtonStyle::Secondary, self.smooth.hover_t(UninstHit::Cancel), self.smooth.press_t(UninstHit::Cancel), true, false);
            draw_button_smooth(&rt, &self.ctx, &mut self.icons, self.confirm_rect, Some(IconName::Trash), "Удалить", ButtonStyle::RecordDanger, self.smooth.hover_t(UninstHit::Confirm), self.smooth.press_t(UninstHit::Confirm), true, false);

            let _ = rt.EndDraw(None, None);
        }
    }
}

unsafe extern "system" fn uninst_wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut UninstState;
    if !ptr.is_null() {
        let mut destroy_win = false;
        let mut handled: Option<LRESULT> = None;
        {
            let st = &mut *ptr;
            match msg {
                WM_ERASEBKGND => handled = Some(LRESULT(1)),
                WM_PAINT => {
                    st.render();
                    let _ = ValidateRect(hwnd, None);
                    handled = Some(LRESULT(0));
                }
                WM_KEYDOWN if wparam.0 as u16 == VK_ESCAPE.0 => {
                    destroy_win = true;
                    handled = Some(LRESULT(0));
                }
                WM_MOUSEMOVE => {
                    let x = px_to_dip((lparam.0 & 0xFFFF) as i16 as i32, st.dpi);
                    let y = px_to_dip(((lparam.0 >> 16) & 0xFFFF) as i16 as i32, st.dpi);
                    let h = st.hit(x, y);
                    if h != st.hovered {
                        st.hovered = h;
                        st.needs_anim = true;
                        st.dirty = true;
                    }
                    handled = Some(LRESULT(0));
                }
                WM_LBUTTONDOWN => {
                    let x = px_to_dip((lparam.0 & 0xFFFF) as i16 as i32, st.dpi);
                    let y = px_to_dip(((lparam.0 >> 16) & 0xFFFF) as i16 as i32, st.dpi);
                    st.pressed = st.hit(x, y);
                    st.needs_anim = true;
                    st.dirty = true;
                    handled = Some(LRESULT(0));
                }
                WM_LBUTTONUP => {
                    let x = px_to_dip((lparam.0 & 0xFFFF) as i16 as i32, st.dpi);
                    let y = px_to_dip(((lparam.0 >> 16) & 0xFFFF) as i16 as i32, st.dpi);
                    if let (Some(p), Some(h)) = (st.pressed.take(), st.hit(x, y)) {
                        if p == h {
                            match h {
                                UninstHit::ToggleSettings => {
                                    st.remove_settings = !st.remove_settings;
                                }
                                UninstHit::Cancel => {
                                    st.result = None;
                                    destroy_win = true;
                                }
                                UninstHit::Confirm => {
                                    st.result = Some(st.remove_settings);
                                    destroy_win = true;
                                }
                            }
                        }
                    }
                    st.needs_anim = true;
                    st.dirty = true;
                    handled = Some(LRESULT(0));
                }
                WM_CLOSE => {
                    destroy_win = true;
                    handled = Some(LRESULT(0));
                }
                WM_DESTROY => {
                    st.closed = true;
                    handled = Some(LRESULT(0));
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

// ============================================================
// 2. Update Available Dialog (matches UpdateAvailableWindow.xaml 1-to-1)
// ============================================================

const WM_DL_PROGRESS: u32 = 0x8000 + 30;
const WM_DL_FINISHED: u32 = 0x8000 + 31;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateDialogOutcome {
    Closed,
    Postpone,
    LaunchedInstaller,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum UpdHit {
    OpenGithub,
    Postpone,
    UpdateNow,
}

struct UpdateState {
    ctx: D2dContext,
    rt: ID2D1HwndRenderTarget,
    icons: IconCache,
    logo: Option<ID2D1Bitmap>,
    dpi: f32,
    w_dip: f32,
    h_dip: f32,

    info: ReleaseUpdateInfo,
    downloading: bool,
    using_direct_update: bool,
    progress: Arc<AtomicU32>,
    dl_result: Arc<Mutex<Option<Result<PathBuf, String>>>>,
    status_text: String,
    is_error: bool,

    notes_scroll_y: f32,
    notes_target_scroll_y: f32,
    notes_max_scroll: f32,
    notes_viewport: UiRect,
    notes_sb_track: UiRect,
    notes_sb_thumb: UiRect,
    scrollbar_hovered: bool,
    dragging_scrollbar: bool,
    scrollbar_drag_offset: f32,

    github_rect: UiRect,
    postpone_rect: UiRect,
    update_rect: UiRect,
    hovered: Option<UpdHit>,
    pressed: Option<UpdHit>,
    smooth: SmoothTracker<UpdHit>,
    display_pct: f32,
    needs_anim: bool,
    dirty: bool,
    closed: bool,
    outcome: UpdateDialogOutcome,
}

pub fn show_update_available_dialog(info: ReleaseUpdateInfo) -> UpdateDialogOutcome {
    let _ = register_window_class(UPDATE_DLG_CLASS, Some(update_wnd_proc));
    let Ok(ctx) = D2dContext::new() else {
        return UpdateDialogOutcome::Closed;
    };

    let w_dip = 496.0f32;
    let h_dip = 398.0f32;
    let style = WS_CAPTION | WS_SYSMENU;
    let ex_style = WS_EX_APPWINDOW;

    let wa = primary_work_area();
    let title = to_wide_null("Доступно обновление — SeShotRec");
    let cls = to_wide_null(UPDATE_DLG_CLASS);

    let Ok(hwnd) = (unsafe {
        CreateWindowExW(
            ex_style,
            PCWSTR(cls.as_ptr()),
            PCWSTR(title.as_ptr()),
            style,
            0, 0, 516, 438,
            None, None, module_handle(), None,
        )
    }) else {
        return UpdateDialogOutcome::Closed;
    };

    apply_dark_titlebar(hwnd);
    let dpi = window_dpi(hwnd);
    let cw_px = dip_to_px(w_dip, dpi);
    let ch_px = dip_to_px(h_dip, dpi);

    let mut wr = RECT { left: 0, top: 0, right: cw_px, bottom: ch_px };
    unsafe {
        let _ = AdjustWindowRectExForDpi(&mut wr, style, false, ex_style, dpi as u32);
        let win_w = wr.right - wr.left;
        let win_h = wr.bottom - wr.top;
        let x = wa.left + (wa.right - wa.left - win_w) / 2;
        let y = wa.top + (wa.bottom - wa.top - win_h) / 2;
        let _ = SetWindowPos(hwnd, None, x, y, win_w, win_h, SWP_NOZORDER);
    }

    let Ok(rt) = ctx.create_hwnd_target(hwnd, cw_px as u32, ch_px as u32, dpi) else {
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
        return UpdateDialogOutcome::Closed;
    };

    let base_rt: ID2D1RenderTarget = rt.clone().into();
    let logo = decode_png_to_premul_bgra(LOGO_PNG_BYTES)
        .ok()
        .and_then(|(w, h, px)| create_bitmap_from_bgra(&base_rt, w, h, &px).ok());

    let footer_y = h_dip - 62.0;
    let btn_y = footer_y + 14.0;
    let mut state = Box::new(UpdateState {
        ctx,
        rt,
        icons: IconCache::new(),
        logo,
        dpi,
        w_dip,
        h_dip,
        info,
        downloading: false,
        using_direct_update: false,
        progress: Arc::new(AtomicU32::new(0)),
        dl_result: Arc::new(Mutex::new(None)),
        status_text: String::new(),
        is_error: false,
        notes_scroll_y: 0.0,
        notes_target_scroll_y: 0.0,
        notes_max_scroll: 0.0,
        notes_viewport: UiRect::default(),
        notes_sb_track: UiRect::default(),
        notes_sb_thumb: UiRect::default(),
        scrollbar_hovered: false,
        dragging_scrollbar: false,
        scrollbar_drag_offset: 0.0,
        github_rect: UiRect::new(22.0, btn_y, 112.0, 34.0),
        postpone_rect: UiRect::new(w_dip - 22.0 - 122.0 - 10.0 - 112.0, btn_y, 112.0, 34.0),
        update_rect: UiRect::new(w_dip - 22.0 - 122.0, btn_y, 122.0, 34.0),
        hovered: None,
        pressed: None,
        smooth: SmoothTracker::new(),
        display_pct: 0.0,
        needs_anim: false,
        dirty: true,
        closed: false,
        outcome: UpdateDialogOutcome::Closed,
    });

    let ptr: *mut UpdateState = &mut *state;
    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, ptr as isize);
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        let _ = InvalidateRect(hwnd, None, false);

        run_vsync_modal_loop(
            || (*ptr).closed,
            || (*ptr).needs_anim || (*ptr).dirty,
            |dt| {
                let st = &mut *ptr;
                let mut active = st.smooth.step(st.hovered, st.pressed, dt);
                let (ns, sm) = exp_approach(
                    st.notes_scroll_y,
                    st.notes_target_scroll_y,
                    22.0,
                    dt,
                    0.25,
                );
                st.notes_scroll_y = ns;
                active |= sm;
                if st.downloading {
                    let target = (st.progress.load(Ordering::Relaxed) as f32) / 1000.0;
                    let (np, mp) = exp_approach(st.display_pct, target, 14.0, dt, 0.002);
                    st.display_pct = np;
                    active |= mp;
                }
                st.needs_anim = active;
                st.render();
                st.dirty = false;
            },
        );
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
    }

    state.outcome
}

impl UpdateState {
    fn hit(&self, x: f32, y: f32) -> Option<UpdHit> {
        if self.github_rect.contains(x, y) { return Some(UpdHit::OpenGithub); }
        if self.postpone_rect.contains(x, y) { return Some(UpdHit::Postpone); }
        if self.update_rect.contains(x, y) { return Some(UpdHit::UpdateNow); }
        None
    }

    fn start_download(&mut self, hwnd: HWND) {
        if self.downloading {
            return;
        }
        if !self.info.has_any_download() {
            open_release_page(Some(&self.info.html_url));
            return;
        }
        let direct = self.info.has_direct_update();
        self.downloading = true;
        self.using_direct_update = direct;
        self.is_error = false;
        self.status_text = if direct {
            "Загрузка обновления…".to_string()
        } else {
            "Загрузка установщика…".to_string()
        };
        self.progress.store(0, Ordering::Relaxed);
        self.display_pct = 0.0;

        let info = self.info.clone();
        let prog = self.progress.clone();
        let res_slot = self.dl_result.clone();
        let hwnd_raw = hwnd.0 as isize;

        thread::spawn(move || {
            let on_prog = |pct: f64| {
                prog.store((pct * 10.0) as u32, Ordering::Relaxed);
                unsafe {
                    let _ = PostMessageW(
                        HWND(hwnd_raw as *mut _),
                        WM_DL_PROGRESS,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            };
            let res = if direct {
                download_portable_update(&info, on_prog)
            } else {
                download_installer(&info, on_prog)
            };
            if let Ok(mut g) = res_slot.lock() {
                *g = Some(res);
            }
            unsafe {
                let _ = PostMessageW(
                    HWND(hwnd_raw as *mut _),
                    WM_DL_FINISHED,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        });
    }

    fn render(&mut self) {
        let rt: ID2D1RenderTarget = self.rt.clone().into();
        let header_h = 78.0f32;
        let footer_y = self.h_dip - 62.0;

        unsafe {
            rt.BeginDraw();
            rt.Clear(Some(&theme::CANVAS_BG));

            // Header (`CardBg`)
            fill_rounded_rect(&rt, UiRect::new(0.0, 0.0, self.w_dip, header_h), 0.0, theme::CARD_BG);
            if let Some(bmp) = &self.logo {
                let rc = D2D_RECT_F { left: 22.0, top: 19.0, right: 62.0, bottom: 59.0 };
                rt.DrawBitmap(bmp, Some(&rc), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
            }
            draw_text(&rt, &self.ctx, UiRect::new(76.0, 16.0, self.w_dip - 96.0, 22.0), "Доступно обновление SeShotRec", &self.ctx.font_14_semi, theme::TEXT_PRIMARY, false, false);

            // Version pills: [v2.0.0] -> [v2.1.0]
            let cur_v = SemVer::current().display_tag();
            let p1 = UiRect::new(76.0, 44.0, 58.0, 21.0);
            fill_rounded_rect(&rt, p1, 6.0, theme::CONTROL_BG);
            stroke_rounded_rect(&rt, p1, 6.0, theme::PANEL_BORDER, 1.0);
            draw_text(&rt, &self.ctx, p1, &cur_v, &self.ctx.font_11, theme::TEXT_MUTED, true, false);

            draw_text(&rt, &self.ctx, UiRect::new(p1.right() + 6.0, 44.0, 16.0, 21.0), "→", &self.ctx.font_12, theme::TEXT_MUTED, true, false);

            let p2 = UiRect::new(p1.right() + 26.0, 44.0, 62.0, 21.0);
            fill_rounded_rect(&rt, p2, 6.0, theme::SUCCESS_SUBTLE_BG);
            stroke_rounded_rect(&rt, p2, 6.0, theme::SUCCESS_SUBTLE_BORDER, 1.0);
            draw_text(&rt, &self.ctx, p2, &self.info.tag_name, &self.ctx.font_11, theme::SUCCESS_TEXT, true, false);
            draw_divider_h(&rt, 0.0, self.w_dip, header_h - 0.5);

            // Body: "Что нового" card (scrollable)
            let notes_card = UiRect::new(22.0, header_h + 18.0, self.w_dip - 44.0, 168.0);
            draw_card(&rt, notes_card);
            draw_text(&rt, &self.ctx, UiRect::new(notes_card.x + 16.0, notes_card.y + 12.0, 200.0, 20.0), "Что нового", &self.ctx.font_13_semi, theme::TEXT_PRIMARY, false, false);
            let notes = if self.info.release_notes.is_empty() {
                "Улучшения стабильности и производительности."
            } else {
                &self.info.release_notes
            };
            let viewport = UiRect::new(
                notes_card.x + 16.0,
                notes_card.y + 36.0,
                notes_card.w - 36.0,
                notes_card.h - 46.0,
            );
            self.notes_viewport = viewport;

            if let Ok(layout) = self.ctx.create_text_layout(notes, &self.ctx.font_12, viewport.w, 10000.0, true) {
                set_layout_alignment(&layout, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
                let mut metrics = DWRITE_TEXT_METRICS::default();
                let content_h = if layout.GetMetrics(&mut metrics).is_ok() {
                    metrics.height + 6.0
                } else {
                    viewport.h
                };
                self.notes_max_scroll = (content_h - viewport.h).max(0.0);
                self.notes_target_scroll_y = self.notes_target_scroll_y.clamp(0.0, self.notes_max_scroll);
                self.notes_scroll_y = self.notes_scroll_y.clamp(0.0, self.notes_max_scroll);

                rt.PushAxisAlignedClip(&viewport.to_d2d(), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                if let Ok(brush) = rt.CreateSolidColorBrush(&theme::TEXT_SECONDARY, None) {
                    rt.DrawTextLayout(
                        D2D_POINT_2F {
                            x: viewport.x,
                            y: viewport.y - self.notes_scroll_y,
                        },
                        &layout,
                        &brush,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    );
                }
                rt.PopAxisAlignedClip();

                if self.notes_max_scroll > 0.5 {
                    let track = UiRect::new(notes_card.right() - 12.0, viewport.y, 5.0, viewport.h);
                    let ratio = (viewport.h / content_h).clamp(0.18, 1.0);
                    let thumb_h = (track.h * ratio).max(24.0);
                    let frac = (self.notes_scroll_y / self.notes_max_scroll).clamp(0.0, 1.0);
                    let thumb_y = track.y + frac * (track.h - thumb_h);
                    let thumb = UiRect::new(track.x, thumb_y, track.w, thumb_h);
                    self.notes_sb_track = track;
                    self.notes_sb_thumb = thumb;

                    let sb_col = if self.dragging_scrollbar || self.scrollbar_hovered {
                        theme::TEXT_MUTED
                    } else {
                        theme::PANEL_BORDER
                    };
                    fill_rounded_rect(&rt, thumb, 2.5, sb_col);
                } else {
                    self.notes_sb_track = UiRect::default();
                    self.notes_sb_thumb = UiRect::default();
                }
            }

            // Download progress or error banner
            let pct = self.display_pct;
            if self.downloading {
                let dl_card = UiRect::new(22.0, notes_card.bottom() + 12.0, self.w_dip - 44.0, 52.0);
                draw_card(&rt, dl_card);
                draw_text(&rt, &self.ctx, UiRect::new(dl_card.x + 14.0, dl_card.y + 10.0, 260.0, 18.0), &self.status_text, &self.ctx.font_12, theme::TEXT_PRIMARY, false, false);
                draw_text(&rt, &self.ctx, UiRect::new(dl_card.right() - 60.0, dl_card.y + 10.0, 46.0, 18.0), &format!("{}%", (pct * 100.0).round() as u32), &self.ctx.font_mono_12, theme::TEXT_SECONDARY, true, false);
                draw_progress_bar(&rt, UiRect::new(dl_card.x + 14.0, dl_card.y + 34.0, dl_card.w - 28.0, 7.0), pct);
            } else if !self.status_text.is_empty() && self.is_error {
                let err_r = UiRect::new(22.0, notes_card.bottom() + 12.0, self.w_dip - 44.0, 40.0);
                fill_rounded_rect(&rt, err_r, 10.0, theme::RECORD_SUBTLE_BG);
                stroke_rounded_rect(&rt, err_r, 10.0, theme::RECORD_SUBTLE_BORDER, 1.0);
                self.icons.draw(&rt, &self.ctx, IconName::WarningCircle, err_r.x + 12.0, err_r.y + 12.0, 15.0, theme::RECORD_TEXT, 1.65);
                draw_text(&rt, &self.ctx, UiRect::new(err_r.x + 34.0, err_r.y + 4.0, err_r.w - 44.0, err_r.h - 8.0), &self.status_text, &self.ctx.font_12, theme::RECORD_TEXT, false, true);
            }

            // Footer (`CardBg`)
            fill_rounded_rect(&rt, UiRect::new(0.0, footer_y, self.w_dip, 62.0), 0.0, theme::CARD_BG);
            draw_divider_h(&rt, 0.0, self.w_dip, footer_y + 0.5);
            draw_button_smooth(&rt, &self.ctx, &mut self.icons, self.github_rect, Some(IconName::OpenNewWindow), "На GitHub", ButtonStyle::Ghost, self.smooth.hover_t(UpdHit::OpenGithub), self.smooth.press_t(UpdHit::OpenGithub), true, false);
            draw_button_smooth(&rt, &self.ctx, &mut self.icons, self.postpone_rect, None, "Отложить", ButtonStyle::Secondary, self.smooth.hover_t(UpdHit::Postpone), self.smooth.press_t(UpdHit::Postpone), !self.downloading, false);
            draw_button_smooth(&rt, &self.ctx, &mut self.icons, self.update_rect, Some(IconName::CloudDownload), if self.downloading { "Загрузка…" } else { "Обновить" }, ButtonStyle::PrimarySatin, self.smooth.hover_t(UpdHit::UpdateNow), self.smooth.press_t(UpdHit::UpdateNow), !self.downloading, false);

            let _ = rt.EndDraw(None, None);
        }
    }
}

unsafe extern "system" fn update_wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut UpdateState;
    if !ptr.is_null() {
        let mut destroy_win = false;
        let mut capture_op: Option<bool> = None;
        let mut handled: Option<LRESULT> = None;
        {
            let st = &mut *ptr;
            match msg {
                WM_ERASEBKGND => handled = Some(LRESULT(1)),
                WM_PAINT => {
                    st.render();
                    let _ = ValidateRect(hwnd, None);
                    handled = Some(LRESULT(0));
                }
                WM_DL_PROGRESS => {
                    st.needs_anim = true;
                    st.dirty = true;
                    handled = Some(LRESULT(0));
                }
                WM_DL_FINISHED => {
                    st.downloading = false;
                    let res = st.dl_result.lock().ok().and_then(|mut g| g.take());
                    if let Some(r) = res {
                        match r {
                            Ok(path) => {
                                let apply_res = if st.using_direct_update {
                                    apply_in_place_update(&path, &st.info.tag_name)
                                } else {
                                    launch_installer(&path)
                                };
                                match apply_res {
                                    Ok(()) => {
                                        st.outcome = UpdateDialogOutcome::LaunchedInstaller;
                                        destroy_win = true;
                                    }
                                    Err(e) => {
                                        st.is_error = true;
                                        st.status_text = e;
                                    }
                                }
                            }
                            Err(e) => {
                                st.is_error = true;
                                st.status_text = e;
                            }
                        }
                    }
                    st.dirty = true;
                    handled = Some(LRESULT(0));
                }
                WM_MOUSEWHEEL => {
                    if st.notes_max_scroll > 0.5 {
                        let delta = ((wparam.0 >> 16) as u16 as i16) as f32;
                        let step = -(delta / 120.0) * 38.0;
                        st.notes_target_scroll_y =
                            (st.notes_target_scroll_y + step).clamp(0.0, st.notes_max_scroll);
                        st.needs_anim = true;
                        st.dirty = true;
                    }
                    handled = Some(LRESULT(0));
                }
                WM_KEYDOWN if wparam.0 as u16 == VK_ESCAPE.0 && !st.downloading => {
                    destroy_win = true;
                    handled = Some(LRESULT(0));
                }
                WM_MOUSEMOVE => {
                    let x = px_to_dip((lparam.0 & 0xFFFF) as i16 as i32, st.dpi);
                    let y = px_to_dip(((lparam.0 >> 16) & 0xFFFF) as i16 as i32, st.dpi);
                    if st.dragging_scrollbar && st.notes_max_scroll > 0.5 {
                        let avail = (st.notes_sb_track.h - st.notes_sb_thumb.h).max(1.0);
                        let rel = (y - st.notes_sb_track.y - st.scrollbar_drag_offset).clamp(0.0, avail);
                        let new_scroll = (rel / avail) * st.notes_max_scroll;
                        st.notes_scroll_y = new_scroll;
                        st.notes_target_scroll_y = new_scroll;
                        st.dirty = true;
                    } else {
                        let sb_hit = st.notes_max_scroll > 0.5
                            && st.notes_sb_thumb.inset(-4.0).contains(x, y);
                        if sb_hit != st.scrollbar_hovered {
                            st.scrollbar_hovered = sb_hit;
                            st.dirty = true;
                        }
                        let h = st.hit(x, y);
                        if h != st.hovered {
                            st.hovered = h;
                            st.needs_anim = true;
                            st.dirty = true;
                        }
                    }
                    handled = Some(LRESULT(0));
                }
                WM_LBUTTONDOWN => {
                    let x = px_to_dip((lparam.0 & 0xFFFF) as i16 as i32, st.dpi);
                    let y = px_to_dip(((lparam.0 >> 16) & 0xFFFF) as i16 as i32, st.dpi);
                    if st.notes_max_scroll > 0.5 && st.notes_sb_thumb.inset(-4.0).contains(x, y) {
                        st.dragging_scrollbar = true;
                        st.scrollbar_drag_offset = y - st.notes_sb_thumb.y;
                        capture_op = Some(true);
                        st.dirty = true;
                    } else if st.notes_max_scroll > 0.5 && st.notes_sb_track.inset(-4.0).contains(x, y) {
                        let avail = (st.notes_sb_track.h - st.notes_sb_thumb.h).max(1.0);
                        let rel = (y - st.notes_sb_track.y - st.notes_sb_thumb.h * 0.5).clamp(0.0, avail);
                        st.notes_target_scroll_y = (rel / avail) * st.notes_max_scroll;
                        st.needs_anim = true;
                        st.dirty = true;
                    } else {
                        st.pressed = st.hit(x, y);
                        st.needs_anim = true;
                        st.dirty = true;
                    }
                    handled = Some(LRESULT(0));
                }
                WM_LBUTTONUP => {
                    let x = px_to_dip((lparam.0 & 0xFFFF) as i16 as i32, st.dpi);
                    let y = px_to_dip(((lparam.0 >> 16) & 0xFFFF) as i16 as i32, st.dpi);
                    if st.dragging_scrollbar {
                        st.dragging_scrollbar = false;
                        capture_op = Some(false);
                        st.dirty = true;
                    } else {
                        if let (Some(p), Some(h)) = (st.pressed.take(), st.hit(x, y)) {
                            if p == h {
                                match h {
                                    UpdHit::OpenGithub => open_release_page(Some(&st.info.html_url)),
                                    UpdHit::Postpone if !st.downloading => {
                                        st.outcome = UpdateDialogOutcome::Postpone;
                                        destroy_win = true;
                                    }
                                    UpdHit::UpdateNow if !st.downloading => st.start_download(hwnd),
                                    _ => {}
                                }
                            }
                        }
                        st.needs_anim = true;
                        st.dirty = true;
                    }
                    handled = Some(LRESULT(0));
                }
                WM_CAPTURECHANGED => {
                    if st.dragging_scrollbar {
                        st.dragging_scrollbar = false;
                        st.dirty = true;
                    }
                    handled = Some(LRESULT(0));
                }
                WM_CLOSE => {
                    destroy_win = true;
                    handled = Some(LRESULT(0));
                }
                WM_DESTROY => {
                    st.closed = true;
                    handled = Some(LRESULT(0));
                }
                _ => {}
            }
        }
        if let Some(cap) = capture_op {
            if cap {
                let _ = SetCapture(hwnd);
            } else {
                let _ = ReleaseCapture();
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

// ============================================================
// 3. FFmpeg Direct Installer Dialog (Studio Graphite)
// ============================================================

pub enum FfmpegDialogOutcome {
    Installed(PathBuf),
    Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FfmpegPhase {
    Prompt,
    Downloading,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum FfHit {
    Cancel,
    Action,
}

struct FfmpegDlgState {
    ctx: D2dContext,
    rt: ID2D1HwndRenderTarget,
    icons: IconCache,
    dpi: f32,
    w_dip: f32,
    h_dip: f32,

    phase: FfmpegPhase,
    error_message: String,
    progress_state: Arc<Mutex<FfmpegProgress>>,
    result_slot: Arc<Mutex<Option<Result<PathBuf, String>>>>,
    cancel_flag: Arc<AtomicBool>,
    display_pct: f32,

    cancel_rect: UiRect,
    action_rect: UiRect,
    hovered: Option<FfHit>,
    pressed: Option<FfHit>,
    smooth: SmoothTracker<FfHit>,
    needs_anim: bool,
    dirty: bool,
    closed: bool,
    outcome: FfmpegDialogOutcome,
}

pub fn show_ffmpeg_install_dialog(auto_start: bool) -> FfmpegDialogOutcome {
    let _ = register_window_class(FFMPEG_DLG_CLASS, Some(ffmpeg_wnd_proc));
    let Ok(ctx) = D2dContext::new() else {
        return FfmpegDialogOutcome::Cancelled;
    };

    let w_dip = 468.0f32;
    let h_dip = 272.0f32;
    let style = WS_CAPTION | WS_SYSMENU;
    let ex_style = WS_EX_APPWINDOW;

    let wa = primary_work_area();
    let title = to_wide_null("Установка FFmpeg — SeShotRec");
    let cls = to_wide_null(FFMPEG_DLG_CLASS);

    let Ok(hwnd) = (unsafe {
        CreateWindowExW(
            ex_style,
            PCWSTR(cls.as_ptr()),
            PCWSTR(title.as_ptr()),
            style,
            0,
            0,
            488,
            306,
            None,
            None,
            module_handle(),
            None,
        )
    }) else {
        return FfmpegDialogOutcome::Cancelled;
    };

    apply_dark_titlebar(hwnd);
    let dpi = window_dpi(hwnd);
    let cw_px = dip_to_px(w_dip, dpi);
    let ch_px = dip_to_px(h_dip, dpi);

    let mut wr = RECT {
        left: 0,
        top: 0,
        right: cw_px,
        bottom: ch_px,
    };
    unsafe {
        let _ = AdjustWindowRectExForDpi(&mut wr, style, false, ex_style, dpi as u32);
        let win_w = wr.right - wr.left;
        let win_h = wr.bottom - wr.top;
        let x = wa.left + (wa.right - wa.left - win_w) / 2;
        let y = wa.top + (wa.bottom - wa.top - win_h) / 2;
        let _ = SetWindowPos(hwnd, None, x, y, win_w, win_h, SWP_NOZORDER);
    }

    let Ok(rt) = ctx.create_hwnd_target(hwnd, cw_px as u32, ch_px as u32, dpi) else {
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
        return FfmpegDialogOutcome::Cancelled;
    };

    let footer_y = h_dip - 62.0;
    let action_w = 176.0;
    let cancel_w = 104.0;
    let mut state = Box::new(FfmpegDlgState {
        ctx,
        rt,
        icons: IconCache::new(),
        dpi,
        w_dip,
        h_dip,
        phase: FfmpegPhase::Prompt,
        error_message: String::new(),
        progress_state: Arc::new(Mutex::new(FfmpegProgress {
            percent: 0,
            downloaded_bytes: 0,
            total_bytes: None,
            status: "Подготовка к загрузке FFmpeg…".to_string(),
        })),
        result_slot: Arc::new(Mutex::new(None)),
        cancel_flag: Arc::new(AtomicBool::new(false)),
        display_pct: 0.0,
        action_rect: UiRect::new(w_dip - 22.0 - action_w, footer_y + 14.0, action_w, 34.0),
        cancel_rect: UiRect::new(
            w_dip - 22.0 - action_w - 10.0 - cancel_w,
            footer_y + 14.0,
            cancel_w,
            34.0,
        ),
        hovered: None,
        pressed: None,
        smooth: SmoothTracker::new(),
        needs_anim: false,
        dirty: true,
        closed: false,
        outcome: FfmpegDialogOutcome::Cancelled,
    });

    if auto_start {
        state.start_download(hwnd);
    }

    let ptr: *mut FfmpegDlgState = &mut *state;
    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, ptr as isize);
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        let _ = InvalidateRect(hwnd, None, false);

        run_vsync_modal_loop(
            || (*ptr).closed,
            || (*ptr).needs_anim || (*ptr).dirty,
            |dt| {
                let st = &mut *ptr;
                let mut active = st.smooth.step(st.hovered, st.pressed, dt);
                if st.phase == FfmpegPhase::Downloading {
                    let target = st
                        .progress_state
                        .lock()
                        .map(|g| g.percent as f32)
                        .unwrap_or(0.0);
                    let (np, mv) = exp_approach(st.display_pct, target, 12.0, dt, 0.15);
                    st.display_pct = np;
                    active |= mv;
                }
                st.needs_anim = active;
                st.render();
                st.dirty = false;
            },
        );
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
    }

    state.outcome
}

impl FfmpegDlgState {
    fn hit(&self, x: f32, y: f32) -> Option<FfHit> {
        if self.cancel_rect.contains(x, y) {
            return Some(FfHit::Cancel);
        }
        if self.phase != FfmpegPhase::Downloading && self.action_rect.contains(x, y) {
            return Some(FfHit::Action);
        }
        None
    }

    fn start_download(&mut self, hwnd: HWND) {
        if self.phase == FfmpegPhase::Downloading {
            return;
        }
        self.phase = FfmpegPhase::Downloading;
        self.error_message.clear();
        self.display_pct = 0.0;
        self.cancel_flag.store(false, Ordering::Relaxed);
        if let Ok(mut g) = self.progress_state.lock() {
            *g = FfmpegProgress {
                percent: 1,
                downloaded_bytes: 0,
                total_bytes: None,
                status: "Подготовка к загрузке FFmpeg…".to_string(),
            };
        }

        let target_base = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(Path::to_path_buf))
            .unwrap_or_else(default_install_folder);
        let cancel = self.cancel_flag.clone();
        let prog = self.progress_state.clone();
        let slot = self.result_slot.clone();
        let hwnd_raw = hwnd.0 as isize;

        thread::spawn(move || {
            let res = install_ffmpeg(&target_base, &cancel, |p| {
                if let Ok(mut g) = prog.lock() {
                    *g = p;
                }
                unsafe {
                    let _ = PostMessageW(
                        HWND(hwnd_raw as *mut _),
                        WM_FFMPEG_PROGRESS,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            });
            if let Ok(mut g) = slot.lock() {
                *g = Some(res);
            }
            unsafe {
                let _ = PostMessageW(
                    HWND(hwnd_raw as *mut _),
                    WM_FFMPEG_DONE,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        });
        self.needs_anim = true;
        self.dirty = true;
    }

    fn render(&mut self) {
        let rt: ID2D1RenderTarget = self.rt.clone().into();
        let footer_y = self.h_dip - 62.0;

        unsafe {
            rt.BeginDraw();
            rt.Clear(Some(&theme::CANVAS_BG));

            draw_icon_badge(
                &rt,
                &self.ctx,
                &mut self.icons,
                UiRect::new(22.0, 20.0, 40.0, 40.0),
                10.0,
                if self.phase == FfmpegPhase::Error {
                    IconName::WarningCircle
                } else {
                    IconName::VideoCamera
                },
                18.0,
                theme::RECORD_SUBTLE_BG,
                theme::RECORD_SUBTLE_BORDER,
                theme::RECORD_TEXT,
            );
            let title = match self.phase {
                FfmpegPhase::Prompt => "Для записи видео нужен FFmpeg",
                FfmpegPhase::Downloading => "Установка FFmpeg…",
                FfmpegPhase::Error => "Не удалось установить FFmpeg",
            };
            let subtitle = match self.phase {
                FfmpegPhase::Prompt => "Компонент видеозаписи не найден на этом ПК",
                FfmpegPhase::Downloading => "Загружается напрямую в папку программы",
                FfmpegPhase::Error => "Проверьте подключение к интернету и повторите попытку",
            };
            draw_text(
                &rt,
                &self.ctx,
                UiRect::new(76.0, 19.0, self.w_dip - 98.0, 22.0),
                title,
                &self.ctx.font_14_semi,
                theme::TEXT_PRIMARY,
                false,
                false,
            );
            draw_text(
                &rt,
                &self.ctx,
                UiRect::new(76.0, 41.0, self.w_dip - 98.0, 18.0),
                subtitle,
                &self.ctx.font_12,
                theme::TEXT_MUTED,
                false,
                false,
            );

            match self.phase {
                FfmpegPhase::Prompt => {
                    draw_text(
                        &rt,
                        &self.ctx,
                        UiRect::new(22.0, 82.0, self.w_dip - 44.0, 96.0),
                        "SeShotRec автоматически скачает официальную сборку FFmpeg (~114 МБ) напрямую с сервера и извлечёт только нужный ffmpeg.exe в папку программы.\n\nСторонние менеджеры пакетов и права администратора не требуются.",
                        &self.ctx.font_13,
                        theme::TEXT_SECONDARY,
                        false,
                        true,
                    );
                }
                FfmpegPhase::Downloading => {
                    let card = UiRect::new(22.0, 82.0, self.w_dip - 44.0, 96.0);
                    draw_card(&rt, card);
                    let (pct, status) = self
                        .progress_state
                        .lock()
                        .map(|g| (g.percent, g.status.clone()))
                        .unwrap_or((0, String::new()));
                    draw_text(
                        &rt,
                        &self.ctx,
                        UiRect::new(card.x + 18.0, card.y + 20.0, card.w - 36.0, 22.0),
                        &format!("{status} ({pct}%)"),
                        &self.ctx.font_12,
                        theme::TEXT_SECONDARY,
                        false,
                        false,
                    );
                    draw_progress_bar(
                        &rt,
                        UiRect::new(card.x + 18.0, card.y + 54.0, card.w - 36.0, 8.0),
                        self.display_pct / 100.0,
                    );
                }
                FfmpegPhase::Error => {
                    let card = UiRect::new(22.0, 82.0, self.w_dip - 44.0, 100.0);
                    fill_rounded_rect(&rt, card, 8.0, theme::RECORD_SUBTLE_BG);
                    stroke_rounded_rect(&rt, card, 8.0, theme::RECORD_SUBTLE_BORDER, 1.0);
                    draw_text(
                        &rt,
                        &self.ctx,
                        UiRect::new(card.x + 16.0, card.y + 14.0, card.w - 32.0, card.h - 28.0),
                        &self.error_message,
                        &self.ctx.font_12,
                        theme::TEXT_SECONDARY,
                        false,
                        true,
                    );
                }
            }

            // Footer (`CardBg`)
            fill_rounded_rect(&rt, UiRect::new(0.0, footer_y, self.w_dip, 62.0), 0.0, theme::CARD_BG);
            draw_divider_h(&rt, 0.0, self.w_dip, footer_y + 0.5);
            draw_button_smooth(
                &rt,
                &self.ctx,
                &mut self.icons,
                self.cancel_rect,
                None,
                "Отмена",
                ButtonStyle::Secondary,
                self.smooth.hover_t(FfHit::Cancel),
                self.smooth.press_t(FfHit::Cancel),
                true,
                false,
            );
            let (btn_icon, btn_text, btn_enabled) = match self.phase {
                FfmpegPhase::Prompt => (IconName::Download, "Установить FFmpeg", true),
                FfmpegPhase::Downloading => (IconName::Download, "Загрузка…", false),
                FfmpegPhase::Error => (IconName::RefreshDouble, "Повторить", true),
            };
            draw_button_smooth(
                &rt,
                &self.ctx,
                &mut self.icons,
                self.action_rect,
                Some(btn_icon),
                btn_text,
                ButtonStyle::PrimarySatin,
                self.smooth.hover_t(FfHit::Action),
                self.smooth.press_t(FfHit::Action),
                btn_enabled,
                false,
            );

            let _ = rt.EndDraw(None, None);
        }
    }
}

unsafe extern "system" fn ffmpeg_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut FfmpegDlgState;
    if !ptr.is_null() {
        let mut destroy_win = false;
        let mut handled: Option<LRESULT> = None;

        {
            let st = &mut *ptr;
            match msg {
                WM_ERASEBKGND => handled = Some(LRESULT(1)),
                WM_PAINT => {
                    st.render();
                    let _ = ValidateRect(hwnd, None);
                    handled = Some(LRESULT(0));
                }
                WM_FFMPEG_PROGRESS => {
                    st.needs_anim = true;
                    st.dirty = true;
                    handled = Some(LRESULT(0));
                }
                WM_FFMPEG_DONE => {
                    let res = st.result_slot.lock().ok().and_then(|mut g| g.take());
                    match res {
                        Some(Ok(path)) => {
                            st.outcome = FfmpegDialogOutcome::Installed(path);
                            destroy_win = true;
                        }
                        Some(Err(err)) => {
                            if st.cancel_flag.load(Ordering::Relaxed) {
                                st.outcome = FfmpegDialogOutcome::Cancelled;
                                destroy_win = true;
                            } else {
                                st.error_message = err;
                                st.phase = FfmpegPhase::Error;
                                st.dirty = true;
                            }
                        }
                        None => {}
                    }
                    handled = Some(LRESULT(0));
                }
                WM_KEYDOWN if wparam.0 as u16 == VK_ESCAPE.0 => {
                    st.cancel_flag.store(true, Ordering::Relaxed);
                    st.outcome = FfmpegDialogOutcome::Cancelled;
                    destroy_win = true;
                    handled = Some(LRESULT(0));
                }
                WM_MOUSEMOVE => {
                    let x = px_to_dip((lparam.0 & 0xFFFF) as i16 as i32, st.dpi);
                    let y = px_to_dip(((lparam.0 >> 16) & 0xFFFF) as i16 as i32, st.dpi);
                    let h = st.hit(x, y);
                    if h != st.hovered {
                        st.hovered = h;
                        st.needs_anim = true;
                        st.dirty = true;
                    }
                    handled = Some(LRESULT(0));
                }
                WM_LBUTTONDOWN => {
                    let x = px_to_dip((lparam.0 & 0xFFFF) as i16 as i32, st.dpi);
                    let y = px_to_dip(((lparam.0 >> 16) & 0xFFFF) as i16 as i32, st.dpi);
                    st.pressed = st.hit(x, y);
                    st.needs_anim = true;
                    st.dirty = true;
                    handled = Some(LRESULT(0));
                }
                WM_LBUTTONUP => {
                    let x = px_to_dip((lparam.0 & 0xFFFF) as i16 as i32, st.dpi);
                    let y = px_to_dip(((lparam.0 >> 16) & 0xFFFF) as i16 as i32, st.dpi);
                    if let (Some(p), Some(h)) = (st.pressed.take(), st.hit(x, y)) {
                        if p == h {
                            match h {
                                FfHit::Cancel => {
                                    st.cancel_flag.store(true, Ordering::Relaxed);
                                    st.outcome = FfmpegDialogOutcome::Cancelled;
                                    destroy_win = true;
                                }
                                FfHit::Action if st.phase != FfmpegPhase::Downloading => {
                                    st.start_download(hwnd);
                                }
                                _ => {}
                            }
                        }
                    }
                    st.needs_anim = true;
                    st.dirty = true;
                    handled = Some(LRESULT(0));
                }
                WM_CLOSE => {
                    st.cancel_flag.store(true, Ordering::Relaxed);
                    st.outcome = FfmpegDialogOutcome::Cancelled;
                    destroy_win = true;
                    handled = Some(LRESULT(0));
                }
                WM_DESTROY => {
                    st.cancel_flag.store(true, Ordering::Relaxed);
                    st.closed = true;
                    handled = Some(LRESULT(0));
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
