//! Studio Graphite modal dialogs on Direct2D:
//! 1. `show_confirm_uninstall_dialog()` — safe uninstall confirmation with optional settings cleanup.
//! 2. `show_update_available_dialog()` — GitHub release details, live download progress, postpone 3 days.

use crate::platform::primary_work_area;
use ssr_core::settings::to_wide_null;
use ssr_core::updater::{
    download_installer, launch_installer, open_release_page, ReleaseUpdateInfo, SemVer,
};
use ssr_ui::d2d::{create_bitmap_from_bgra, decode_png_to_premul_bgra, D2dContext};
use ssr_ui::iconoir::{IconCache, IconName};
use ssr_ui::theme;
use ssr_ui::widgets::{
    draw_badge, draw_button, draw_card, draw_progress_bar, draw_text, draw_toggle_switch,
    fill_rounded_rect, stroke_rounded_rect, ButtonStyle, UiRect,
};
use ssr_ui::win32_window::{
    apply_dark_titlebar, dip_to_px, module_handle, px_to_dip, register_window_class, window_dpi,
};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Direct2D::{
    ID2D1Bitmap, ID2D1HwndRenderTarget, ID2D1RenderTarget, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
};
use windows::Win32::Graphics::Gdi::{InvalidateRect, ValidateRect};
use windows::Win32::UI::HiDpi::AdjustWindowRectExForDpi;
use windows::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
    GetMessageW, GetWindowLongPtrW, PostMessageW, SetForegroundWindow,
    SetWindowLongPtrW, ShowWindow, TranslateMessage, GWLP_USERDATA, MSG, SW_SHOW, WM_CLOSE,
    WM_DESTROY, WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_PAINT,
    WS_CAPTION, WS_EX_APPWINDOW, WS_SYSMENU,
};

const LOGO_PNG_BYTES: &[u8] = include_bytes!("../../../assets/SeShotRec-logo.png");
const UNINSTALL_DLG_CLASS: &str = "SeShotRec_ConfirmUninstallDlg";
const UPDATE_DLG_CLASS: &str = "SeShotRec_UpdateAvailableDlg";

// ============================================================
// 1. Confirm Uninstall Dialog
// ============================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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

    remove_settings: bool,
    toggle_rect: UiRect,
    cancel_rect: UiRect,
    confirm_rect: UiRect,
    hovered: Option<UninstHit>,
    pressed: Option<UninstHit>,
    closed: bool,
    result: Option<bool>,
}

/// Returns `Some(remove_user_settings)` if user confirmed uninstall, or `None` if cancelled.
pub fn show_confirm_uninstall_dialog() -> Option<bool> {
    let _ = register_window_class(UNINSTALL_DLG_CLASS, Some(uninst_wnd_proc));
    let ctx = D2dContext::new().ok()?;

    let w_dip = 440.0f32;
    let h_dip = 248.0f32;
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
            0,
            0,
            460,
            290,
            None,
            None,
            module_handle(),
            None,
        )
        .ok()?
    };

    apply_dark_titlebar(hwnd);
    let dpi = window_dpi(hwnd);
    let cw_px = dip_to_px(w_dip, dpi);
    let ch_px = dip_to_px(h_dip, dpi);

    let mut wr = windows::Win32::Foundation::RECT {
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
        let _ = windows::Win32::UI::WindowsAndMessaging::SetWindowPos(
            hwnd,
            None,
            x,
            y,
            win_w,
            win_h,
            windows::Win32::UI::WindowsAndMessaging::SWP_NOZORDER,
        );
    }

    let rt = ctx.create_hwnd_target(hwnd, cw_px as u32, ch_px as u32, dpi).ok()?;

    let mut state = Box::new(UninstState {
        ctx,
        rt,
        icons: IconCache::new(),
        dpi,
        w_dip,
        remove_settings: false,
        toggle_rect: UiRect::new(20.0, 126.0, w_dip - 40.0, 44.0),
        cancel_rect: UiRect::new(w_dip - 20.0 - 118.0 - 10.0 - 96.0, h_dip - 20.0 - 36.0, 96.0, 36.0),
        confirm_rect: UiRect::new(w_dip - 20.0 - 118.0, h_dip - 20.0 - 36.0, 118.0, 36.0),
        hovered: None,
        pressed: None,
        closed: false,
        result: None,
    });

    let ptr: *mut UninstState = &mut *state;
    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, ptr as isize);
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        let _ = InvalidateRect(hwnd, None, false);

        let mut msg = MSG::default();
        while !(*ptr).closed && GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
    }

    state.result
}

