#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! Native Studio Graphite Installer matching v1.0.5 (`SetupWindow.xaml`) 1-to-1:
//! - Brand Header (`CardBg`) with SSR logo, `SeShotRec` bold title, version badge, subtitle
//! - 3-step flow: Config (3 cards: `Папка установки`, `Параметры`, `Компонент видеозаписи (FFmpeg)`),
//!   Installing Progress card, Done card with "Запустить SeShotRec сейчас" switch
//! - Sticky Bottom Footer (`CardBg`) with `Отмена` + `Установить` / `Готово`

mod installer;

use installer::{
    find_installed_ffmpeg, launch_installed_exe, pack_payload, perform_install, InstallOptions,
};
use ssr_core::settings::to_wide_null;
use ssr_core::APP_VERSION;
use ssr_ui::d2d::{create_bitmap_from_bgra, decode_png_to_premul_bgra, D2dContext};
use ssr_ui::iconoir::{IconCache, IconName};
use ssr_ui::theme;
use ssr_ui::widgets::{
    draw_button, draw_card, draw_divider_h, draw_icon_badge, draw_progress_bar, draw_status_pill,
    draw_text, draw_text_field, draw_toggle_switch_animated, fill_rounded_rect, stroke_rounded_rect,
    ButtonStyle, UiRect,
};
use ssr_ui::win32_window::{
    apply_dark_titlebar, dip_to_px, module_handle, pick_folder_dialog, px_to_dip,
    register_window_class, window_dpi,
};
use std::path::PathBuf;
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
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
    GetWindowLongPtrW, KillTimer, PostMessageW, PostQuitMessage, SetForegroundWindow, SetTimer,
    SetWindowLongPtrW, SetWindowPos, ShowWindow, SystemParametersInfoW, TranslateMessage,
    GWLP_USERDATA, MSG, SPI_GETWORKAREA, SWP_NOZORDER, SW_SHOW, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
    WM_CLOSE, WM_DESTROY, WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
    WM_PAINT, WM_TIMER, WS_CAPTION, WS_EX_APPWINDOW, WS_MINIMIZEBOX, WS_SYSMENU,
};

const LOGO_PNG_BYTES: &[u8] = include_bytes!("../../../assets/SeShotRec-logo.png");
const SETUP_CLASS: &str = "SeShotRec_SetupWindow";
const WM_INSTALL_PROGRESS: u32 = 0x8000 + 50;
const WM_INSTALL_DONE: u32 = 0x8000 + 51;
const TIMER_SETUP_ANIM: usize = 401;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SetupHit {
    BrowseDir,
    ToggleDesktop,
    ToggleStartMenu,
    ToggleAutostart,
    ToggleFfmpeg,
    ToggleLaunchAfter,
    Cancel,
    Install,
    Finish,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Configure,
    Installing,
    Done,
    Error,
}

struct SetupState {
    ctx: D2dContext,
    rt: ID2D1HwndRenderTarget,
    icons: IconCache,
    logo: Option<ID2D1Bitmap>,
    dpi: f32,
    w_dip: f32,
    h_dip: f32,

    options: InstallOptions,
    ffmpeg_path: Option<String>,
    launch_after_install: bool,
    phase: Phase,
    switch_anim: [f32; 5],
    display_pct: f32,
    anim_running: bool,

    progress_state: Arc<Mutex<(u32, String)>>,
    result_slot: Arc<Mutex<Option<Result<PathBuf, String>>>>,
    installed_exe: Option<PathBuf>,
    error_message: String,

    hits: Vec<(SetupHit, UiRect)>,
    hovered: Option<SetupHit>,
    pressed: Option<SetupHit>,
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() == 4 && args[1] == "--pack-payload" {
        if let Err(e) = pack_payload(&PathBuf::from(&args[2]), &PathBuf::from(&args[3])) {
            eprintln!("pack-payload failed: {e}");
            std::process::exit(1);
        }
        return;
    }

