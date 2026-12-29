//! Native Studio Graphite Settings Window rendered via Direct2D + DirectWrite.
//! Supports folders, image format, video FPS/quality/encoder, WASAPI microphone selector,
//! live hotkey capture, autostart/admin/notifications toggles, manual update check, and uninstall.

use crate::dialogs::{show_confirm_uninstall_dialog, show_update_available_dialog, UpdateDialogOutcome};
use crate::platform::{is_running_as_administrator, primary_work_area};
use crate::recorder::resolve_ffmpeg_path;
use crate::wasapi::{enumerate_microphones, AudioDeviceInfo};
use ssr_core::hotkeys::{format_hotkey, is_modifier_vk, MOD_ALT, MOD_CONTROL, MOD_SHIFT, MOD_WIN};
use ssr_core::settings::{to_wide_null, AppSettings, EncoderPreference, VideoQualityPreset};
use ssr_core::updater::{check_for_update, SemVer, UpdateCheckResult, UpdateCheckStatus};
use ssr_ui::d2d::{create_bitmap_from_bgra, decode_png_to_premul_bgra, D2dContext};
use ssr_ui::iconoir::{IconCache, IconName};
use ssr_ui::theme;
use ssr_ui::widgets::{
    draw_badge, draw_button, draw_card, draw_divider_h, draw_text, draw_text_field,
    draw_toggle_switch, fill_rounded_rect, ButtonStyle, UiRect,
};
use ssr_ui::win32_window::{
    apply_dark_titlebar, dip_to_px, module_handle, pick_folder_dialog, px_to_dip,
    register_window_class, window_dpi,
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
    GetKeyState, VK_CONTROL, VK_ESCAPE, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
    GetMessageW, GetWindowLongPtrW, PostMessageW, SetForegroundWindow,
    SetWindowLongPtrW, SetWindowPos, ShowWindow, TranslateMessage, GWLP_USERDATA, MSG,
    SWP_NOZORDER, SW_SHOW, WM_CLOSE, WM_DESTROY, WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_PAINT, WM_SYSKEYDOWN, WS_CAPTION,
    WS_EX_APPWINDOW, WS_MINIMIZEBOX, WS_SYSMENU,
};

const LOGO_PNG_BYTES: &[u8] = include_bytes!("../../../assets/SeShotRec-logo.png");
const SETTINGS_CLASS: &str = "SeShotRec_SettingsWindow";
const WM_UPDATE_CHECK_DONE: u32 = 0x8000 + 40;

pub enum SettingsOutcome {
    Cancelled,
    Saved(AppSettings),
    RequestUninstall { remove_user_settings: bool },
    RequestPostponeUpdate(String),
    ExitForInstaller,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HitId {
    BrowseScreenshots,
    BrowseVideos,
    FormatPng,
    FormatJpg,
    ToggleQuickSave,
    Fps30,
    Fps60,
    QualHigh,
    QualMedium,
    QualCompact,
    EncAuto,
    EncCpu,
    ToggleCursor,
    ToggleSysAudio,
    ToggleMic,
    CycleMicDevice,
    ResetFfmpeg,
    Hotkey(usize),
    ToggleAutostart,
    ToggleAdmin,
    ToggleNotifications,
    CheckUpdates,
    UninstallApp,
    Cancel,
    Save,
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
    ffmpeg_found: bool,

    scroll_y: f32,
    max_scroll: f32,
    capturing_hotkey: Option<usize>,

    checking_updates: bool,
    update_status: String,
    update_status_ok: bool,
    update_check_slot: Arc<Mutex<Option<UpdateCheckResult>>>,

    // Hitboxes rebuilt each render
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

    let w_dip = 620.0f32;
    let h_dip = 680.0f32;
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
            640,
            720,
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
        return SettingsOutcome::Cancelled;
    };

    let base_rt: ID2D1RenderTarget = rt.clone().into();
    let logo = decode_png_to_premul_bgra(LOGO_PNG_BYTES)
        .ok()
        .and_then(|(w, h, px)| create_bitmap_from_bgra(&base_rt, w, h, &px).ok());