impl UninstState {
    fn hit(&self, x: f32, y: f32) -> Option<UninstHit> {
        if self.toggle_rect.contains(x, y) {
            return Some(UninstHit::ToggleSettings);
        }
        if self.cancel_rect.contains(x, y) {
            return Some(UninstHit::Cancel);
        }
        if self.confirm_rect.contains(x, y) {
            return Some(UninstHit::Confirm);
        }
        None
    }

    fn render(&mut self) {
        let rt: ID2D1RenderTarget = self.rt.clone().into();
        unsafe {
            rt.BeginDraw();
            rt.Clear(Some(&theme::CANVAS_BG));

            // Danger icon badge
            let badge = UiRect::new(20.0, 20.0, 42.0, 42.0);
            fill_rounded_rect(&rt, badge, 10.0, theme::RECORD_SUBTLE_BG);
            stroke_rounded_rect(&rt, badge, 10.0, theme::RECORD_SUBTLE_BORDER, 1.0);
            self.icons.draw(
                &rt,
                &self.ctx,
                IconName::Trash,
                badge.x + 11.0,
                badge.y + 11.0,
                20.0,
                theme::RECORD_TEXT,
                1.7,
            );

            draw_text(
                &rt,
                &self.ctx,
                UiRect::new(76.0, 18.0, self.w_dip - 96.0, 24.0),
                "Удалить SeShotRec?",
                &self.ctx.font_14_semi,
                theme::TEXT_PRIMARY,
                false,
                false,
            );
            draw_text(
                &rt,
                &self.ctx,
                UiRect::new(76.0, 44.0, self.w_dip - 96.0, 62.0),
                "Программа, ярлыки и запись в автозапуске будут удалены.\nВаши скриншоты и видео останутся нетронутыми.",
                &self.ctx.font_12,
                theme::TEXT_MUTED,
                false,
                true,
            );

            // Toggle row card
            draw_card(&rt, self.toggle_rect);
            draw_text(
                &rt,
                &self.ctx,
                UiRect::new(self.toggle_rect.x + 14.0, self.toggle_rect.y, self.toggle_rect.w - 76.0, self.toggle_rect.h),
                "Также удалить настройки (%AppData%\\SeShotRec)",
                &self.ctx.font_12,
                theme::TEXT_SECONDARY,
                false,
                false,
            );
            draw_toggle_switch(
                &rt,
                UiRect::new(self.toggle_rect.right() - 56.0, self.toggle_rect.y, 44.0, self.toggle_rect.h),
                self.remove_settings,
                self.hovered == Some(UninstHit::ToggleSettings),
            );

            draw_button(
                &rt,
                &self.ctx,
                &mut self.icons,
                self.cancel_rect,
                None,
                "Отмена",
                ButtonStyle::Secondary,
                self.hovered == Some(UninstHit::Cancel),
                self.pressed == Some(UninstHit::Cancel),
                true,
                false,
            );
            draw_button(
                &rt,
                &self.ctx,
                &mut self.icons,
                self.confirm_rect,
                Some(IconName::Trash),
                "Удалить",
                ButtonStyle::RecordDanger,
                self.hovered == Some(UninstHit::Confirm),
                self.pressed == Some(UninstHit::Confirm),
                true,
                false,
            );

            let _ = rt.EndDraw(None, None);
        }
    }
}