    let _ = register_window_class(SETUP_CLASS, Some(setup_wnd_proc));
    let Ok(ctx) = D2dContext::new() else { return };

    let ffmpeg_path = find_installed_ffmpeg().map(|p| p.to_string_lossy().into_owned());
    let w_dip = 568.0f32;
    let h_dip = if ffmpeg_path.is_some() { 632.0f32 } else { 680.0f32 };
    let style = WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
    let ex_style = WS_EX_APPWINDOW;

    let cls = to_wide_null(SETUP_CLASS);
    let title = to_wide_null("Установка — SeShotRec");
    let Ok(hwnd) = (unsafe {
        CreateWindowExW(
            ex_style,
            PCWSTR(cls.as_ptr()),
            PCWSTR(title.as_ptr()),
            style,
            0, 0, 588, 690,
            None, None, module_handle(), None,
        )
    }) else {
        return;
    };

    apply_dark_titlebar(hwnd);
    let dpi = window_dpi(hwnd);
    let cw_px = dip_to_px(w_dip, dpi);
    let ch_px = dip_to_px(h_dip, dpi);

    let mut wa = RECT { left: 0, top: 0, right: 1920, bottom: 1040 };
    let mut wr = RECT { left: 0, top: 0, right: cw_px, bottom: ch_px };
    unsafe {
        let _ = SystemParametersInfoW(
            SPI_GETWORKAREA, 0, Some(&mut wa as *mut RECT as *mut _),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        );
        let _ = AdjustWindowRectExForDpi(&mut wr, style, false, ex_style, dpi as u32);
        let win_w = wr.right - wr.left;
        let win_h = wr.bottom - wr.top;
        let x = wa.left + (wa.right - wa.left - win_w) / 2;
        let y = wa.top + (wa.bottom - wa.top - win_h) / 2;
        let _ = SetWindowPos(hwnd, None, x, y, win_w, win_h, SWP_NOZORDER);
    }

    let Ok(rt) = ctx.create_hwnd_target(hwnd, cw_px as u32, ch_px as u32, dpi) else {
        unsafe { let _ = DestroyWindow(hwnd); }
        return;
    };

    let base_rt: ID2D1RenderTarget = rt.clone().into();
    let logo = decode_png_to_premul_bgra(LOGO_PNG_BYTES)
        .ok()
        .and_then(|(w, h, px)| create_bitmap_from_bgra(&base_rt, w, h, &px).ok());

    let default_opts = InstallOptions::default();
    let mut state = Box::new(SetupState {
        ctx,
        rt,
        icons: IconCache::new(),
        logo,
        dpi,
        w_dip,
        h_dip,
        switch_anim: [
            if default_opts.create_desktop_shortcut { 1.0 } else { 0.0 },
            if default_opts.create_start_menu_shortcut { 1.0 } else { 0.0 },
            if default_opts.enable_autostart { 1.0 } else { 0.0 },
            if default_opts.install_ffmpeg_if_missing { 1.0 } else { 0.0 },
            1.0,
        ],
        display_pct: 0.0,
        anim_running: false,
        options: default_opts,
        ffmpeg_path,
        launch_after_install: true,
        phase: Phase::Configure,
        progress_state: Arc::new(Mutex::new((0, String::new()))),
        result_slot: Arc::new(Mutex::new(None)),
        installed_exe: None,
        error_message: String::new(),
        hits: Vec::new(),
        hovered: None,
        pressed: None,
    });

    let ptr: *mut SetupState = &mut *state;
    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, ptr as isize);
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        let _ = InvalidateRect(hwnd, None, false);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
    }
}

impl SetupState {
    fn ensure_anim(&mut self, hwnd: HWND) {
        if !self.anim_running {
            self.anim_running = true;
            unsafe {
                SetTimer(hwnd, TIMER_SETUP_ANIM, 15, None);
            }
        }
    }

