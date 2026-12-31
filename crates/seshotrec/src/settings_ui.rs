//! Native Studio Graphite Settings Window matching SeShotRec v1.0.5 (`SettingsWindow.xaml` & `settings.png`) 1-to-1:
//! - Brand Header (`CardBg`) with SSR logo, `SeShotRec` bold title, version pill, subtitle
//! - 5 cards (`Сохранение`, `Видеозапись (MP4 / H.264)`, `Аудио (WASAPI)`, `Горячие клавиши`, `Система`)
//!   with 30x30 icon badges, interactive ComboBox dropdown popups, two-line Satin Silver switches,
//!   FFmpeg path picker + full-width status pill, hotkey capture with Backspace clear, updates & uninstall
//! - Sticky Bottom Footer (`CardBg`) with `Отмена` and Satin Silver `✓ Сохранить`

use crate::dialogs::{
    show_confirm_uninstall_dialog, show_ffmpeg_install_dialog, show_update_available_dialog,
    FfmpegDialogOutcome, UpdateDialogOutcome,
};
use crate::platform::{
    is_running_as_administrator, pick_ffmpeg_exe_dialog, primary_work_area,
};
use crate::recorder::resolve_ffmpeg_path;
use crate::wasapi::{enumerate_microphones, AudioDeviceInfo};
use ssr_core::hotkeys::{format_hotkey, is_modifier_vk, MOD_ALT, MOD_CONTROL, MOD_SHIFT, MOD_WIN};
use ssr_core::settings::{
    to_wide_null, AppSettings, EncoderPreference, SettingsService, VideoQualityPreset,
};
use ssr_core::updater::{check_for_update, SemVer, UpdateCheckResult, UpdateCheckStatus};
use ssr_ui::d2d::{create_bitmap_from_bgra, decode_png_to_premul_bgra, D2dContext};
use ssr_ui::iconoir::{IconCache, IconName};
use ssr_ui::theme;
use ssr_ui::widgets::{
    draw_button_smooth, draw_card, draw_combobox, draw_divider_h, draw_icon_badge,
    draw_panel_surface, draw_status_pill, draw_text, draw_text_field, draw_toggle_switch_animated,
    exp_approach, fill_rounded_rect, stroke_rounded_rect, ButtonStyle, SmoothTracker, UiRect,
};
use ssr_ui::win32_window::{
    apply_dark_titlebar, dip_to_px, module_handle, pick_folder_dialog, px_to_dip,
    register_window_class, run_vsync_modal_loop, window_dpi,
};
use std::sync::{Arc, Mutex};
use std::thread;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Direct2D::{
    ID2D1Bitmap, ID2D1HwndRenderTarget, ID2D1RenderTarget, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
};
use windows::Win32::Graphics::Gdi::{InvalidateRect, ValidateRect};
use windows::Win32::UI::HiDpi::AdjustWindowRectExForDpi;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, VK_BACK, VK_CONTROL, VK_DELETE, VK_ESCAPE, VK_LWIN,
    VK_MENU, VK_RWIN, VK_SHIFT, VK_SNAPSHOT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetWindowLongPtrW, LoadCursorW, PostMessageW,
    SetCursor, SetForegroundWindow, SetWindowLongPtrW, SetWindowPos, ShowWindow, GWLP_USERDATA,
    IDC_ARROW, IDC_HAND, SWP_NOZORDER, SW_SHOW, WM_CAPTURECHANGED, WM_CLOSE, WM_DESTROY,
    WM_ERASEBKGND, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL,
    WM_PAINT, WM_SETCURSOR, WM_SYSKEYDOWN, WS_CAPTION, WS_EX_APPWINDOW, WS_MINIMIZEBOX, WS_SYSMENU,
};

const LOGO_PNG_BYTES: &[u8] = include_bytes!("../../../assets/SeShotRec-logo.png");
const SETTINGS_CLASS: &str = "SeShotRec_SettingsWindow";
const WM_UPDATE_CHECK_DONE: u32 = 0x8000 + 40;

pub enum SettingsOutcome {
    Cancelled,
    Saved(Box<AppSettings>),
    RequestUninstall { remove_user_settings: bool },
    ExitForInstaller,
}