    let mics = enumerate_microphones();
    let ffmpeg_found = resolve_ffmpeg_path(&current.ffmpeg_path).is_some();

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
        ffmpeg_found,
        scroll_y: 0.0,
        max_scroll: 480.0,
        capturing_hotkey: None,
        checking_updates: false,
        update_status: String::new(),
        update_status_ok: true,
        update_check_slot: Arc::new(Mutex::new(None)),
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

        let mut msg = MSG::default();
        while !(*ptr).closed && GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
    }

    state.outcome
}

impl SettingsState {
    fn header_h(&self) -> f32 {
        68.0
    }
    fn footer_h(&self) -> f32 {
        64.0
    }

    fn hit(&self, x: f32, y: f32) -> Option<HitId> {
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

    fn current_mic_label(&self) -> String {
        if self.draft.microphone_device_id.trim().is_empty() {
            return "Микрофон по умолчанию (Windows)".to_string();
        }
        for m in &self.mics {
            if m.id == self.draft.microphone_device_id {
                return m.name.clone();
            }
        }
        "Микрофон по умолчанию (Windows)".to_string()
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

    fn handle_click(&mut self, hwnd: HWND, id: HitId) {
        self.capturing_hotkey = None;
        match id {
            HitId::BrowseScreenshots => {
                if let Some(dir) = pick_folder_dialog(hwnd, "Выберите папку для скриншотов") {
                    self.draft.screenshots_folder = dir.to_string_lossy().into_owned();
                }
            }
            HitId::BrowseVideos => {
                if let Some(dir) = pick_folder_dialog(hwnd, "Выберите папку для видео") {
                    self.draft.videos_folder = dir.to_string_lossy().into_owned();
                }
            }
            HitId::FormatPng => self.draft.image_format = "png".to_string(),
            HitId::FormatJpg => self.draft.image_format = "jpg".to_string(),
            HitId::ToggleQuickSave => self.draft.quick_save_on_ctrl_s = !self.draft.quick_save_on_ctrl_s,
            HitId::Fps30 => self.draft.video_fps = 30,
            HitId::Fps60 => self.draft.video_fps = 60,
            HitId::QualHigh => self.draft.video_quality = VideoQualityPreset::High,
            HitId::QualMedium => self.draft.video_quality = VideoQualityPreset::Medium,
            HitId::QualCompact => self.draft.video_quality = VideoQualityPreset::Compact,
            HitId::EncAuto => self.draft.encoder_preference = EncoderPreference::Auto,
            HitId::EncCpu => self.draft.encoder_preference = EncoderPreference::CpuX264,
            HitId::ToggleCursor => self.draft.show_cursor_in_video = !self.draft.show_cursor_in_video,
            HitId::ToggleSysAudio => self.draft.record_system_audio = !self.draft.record_system_audio,
            HitId::ToggleMic => self.draft.record_microphone = !self.draft.record_microphone,
            HitId::CycleMicDevice => {
                if self.mics.is_empty() {
                    self.draft.microphone_device_id.clear();
                } else if self.draft.microphone_device_id.is_empty() {
                    self.draft.microphone_device_id = self.mics[0].id.clone();
                } else if let Some(pos) = self.mics.iter().position(|m| m.id == self.draft.microphone_device_id) {
                    if pos + 1 < self.mics.len() {
                        self.draft.microphone_device_id = self.mics[pos + 1].id.clone();
                    } else {
                        self.draft.microphone_device_id.clear();
                    }
                } else {
                    self.draft.microphone_device_id.clear();
                }
            }
            HitId::ResetFfmpeg => {
                self.draft.ffmpeg_path.clear();
                self.ffmpeg_found = resolve_ffmpeg_path("").is_some();
            }
            HitId::Hotkey(idx) => {
                self.capturing_hotkey = Some(idx);
            }
            HitId::ToggleAutostart => self.draft.autostart_with_windows = !self.draft.autostart_with_windows,
            HitId::ToggleAdmin => self.draft.run_as_administrator = !self.draft.run_as_administrator,
            HitId::ToggleNotifications => self.draft.show_notifications = !self.draft.show_notifications,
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
            HitId::UninstallApp => {
                if let Some(remove_user_settings) = show_confirm_uninstall_dialog() {
                    self.outcome = SettingsOutcome::RequestUninstall { remove_user_settings };
                    unsafe {
                        let _ = DestroyWindow(hwnd);
                    }
                }
            }
            HitId::Cancel => {
                self.outcome = SettingsOutcome::Cancelled;
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
            }
            HitId::Save => {
                self.outcome = SettingsOutcome::Saved(self.draft.clone());
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
            }
        }
    }

    fn render(&mut self) {
        self.scroll_hits.clear();
        self.fixed_hits.clear();

        let rt: ID2D1RenderTarget = self.rt.clone().into();
        let header_h = self.header_h();
        let footer_h = self.footer_h();
        let view_h = self.h_dip - header_h - footer_h;

        unsafe {
            rt.BeginDraw();
            rt.Clear(Some(&theme::CANVAS_BG));

            // ---- Header ----
            if let Some(bmp) = &self.logo {
                let rc = D2D_RECT_F {
                    left: 20.0,
                    top: 14.0,
                    right: 54.0,
                    bottom: 48.0,
                };
                rt.DrawBitmap(bmp, Some(&rc), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
            }
            draw_text(
                &rt,
                &self.ctx,
                UiRect::new(66.0, 12.0, 260.0, 24.0),
                "Настройки SeShotRec",
                &self.ctx.font_14_semi,
                theme::TEXT_PRIMARY,
                false,
                false,
            );
            draw_text(
                &rt,
                &self.ctx,
                UiRect::new(66.0, 34.0, 320.0, 18.0),
                &format!("Studio Graphite · Rust Native {}", SemVer::current().display_tag()),
                &self.ctx.font_11,
                theme::TEXT_MUTED,
                false,
                false,
            );
            draw_divider_h(&rt, 0.0, self.w_dip, header_h - 0.5);

            // ---- Scrollable Body ----
            let clip = D2D_RECT_F {
                left: 0.0,
                top: header_h,
                right: self.w_dip,
                bottom: self.h_dip - footer_h,
            };
            rt.PushAxisAlignedClip(&clip, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);

            let card_x = 20.0f32;
            let card_w = self.w_dip - 40.0;
            let mut y = header_h + 16.0 - self.scroll_y;
            let content_start = y;

            // CARD 1: Папки и скриншоты
            let c1_h = 204.0f32;
            draw_card(&rt, UiRect::new(card_x, y, card_w, c1_h));
            draw_section_header(&rt, &self.ctx, &mut self.icons, card_x + 16.0, y + 14.0, IconName::MediaImageFolder, "Папки и скриншоты");

            let mut ry = y + 44.0;
            self.draw_folder_row(&rt, card_x + 16.0, ry, card_w - 32.0, "Скриншоты", &self.draft.screenshots_folder.clone(), HitId::BrowseScreenshots);
            ry += 40.0;
            self.draw_folder_row(&rt, card_x + 16.0, ry, card_w - 32.0, "Видео", &self.draft.videos_folder.clone(), HitId::BrowseVideos);
            ry += 42.0;

            // Format PNG / JPG
            draw_text(&rt, &self.ctx, UiRect::new(card_x + 16.0, ry, 200.0, 30.0), "Формат скриншота", &self.ctx.font_12, theme::TEXT_SECONDARY, false, false);
            let is_jpg = self.draft.image_format.eq_ignore_ascii_case("jpg");
            self.draw_seg(&rt, UiRect::new(card_x + card_w - 16.0 - 148.0, ry, 70.0, 30.0), "PNG", !is_jpg, HitId::FormatPng);
            self.draw_seg(&rt, UiRect::new(card_x + card_w - 16.0 - 72.0, ry, 72.0, 30.0), "JPG", is_jpg, HitId::FormatJpg);
            ry += 38.0;

            self.draw_toggle_row(&rt, card_x + 16.0, ry, card_w - 32.0, "Быстро сохранять по Ctrl+S без диалога", self.draft.quick_save_on_ctrl_s, HitId::ToggleQuickSave);
            y += c1_h + 14.0;

            // CARD 2: Запись видео и звука
            let c2_h = 312.0f32;
            draw_card(&rt, UiRect::new(card_x, y, card_w, c2_h));
            draw_section_header(&rt, &self.ctx, &mut self.icons, card_x + 16.0, y + 14.0, IconName::VideoCamera, "Запись видео и звука");

            let mut ry = y + 46.0;
            draw_text(&rt, &self.ctx, UiRect::new(card_x + 16.0, ry, 200.0, 30.0), "Частота кадров", &self.ctx.font_12, theme::TEXT_SECONDARY, false, false);
            self.draw_seg(&rt, UiRect::new(card_x + card_w - 16.0 - 156.0, ry, 74.0, 30.0), "30 FPS", self.draft.video_fps < 60, HitId::Fps30);
            self.draw_seg(&rt, UiRect::new(card_x + card_w - 16.0 - 76.0, ry, 76.0, 30.0), "60 FPS", self.draft.video_fps >= 60, HitId::Fps60);
            ry += 38.0;

            draw_text(&rt, &self.ctx, UiRect::new(card_x + 16.0, ry, 180.0, 30.0), "Качество видео", &self.ctx.font_12, theme::TEXT_SECONDARY, false, false);
            let qx = card_x + card_w - 16.0 - 278.0;
            self.draw_seg(&rt, UiRect::new(qx, ry, 86.0, 30.0), "Высокое", self.draft.video_quality == VideoQualityPreset::High, HitId::QualHigh);
            self.draw_seg(&rt, UiRect::new(qx + 92.0, ry, 86.0, 30.0), "Среднее", self.draft.video_quality == VideoQualityPreset::Medium, HitId::QualMedium);
            self.draw_seg(&rt, UiRect::new(qx + 184.0, ry, 94.0, 30.0), "Компактное", self.draft.video_quality == VideoQualityPreset::Compact, HitId::QualCompact);
            ry += 38.0;

            draw_text(&rt, &self.ctx, UiRect::new(card_x + 16.0, ry, 180.0, 30.0), "Кодировщик", &self.ctx.font_12, theme::TEXT_SECONDARY, false, false);
            self.draw_seg(&rt, UiRect::new(card_x + card_w - 16.0 - 216.0, ry, 110.0, 30.0), "Авто (GPU)", self.draft.encoder_preference == EncoderPreference::Auto, HitId::EncAuto);
            self.draw_seg(&rt, UiRect::new(card_x + card_w - 16.0 - 100.0, ry, 100.0, 30.0), "CPU (x264)", self.draft.encoder_preference == EncoderPreference::CpuX264, HitId::EncCpu);
            ry += 38.0;

            self.draw_toggle_row(&rt, card_x + 16.0, ry, card_w - 32.0, "Показывать курсор на видео", self.draft.show_cursor_in_video, HitId::ToggleCursor);
            ry += 34.0;
            self.draw_toggle_row(&rt, card_x + 16.0, ry, card_w - 32.0, "Записывать системный звук", self.draft.record_system_audio, HitId::ToggleSysAudio);
            ry += 34.0;
            self.draw_toggle_row(&rt, card_x + 16.0, ry, card_w - 32.0, "Записывать микрофон", self.draft.record_microphone, HitId::ToggleMic);
            ry += 38.0;

            // Mic selector + FFmpeg badge
            let mic_label = self.current_mic_label();
            draw_text(&rt, &self.ctx, UiRect::new(card_x + 16.0, ry, 92.0, 30.0), "Микрофон", &self.ctx.font_12, theme::TEXT_SECONDARY, false, false);
            let mic_btn = UiRect::new(card_x + 114.0, ry, 250.0, 30.0);
            self.draw_scroll_btn(&rt, mic_btn, Some(IconName::Microphone), &mic_label, ButtonStyle::Secondary, HitId::CycleMicDevice, true);

            let ff_badge = UiRect::new(card_x + card_w - 16.0 - 184.0, ry + 3.0, 108.0, 24.0);
            if self.ffmpeg_found {
                draw_badge(&rt, &self.ctx, ff_badge, "FFmpeg найден", theme::SUCCESS_SUBTLE_BG, theme::SUCCESS_SUBTLE_BORDER, theme::SUCCESS_TEXT);
            } else {
                draw_badge(&rt, &self.ctx, ff_badge, "Нет FFmpeg", theme::PAUSE_SUBTLE_BG, theme::PAUSE_SUBTLE_BORDER, theme::PAUSE_TEXT);
            }
            let ff_btn = UiRect::new(card_x + card_w - 16.0 - 70.0, ry, 70.0, 30.0);
            self.draw_scroll_btn(&rt, ff_btn, Some(IconName::Refresh), "Авто", ButtonStyle::Secondary, HitId::ResetFfmpeg, false);
            y += c2_h + 14.0;

            // CARD 3: Горячие клавиши
            let c3_h = 228.0f32;
            draw_card(&rt, UiRect::new(card_x, y, card_w, c3_h));
            draw_section_header(&rt, &self.ctx, &mut self.icons, card_x + 16.0, y + 14.0, IconName::KeyCommand, "Горячие клавиши (нажмите на поле для смены)");

            let hk_labels = [
                "Скриншот / выделить область",
                "Запасная комбинация скриншота",
                "Записать весь экран",
                "Пауза / продолжить запись",
                "Остановить запись",
            ];
            let mut ry = y + 46.0;
            for (idx, lbl) in hk_labels.iter().enumerate() {
                draw_text(&rt, &self.ctx, UiRect::new(card_x + 16.0, ry, 300.0, 30.0), lbl, &self.ctx.font_12, theme::TEXT_SECONDARY, false, false);
                let field_rect = UiRect::new(card_x + card_w - 16.0 - 180.0, ry, 180.0, 30.0);
                let is_cap = self.capturing_hotkey == Some(idx);
                let text = if is_cap {
                    "Нажмите клавиши…".to_string()
                } else {
                    self.hotkey_ref(idx).to_string()
                };
                draw_text_field(
                    &rt,
                    &self.ctx,
                    field_rect,
                    &text,
                    "Не назначено",
                    is_cap,
                    self.hovered == Some(HitId::Hotkey(idx)),
                );
                self.scroll_hits.push((HitId::Hotkey(idx), field_rect));
                ry += 35.0;
            }
            y += c3_h + 14.0;

            // CARD 4: Система, обновления и удаление
            let c4_h = 248.0f32;
            draw_card(&rt, UiRect::new(card_x, y, card_w, c4_h));
            draw_section_header(&rt, &self.ctx, &mut self.icons, card_x + 16.0, y + 14.0, IconName::ShieldCheck, "Система и обновления");

            let mut ry = y + 46.0;
            self.draw_toggle_row(&rt, card_x + 16.0, ry, card_w - 32.0, "Запускать вместе с Windows", self.draft.autostart_with_windows, HitId::ToggleAutostart);
            ry += 36.0;

            draw_text(&rt, &self.ctx, UiRect::new(card_x + 16.0, ry, 280.0, 30.0), "Запускать с правами администратора", &self.ctx.font_12, theme::TEXT_SECONDARY, false, false);
            if self.is_admin_now {
                draw_badge(&rt, &self.ctx, UiRect::new(card_x + 258.0, ry + 4.0, 66.0, 22.0), "Активно", theme::SUCCESS_SUBTLE_BG, theme::SUCCESS_SUBTLE_BORDER, theme::SUCCESS_TEXT);
            }
            let admin_sw = UiRect::new(card_x + card_w - 16.0 - 44.0, ry, 44.0, 30.0);
            draw_toggle_switch(&rt, admin_sw, self.draft.run_as_administrator, self.hovered == Some(HitId::ToggleAdmin));
            self.scroll_hits.push((HitId::ToggleAdmin, admin_sw));
            ry += 36.0;

            self.draw_toggle_row(&rt, card_x + 16.0, ry, card_w - 32.0, "Показывать уведомления после сохранения", self.draft.show_notifications, HitId::ToggleNotifications);
            ry += 42.0;

            // Updates row
            let upd_btn = UiRect::new(card_x + 16.0, ry, 182.0, 32.0);
            self.draw_scroll_btn(
                &rt,
                upd_btn,
                Some(IconName::RefreshDouble),
                if self.checking_updates { "Проверка…" } else { "Проверить обновления" },
                ButtonStyle::Secondary,
                HitId::CheckUpdates,
                false,
            );
            if !self.update_status.is_empty() {
                draw_text(
                    &rt,
                    &self.ctx,
                    UiRect::new(upd_btn.right() + 12.0, ry, card_w - 220.0, 32.0),
                    &self.update_status,
                    &self.ctx.font_11,
                    if self.update_status_ok { theme::SUCCESS_TEXT } else { theme::RECORD_TEXT },
                    false,
                    false,
                );
            }
            ry += 44.0;

            // Uninstall button
            let uninst_btn = UiRect::new(card_x + 16.0, ry, 182.0, 32.0);
            self.draw_scroll_btn(&rt, uninst_btn, Some(IconName::Trash), "Удалить программу…", ButtonStyle::DangerSubtle, HitId::UninstallApp, false);

            y += c4_h + 18.0;

            let total_content_h = y - content_start;
            self.max_scroll = (total_content_h - view_h).max(0.0);
            self.scroll_y = self.scroll_y.clamp(0.0, self.max_scroll);

            rt.PopAxisAlignedClip();

            // Thin scrollbar thumb
            if self.max_scroll > 1.0 {
                let track_h = view_h - 16.0;
                let thumb_h = (track_h * (view_h / total_content_h)).clamp(28.0, track_h);
                let thumb_y = header_h + 8.0 + (self.scroll_y / self.max_scroll) * (track_h - thumb_h);
                fill_rounded_rect(
                    &rt,
                    UiRect::new(self.w_dip - 8.0, thumb_y, 4.0, thumb_h),
                    2.0,
                    theme::PANEL_BORDER,
                );
            }

            // ---- Fixed Footer ----
            let fy = self.h_dip - footer_h;
            fill_rounded_rect(&rt, UiRect::new(0.0, fy, self.w_dip, footer_h), 0.0, theme::CANVAS_BG);
            draw_divider_h(&rt, 0.0, self.w_dip, fy + 0.5);

            let save_r = UiRect::new(self.w_dip - 20.0 - 122.0, fy + 14.0, 122.0, 36.0);
            let cancel_r = UiRect::new(save_r.x - 10.0 - 96.0, fy + 14.0, 96.0, 36.0);
            draw_button(&rt, &self.ctx, &mut self.icons, cancel_r, None, "Отмена", ButtonStyle::Secondary, self.hovered == Some(HitId::Cancel), self.pressed == Some(HitId::Cancel), true, false);
            draw_button(&rt, &self.ctx, &mut self.icons, save_r, Some(IconName::Check), "Сохранить", ButtonStyle::PrimarySatin, self.hovered == Some(HitId::Save), self.pressed == Some(HitId::Save), true, false);
            self.fixed_hits.push((HitId::Cancel, cancel_r));
            self.fixed_hits.push((HitId::Save, save_r));

            let _ = rt.EndDraw(None, None);
        }
    }

    fn draw_folder_row(&mut self, rt: &ID2D1RenderTarget, x: f32, y: f32, w: f32, label: &str, value: &str, hit: HitId) {
        draw_text(rt, &self.ctx, UiRect::new(x, y, 88.0, 30.0), label, &self.ctx.font_12, theme::TEXT_SECONDARY, false, false);
        let field_w = (w - 88.0 - 94.0 - 8.0).max(100.0);
        draw_text_field(rt, &self.ctx, UiRect::new(x + 88.0, y, field_w, 30.0), value, "", false, false);
        let btn_r = UiRect::new(x + w - 94.0, y, 94.0, 30.0);
        self.draw_scroll_btn(rt, btn_r, Some(IconName::Folder), "Обзор…", ButtonStyle::Secondary, hit, false);
    }

    fn draw_toggle_row(&mut self, rt: &ID2D1RenderTarget, x: f32, y: f32, w: f32, label: &str, checked: bool, hit: HitId) {
        draw_text(rt, &self.ctx, UiRect::new(x, y, w - 54.0, 30.0), label, &self.ctx.font_12, theme::TEXT_SECONDARY, false, false);
        let sw = UiRect::new(x + w - 44.0, y, 44.0, 30.0);
        draw_toggle_switch(rt, sw, checked, self.hovered == Some(hit));
        self.scroll_hits.push((hit, sw));
    }

    fn draw_seg(&mut self, rt: &ID2D1RenderTarget, rect: UiRect, label: &str, active: bool, hit: HitId) {
        let style = if active { ButtonStyle::ActivePill } else { ButtonStyle::Secondary };
        draw_button(rt, &self.ctx, &mut self.icons, rect, None, label, style, self.hovered == Some(hit), self.pressed == Some(hit), true, false);
        self.scroll_hits.push((hit, rect));
    }

    fn draw_scroll_btn(&mut self, rt: &ID2D1RenderTarget, rect: UiRect, icon: Option<IconName>, label: &str, style: ButtonStyle, hit: HitId, align_left: bool) {
        draw_button(rt, &self.ctx, &mut self.icons, rect, icon, label, style, self.hovered == Some(hit), self.pressed == Some(hit), true, align_left);
        self.scroll_hits.push((hit, rect));
    }
}

fn draw_section_header(
    rt: &ID2D1RenderTarget,
    ctx: &D2dContext,
    icons: &mut IconCache,
    x: f32,
    y: f32,
    icon: IconName,
    title: &str,
) {
    icons.draw(rt, ctx, icon, x, y + 2.0, 15.0, theme::TEXT_SECONDARY, 1.65);
    draw_text(
        rt,
        ctx,
        UiRect::new(x + 22.0, y, 480.0, 20.0),
        title,
        &ctx.font_13_semi,
        theme::TEXT_PRIMARY,
        false,
        false,
    );
}

unsafe extern "system" fn settings_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut SettingsState;
    if !ptr.is_null() {
        let st = &mut *ptr;
        match msg {
            WM_ERASEBKGND => return LRESULT(1),
            WM_PAINT => {
                st.render();
                let _ = ValidateRect(hwnd, None);
                return LRESULT(0);
            }
            WM_MOUSEWHEEL => {
                let delta = ((wparam.0 >> 16) as i16) as f32;
                st.scroll_y = (st.scroll_y - delta * 0.45).clamp(0.0, st.max_scroll);
                let _ = InvalidateRect(hwnd, None, false);
                return LRESULT(0);
            }
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                let vk = wparam.0 as u32;
                if let Some(idx) = st.capturing_hotkey {
                    if vk == VK_ESCAPE.0 as u32 {
                        st.capturing_hotkey = None;
                        let _ = InvalidateRect(hwnd, None, false);
                        return LRESULT(0);
                    }
                    if !is_modifier_vk(vk) {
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
                        if ((GetKeyState(VK_LWIN.0 as i32) | GetKeyState(VK_RWIN.0 as i32)) as u16 & 0x8000) != 0 {
                            mods |= MOD_WIN;
                        }
                        let formatted = format_hotkey(mods, vk);
                        if !formatted.is_empty() {
                            *st.hotkey_mut(idx) = formatted;
                            st.capturing_hotkey = None;
                            let _ = InvalidateRect(hwnd, None, false);
                        }
                    }
                    return LRESULT(0);
                } else if vk == VK_ESCAPE.0 as u32 {
                    let _ = DestroyWindow(hwnd);
                    return LRESULT(0);
                }
            }
            WM_UPDATE_CHECK_DONE => {
                st.checking_updates = false;
                let res = st.update_check_slot.lock().ok().and_then(|mut g| g.take());
                if let Some(r) = res {
                    match r.status {
                        UpdateCheckStatus::UpToDate => {
                            st.update_status_ok = true;
                            st.update_status = format!("У вас последняя версия ({})", SemVer::current().display_tag());
                        }
                        UpdateCheckStatus::UpdateAvailable => {
                            if let Some(info) = r.update {
                                let tag = info.tag_name.clone();
                                st.update_status_ok = true;
                                st.update_status = format!("Доступна версия {tag}");
                                match show_update_available_dialog(info) {
                                    UpdateDialogOutcome::LaunchedInstaller => {
                                        st.outcome = SettingsOutcome::ExitForInstaller;
                                        let _ = DestroyWindow(hwnd);
                                        return LRESULT(0);
                                    }
                                    UpdateDialogOutcome::Postpone => {
                                        st.outcome = SettingsOutcome::RequestPostponeUpdate(tag);
                                    }
                                    UpdateDialogOutcome::Closed => {}
                                }
                            }
                        }
                        UpdateCheckStatus::Failed => {
                            st.update_status_ok = false;
                            st.update_status = r.error_message.unwrap_or_else(|| "Не удалось проверить обновления".to_string());
                        }
                    }
                }
                let _ = InvalidateRect(hwnd, None, false);
                return LRESULT(0);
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
                        st.handle_click(hwnd, h);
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