    fn tick_anim(&mut self, hwnd: HWND) {
        let targets = [
            if self.options.create_desktop_shortcut { 1.0 } else { 0.0 },
            if self.options.create_start_menu_shortcut { 1.0 } else { 0.0 },
            if self.options.enable_autostart { 1.0 } else { 0.0 },
            if self.options.install_ffmpeg_if_missing { 1.0 } else { 0.0 },
            if self.launch_after_install { 1.0 } else { 0.0 },
        ];
        let mut active = false;
        for i in 0..5 {
            let d = targets[i] - self.switch_anim[i];
            if d.abs() > 0.01 {
                self.switch_anim[i] += d * 0.32;
                active = true;
            } else {
                self.switch_anim[i] = targets[i];
            }
        }
        if self.phase == Phase::Installing {
            let target_pct = self.progress_state.lock().map(|g| g.0 as f32).unwrap_or(0.0);
            let dp = target_pct - self.display_pct;
            if dp.abs() > 0.2 {
                self.display_pct += dp * 0.18;
                active = true;
            } else {
                self.display_pct = target_pct;
            }
        }
        if !active && self.anim_running {
            self.anim_running = false;
            unsafe {
                let _ = KillTimer(hwnd, TIMER_SETUP_ANIM);
            }
        }
        unsafe {
            let _ = InvalidateRect(hwnd, None, false);
        }
    }

    fn hit(&self, x: f32, y: f32) -> Option<SetupHit> {
        for &(id, r) in &self.hits {
            if r.contains(x, y) {
                return Some(id);
            }
        }
        None
    }

    fn start_install(&mut self, hwnd: HWND) {
        if self.phase == Phase::Installing { return; }
        self.phase = Phase::Installing;
        if let Ok(mut g) = self.progress_state.lock() {
            *g = (5, "Подготовка…".to_string());
        }
        let opts = self.options.clone();
        let prog = self.progress_state.clone();
        let res_slot = self.result_slot.clone();
        let hwnd_raw = hwnd.0 as isize;

        thread::spawn(move || {
            let res = perform_install(&opts, |pct, msg| {
                if let Ok(mut g) = prog.lock() {
                    *g = (pct, msg.to_string());
                }
                unsafe {
                    let _ = PostMessageW(HWND(hwnd_raw as *mut _), WM_INSTALL_PROGRESS, WPARAM(0), LPARAM(0));
                }
            });
            if let Ok(mut g) = res_slot.lock() {
                *g = Some(res);
            }
            unsafe {
                let _ = PostMessageW(HWND(hwnd_raw as *mut _), WM_INSTALL_DONE, WPARAM(0), LPARAM(0));
            }
        });
    }

    fn handle_click(&mut self, hwnd: HWND, id: SetupHit) {
        match id {
            SetupHit::BrowseDir if self.phase == Phase::Configure => {
                if let Some(dir) = pick_folder_dialog(hwnd, "Выберите папку установки SeShotRec") {
                    let chosen = if dir.file_name().map(|n| n.to_string_lossy().eq_ignore_ascii_case("SeShotRec")).unwrap_or(false) {
                        dir
                    } else {
                        dir.join("SeShotRec")
                    };
                    self.options.install_dir = chosen;
                }
            }
            SetupHit::ToggleDesktop if self.phase == Phase::Configure => {
                self.options.create_desktop_shortcut = !self.options.create_desktop_shortcut;
                self.ensure_anim(hwnd);
            }
            SetupHit::ToggleStartMenu if self.phase == Phase::Configure => {
                self.options.create_start_menu_shortcut = !self.options.create_start_menu_shortcut;
                self.ensure_anim(hwnd);
            }
            SetupHit::ToggleAutostart if self.phase == Phase::Configure => {
                self.options.enable_autostart = !self.options.enable_autostart;
                self.ensure_anim(hwnd);
            }
            SetupHit::ToggleFfmpeg if self.phase == Phase::Configure && self.ffmpeg_path.is_none() => {
                self.options.install_ffmpeg_if_missing = !self.options.install_ffmpeg_if_missing;
                self.ensure_anim(hwnd);
            }
            SetupHit::ToggleLaunchAfter if self.phase == Phase::Done => {
                self.launch_after_install = !self.launch_after_install;
                self.ensure_anim(hwnd);
            }
            SetupHit::Install if self.phase == Phase::Configure || self.phase == Phase::Error => {
                self.start_install(hwnd);
            }
            SetupHit::Finish => {
                if self.launch_after_install {
                    if let Some(exe) = &self.installed_exe {
                        launch_installed_exe(exe);
                    }
                }
                unsafe { let _ = DestroyWindow(hwnd); }
            }
            SetupHit::Cancel if self.phase != Phase::Installing => unsafe {
                let _ = DestroyWindow(hwnd);
            },
            _ => {}
        }
    }