enum SettingsDeferred {
    None,
    BrowseScreenshots,
    BrowseVideos,
    BrowseFfmpeg,
    InstallFfmpeg,
    ConfirmUninstall,
    ShowUpdateDialog(ssr_core::updater::ReleaseUpdateInfo),
    Destroy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum ComboKind {
    ImageFormat,
    Fps,
    Quality,
    Encoder,
    Microphone,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum HitId {
    BrowseScreenshots,
    BrowseVideos,
    Combo(ComboKind),
    DropdownItem(ComboKind, usize),
    ToggleQuickSave,
    ToggleCursor,
    BrowseFfmpeg,
    InstallFfmpeg,
    ToggleSysAudio,
    ToggleMic,
    Hotkey(usize),
    ToggleNotifications,
    ToggleAutostart,
    ToggleAdmin,
    CheckUpdates,
    UninstallApp,
    Cancel,
    Save,
}

struct OpenDropdown {
    kind: ComboKind,
    anchor: UiRect,
}

struct SettingsState {
    ctx: D2dContext,
    rt: ID2D1HwndRenderTarget,
    icons: IconCache,
    logo: Option<ID2D1Bitmap>,
    dpi: f32,
    w_dip: f32,
    h_dip: f32,

    draft: AppSettings,
    mics: Vec<AudioDeviceInfo>,
    is_admin_now: bool,
    ffmpeg_resolved: Option<String>,

    scroll_y: f32,
    target_scroll_y: f32,
    max_scroll: f32,
    scrollbar_thumb: UiRect,
    dragging_scrollbar: bool,
    scrollbar_drag_offset: f32,
    switch_anim: [f32; 7],
    dropdown_t: f32,
    smooth: SmoothTracker<HitId>,
    needs_anim: bool,
    dirty: bool,
    capturing_hotkey: Option<usize>,
    open_dropdown: Option<OpenDropdown>,

    checking_updates: bool,
    update_status: String,
    update_status_ok: bool,
    update_check_slot: Arc<Mutex<Option<UpdateCheckResult>>>,

    dropdown_hits: Vec<(HitId, UiRect)>,
    scroll_hits: Vec<(HitId, UiRect)>,
    fixed_hits: Vec<(HitId, UiRect)>,
    hovered: Option<HitId>,
    pressed: Option<HitId>,
    closed: bool,
    outcome: SettingsOutcome,
}

pub fn show_settings_window(current: &AppSettings) -> SettingsOutcome {
    let _ = register_window_class(SETTINGS_CLASS, Some(settings_wnd_proc));
    let Ok(ctx) = D2dContext::new() else {
        return SettingsOutcome::Cancelled;
    };

    let w_dip = 640.0f32;
    let h_dip = 710.0f32;
    let style = WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
    let ex_style = WS_EX_APPWINDOW;

    let wa = primary_work_area();
    let title = to_wide_null("Настройки — SeShotRec");
    let cls = to_wide_null(SETTINGS_CLASS);

    let Ok(hwnd) = (unsafe {
        CreateWindowExW(
            ex_style,
            PCWSTR(cls.as_ptr()),
            PCWSTR(title.as_ptr()),
            style,
            0,
            0,
            660,
            750,
            None,
            None,
            module_handle(),
            None,
        )
    }) else {
        return SettingsOutcome::Cancelled;
    };

    apply_dark_titlebar(hwnd);
    let dpi = window_dpi(hwnd);
    // Fit cleanly inside the monitor work area even on 1366x768 or 150%/175% DPI scaling
    let wa_h_dip = px_to_dip(wa.bottom - wa.top, dpi);
    let h_dip = h_dip.min((wa_h_dip - 48.0).max(460.0));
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
        let x = (wa.left + (wa.right - wa.left - win_w) / 2).max(wa.left);
        let y = (wa.top + (wa.bottom - wa.top - win_h) / 2).max(wa.top);
        let _ = SetWindowPos(hwnd, None, x, y, win_w, win_h, SWP_NOZORDER);
    }

    let Ok(rt) = ctx.create_hwnd_target(hwnd, cw_px as u32, ch_px as u32, dpi) else {
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
        return SettingsOutcome::Cancelled;
    };

    let base_rt: ID2D1RenderTarget = rt.clone().into();
    let logo = decode_png_to_premul_bgra(LOGO_PNG_BYTES)
        .ok()
        .and_then(|(w, h, px)| create_bitmap_from_bgra(&base_rt, w, h, &px).ok());

    let mics = enumerate_microphones();
    let ffmpeg_resolved =
        resolve_ffmpeg_path(&current.ffmpeg_path).map(|p| p.to_string_lossy().into_owned());

    let mut state = Box::new(SettingsState {
        ctx,
        rt,
        icons: IconCache::new(),
        logo,
        dpi,
        w_dip,
        h_dip,
        draft: current.clone(),
        mics,
        is_admin_now: is_running_as_administrator(),
        ffmpeg_resolved,
        scroll_y: 0.0,
        target_scroll_y: 0.0,
        max_scroll: 900.0,
        scrollbar_thumb: UiRect::default(),
        dragging_scrollbar: false,
        scrollbar_drag_offset: 0.0,
        switch_anim: [
            if current.quick_save_on_ctrl_s { 1.0 } else { 0.0 },
            if current.show_cursor_in_video { 1.0 } else { 0.0 },
            if current.record_system_audio { 1.0 } else { 0.0 },
            if current.record_microphone { 1.0 } else { 0.0 },
            if current.show_notifications { 1.0 } else { 0.0 },
            if current.autostart_with_windows { 1.0 } else { 0.0 },
            if current.run_as_administrator { 1.0 } else { 0.0 },
        ],
        dropdown_t: 0.0,
        smooth: SmoothTracker::new(),
        needs_anim: false,
        dirty: true,
        capturing_hotkey: None,
        open_dropdown: None,
        checking_updates: false,
        update_status: "Проверка новых релизов на GitHub".to_string(),
        update_status_ok: true,
        update_check_slot: Arc::new(Mutex::new(None)),
        dropdown_hits: Vec::new(),
        scroll_hits: Vec::new(),
        fixed_hits: Vec::new(),
        hovered: None,
        pressed: None,
        closed: false,
        outcome: SettingsOutcome::Cancelled,
    });

    let ptr: *mut SettingsState = &mut *state;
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
                st.step_animations(dt);
                st.render();
                st.dirty = false;
            },
        );
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
    }

    state.outcome
}

impl SettingsState {
    fn switch_targets(&self) -> [f32; 7] {
        [
            if self.draft.quick_save_on_ctrl_s { 1.0 } else { 0.0 },
            if self.draft.show_cursor_in_video { 1.0 } else { 0.0 },
            if self.draft.record_system_audio { 1.0 } else { 0.0 },
            if self.draft.record_microphone { 1.0 } else { 0.0 },
            if self.draft.show_notifications { 1.0 } else { 0.0 },
            if self.draft.autostart_with_windows { 1.0 } else { 0.0 },
            if self.draft.run_as_administrator { 1.0 } else { 0.0 },
        ]
    }

    fn step_animations(&mut self, dt: f32) {
        let mut active = self.smooth.step(self.hovered, self.pressed, dt);

        // Ultra-smooth frame-rate-independent inertial scrolling
        let (ns, sm) = exp_approach(self.scroll_y, self.target_scroll_y, 16.0, dt, 0.25);
        self.scroll_y = ns;
        active |= sm;

        let targets = self.switch_targets();
        for i in 0..7 {
            let (nv, mv) = exp_approach(self.switch_anim[i], targets[i], 22.0, dt, 0.004);
            self.switch_anim[i] = nv;
            active |= mv;
        }

        let dd_target = if self.open_dropdown.is_some() { 1.0 } else { 0.0 };
        let (nd, dm) = exp_approach(self.dropdown_t, dd_target, 28.0, dt, 0.004);
        self.dropdown_t = nd;
        active |= dm;

        self.needs_anim = active;
    }

    fn mark_anim(&mut self) {
        self.needs_anim = true;
        self.dirty = true;
    }

    fn header_h(&self) -> f32 {
        76.0
    }
    fn footer_h(&self) -> f32 {
        62.0
    }

    fn combo_items(&self, kind: ComboKind) -> Vec<String> {
        match kind {
            ComboKind::ImageFormat => vec![
                "PNG (без потерь)".to_string(),
                "JPEG (компактный)".to_string(),
            ],
            ComboKind::Fps => vec!["30 FPS".to_string(), "60 FPS".to_string()],
            ComboKind::Quality => vec![
                "Высокое (CRF 19)".to_string(),
                "Среднее (CRF 24)".to_string(),
                "Компактное (CRF 29)".to_string(),
            ],
            ComboKind::Encoder => vec![
                "Авто (GPU NVENC/QSV/AMF → CPU)".to_string(),
                "Только CPU (libx264)".to_string(),
            ],
            ComboKind::Microphone => {
                let mut v = vec!["По умолчанию (Windows)".to_string()];
                for m in &self.mics {
                    v.push(m.name.clone());
                }
                v
            }
        }
    }