unsafe extern "system" fn uninst_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut UninstState;
    if !ptr.is_null() {
        let st = &mut *ptr;
        match msg {
            WM_ERASEBKGND => return LRESULT(1),
            WM_PAINT => {
                st.render();
                let _ = ValidateRect(hwnd, None);
                return LRESULT(0);
            }
            WM_KEYDOWN => {
                if wparam.0 as u16 == VK_ESCAPE.0 {
                    let _ = DestroyWindow(hwnd);
                    return LRESULT(0);
                }
            }
            WM_MOUSEMOVE => {
                let x = px_to_dip((lparam.0 & 0xFFFF) as i16 as i32, st.dpi);
                let y = px_to_dip(((lparam.0 >> 16) & 0xFFFF) as i16 as i32, st.dpi);
                let h = st.hit(x, y);
                if h != st.hovered {
                    st.hovered = h;
                    let _ = InvalidateRect(hwnd, None, false);
                }
                return LRESULT(0);
            }
            WM_LBUTTONDOWN => {
                let x = px_to_dip((lparam.0 & 0xFFFF) as i16 as i32, st.dpi);
                let y = px_to_dip(((lparam.0 >> 16) & 0xFFFF) as i16 as i32, st.dpi);
                st.pressed = st.hit(x, y);
                let _ = InvalidateRect(hwnd, None, false);
                return LRESULT(0);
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
                                let _ = DestroyWindow(hwnd);
                                return LRESULT(0);
                            }
                            UninstHit::Confirm => {
                                st.result = Some(st.remove_settings);
                                let _ = DestroyWindow(hwnd);
                                return LRESULT(0);
                            }
                        }
                    }
                }
                let _ = InvalidateRect(hwnd, None, false);
                return LRESULT(0);
            }
            WM_CLOSE => {
                let _ = DestroyWindow(hwnd);
                return LRESULT(0);
            }
            WM_DESTROY => {
                st.closed = true;
                return LRESULT(0);
            }
            _ => {}
        }
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

// ============================================================
// 2. Update Available Dialog
// ============================================================

const WM_DL_PROGRESS: u32 = 0x8000 + 30;
const WM_DL_FINISHED: u32 = 0x8000 + 31;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateDialogOutcome {
    Closed,
    Postpone,
    LaunchedInstaller,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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

    info: ReleaseUpdateInfo,
    downloading: bool,
    progress: Arc<AtomicU32>, // 0..=1000 (tenths of percent)
    dl_result: Arc<Mutex<Option<Result<PathBuf, String>>>>,
    status_text: String,
    is_error: bool,

    github_rect: UiRect,
    postpone_rect: UiRect,
    update_rect: UiRect,
    hovered: Option<UpdHit>,
    pressed: Option<UpdHit>,
    closed: bool,
    outcome: UpdateDialogOutcome,
}

pub fn show_update_available_dialog(info: ReleaseUpdateInfo) -> UpdateDialogOutcome {
    let _ = register_window_class(UPDATE_DLG_CLASS, Some(update_wnd_proc));
    let Ok(ctx) = D2dContext::new() else {
        return UpdateDialogOutcome::Closed;
    };

    let w_dip = 490.0f32;
    let h_dip = 360.0f32;
    let style = WS_CAPTION | WS_SYSMENU;
    let ex_style = WS_EX_APPWINDOW;

    let wa = primary_work_area();
    let title = to_wide_null("Доступно обновление SeShotRec");
    let cls = to_wide_null(UPDATE_DLG_CLASS);

    let Ok(hwnd) = (unsafe {
        CreateWindowExW(
            ex_style,
            PCWSTR(cls.as_ptr()),
            PCWSTR(title.as_ptr()),
            style,
            0,
            0,
            510,
            400,
            None,
            None,
            module_handle(),
            None,
        )
    }) else {
        return UpdateDialogOutcome::Closed;
    };

    apply_dark_titlebar(hwnd);
    let dpi = window_dpi(hwnd);
    let cw_px = dip_to_px(w_dip, dpi);
    let ch_px = dip_to_px(h_dip, dpi);

    let mut wr = windows::Win32::Foundation::RECT {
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
        let _ = windows::Win32::UI::WindowsAndMessaging::SetWindowPos(
            hwnd,
            None,
            x,
            y,
            win_w,
            win_h,
            windows::Win32::UI::WindowsAndMessaging::SWP_NOZORDER,
        );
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

    let btn_y = h_dip - 20.0 - 36.0;
    let mut state = Box::new(UpdateState {
        ctx,
        rt,
        icons: IconCache::new(),
        logo,
        dpi,
        w_dip,
        info,
        downloading: false,
        progress: Arc::new(AtomicU32::new(0)),
        dl_result: Arc::new(Mutex::new(None)),
        status_text: String::new(),
        is_error: false,
        github_rect: UiRect::new(20.0, btn_y, 112.0, 36.0),
        postpone_rect: UiRect::new(w_dip - 20.0 - 150.0 - 8.0 - 134.0, btn_y, 134.0, 36.0),
        update_rect: UiRect::new(w_dip - 20.0 - 150.0, btn_y, 150.0, 36.0),
        hovered: None,
        pressed: None,
        closed: false,
        outcome: UpdateDialogOutcome::Closed,
    });

    let ptr: *mut UpdateState = &mut *state;
    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, ptr as isize);
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        let _ = InvalidateRect(hwnd, None, false);

        let mut msg = MSG::default();
        while !(*ptr).closed && GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
    }

    state.outcome
}