    fn render(&mut self) {
        self.hits.clear();
        let rt: ID2D1RenderTarget = self.rt.clone().into();
        let header_h = 76.0f32;
        let footer_y = self.h_dip - 62.0;

        unsafe {
            rt.BeginDraw();
            rt.Clear(Some(&theme::CANVAS_BG));

            // ---- Brand Header (`CardBg`, matching SetupWindow.xaml 1-to-1) ----
            fill_rounded_rect(&rt, UiRect::new(0.0, 0.0, self.w_dip, header_h), 0.0, theme::CARD_BG);
            if let Some(bmp) = &self.logo {
                let rc = D2D_RECT_F { left: 22.0, top: 17.0, right: 64.0, bottom: 59.0 };
                rt.DrawBitmap(bmp, Some(&rc), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
            }
            draw_text(&rt, &self.ctx, UiRect::new(78.0, 15.0, 112.0, 24.0), "SeShotRec", &self.ctx.font_18_bold, theme::TEXT_PRIMARY, false, false);
            let vb = UiRect::new(186.0, 18.0, 56.0, 21.0);
            fill_rounded_rect(&rt, vb, 6.0, theme::CONTROL_BG);
            stroke_rounded_rect(&rt, vb, 6.0, theme::PANEL_BORDER, 1.0);
            draw_text(&rt, &self.ctx, vb, &format!("v{APP_VERSION}"), &self.ctx.font_11, theme::TEXT_SECONDARY, true, false);
            draw_text(&rt, &self.ctx, UiRect::new(78.0, 42.0, 440.0, 18.0), "Мастер установки скриншотера и видеорекордера экрана", &self.ctx.font_12, theme::TEXT_MUTED, false, false);
            draw_divider_h(&rt, 0.0, self.w_dip, header_h - 0.5);

            let card_x = 22.0f32;
            let card_w = self.w_dip - 44.0;
            let inner_x = card_x + 18.0;
            let inner_w = card_w - 36.0;

            match self.phase {
                Phase::Configure | Phase::Error => {
                    let mut y = header_h + 18.0;

                    // Card 1: Папка установки
                    let c1_h = 108.0f32;
                    draw_card(&rt, UiRect::new(card_x, y, card_w, c1_h));
                    draw_icon_badge(&rt, &self.ctx, &mut self.icons, UiRect::new(inner_x, y + 16.0, 30.0, 30.0), 8.0, IconName::Folder, 15.0, theme::CONTROL_BG, theme::PANEL_BORDER, theme::TEXT_PRIMARY);
                    draw_text(&rt, &self.ctx, UiRect::new(inner_x + 40.0, y + 16.0, 300.0, 30.0), "Папка установки", &self.ctx.font_14_semi, theme::TEXT_PRIMARY, false, false);

                    let field_r = UiRect::new(inner_x, y + 58.0, inner_w - 120.0, 34.0);
                    draw_text_field(&rt, &self.ctx, field_r, &self.options.install_dir.to_string_lossy(), "", false, false);
                    let browse_r = UiRect::new(inner_x + inner_w - 112.0, y + 58.0, 112.0, 34.0);
                    draw_button(&rt, &self.ctx, &mut self.icons, browse_r, Some(IconName::Folder), "Обзор…", ButtonStyle::Secondary, self.hovered == Some(SetupHit::BrowseDir), self.pressed == Some(SetupHit::BrowseDir), true, false);
                    self.hits.push((SetupHit::BrowseDir, browse_r));
                    y += c1_h + 16.0;

                    // Card 2: Параметры
                    let c2_h = 222.0f32;
                    draw_card(&rt, UiRect::new(card_x, y, card_w, c2_h));
                    draw_icon_badge(&rt, &self.ctx, &mut self.icons, UiRect::new(inner_x, y + 16.0, 30.0, 30.0), 8.0, IconName::Settings, 15.0, theme::CONTROL_BG, theme::PANEL_BORDER, theme::TEXT_PRIMARY);
                    draw_text(&rt, &self.ctx, UiRect::new(inner_x + 40.0, y + 16.0, 300.0, 30.0), "Параметры", &self.ctx.font_14_semi, theme::TEXT_PRIMARY, false, false);

                    let mut ry = y + 60.0;
                    let rows = [
                        ("Ярлык на рабочем столе", "Быстрый запуск SeShotRec с рабочего стола", self.switch_anim[0], SetupHit::ToggleDesktop),
                        ("Ярлык в меню «Пуск»", "Добавить SeShotRec в список программ Windows", self.switch_anim[1], SetupHit::ToggleStartMenu),
                        ("Запускать вместе с Windows", "Программа автоматически запустится в трее при входе в систему", self.switch_anim[2], SetupHit::ToggleAutostart),
                    ];
                    for (t, sub, anim_p, hit) in rows {
                        draw_text(&rt, &self.ctx, UiRect::new(inner_x, ry, inner_w - 58.0, 20.0), t, &self.ctx.font_13_semi, theme::TEXT_PRIMARY, false, false);
                        draw_text(&rt, &self.ctx, UiRect::new(inner_x, ry + 20.0, inner_w - 58.0, 18.0), sub, &self.ctx.font_12, theme::TEXT_MUTED, false, false);
                        draw_toggle_switch_animated(&rt, UiRect::new(inner_x + inner_w - 44.0, ry + 4.0, 44.0, 30.0), anim_p, self.hovered == Some(hit));
                        self.hits.push((hit, UiRect::new(inner_x, ry, inner_w, 38.0)));
                        ry += 52.0;
                    }
                    y += c2_h + 16.0;

                    // Card 3: Компонент видеозаписи (FFmpeg)
                    let ff_ok = self.ffmpeg_path.is_some();
                    let c3_h = if ff_ok { 106.0f32 } else { 158.0f32 };
                    draw_card(&rt, UiRect::new(card_x, y, card_w, c3_h));
                    draw_icon_badge(&rt, &self.ctx, &mut self.icons, UiRect::new(inner_x, y + 16.0, 30.0, 30.0), 8.0, IconName::VideoCamera, 15.0, theme::RECORD_SUBTLE_BG, theme::RECORD_SUBTLE_BORDER, theme::RECORD_TEXT);
                    draw_text(&rt, &self.ctx, UiRect::new(inner_x + 40.0, y + 16.0, 360.0, 30.0), "Компонент видеозаписи (FFmpeg)", &self.ctx.font_14_semi, theme::TEXT_PRIMARY, false, false);

                    let ff_txt = match &self.ffmpeg_path {
                        Some(p) => format!("Найден: {p}"),
                        None => "FFmpeg не найден — можно установить автоматически".to_string(),
                    };
                    draw_status_pill(&rt, &self.ctx, &mut self.icons, UiRect::new(inner_x, y + 58.0, inner_w, 32.0), ff_ok, &ff_txt);

                    if !ff_ok {
                        let sy = y + 104.0;
                        draw_text(&rt, &self.ctx, UiRect::new(inner_x, sy, inner_w - 58.0, 20.0), "Установить FFmpeg автоматически (winget)", &self.ctx.font_13_semi, theme::TEXT_PRIMARY, false, false);
                        draw_text(&rt, &self.ctx, UiRect::new(inner_x, sy + 20.0, inner_w - 58.0, 18.0), "Необходим для записи видео MP4 со звуком", &self.ctx.font_12, theme::TEXT_MUTED, false, false);
                        draw_toggle_switch_animated(&rt, UiRect::new(inner_x + inner_w - 44.0, sy + 4.0, 44.0, 30.0), self.switch_anim[3], self.hovered == Some(SetupHit::ToggleFfmpeg));
                        self.hits.push((SetupHit::ToggleFfmpeg, UiRect::new(inner_x, sy, inner_w, 38.0)));
                    }

                    if self.phase == Phase::Error && !self.error_message.is_empty() {
                        draw_text(&rt, &self.ctx, UiRect::new(card_x, y + c3_h + 10.0, card_w, 36.0), &self.error_message, &self.ctx.font_12, theme::RECORD_TEXT, false, true);
                    }
                }
                Phase::Installing => {
                    let card = UiRect::new(card_x, header_h + 24.0, card_w, 124.0);
                    draw_card(&rt, card);
                    let (pct, status) = self.progress_state.lock().map(|g| g.clone()).unwrap_or((0, String::new()));
                    draw_text(&rt, &self.ctx, UiRect::new(card.x + 22.0, card.y + 24.0, card.w - 44.0, 24.0), "Установка SeShotRec…", &self.ctx.font_14_semi, theme::TEXT_PRIMARY, false, false);
                    draw_text(&rt, &self.ctx, UiRect::new(card.x + 22.0, card.y + 52.0, card.w - 44.0, 20.0), &format!("{status} ({pct}%)"), &self.ctx.font_12, theme::TEXT_MUTED, false, false);
                    draw_progress_bar(&rt, UiRect::new(card.x + 22.0, card.y + 88.0, card.w - 44.0, 8.0), self.display_pct / 100.0);
                }
                Phase::Done => {
                    let card = UiRect::new(card_x, header_h + 24.0, card_w, 166.0);
                    draw_card(&rt, card);
                    draw_icon_badge(&rt, &self.ctx, &mut self.icons, UiRect::new(card.x + 22.0, card.y + 22.0, 42.0, 42.0), 10.0, IconName::Check, 20.0, theme::SUCCESS_SUBTLE_BG, theme::SUCCESS_SUBTLE_BORDER, theme::SUCCESS_TEXT);
                    draw_text(&rt, &self.ctx, UiRect::new(card.x + 78.0, card.y + 22.0, card.w - 100.0, 22.0), "SeShotRec успешно установлен", &self.ctx.font_14_semi, theme::TEXT_PRIMARY, false, false);
                    let path_s = self.installed_exe.as_ref().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
                    draw_text(&rt, &self.ctx, UiRect::new(card.x + 78.0, card.y + 46.0, card.w - 100.0, 18.0), &path_s, &self.ctx.font_12, theme::TEXT_MUTED, false, false);

                    draw_divider_h(&rt, card.x + 22.0, card.right() - 22.0, card.y + 84.0);

                    let sy = card.y + 102.0;
                    draw_text(&rt, &self.ctx, UiRect::new(card.x + 22.0, sy, card.w - 102.0, 20.0), "Запустить SeShotRec сейчас", &self.ctx.font_13_semi, theme::TEXT_PRIMARY, false, false);
                    draw_text(&rt, &self.ctx, UiRect::new(card.x + 22.0, sy + 20.0, card.w - 102.0, 18.0), "Приложение откроется в системном трее рядом с часами", &self.ctx.font_12, theme::TEXT_MUTED, false, false);
                    draw_toggle_switch_animated(&rt, UiRect::new(card.right() - 66.0, sy + 4.0, 44.0, 30.0), self.switch_anim[4], self.hovered == Some(SetupHit::ToggleLaunchAfter));
                    self.hits.push((SetupHit::ToggleLaunchAfter, UiRect::new(card.x + 22.0, sy, card.w - 44.0, 38.0)));
                }
            }

            // ---- Sticky Bottom Footer (`CardBg`) ----
            fill_rounded_rect(&rt, UiRect::new(0.0, footer_y, self.w_dip, 62.0), 0.0, theme::CARD_BG);
            draw_divider_h(&rt, 0.0, self.w_dip, footer_y + 0.5);
            let btn_y = footer_y + 14.0;
            if self.phase == Phase::Done {
                let fin_r = UiRect::new(self.w_dip - 22.0 - 118.0, btn_y, 118.0, 34.0);
                draw_button(&rt, &self.ctx, &mut self.icons, fin_r, Some(IconName::Check), "Готово", ButtonStyle::PrimarySatin, self.hovered == Some(SetupHit::Finish), self.pressed == Some(SetupHit::Finish), true, false);
                self.hits.push((SetupHit::Finish, fin_r));
            } else {
                let inst_r = UiRect::new(self.w_dip - 22.0 - 138.0, btn_y, 138.0, 34.0);
                let cancel_r = UiRect::new(inst_r.x - 10.0 - 108.0, btn_y, 108.0, 34.0);
                draw_button(&rt, &self.ctx, &mut self.icons, cancel_r, None, "Отмена", ButtonStyle::Secondary, self.hovered == Some(SetupHit::Cancel), self.pressed == Some(SetupHit::Cancel), self.phase != Phase::Installing, false);
                draw_button(&rt, &self.ctx, &mut self.icons, inst_r, Some(IconName::Download), if self.phase == Phase::Installing { "Установка…" } else { "Установить" }, ButtonStyle::PrimarySatin, self.hovered == Some(SetupHit::Install), self.pressed == Some(SetupHit::Install), self.phase != Phase::Installing, false);
                self.hits.push((SetupHit::Cancel, cancel_r));
                self.hits.push((SetupHit::Install, inst_r));
            }

            let _ = rt.EndDraw(None, None);
        }
    }
}

unsafe extern "system" fn setup_wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut SetupState;
    if !ptr.is_null() {
        let st = &mut *ptr;
        match msg {
            WM_ERASEBKGND => return LRESULT(1),
            WM_PAINT => {
                st.render();
                let _ = ValidateRect(hwnd, None);
                return LRESULT(0);
            }
            WM_TIMER if wparam.0 == TIMER_SETUP_ANIM => {
                st.tick_anim(hwnd);
                return LRESULT(0);
            }
            WM_INSTALL_PROGRESS => {
                st.ensure_anim(hwnd);
                let _ = InvalidateRect(hwnd, None, false);
                return LRESULT(0);
            }
            WM_INSTALL_DONE => {
                let res = st.result_slot.lock().ok().and_then(|mut g| g.take());
                if let Some(r) = res {
                    match r {
                        Ok(exe) => {
                            st.installed_exe = Some(exe);
                            st.phase = Phase::Done;
                        }
                        Err(e) => {
                            st.error_message = e;
                            st.phase = Phase::Error;
                        }
                    }
                }
                let _ = InvalidateRect(hwnd, None, false);
                return LRESULT(0);
            }
            WM_KEYDOWN if wparam.0 as u16 == VK_ESCAPE.0 && st.phase != Phase::Installing => {
                let _ = DestroyWindow(hwnd);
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
                if st.phase != Phase::Installing {
                    let _ = DestroyWindow(hwnd);
                }
                return LRESULT(0);
            }
            WM_DESTROY => {
                let _ = KillTimer(hwnd, TIMER_SETUP_ANIM);
                PostQuitMessage(0);
                return LRESULT(0);
            }
            _ => {}
        }
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}