    fn combo_selected_idx(&self, kind: ComboKind) -> usize {
        match kind {
            ComboKind::ImageFormat => {
                if self.draft.image_format.eq_ignore_ascii_case("jpg") { 1 } else { 0 }
            }
            ComboKind::Fps => {
                if self.draft.video_fps >= 60 { 1 } else { 0 }
            }
            ComboKind::Quality => match self.draft.video_quality {
                VideoQualityPreset::High => 0,
                VideoQualityPreset::Medium => 1,
                VideoQualityPreset::Compact => 2,
            },
            ComboKind::Encoder => match self.draft.encoder_preference {
                EncoderPreference::Auto => 0,
                EncoderPreference::CpuX264 => 1,
            },
            ComboKind::Microphone => {
                if self.draft.microphone_device_id.trim().is_empty() {
                    0
                } else {
                    self.mics
                        .iter()
                        .position(|m| m.id == self.draft.microphone_device_id)
                        .map(|i| i + 1)
                        .unwrap_or(0)
                }
            }
        }
    }

    fn select_combo_item(&mut self, kind: ComboKind, idx: usize) {
        match kind {
            ComboKind::ImageFormat => {
                self.draft.image_format = if idx == 1 { "jpg".to_string() } else { "png".to_string() };
            }
            ComboKind::Fps => {
                self.draft.video_fps = if idx == 1 { 60 } else { 30 };
            }
            ComboKind::Quality => {
                self.draft.video_quality = match idx {
                    1 => VideoQualityPreset::Medium,
                    2 => VideoQualityPreset::Compact,
                    _ => VideoQualityPreset::High,
                };
            }
            ComboKind::Encoder => {
                self.draft.encoder_preference = if idx == 1 {
                    EncoderPreference::CpuX264
                } else {
                    EncoderPreference::Auto
                };
            }
            ComboKind::Microphone => {
                if idx == 0 {
                    self.draft.microphone_device_id.clear();
                } else if let Some(m) = self.mics.get(idx - 1) {
                    self.draft.microphone_device_id = m.id.clone();
                }
            }
        }
    }

    fn hit(&self, x: f32, y: f32) -> Option<HitId> {
        // Dropdown popup always has top Z-order priority
        if self.open_dropdown.is_some() {
            for &(id, r) in &self.dropdown_hits {
                if r.contains(x, y) {
                    return Some(id);
                }
            }
            return None;
        }
        for &(id, r) in &self.fixed_hits {
            if r.contains(x, y) {
                return Some(id);
            }
        }
        if y >= self.header_h() && y <= self.h_dip - self.footer_h() {
            for &(id, r) in &self.scroll_hits {
                if r.contains(x, y) {
                    return Some(id);
                }
            }
        }
        None
    }

    fn hotkey_ref(&self, idx: usize) -> &str {
        match idx {
            0 => &self.draft.capture_hotkey,
            1 => &self.draft.capture_fallback_hotkey,
            2 => &self.draft.record_fullscreen_hotkey,
            3 => &self.draft.pause_recording_hotkey,
            _ => &self.draft.stop_recording_hotkey,
        }
    }

    fn hotkey_mut(&mut self, idx: usize) -> &mut String {
        match idx {
            0 => &mut self.draft.capture_hotkey,
            1 => &mut self.draft.capture_fallback_hotkey,
            2 => &mut self.draft.record_fullscreen_hotkey,
            3 => &mut self.draft.pause_recording_hotkey,
            _ => &mut self.draft.stop_recording_hotkey,
        }
    }

    fn handle_click(&mut self, hwnd: HWND, id: HitId) -> SettingsDeferred {
        self.capturing_hotkey = None;
        match id {
            HitId::DropdownItem(kind, idx) => {
                self.select_combo_item(kind, idx);
                self.open_dropdown = None;
            }
            HitId::Combo(kind) => {
                if self.open_dropdown.as_ref().map(|d| d.kind) == Some(kind) {
                    self.open_dropdown = None;
                } else if let Some(&(_, anchor)) =
                    self.scroll_hits.iter().find(|(h, _)| *h == HitId::Combo(kind))
                {
                    self.open_dropdown = Some(OpenDropdown { kind, anchor });
                    self.dropdown_t = 0.0;
                }
                self.mark_anim();
            }
            HitId::BrowseScreenshots => return SettingsDeferred::BrowseScreenshots,
            HitId::BrowseVideos => return SettingsDeferred::BrowseVideos,
            HitId::BrowseFfmpeg => return SettingsDeferred::BrowseFfmpeg,
            HitId::InstallFfmpeg => return SettingsDeferred::InstallFfmpeg,
            HitId::ToggleQuickSave => {
                self.draft.quick_save_on_ctrl_s = !self.draft.quick_save_on_ctrl_s;
                self.mark_anim();
            }
            HitId::ToggleCursor => {
                self.draft.show_cursor_in_video = !self.draft.show_cursor_in_video;
                self.mark_anim();
            }
            HitId::ToggleSysAudio => {
                self.draft.record_system_audio = !self.draft.record_system_audio;
                self.mark_anim();
            }
            HitId::ToggleMic => {
                self.draft.record_microphone = !self.draft.record_microphone;
                self.mark_anim();
            }
            HitId::Hotkey(idx) => {
                self.capturing_hotkey = Some(idx);
                self.dirty = true;
            }
            HitId::ToggleNotifications => {
                self.draft.show_notifications = !self.draft.show_notifications;
                self.mark_anim();
            }
            HitId::ToggleAutostart => {
                self.draft.autostart_with_windows = !self.draft.autostart_with_windows;
                self.mark_anim();
            }
            HitId::ToggleAdmin => {
                self.draft.run_as_administrator = !self.draft.run_as_administrator;
                self.mark_anim();
            }
            HitId::CheckUpdates => {
                if !self.checking_updates {
                    self.checking_updates = true;
                    self.update_status = "Проверка обновлений на GitHub…".to_string();
                    self.update_status_ok = true;
                    let slot = self.update_check_slot.clone();
                    let hwnd_raw = hwnd.0 as isize;
                    thread::spawn(move || {
                        let res = check_for_update();
                        if let Ok(mut g) = slot.lock() {
                            *g = Some(res);
                        }
                        unsafe {
                            let _ = PostMessageW(
                                HWND(hwnd_raw as *mut _),
                                WM_UPDATE_CHECK_DONE,
                                WPARAM(0),
                                LPARAM(0),
                            );
                        }
                    });
                }
            }
            HitId::UninstallApp => return SettingsDeferred::ConfirmUninstall,
            HitId::Cancel => {
                self.outcome = SettingsOutcome::Cancelled;
                return SettingsDeferred::Destroy;
            }
            HitId::Save => {
                self.outcome = SettingsOutcome::Saved(Box::new(self.draft.clone()));
                return SettingsDeferred::Destroy;
            }
        }
        SettingsDeferred::None
    }

