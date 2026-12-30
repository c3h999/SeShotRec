//! Studio Graphite modal dialogs matching v1.0.5 (`ConfirmUninstallWindow.xaml` & `UpdateAvailableWindow.xaml`) 1-to-1.

use crate::platform::primary_work_area;
use ssr_core::settings::to_wide_null;
use ssr_core::updater::{
    download_installer, launch_installer, open_release_page, ReleaseUpdateInfo, SemVer,
};
use ssr_ui::d2d::{create_bitmap_from_bgra, decode_png_to_premul_bgra, D2dContext};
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
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Direct2D::{
    ID2D1Bitmap, ID2D1HwndRenderTarget, ID2D1RenderTarget, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
};
use windows::Win32::Graphics::Gdi::{InvalidateRect, ValidateRect};
use windows::Win32::UI::HiDpi::AdjustWindowRectExForDpi;
use windows::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetWindowLongPtrW, PostMessageW,
    SetForegroundWindow, SetWindowLongPtrW, SetWindowPos, ShowWindow, GWLP_USERDATA, SWP_NOZORDER,
    SW_SHOW, WM_CLOSE, WM_DESTROY, WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MOUSEMOVE, WM_PAINT, WS_CAPTION, WS_EX_APPWINDOW, WS_SYSMENU,
};

const LOGO_PNG_BYTES: &[u8] = include_bytes!("../../../assets/SeShotRec-logo.png");
const UNINSTALL_DLG_CLASS: &str = "SeShotRec_ConfirmUninstallDlg";
const UPDATE_DLG_CLASS: &str = "SeShotRec_UpdateAvailableDlg";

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
    progress: Arc<AtomicU32>,
    dl_result: Arc<Mutex<Option<Result<PathBuf, String>>>>,
    status_text: String,
    is_error: bool,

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
        progress: Arc::new(AtomicU32::new(0)),
        dl_result: Arc::new(Mutex::new(None)),
        status_text: String::new(),
        is_error: false,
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
        if self.downloading { return; }
        if self.info.installer_download_url.is_none() {
            open_release_page(Some(&self.info.html_url));
            return;
        }
        self.downloading = true;
        self.is_error = false;
        self.status_text = "Загрузка установщика…".to_string();
        self.progress.store(0, Ordering::Relaxed);

        let info = self.info.clone();
        let prog = self.progress.clone();
        let res_slot = self.dl_result.clone();
        let hwnd_raw = hwnd.0 as isize;

        thread::spawn(move || {
            let res = download_installer(&info, |pct| {
                prog.store((pct * 10.0) as u32, Ordering::Relaxed);
                unsafe {
                    let _ = PostMessageW(HWND(hwnd_raw as *mut _), WM_DL_PROGRESS, WPARAM(0), LPARAM(0));
                }
            });
            if let Ok(mut g) = res_slot.lock() {
                *g = Some(res);
            }
            unsafe {
                let _ = PostMessageW(HWND(hwnd_raw as *mut _), WM_DL_FINISHED, WPARAM(0), LPARAM(0));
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

            // Body: "Что нового" card
            let notes_card = UiRect::new(22.0, header_h + 18.0, self.w_dip - 44.0, 168.0);
            draw_card(&rt, notes_card);
            draw_text(&rt, &self.ctx, UiRect::new(notes_card.x + 16.0, notes_card.y + 12.0, 200.0, 20.0), "Что нового", &self.ctx.font_13_semi, theme::TEXT_PRIMARY, false, false);
            let notes = if self.info.release_notes.is_empty() {
                "Улучшения стабильности и производительности."
            } else {
                &self.info.release_notes
            };
            draw_text(&rt, &self.ctx, UiRect::new(notes_card.x + 16.0, notes_card.y + 38.0, notes_card.w - 32.0, notes_card.h - 48.0), notes, &self.ctx.font_12, theme::TEXT_SECONDARY, false, true);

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
                            Ok(path) => match launch_installer(&path) {
                                Ok(()) => {
                                    st.outcome = UpdateDialogOutcome::LaunchedInstaller;
                                    destroy_win = true;
                                }
                                Err(e) => {
                                    st.is_error = true;
                                    st.status_text = e;
                                }
                            },
                            Err(e) => {
                                st.is_error = true;
                                st.status_text = e;
                            }
                        }
                    }
                    st.dirty = true;
                    handled = Some(LRESULT(0));
                }
                WM_KEYDOWN if wparam.0 as u16 == VK_ESCAPE.0 && !st.downloading => {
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