impl UpdateState {
    fn hit(&self, x: f32, y: f32) -> Option<UpdHit> {
        if self.github_rect.contains(x, y) {
            return Some(UpdHit::OpenGithub);
        }
        if self.postpone_rect.contains(x, y) {
            return Some(UpdHit::Postpone);
        }
        if self.update_rect.contains(x, y) {
            return Some(UpdHit::UpdateNow);
        }
        None
    }

    fn start_download(&mut self, hwnd: HWND) {
        if self.downloading {
            return;
        }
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
        unsafe {
            rt.BeginDraw();
            rt.Clear(Some(&theme::CANVAS_BG));

            // Header: Logo + Title + Version badge
            if let Some(bmp) = &self.logo {
                let logo_rc = D2D_RECT_F {
                    left: 20.0,
                    top: 18.0,
                    right: 64.0,
                    bottom: 62.0,
                };
                rt.DrawBitmap(bmp, Some(&logo_rc), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
            }
            draw_text(
                &rt,
                &self.ctx,
                UiRect::new(78.0, 18.0, self.w_dip - 98.0, 24.0),
                &self.info.release_title,
                &self.ctx.font_14_semi,
                theme::TEXT_PRIMARY,
                false,
                false,
            );

            let ver_text = format!("{}  →  {}", SemVer::current().display_tag(), self.info.tag_name);
            draw_badge(
                &rt,
                &self.ctx,
                UiRect::new(78.0, 44.0, 140.0, 22.0),
                &ver_text,
                theme::SUCCESS_SUBTLE_BG,
                theme::SUCCESS_SUBTLE_BORDER,
                theme::SUCCESS_TEXT,
            );

            // Release notes card
            let notes_card = UiRect::new(20.0, 80.0, self.w_dip - 40.0, 174.0);
            draw_card(&rt, notes_card);
            let notes = if self.info.release_notes.is_empty() {
                "Улучшения стабильности и производительности."
            } else {
                &self.info.release_notes
            };
            draw_text(
                &rt,
                &self.ctx,
                notes_card.inset(14.0),
                notes,
                &self.ctx.font_12,
                theme::TEXT_SECONDARY,
                false,
                true,
            );

            // Download progress or status line
            let pct = (self.progress.load(Ordering::Relaxed) as f32) / 1000.0;
            if self.downloading {
                let pct_txt = format!("{} {}%", self.status_text, (pct * 100.0).round() as u32);
                draw_text(
                    &rt,
                    &self.ctx,
                    UiRect::new(20.0, 264.0, self.w_dip - 40.0, 18.0),
                    &pct_txt,
                    &self.ctx.font_11,
                    theme::TEXT_MUTED,
                    false,
                    false,
                );
                draw_progress_bar(&rt, UiRect::new(20.0, 286.0, self.w_dip - 40.0, 6.0), pct);
            } else if !self.status_text.is_empty() {
                draw_text(
                    &rt,
                    &self.ctx,
                    UiRect::new(20.0, 266.0, self.w_dip - 40.0, 26.0),
                    &self.status_text,
                    &self.ctx.font_12,
                    if self.is_error { theme::RECORD_TEXT } else { theme::SUCCESS_TEXT },
                    false,
                    true,
                );
            }

            // Action buttons
            draw_button(
                &rt,
                &self.ctx,
                &mut self.icons,
                self.github_rect,
                Some(IconName::OpenNewWindow),
                "На GitHub",
                ButtonStyle::Ghost,
                self.hovered == Some(UpdHit::OpenGithub),
                self.pressed == Some(UpdHit::OpenGithub),
                true,
                false,
            );
            draw_button(
                &rt,
                &self.ctx,
                &mut self.icons,
                self.postpone_rect,
                None,
                "Отложить на 3 дня",
                ButtonStyle::Secondary,
                self.hovered == Some(UpdHit::Postpone),
                self.pressed == Some(UpdHit::Postpone),
                !self.downloading,
                false,
            );
            draw_button(
                &rt,
                &self.ctx,
                &mut self.icons,
                self.update_rect,
                Some(IconName::CloudDownload),
                if self.downloading { "Загрузка…" } else { "Обновить сейчас" },
                ButtonStyle::PrimarySatin,
                self.hovered == Some(UpdHit::UpdateNow),
                self.pressed == Some(UpdHit::UpdateNow),
                !self.downloading,
                false,
            );

            let _ = rt.EndDraw(None, None);
        }
    }
}

unsafe extern "system" fn update_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut UpdateState;
    if !ptr.is_null() {
        let st = &mut *ptr;
        match msg {
            WM_ERASEBKGND => return LRESULT(1),
            WM_PAINT => {
                st.render();
                let _ = ValidateRect(hwnd, None);
                return LRESULT(0);
            }
            WM_DL_PROGRESS => {
                let _ = InvalidateRect(hwnd, None, false);
                return LRESULT(0);
            }
            WM_DL_FINISHED => {
                st.downloading = false;
                let res = st.dl_result.lock().ok().and_then(|mut g| g.take());
                if let Some(r) = res {
                    match r {
                        Ok(path) => match launch_installer(&path) {
                            Ok(()) => {
                                st.outcome = UpdateDialogOutcome::LaunchedInstaller;
                                let _ = DestroyWindow(hwnd);
                                return LRESULT(0);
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
                let _ = InvalidateRect(hwnd, None, false);
                return LRESULT(0);
            }
            WM_KEYDOWN => {
                if wparam.0 as u16 == VK_ESCAPE.0 && !st.downloading {
                    let _ = DestroyWindow(hwnd);
                    return LRESULT(0);
                }
            }
            WM_MOUSEMOVE => {
                let x = px_to_dip((lparam.0 & 0xFFFF) as i16 as i32, st.dpi);
                let y = px_to_dip(((lparam.0 >> 16) & 0xFFFF) as i16 as i32, st.dpi);
                let h = st.hit(x, y);
                if h != st.hovered {
                    st.hovered = h;
                    let _ = InvalidateRect(hwnd, None, false);
                }
                return LRESULT(0);
            }
            WM_LBUTTONDOWN => {
                let x = px_to_dip((lparam.0 & 0xFFFF) as i16 as i32, st.dpi);
                let y = px_to_dip(((lparam.0 >> 16) & 0xFFFF) as i16 as i32, st.dpi);
                st.pressed = st.hit(x, y);
                let _ = InvalidateRect(hwnd, None, false);
                return LRESULT(0);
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
                                let _ = DestroyWindow(hwnd);
                                return LRESULT(0);
                            }
                            UpdHit::UpdateNow if !st.downloading => {
                                st.start_download(hwnd);
                            }
                            _ => {}
                        }
                    }
                }
                let _ = InvalidateRect(hwnd, None, false);
                return LRESULT(0);
            }
            WM_CLOSE => {
                let _ = DestroyWindow(hwnd);
                return LRESULT(0);
            }
            WM_DESTROY => {
                st.closed = true;
                return LRESULT(0);
            }
            _ => {}
        }
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}