    fn render(&mut self) {
        self.scroll_hits.clear();
        self.fixed_hits.clear();
        self.dropdown_hits.clear();

        let rt: ID2D1RenderTarget = self.rt.clone().into();
        let header_h = self.header_h();
        let footer_h = self.footer_h();
        let view_h = self.h_dip - header_h - footer_h;

        unsafe {
            rt.BeginDraw();
            rt.Clear(Some(&theme::CANVAS_BG));

            // ---- Brand Header (`CardBg`, matching settings.png 1-to-1) ----
            fill_rounded_rect(&rt, UiRect::new(0.0, 0.0, self.w_dip, header_h), 0.0, theme::CARD_BG);
            if let Some(bmp) = &self.logo {
                let rc = D2D_RECT_F {
                    left: 22.0,
                    top: 17.0,
                    right: 64.0,
                    bottom: 59.0,
                };
                rt.DrawBitmap(bmp, Some(&rc), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
            }
            draw_text(
                &rt,
                &self.ctx,
                UiRect::new(78.0, 15.0, 112.0, 24.0),
                "SeShotRec",
                &self.ctx.font_18_bold,
                theme::TEXT_PRIMARY,
                false,
                false,
            );
            let ver_tag = SemVer::current().display_tag();
            let v_badge = UiRect::new(186.0, 18.0, 56.0, 21.0);
            fill_rounded_rect(&rt, v_badge, 6.0, theme::CONTROL_BG);
            stroke_rounded_rect(&rt, v_badge, 6.0, theme::PANEL_BORDER, 1.0);
            draw_text(&rt, &self.ctx, v_badge, &ver_tag, &self.ctx.font_11, theme::TEXT_SECONDARY, true, false);

            draw_text(
                &rt,
                &self.ctx,
                UiRect::new(78.0, 42.0, 420.0, 18.0),
                "Настройки скриншотов, видеозаписи и горячих клавиш",
                &self.ctx.font_12,
                theme::TEXT_MUTED,
                false,
                false,
            );
            draw_divider_h(&rt, 0.0, self.w_dip, header_h - 0.5);

            // ---- Scrollable Cards ----
            let clip = D2D_RECT_F {
                left: 0.0,
                top: header_h,
                right: self.w_dip,
                bottom: self.h_dip - footer_h,
            };
            rt.PushAxisAlignedClip(&clip, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);

            let card_x = 22.0f32;
            let card_w = self.w_dip - 44.0;
            let inner_x = card_x + 18.0;
            let inner_w = card_w - 36.0;
            let mut y = header_h + 18.0 - self.scroll_y;
            let content_start = y;

            // 1. Сохранение
            let c1_h = 304.0f32;
            draw_card(&rt, UiRect::new(card_x, y, card_w, c1_h));
            draw_card_header(
                &rt, &self.ctx, &mut self.icons, inner_x, y + 16.0,
                IconName::Folder, theme::CONTROL_BG, theme::PANEL_BORDER, theme::TEXT_PRIMARY,
                "Сохранение",
            );
            let mut ry = y + 58.0;
            draw_text(&rt, &self.ctx, UiRect::new(inner_x, ry, 240.0, 18.0), "Папка для скриншотов", &self.ctx.font_13, theme::TEXT_SECONDARY, false, false);
            ry += 24.0;
            self.draw_path_row(&rt, inner_x, ry, inner_w, &self.draft.screenshots_folder.clone(), "", Some(IconName::Folder), "Обзор…", HitId::BrowseScreenshots);
            ry += 46.0;

            draw_text(&rt, &self.ctx, UiRect::new(inner_x, ry, 240.0, 18.0), "Папка для видео", &self.ctx.font_13, theme::TEXT_SECONDARY, false, false);
            ry += 24.0;
            self.draw_path_row(&rt, inner_x, ry, inner_w, &self.draft.videos_folder.clone(), "", Some(IconName::Folder), "Обзор…", HitId::BrowseVideos);
            ry += 48.0;

            self.draw_combo_row(&rt, inner_x, ry, inner_w, "Формат скриншота", ComboKind::ImageFormat);
            ry += 48.0;

            self.draw_two_line_switch(
                &rt, inner_x, ry, inner_w,
                "Быстрое сохранение по Ctrl+S",
                "Сохраняет сразу в папку без диалога (Ctrl+Shift+S — «Сохранить как»)",
                self.switch_anim[0],
                HitId::ToggleQuickSave,
                false,
            );
            y += c1_h + 16.0;

            // 2. Видеозапись (MP4 / H.264)
            let ff_missing = self.ffmpeg_resolved.is_none();
            let c2_h = if ff_missing { 418.0f32 } else { 374.0f32 };
            draw_card(&rt, UiRect::new(card_x, y, card_w, c2_h));
            draw_card_header(
                &rt, &self.ctx, &mut self.icons, inner_x, y + 16.0,
                IconName::VideoCamera, theme::RECORD_SUBTLE_BG, theme::RECORD_SUBTLE_BORDER, theme::RECORD_TEXT,
                "Видеозапись (MP4 / H.264)",
            );
            let mut ry = y + 60.0;
            self.draw_combo_row(&rt, inner_x, ry, inner_w, "Частота кадров", ComboKind::Fps);
            ry += 44.0;
            self.draw_combo_row(&rt, inner_x, ry, inner_w, "Качество видео", ComboKind::Quality);
            ry += 44.0;
            self.draw_combo_row(&rt, inner_x, ry, inner_w, "Кодировщик", ComboKind::Encoder);
            ry += 50.0;

            self.draw_two_line_switch(
                &rt, inner_x, ry, inner_w,
                "Показывать курсор мыши",
                "Отображать указатель мыши на записанном видео",
                self.switch_anim[1],
                HitId::ToggleCursor,
                false,
            );
            ry += 54.0;

            draw_text(&rt, &self.ctx, UiRect::new(inner_x, ry, inner_w, 18.0), "Путь к FFmpeg (необязательно — определяется автоматически)", &self.ctx.font_13, theme::TEXT_SECONDARY, false, false);
            ry += 24.0;
            self.draw_path_row(&rt, inner_x, ry, inner_w, &self.draft.ffmpeg_path.clone(), "Автоматически (папка программы / PATH)", None, "Указать…", HitId::BrowseFfmpeg);
            ry += 44.0;

            let (ff_ok, ff_text) = match &self.ffmpeg_resolved {
                Some(p) => (true, format!("Найден: {p}")),
                None => (false, "FFmpeg не найден — необходим для записи видео MP4".to_string()),
            };
            draw_status_pill(&rt, &self.ctx, &mut self.icons, UiRect::new(inner_x, ry, inner_w, 32.0), ff_ok, &ff_text);
            if ff_missing {
                ry += 42.0;
                let btn_w = 176.0f32;
                draw_text(
                    &rt,
                    &self.ctx,
                    UiRect::new(inner_x, ry, inner_w - btn_w - 12.0, 34.0),
                    "Компактная сборка (~2 МБ, скачивается за пару секунд)",
                    &self.ctx.font_12,
                    theme::TEXT_MUTED,
                    false,
                    false,
                );
                let inst_r = UiRect::new(inner_x + inner_w - btn_w, ry, btn_w, 34.0);
                draw_button_smooth(
                    &rt,
                    &self.ctx,
                    &mut self.icons,
                    inst_r,
                    Some(IconName::Download),
                    "Установить FFmpeg",
                    ButtonStyle::PrimarySatin,
                    self.smooth.hover_t(HitId::InstallFfmpeg),
                    self.smooth.press_t(HitId::InstallFfmpeg),
                    true,
                    false,
                );
                self.scroll_hits.push((HitId::InstallFfmpeg, inst_r));
            }
            y += c2_h + 16.0;

            // 3. Аудио (WASAPI)
            let c3_h = 228.0f32;
            draw_card(&rt, UiRect::new(card_x, y, card_w, c3_h));
            draw_card_header(
                &rt, &self.ctx, &mut self.icons, inner_x, y + 16.0,
                IconName::SoundHigh, theme::SUCCESS_SUBTLE_BG, theme::SUCCESS_SUBTLE_BORDER, theme::SUCCESS_TEXT,
                "Аудио (WASAPI)",
            );
            let mut ry = y + 60.0;
            self.draw_two_line_switch(
                &rt, inner_x, ry, inner_w,
                "Записывать системный звук",
                "Звук из игр, браузера и приложений (WASAPI Loopback)",
                self.switch_anim[2],
                HitId::ToggleSysAudio,
                false,
            );
            ry += 52.0;
            self.draw_two_line_switch(
                &rt, inner_x, ry, inner_w,
                "Записывать микрофон",
                "Микшируется с системным звуком в единую дорожку",
                self.switch_anim[3],
                HitId::ToggleMic,
                false,
            );
            ry += 54.0;
            self.draw_combo_row(&rt, inner_x, ry, inner_w, "Устройство микрофона", ComboKind::Microphone);
            y += c3_h + 16.0;

            // 4. Горячие клавиши
            let c4_h = 304.0f32;
            draw_card(&rt, UiRect::new(card_x, y, card_w, c4_h));
            draw_card_header(
                &rt, &self.ctx, &mut self.icons, inner_x, y + 16.0,
                IconName::KeyCommand, theme::CONTROL_BG, theme::PANEL_BORDER, theme::TEXT_PRIMARY,
                "Горячие клавиши",
            );
            draw_text(
                &rt,
                &self.ctx,
                UiRect::new(inner_x + 40.0, y + 48.0, inner_w - 40.0, 16.0),
                "Кликните на поле и нажмите нужную комбинацию (Backspace — очистить)",
                &self.ctx.font_12,
                theme::TEXT_MUTED,
                false,
                false,
            );
            let hk_labels = [
                "Скриншот / Выделить область",
                "Резервный хоткей захвата",
                "Записать весь экран",
                "Пауза / Продолжить запись",
                "Остановить запись",
            ];
            let mut ry = y + 76.0;
            for (idx, lbl) in hk_labels.iter().enumerate() {
                draw_text(&rt, &self.ctx, UiRect::new(inner_x, ry, inner_w - 200.0, 34.0), lbl, &self.ctx.font_13, theme::TEXT_SECONDARY, false, false);
                let field_r = UiRect::new(inner_x + inner_w - 190.0, ry, 190.0, 34.0);
                let is_cap = self.capturing_hotkey == Some(idx);
                let bg = if is_cap { theme::CARD_ELEVATED } else { theme::CONTROL_BG };
                let border = if is_cap {
                    theme::FOCUS_BORDER
                } else if self.hovered == Some(HitId::Hotkey(idx)) {
                    theme::INPUT_BORDER
                } else {
                    theme::PANEL_BORDER
                };
                fill_rounded_rect(&rt, field_r, theme::RADIUS_BUTTON, bg);
                stroke_rounded_rect(&rt, field_r, theme::RADIUS_BUTTON, border, if is_cap { 1.5 } else { 1.0 });
                let txt = if is_cap { "Нажмите клавиши…".to_string() } else { self.hotkey_ref(idx).to_string() };
                let col = if is_cap || txt.is_empty() { theme::TEXT_MUTED } else { theme::TEXT_PRIMARY };
                let shown = if txt.is_empty() { "Не назначено" } else { &txt };
                draw_text(&rt, &self.ctx, field_r, shown, &self.ctx.font_mono_12, col, true, false);
                self.scroll_hits.push((HitId::Hotkey(idx), field_r));
                ry += 42.0;
            }
            y += c4_h + 16.0;

            // 5. Система
            let c5_h = 374.0f32;
            draw_card(&rt, UiRect::new(card_x, y, card_w, c5_h));
            draw_card_header(
                &rt, &self.ctx, &mut self.icons, inner_x, y + 16.0,
                IconName::Settings, theme::CONTROL_BG, theme::PANEL_BORDER, theme::TEXT_PRIMARY,
                "Система",
            );
            let mut ry = y + 60.0;
            self.draw_two_line_switch(
                &rt, inner_x, ry, inner_w,
                "Показывать уведомления",
                "Всплывающие окна после сохранения или копирования скриншотов и видео",
                self.switch_anim[4],
                HitId::ToggleNotifications,
                false,
            );
            ry += 52.0;
            self.draw_two_line_switch(
                &rt, inner_x, ry, inner_w,
                "Автозапуск с Windows",
                "Автоматически запускать SeShotRec в трее при входе в систему",
                self.switch_anim[5],
                HitId::ToggleAutostart,
                false,
            );
            ry += 52.0;
            self.draw_two_line_switch(
                &rt, inner_x, ry, inner_w,
                "Запускать с правами администратора",
                "Горячие клавиши будут работать поверх админской консоли, Диспетчера задач и игр",
                self.switch_anim[6],
                HitId::ToggleAdmin,
                self.is_admin_now,
            );
            ry += 56.0;

            draw_divider_h(&rt, inner_x, inner_x + inner_w, ry);
            ry += 14.0;

            // Updates row
            draw_text(&rt, &self.ctx, UiRect::new(inner_x, ry, inner_w - 205.0, 20.0), "Обновления программы", &self.ctx.font_13_semi, theme::TEXT_PRIMARY, false, false);
            draw_text(
                &rt,
                &self.ctx,
                UiRect::new(inner_x, ry + 20.0, inner_w - 205.0, 18.0),
                &self.update_status,
                &self.ctx.font_12,
                if self.update_status_ok { theme::TEXT_MUTED } else { theme::RECORD_TEXT },
                false,
                false,
            );
            let upd_r = UiRect::new(inner_x + inner_w - 190.0, ry + 2.0, 190.0, 34.0);
            draw_button_smooth(
                &rt, &self.ctx, &mut self.icons, upd_r,
                Some(IconName::RefreshDouble),
                if self.checking_updates { "Проверка…" } else { "Проверить обновления" },
                ButtonStyle::Secondary,
                self.smooth.hover_t(HitId::CheckUpdates),
                self.smooth.press_t(HitId::CheckUpdates),
                !self.checking_updates,
                false,
            );
            self.scroll_hits.push((HitId::CheckUpdates, upd_r));
            ry += 52.0;

            draw_divider_h(&rt, inner_x, inner_x + inner_w, ry);
            ry += 14.0;

            // Uninstall row
            draw_text(&rt, &self.ctx, UiRect::new(inner_x, ry, inner_w - 130.0, 20.0), "Удалить программу", &self.ctx.font_13_semi, theme::TEXT_PRIMARY, false, false);
            draw_text(&rt, &self.ctx, UiRect::new(inner_x, ry + 20.0, inner_w - 130.0, 18.0), "Удалит SeShotRec, ярлыки и автозапуск (скриншоты и видео останутся)", &self.ctx.font_12, theme::TEXT_MUTED, false, false);
            let uninst_r = UiRect::new(inner_x + inner_w - 112.0, ry + 2.0, 112.0, 34.0);
            draw_button_smooth(
                &rt, &self.ctx, &mut self.icons, uninst_r,
                Some(IconName::Trash),
                "Удалить",
                ButtonStyle::DangerSubtle,
                self.smooth.hover_t(HitId::UninstallApp),
                self.smooth.press_t(HitId::UninstallApp),
                true,
                false,
            );
            self.scroll_hits.push((HitId::UninstallApp, uninst_r));

            y += c5_h + 18.0;

            let total_content_h = y - content_start;
            self.max_scroll = (total_content_h - view_h).max(0.0);
            self.scroll_y = self.scroll_y.clamp(0.0, self.max_scroll);
            self.target_scroll_y = self.target_scroll_y.clamp(0.0, self.max_scroll);

            // Render open ComboBox dropdown popup with smooth slide-in
            if let Some(dd) = &self.open_dropdown {
                let kind = dd.kind;
                let items = self.combo_items(kind);
                let selected = self.combo_selected_idx(kind);
                let row_h = 32.0f32;
                let pop_h = items.len() as f32 * row_h + 12.0;
                let mut pop_y = dd.anchor.bottom() + 4.0;
                if pop_y + pop_h > self.h_dip - footer_h - 6.0 {
                    pop_y = (dd.anchor.y - pop_h - 4.0).max(header_h + 6.0);
                }
                let slide = (1.0 - self.dropdown_t) * -6.0;
                let pop_r = UiRect::new(dd.anchor.x, pop_y + slide, dd.anchor.w, pop_h);
                draw_panel_surface(&rt, pop_r, 10.0, true);
                for (i, text) in items.iter().enumerate() {
                    let ir = UiRect::new(pop_r.x + 6.0, pop_r.y + 6.0 + i as f32 * row_h, pop_r.w - 12.0, row_h);
                    let id = HitId::DropdownItem(kind, i);
                    let style = if i == selected {
                        ButtonStyle::ActivePill
                    } else {
                        ButtonStyle::Ghost
                    };
                    draw_button_smooth(
                        &rt, &self.ctx, &mut self.icons, ir,
                        None, text, style,
                        self.smooth.hover_t(id),
                        self.smooth.press_t(id),
                        true, true,
                    );
                    self.dropdown_hits.push((id, ir));
                }
            }

            rt.PopAxisAlignedClip();

            // Draggable dark scrollbar thumb
            if self.max_scroll > 1.0 {
                let track_h = view_h - 16.0;
                let thumb_h = (track_h * (view_h / total_content_h)).clamp(36.0, track_h);
                let thumb_y = header_h + 8.0 + (self.scroll_y / self.max_scroll) * (track_h - thumb_h);
                let thumb_r = UiRect::new(self.w_dip - 10.0, thumb_y, 5.0, thumb_h);
                self.scrollbar_thumb = UiRect::new(self.w_dip - 16.0, thumb_y, 14.0, thumb_h);
                fill_rounded_rect(
                    &rt,
                    thumb_r,
                    2.5,
                    if self.dragging_scrollbar { theme::FOCUS_BORDER } else { theme::PANEL_BORDER },
                );
            } else {
                self.scrollbar_thumb = UiRect::default();
            }

            // ---- Sticky Bottom Footer (`CardBg`, matching settings.png 1-to-1) ----
            let fy = self.h_dip - footer_h;
            fill_rounded_rect(&rt, UiRect::new(0.0, fy, self.w_dip, footer_h), 0.0, theme::CARD_BG);
            draw_divider_h(&rt, 0.0, self.w_dip, fy + 0.5);

            let save_r = UiRect::new(self.w_dip - 22.0 - 126.0, fy + 14.0, 126.0, 34.0);
            let cancel_r = UiRect::new(save_r.x - 10.0 - 108.0, fy + 14.0, 108.0, 34.0);
            draw_button_smooth(&rt, &self.ctx, &mut self.icons, cancel_r, None, "Отмена", ButtonStyle::Secondary, self.smooth.hover_t(HitId::Cancel), self.smooth.press_t(HitId::Cancel), true, false);
            draw_button_smooth(&rt, &self.ctx, &mut self.icons, save_r, Some(IconName::Check), "Сохранить", ButtonStyle::PrimarySatin, self.smooth.hover_t(HitId::Save), self.smooth.press_t(HitId::Save), true, false);
            self.fixed_hits.push((HitId::Cancel, cancel_r));
            self.fixed_hits.push((HitId::Save, save_r));

            let _ = rt.EndDraw(None, None);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_path_row(
        &mut self,
        rt: &ID2D1RenderTarget,
        x: f32,
        y: f32,
        w: f32,
        value: &str,
        placeholder: &str,
        btn_icon: Option<IconName>,
        btn_label: &str,
        hit: HitId,
    ) {
        let btn_w = 112.0f32;
        draw_text_field(rt, &self.ctx, UiRect::new(x, y, w - btn_w - 8.0, 34.0), value, placeholder, false, false);
        let btn_r = UiRect::new(x + w - btn_w, y, btn_w, 34.0);
        draw_button_smooth(rt, &self.ctx, &mut self.icons, btn_r, btn_icon, btn_label, ButtonStyle::Secondary, self.smooth.hover_t(hit), self.smooth.press_t(hit), true, false);
        self.scroll_hits.push((hit, btn_r));
    }

    fn draw_combo_row(&mut self, rt: &ID2D1RenderTarget, x: f32, y: f32, w: f32, label: &str, kind: ComboKind) {
        let label_w = 185.0f32;
        draw_text(rt, &self.ctx, UiRect::new(x, y, label_w, 34.0), label, &self.ctx.font_13, theme::TEXT_SECONDARY, false, false);
        let combo_r = UiRect::new(x + label_w, y, w - label_w, 34.0);
        let items = self.combo_items(kind);
        let idx = self.combo_selected_idx(kind);
        let val = items.get(idx).map(String::as_str).unwrap_or("");
        let is_open = self.open_dropdown.as_ref().map(|d| d.kind) == Some(kind);
        draw_combobox(rt, &self.ctx, &mut self.icons, combo_r, val, is_open, self.hovered == Some(HitId::Combo(kind)));
        self.scroll_hits.push((HitId::Combo(kind), combo_r));
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_two_line_switch(
        &mut self,
        rt: &ID2D1RenderTarget,
        x: f32,
        y: f32,
        w: f32,
        title: &str,
        subtitle: &str,
        anim_progress: f32,
        hit: HitId,
        show_admin_badge: bool,
    ) {
        let text_w = w - 58.0;
        draw_text(rt, &self.ctx, UiRect::new(x, y, text_w, 20.0), title, &self.ctx.font_13_semi, theme::TEXT_PRIMARY, false, false);
        if show_admin_badge {
            let (tw, _) = self.ctx.measure_text(title, &self.ctx.font_13_semi);
            let br = UiRect::new(x + tw + 10.0, y, 76.0, 20.0);
            fill_rounded_rect(rt, br, 6.0, theme::SUCCESS_SUBTLE_BG);
            stroke_rounded_rect(rt, br, 6.0, theme::SUCCESS_SUBTLE_BORDER, 1.0);
            self.icons.draw(rt, &self.ctx, IconName::ShieldCheck, br.x + 6.0, br.y + 4.0, 12.0, theme::SUCCESS_TEXT, 1.65);
            draw_text(rt, &self.ctx, UiRect::new(br.x + 21.0, br.y, br.w - 24.0, br.h), "Активно", &self.ctx.font_11, theme::SUCCESS_TEXT, false, false);
        }
        draw_text(rt, &self.ctx, UiRect::new(x, y + 20.0, text_w, 18.0), subtitle, &self.ctx.font_12, theme::TEXT_MUTED, false, false);
        let sw_r = UiRect::new(x + w - 44.0, y + 4.0, 44.0, 30.0);
        let full_row = UiRect::new(x, y, w, 38.0);
        draw_toggle_switch_animated(rt, sw_r, anim_progress, self.hovered == Some(hit));
        self.scroll_hits.push((hit, full_row));
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_card_header(
    rt: &ID2D1RenderTarget,
    ctx: &D2dContext,
    icons: &mut IconCache,
    x: f32,
    y: f32,
    icon: IconName,
    bg: windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F,
    border: windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F,
    fg: windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F,
    title: &str,
) {
    draw_icon_badge(rt, ctx, icons, UiRect::new(x, y, 30.0, 30.0), 8.0, icon, 15.0, bg, border, fg);
    draw_text(rt, ctx, UiRect::new(x + 40.0, y, 420.0, 30.0), title, &ctx.font_14_semi, theme::TEXT_PRIMARY, false, false);
}

unsafe extern "system" fn settings_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut SettingsState;
    if !ptr.is_null() {
        let mut deferred = SettingsDeferred::None;
        let mut set_capture = false;
        let mut release_capture = false;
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
                WM_MOUSEWHEEL => {
                    st.open_dropdown = None;
                    let delta = ((wparam.0 >> 16) as i16) as f32;
                    st.target_scroll_y =
                        (st.target_scroll_y - delta * 0.72).clamp(0.0, st.max_scroll);
                    st.mark_anim();
                    handled = Some(LRESULT(0));
                }
                WM_SETCURSOR => {
                    let id = if st.hovered.is_some() || st.dragging_scrollbar {
                        IDC_HAND
                    } else {
                        IDC_ARROW
                    };
                    if let Ok(cur) = LoadCursorW(None, id) {
                        SetCursor(cur);
                    }
                    handled = Some(LRESULT(1));
                }
                WM_CAPTURECHANGED => {
                    if st.dragging_scrollbar || st.pressed.is_some() {
                        st.dragging_scrollbar = false;
                        st.pressed = None;
                        st.dirty = true;
                    }
                    handled = Some(LRESULT(0));
                }
                WM_KEYUP => {
                    // Windows often emits only WM_KEYUP (not WM_KEYDOWN) for PrintScreen (VK_SNAPSHOT)
                    let vk = wparam.0 as u32;
                    if vk == VK_SNAPSHOT.0 as u32 {
                        if let Some(idx) = st.capturing_hotkey {
                            let mut mods = 0u32;
                            if (GetKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0 {
                                mods |= MOD_CONTROL;
                            }
                            if (GetKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000) != 0 {
                                mods |= MOD_SHIFT;
                            }
                            if (GetKeyState(VK_MENU.0 as i32) as u16 & 0x8000) != 0 {
                                mods |= MOD_ALT;
                            }
                            if ((GetKeyState(VK_LWIN.0 as i32) | GetKeyState(VK_RWIN.0 as i32))
                                as u16
                                & 0x8000)
                                != 0
                            {
                                mods |= MOD_WIN;
                            }
                            let formatted = format_hotkey(mods, vk);
                            if !formatted.is_empty() {
                                *st.hotkey_mut(idx) = formatted;
                                st.capturing_hotkey = None;
                                st.dirty = true;
                            }
                            handled = Some(LRESULT(0));
                        }
                    }
                }
                WM_KEYDOWN | WM_SYSKEYDOWN => {
                    let vk = wparam.0 as u32;
                    if let Some(idx) = st.capturing_hotkey {
                        if vk == VK_ESCAPE.0 as u32 {
                            st.capturing_hotkey = None;
                            st.dirty = true;
                        } else if vk == VK_BACK.0 as u32 || vk == VK_DELETE.0 as u32 {
                            st.hotkey_mut(idx).clear();
                            st.capturing_hotkey = None;
                            st.dirty = true;
                        } else if !is_modifier_vk(vk) {
                            let mut mods = 0u32;
                            if (GetKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0 {
                                mods |= MOD_CONTROL;
                            }
                            if (GetKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000) != 0 {
                                mods |= MOD_SHIFT;
                            }
                            if (GetKeyState(VK_MENU.0 as i32) as u16 & 0x8000) != 0 {
                                mods |= MOD_ALT;
                            }
                            if ((GetKeyState(VK_LWIN.0 as i32) | GetKeyState(VK_RWIN.0 as i32))
                                as u16
                                & 0x8000)
                                != 0
                            {
                                mods |= MOD_WIN;
                            }
                            let formatted = format_hotkey(mods, vk);
                            if !formatted.is_empty() {
                                *st.hotkey_mut(idx) = formatted;
                                st.capturing_hotkey = None;
                                st.dirty = true;
                            }
                        }
                        handled = Some(LRESULT(0));
                    } else if vk == VK_ESCAPE.0 as u32 {
                        if st.open_dropdown.is_some() {
                            st.open_dropdown = None;
                            st.mark_anim();
                        } else {
                            deferred = SettingsDeferred::Destroy;
                        }
                        handled = Some(LRESULT(0));
                    }
                }
                WM_UPDATE_CHECK_DONE => {
                    st.checking_updates = false;
                    let res = st.update_check_slot.lock().ok().and_then(|mut g| g.take());
                    if let Some(r) = res {
                        match r.status {
                            UpdateCheckStatus::UpToDate => {
                                st.update_status_ok = true;
                                st.update_status = format!(
                                    "У вас последняя версия ({})",
                                    SemVer::current().display_tag()
                                );
                            }
                            UpdateCheckStatus::UpdateAvailable => {
                                if let Some(info) = r.update {
                                    st.update_status_ok = true;
                                    st.update_status = format!("Доступна версия {}", info.tag_name);
                                    deferred = SettingsDeferred::ShowUpdateDialog(info);
                                }
                            }
                            UpdateCheckStatus::Failed => {
                                st.update_status_ok = false;
                                st.update_status = r
                                    .error_message
                                    .unwrap_or_else(|| "Не удалось проверить обновления".to_string());
                            }
                        }
                    }
                    st.dirty = true;
                    handled = Some(LRESULT(0));
                }
                WM_MOUSEMOVE => {
                    let x = px_to_dip((lparam.0 & 0xFFFF) as i16 as i32, st.dpi);
                    let y = px_to_dip(((lparam.0 >> 16) & 0xFFFF) as i16 as i32, st.dpi);
                    if st.dragging_scrollbar && st.max_scroll > 1.0 {
                        let view_h = st.h_dip - st.header_h() - st.footer_h();
                        let track_h = (view_h - 16.0 - st.scrollbar_thumb.h).max(1.0);
                        let rel = (y - st.scrollbar_drag_offset - (st.header_h() + 8.0)) / track_h;
                        let target = rel.clamp(0.0, 1.0) * st.max_scroll;
                        st.target_scroll_y = target;
                        st.scroll_y = target;
                        st.dirty = true;
                    } else {
                        let h = st.hit(x, y);
                        if h != st.hovered {
                            st.hovered = h;
                            st.mark_anim();
                        }
                    }
                    handled = Some(LRESULT(0));
                }
                WM_LBUTTONDOWN => {
                    let x = px_to_dip((lparam.0 & 0xFFFF) as i16 as i32, st.dpi);
                    let y = px_to_dip(((lparam.0 >> 16) & 0xFFFF) as i16 as i32, st.dpi);
                    if st.scrollbar_thumb.w > 0.0 && st.scrollbar_thumb.contains(x, y) {
                        st.open_dropdown = None;
                        st.dragging_scrollbar = true;
                        st.scrollbar_drag_offset = y - st.scrollbar_thumb.y;
                        set_capture = true;
                        st.dirty = true;
                    } else {
                        let hit = st.hit(x, y);
                        if hit.is_none() && st.open_dropdown.is_some() {
                            st.open_dropdown = None;
                            st.mark_anim();
                        } else {
                            st.pressed = hit;
                            st.mark_anim();
                        }
                    }
                    handled = Some(LRESULT(0));
                }
                WM_LBUTTONUP => {
                    if st.dragging_scrollbar {
                        st.dragging_scrollbar = false;
                        release_capture = true;
                        st.dirty = true;
                    } else {
                        let x = px_to_dip((lparam.0 & 0xFFFF) as i16 as i32, st.dpi);
                        let y = px_to_dip(((lparam.0 >> 16) & 0xFFFF) as i16 as i32, st.dpi);
                        if let (Some(p), Some(h)) = (st.pressed.take(), st.hit(x, y)) {
                            if p == h {
                                deferred = st.handle_click(hwnd, h);
                            }
                        }
                        st.mark_anim();
                    }
                    handled = Some(LRESULT(0));
                }
                WM_CLOSE => {
                    deferred = SettingsDeferred::Destroy;
                    handled = Some(LRESULT(0));
                }
                WM_DESTROY => {
                    st.closed = true;
                    handled = Some(LRESULT(0));
                }
                _ => {}
            }
        }

        // Execute Win32 calls & nested modal dialogs strictly outside `&mut SettingsState`!
        if set_capture {
            SetCapture(hwnd);
        }
        if release_capture {
            let _ = ReleaseCapture();
        }
        match deferred {
            SettingsDeferred::None => {}
            SettingsDeferred::BrowseScreenshots => {
                if let Some(dir) = pick_folder_dialog(hwnd, "Выберите папку для скриншотов") {
                    let st = &mut *ptr;
                    st.draft.screenshots_folder = dir.to_string_lossy().into_owned();
                    st.dirty = true;
                }
            }
            SettingsDeferred::BrowseVideos => {
                if let Some(dir) = pick_folder_dialog(hwnd, "Выберите папку для видео") {
                    let st = &mut *ptr;
                    st.draft.videos_folder = dir.to_string_lossy().into_owned();
                    st.dirty = true;
                }
            }
            SettingsDeferred::BrowseFfmpeg => {
                if let Some(path) = pick_ffmpeg_exe_dialog(hwnd) {
                    let st = &mut *ptr;
                    st.draft.ffmpeg_path = path.to_string_lossy().into_owned();
                    st.ffmpeg_resolved = resolve_ffmpeg_path(&st.draft.ffmpeg_path)
                        .map(|p| p.to_string_lossy().into_owned());
                    st.dirty = true;
                }
            }
            SettingsDeferred::InstallFfmpeg => {
                if let FfmpegDialogOutcome::Installed(path) = show_ffmpeg_install_dialog(true) {
                    let st = &mut *ptr;
                    st.ffmpeg_resolved = Some(path.to_string_lossy().into_owned());
                    st.dirty = true;
                }
            }
            SettingsDeferred::ConfirmUninstall => {
                if let Some(remove_user_settings) = show_confirm_uninstall_dialog() {
                    {
                        let st = &mut *ptr;
                        st.outcome = SettingsOutcome::RequestUninstall {
                            remove_user_settings,
                        };
                    }
                    let _ = DestroyWindow(hwnd);
                }
            }
            SettingsDeferred::ShowUpdateDialog(info) => {
                let tag = info.tag_name.clone();
                match show_update_available_dialog(info) {
                    UpdateDialogOutcome::LaunchedInstaller => {
                        {
                            let st = &mut *ptr;
                            st.outcome = SettingsOutcome::ExitForInstaller;
                        }
                        let _ = DestroyWindow(hwnd);
                    }
                    UpdateDialogOutcome::Postpone => {
                        let mut svc = SettingsService::load_default();
                        svc.postpone_update(&tag, 3 * 24 * 3600);
                        let st = &mut *ptr;
                        st.draft.postponed_update_version = svc.current.postponed_update_version;
                        st.draft.postponed_update_until_utc =
                            svc.current.postponed_update_until_utc;
                        st.dirty = true;
                    }
                    UpdateDialogOutcome::Closed => {}
                }
            }
            SettingsDeferred::Destroy => {
                let _ = DestroyWindow(hwnd);
            }
        }
        if let Some(res) = handled {
            return res;
        }
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}
