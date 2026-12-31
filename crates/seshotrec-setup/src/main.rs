#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! Native Studio Graphite Installer matching v1.0.5 (`SetupWindow.xaml`) 1-to-1:
//! - Brand Header (`CardBg`) with SSR logo, `SeShotRec` bold title, version badge, subtitle
//! - 3-step flow: Config (3 cards: `Папка установки`, `Параметры`, `Компонент видеозаписи (FFmpeg)`),
//!   Installing Progress card, Done card with "Запустить SeShotRec сейчас" switch
//! - Sticky Bottom Footer (`CardBg`) with `Отмена` + `Установить` / `Готово`

mod installer;

use installer::{
    launch_installed_exe, pack_payload, perform_install, retry_install_ffmpeg, InstallOptions,
    InstallOutcome, HAS_EMBEDDED_FFMPEG,
};
use ssr_core::ffmpeg::find_ffmpeg;
use ssr_core::settings::to_wide_null;
use ssr_core::APP_VERSION;
use ssr_ui::d2d::{create_bitmap_from_bgra, decode_png_to_premul_bgra, D2dContext};
use ssr_ui::iconoir::{IconCache, IconName};
use ssr_ui::theme;
use ssr_ui::widgets::{
    draw_button_smooth, draw_card, draw_divider_h, draw_icon_badge, draw_progress_bar,
    draw_status_pill, draw_text, draw_text_field, draw_toggle_switch_animated, exp_approach,
    fill_rounded_rect, stroke_rounded_rect, ButtonStyle, SmoothTracker, UiRect,
};
use ssr_ui::win32_window::{
    apply_dark_titlebar, dip_to_px, module_handle, pick_folder_dialog, px_to_dip,
    register_window_class, run_vsync_modal_loop, window_dpi,
};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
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
    SetForegroundWindow, SetWindowLongPtrW, SetWindowPos, ShowWindow, SystemParametersInfoW,
    GWLP_USERDATA, SPI_GETWORKAREA, SWP_NOZORDER, SW_SHOW, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
    WM_CLOSE, WM_DESTROY, WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
    WM_PAINT, WS_CAPTION, WS_EX_APPWINDOW, WS_MINIMIZEBOX, WS_SYSMENU,
};

const LOGO_PNG_BYTES: &[u8] = include_bytes!("../../../assets/SeShotRec-logo.png");
const SETUP_CLASS: &str = "SeShotRec_SetupWindow";
const WM_INSTALL_PROGRESS: u32 = 0x8000 + 50;
const WM_INSTALL_DONE: u32 = 0x8000 + 51;
const WM_RETRY_FFMPEG_DONE: u32 = 0x8000 + 52;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum SetupHit {
    BrowseDir,
    ToggleDesktop,
    ToggleStartMenu,
    ToggleAutostart,
    ToggleFfmpeg,
    ToggleLaunchAfter,
    RetryFfmpeg,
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
    ffmpeg_warning: Option<String>,
    retrying_ffmpeg: bool,
    launch_after_install: bool,
    phase: Phase,
    switch_anim: [f32; 5],
    display_pct: f32,
    smooth: SmoothTracker<SetupHit>,
    needs_anim: bool,
    dirty: bool,
    closed: bool,

    cancel_flag: Arc<AtomicBool>,
    progress_state: Arc<Mutex<(u32, String)>>,
    result_slot: Arc<Mutex<Option<Result<InstallOutcome, String>>>>,
    retry_result_slot: Arc<Mutex<Option<Result<PathBuf, String>>>>,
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

    let default_opts = InstallOptions::default();
    let ffmpeg_path =
        find_ffmpeg("", Some(&default_opts.install_dir)).map(|p| p.to_string_lossy().into_owned());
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
        smooth: SmoothTracker::new(),
        needs_anim: false,
        dirty: true,
        closed: false,
        options: default_opts,
        ffmpeg_path,
        ffmpeg_warning: None,
        retrying_ffmpeg: false,
        launch_after_install: true,
        phase: Phase::Configure,
        cancel_flag: Arc::new(AtomicBool::new(false)),
        progress_state: Arc::new(Mutex::new((0, String::new()))),
        result_slot: Arc::new(Mutex::new(None)),
        retry_result_slot: Arc::new(Mutex::new(None)),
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

        run_vsync_modal_loop(
            || (*ptr).closed,
            || (*ptr).needs_anim || (*ptr).dirty,
            |dt| {
                let st = &mut *ptr;
                st.step_anim(dt);
                st.render();
                st.dirty = false;
            },
        );
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
    }
}

enum SetupDeferred {
    None,
    BrowseDir,
    Destroy,
}

impl SetupState {
    fn mark_anim(&mut self) {
        self.needs_anim = true;
        self.dirty = true;
    }

    fn step_anim(&mut self, dt: f32) {
        let mut active = self.smooth.step(self.hovered, self.pressed, dt);
        let targets = [
            if self.options.create_desktop_shortcut { 1.0 } else { 0.0 },
            if self.options.create_start_menu_shortcut { 1.0 } else { 0.0 },
            if self.options.enable_autostart { 1.0 } else { 0.0 },
            if self.options.install_ffmpeg_if_missing { 1.0 } else { 0.0 },
            if self.launch_after_install { 1.0 } else { 0.0 },
        ];
        for i in 0..5 {
            let (nv, mv) = exp_approach(self.switch_anim[i], targets[i], 22.0, dt, 0.004);
            self.switch_anim[i] = nv;
            active |= mv;
        }
        if self.phase == Phase::Installing {
            let target_pct = self.progress_state.lock().map(|g| g.0 as f32).unwrap_or(0.0);
            let (np, mp) = exp_approach(self.display_pct, target_pct, 12.0, dt, 0.15);
            self.display_pct = np;
            active |= mp;
        }
        self.needs_anim = active;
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
        self.retrying_ffmpeg = false;
        self.ffmpeg_warning = None;
        self.display_pct = 0.0;
        self.cancel_flag.store(false, Ordering::Relaxed);
        if let Ok(mut g) = self.progress_state.lock() {
            *g = (2, "Подготовка…".to_string());
        }
        let opts = self.options.clone();
        let cancel = self.cancel_flag.clone();
        let prog = self.progress_state.clone();
        let res_slot = self.result_slot.clone();
        let hwnd_raw = hwnd.0 as isize;

        thread::spawn(move || {
            let res = perform_install(&opts, &cancel, |pct, msg| {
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

    fn start_retry_ffmpeg(&mut self, hwnd: HWND) {
        if self.phase == Phase::Installing { return; }
        self.phase = Phase::Installing;
        self.retrying_ffmpeg = true;
        self.display_pct = 0.0;
        self.cancel_flag.store(false, Ordering::Relaxed);
        if let Ok(mut g) = self.progress_state.lock() {
            *g = (1, "Подключение к серверу FFmpeg…".to_string());
        }
        let dir = self.options.install_dir.clone();
        let cancel = self.cancel_flag.clone();
        let prog = self.progress_state.clone();
        let res_slot = self.retry_result_slot.clone();
        let hwnd_raw = hwnd.0 as isize;

        thread::spawn(move || {
            let res = retry_install_ffmpeg(&dir, &cancel, |pct, msg| {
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
                let _ = PostMessageW(HWND(hwnd_raw as *mut _), WM_RETRY_FFMPEG_DONE, WPARAM(0), LPARAM(0));
            }
        });
    }

    fn handle_click(&mut self, hwnd: HWND, id: SetupHit) -> SetupDeferred {
        match id {
            SetupHit::BrowseDir if self.phase == Phase::Configure => {
                return SetupDeferred::BrowseDir;
            }
            SetupHit::ToggleDesktop if self.phase == Phase::Configure => {
                self.options.create_desktop_shortcut = !self.options.create_desktop_shortcut;
                self.mark_anim();
            }
            SetupHit::ToggleStartMenu if self.phase == Phase::Configure => {
                self.options.create_start_menu_shortcut = !self.options.create_start_menu_shortcut;
                self.mark_anim();
            }
            SetupHit::ToggleAutostart if self.phase == Phase::Configure => {
                self.options.enable_autostart = !self.options.enable_autostart;
                self.mark_anim();
            }
            SetupHit::ToggleFfmpeg if self.phase == Phase::Configure && self.ffmpeg_path.is_none() => {
                self.options.install_ffmpeg_if_missing = !self.options.install_ffmpeg_if_missing;
                self.mark_anim();
            }
            SetupHit::ToggleLaunchAfter if self.phase == Phase::Done => {
                self.launch_after_install = !self.launch_after_install;
                self.mark_anim();
            }
            SetupHit::RetryFfmpeg if self.phase == Phase::Done => {
                self.start_retry_ffmpeg(hwnd);
                self.mark_anim();
            }
            SetupHit::Install if self.phase == Phase::Configure || self.phase == Phase::Error => {
                self.start_install(hwnd);
                self.mark_anim();
            }
            SetupHit::Finish => {
                if self.launch_after_install {
                    if let Some(exe) = &self.installed_exe {
                        launch_installed_exe(exe);
                    }
                }
                return SetupDeferred::Destroy;
            }
            SetupHit::Cancel if self.phase == Phase::Installing && self.retrying_ffmpeg => {
                self.cancel_flag.store(true, Ordering::Relaxed);
                self.mark_anim();
            }
            SetupHit::Cancel if self.phase != Phase::Installing => {
                self.cancel_flag.store(true, Ordering::Relaxed);
                return SetupDeferred::Destroy;
            }
            _ => {}
        }
        SetupDeferred::None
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
                    draw_button_smooth(&rt, &self.ctx, &mut self.icons, browse_r, Some(IconName::Folder), "Обзор…", ButtonStyle::Secondary, self.smooth.hover_t(SetupHit::BrowseDir), self.smooth.press_t(SetupHit::BrowseDir), true, false);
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
                        None if HAS_EMBEDDED_FFMPEG => {
                            "Встроен в установщик (установится мгновенно, без интернета)"
                                .to_string()
                        }
                        None => "FFmpeg не найден — можно установить автоматически".to_string(),
                    };
                    draw_status_pill(&rt, &self.ctx, &mut self.icons, UiRect::new(inner_x, y + 58.0, inner_w, 32.0), ff_ok, &ff_txt);

                    if !ff_ok {
                        let sy = y + 104.0;
                        let (sw_title, sw_sub) = if HAS_EMBEDDED_FFMPEG {
                            (
                                "Установить встроенный FFmpeg (рекомендуется)",
                                "Компактная сборка для записи видео MP4 со звуком (работает офлайн)",
                            )
                        } else {
                            (
                                "Скачать и установить FFmpeg автоматически",
                                "Компактная сборка (~2 МБ, загружается напрямую с GitHub)",
                            )
                        };
                        draw_text(&rt, &self.ctx, UiRect::new(inner_x, sy, inner_w - 58.0, 20.0), sw_title, &self.ctx.font_13_semi, theme::TEXT_PRIMARY, false, false);
                        draw_text(&rt, &self.ctx, UiRect::new(inner_x, sy + 20.0, inner_w - 58.0, 18.0), sw_sub, &self.ctx.font_12, theme::TEXT_MUTED, false, false);
                        draw_toggle_switch_animated(&rt, UiRect::new(inner_x + inner_w - 44.0, sy + 4.0, 44.0, 30.0), self.switch_anim[3], self.hovered == Some(SetupHit::ToggleFfmpeg));
                        self.hits.push((SetupHit::ToggleFfmpeg, UiRect::new(inner_x, sy, inner_w, 38.0)));
                    }

                    if self.phase == Phase::Error && !self.error_message.is_empty() {
                        draw_text(&rt, &self.ctx, UiRect::new(card_x, y + c3_h + 10.0, card_w, 36.0), &self.error_message, &self.ctx.font_12, theme::RECORD_TEXT, false, true);
                    }
                }
                Phase::Installing => {
                    let card = UiRect::new(card_x, header_h + 24.0, card_w, 128.0);
                    draw_card(&rt, card);
                    let (pct, status) = self.progress_state.lock().map(|g| g.clone()).unwrap_or((0, String::new()));
                    let heading = if self.retrying_ffmpeg {
                        "Загрузка FFmpeg…"
                    } else {
                        "Установка SeShotRec…"
                    };
                    draw_text(&rt, &self.ctx, UiRect::new(card.x + 22.0, card.y + 24.0, card.w - 44.0, 24.0), heading, &self.ctx.font_14_semi, theme::TEXT_PRIMARY, false, false);
                    draw_text(&rt, &self.ctx, UiRect::new(card.x + 22.0, card.y + 52.0, card.w - 44.0, 20.0), &format!("{status} ({pct}%)"), &self.ctx.font_12, theme::TEXT_MUTED, false, false);
                    draw_progress_bar(&rt, UiRect::new(card.x + 22.0, card.y + 88.0, card.w - 44.0, 8.0), self.display_pct / 100.0);
                }
                Phase::Done => {
                    let has_warn = self.ffmpeg_warning.is_some();
                    let card_h = if has_warn { 306.0 } else { 208.0 };
                    let card = UiRect::new(card_x, header_h + 24.0, card_w, card_h);
                    draw_card(&rt, card);
                    draw_icon_badge(&rt, &self.ctx, &mut self.icons, UiRect::new(card.x + 22.0, card.y + 22.0, 42.0, 42.0), 10.0, IconName::Check, 20.0, theme::SUCCESS_SUBTLE_BG, theme::SUCCESS_SUBTLE_BORDER, theme::SUCCESS_TEXT);
                    draw_text(&rt, &self.ctx, UiRect::new(card.x + 78.0, card.y + 22.0, card.w - 100.0, 22.0), "SeShotRec успешно установлен", &self.ctx.font_14_semi, theme::TEXT_PRIMARY, false, false);
                    let path_s = self.installed_exe.as_ref().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
                    draw_text(&rt, &self.ctx, UiRect::new(card.x + 78.0, card.y + 46.0, card.w - 100.0, 18.0), &path_s, &self.ctx.font_12, theme::TEXT_MUTED, false, false);

                    let mut cur_y = card.y + 80.0;
                    if let Some(warn) = &self.ffmpeg_warning {
                        let warn_r = UiRect::new(card.x + 22.0, cur_y, card.w - 44.0, 96.0);
                        fill_rounded_rect(&rt, warn_r, 8.0, theme::RECORD_SUBTLE_BG);
                        stroke_rounded_rect(&rt, warn_r, 8.0, theme::RECORD_SUBTLE_BORDER, 1.0);
                        self.icons.draw(&rt, &self.ctx, IconName::WarningCircle, warn_r.x + 12.0, warn_r.y + 12.0, 16.0, theme::RECORD_TEXT, 1.65);
                        draw_text(&rt, &self.ctx, UiRect::new(warn_r.x + 34.0, warn_r.y + 10.0, warn_r.w - 46.0, 20.0), "Не удалось установить FFmpeg", &self.ctx.font_13_semi, theme::RECORD_TEXT, false, false);
                        draw_text(&rt, &self.ctx, UiRect::new(warn_r.x + 12.0, warn_r.y + 34.0, warn_r.w - 24.0, 34.0), warn, &self.ctx.font_11, theme::TEXT_SECONDARY, false, true);
                        draw_text(&rt, &self.ctx, UiRect::new(warn_r.x + 12.0, warn_r.y + 70.0, warn_r.w - 24.0, 18.0), "Скриншоты уже работают. Можно повторить сейчас или позже в Настройках.", &self.ctx.font_11, theme::TEXT_MUTED, false, false);

                        let retry_r = UiRect::new(card.x + 22.0, cur_y + 106.0, 224.0, 34.0);
                        draw_button_smooth(&rt, &self.ctx, &mut self.icons, retry_r, Some(IconName::RefreshDouble), "Повторить загрузку FFmpeg", ButtonStyle::Secondary, self.smooth.hover_t(SetupHit::RetryFfmpeg), self.smooth.press_t(SetupHit::RetryFfmpeg), true, false);
                        self.hits.push((SetupHit::RetryFfmpeg, retry_r));
                        cur_y += 154.0;
                    } else if let Some(ff) = &self.ffmpeg_path {
                        draw_status_pill(&rt, &self.ctx, &mut self.icons, UiRect::new(card.x + 22.0, cur_y, card.w - 44.0, 32.0), true, &format!("FFmpeg готов: {ff}"));
                        cur_y += 46.0;
                    } else {
                        cur_y += 4.0;
                    }

                    draw_divider_h(&rt, card.x + 22.0, card.right() - 22.0, cur_y);

                    let sy = cur_y + 16.0;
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
                draw_button_smooth(&rt, &self.ctx, &mut self.icons, fin_r, Some(IconName::Check), "Готово", ButtonStyle::PrimarySatin, self.smooth.hover_t(SetupHit::Finish), self.smooth.press_t(SetupHit::Finish), true, false);
                self.hits.push((SetupHit::Finish, fin_r));
            } else {
                let inst_r = UiRect::new(self.w_dip - 22.0 - 138.0, btn_y, 138.0, 34.0);
                let cancel_r = UiRect::new(inst_r.x - 10.0 - 108.0, btn_y, 108.0, 34.0);
                let can_cancel = self.phase != Phase::Installing || self.retrying_ffmpeg;
                draw_button_smooth(&rt, &self.ctx, &mut self.icons, cancel_r, None, "Отмена", ButtonStyle::Secondary, self.smooth.hover_t(SetupHit::Cancel), self.smooth.press_t(SetupHit::Cancel), can_cancel, false);
                draw_button_smooth(&rt, &self.ctx, &mut self.icons, inst_r, Some(IconName::Download), if self.phase == Phase::Installing { "Установка…" } else { "Установить" }, ButtonStyle::PrimarySatin, self.smooth.hover_t(SetupHit::Install), self.smooth.press_t(SetupHit::Install), self.phase != Phase::Installing, false);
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
        let mut deferred = SetupDeferred::None;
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
                WM_INSTALL_PROGRESS => {
                    st.mark_anim();
                    handled = Some(LRESULT(0));
                }
                WM_INSTALL_DONE => {
                    let res = st.result_slot.lock().ok().and_then(|mut g| g.take());
                    if let Some(r) = res {
                        match r {
                            Ok(outcome) => {
                                st.installed_exe = Some(outcome.installed_exe);
                                st.ffmpeg_path = outcome
                                    .ffmpeg_installed_path
                                    .map(|p| p.to_string_lossy().into_owned());
                                st.ffmpeg_warning = outcome.ffmpeg_warning;
                                st.phase = Phase::Done;
                            }
                            Err(e) => {
                                st.error_message = e;
                                st.phase = Phase::Error;
                            }
                        }
                    }
                    st.retrying_ffmpeg = false;
                    st.mark_anim();
                    handled = Some(LRESULT(0));
                }
                WM_RETRY_FFMPEG_DONE => {
                    let res = st.retry_result_slot.lock().ok().and_then(|mut g| g.take());
                    if let Some(r) = res {
                        match r {
                            Ok(ff_path) => {
                                st.ffmpeg_path = Some(ff_path.to_string_lossy().into_owned());
                                st.ffmpeg_warning = None;
                            }
                            Err(e) => {
                                st.ffmpeg_warning = Some(e);
                            }
                        }
                    }
                    st.retrying_ffmpeg = false;
                    st.phase = Phase::Done;
                    st.mark_anim();
                    handled = Some(LRESULT(0));
                }
                WM_KEYDOWN if wparam.0 as u16 == VK_ESCAPE.0 && st.phase != Phase::Installing => {
                    deferred = SetupDeferred::Destroy;
                    handled = Some(LRESULT(0));
                }
                WM_MOUSEMOVE => {
                    let x = px_to_dip((lparam.0 & 0xFFFF) as i16 as i32, st.dpi);
                    let y = px_to_dip(((lparam.0 >> 16) & 0xFFFF) as i16 as i32, st.dpi);
                    let h = st.hit(x, y);
                    if h != st.hovered {
                        st.hovered = h;
                        st.mark_anim();
                    }
                    handled = Some(LRESULT(0));
                }
                WM_LBUTTONDOWN => {
                    let x = px_to_dip((lparam.0 & 0xFFFF) as i16 as i32, st.dpi);
                    let y = px_to_dip(((lparam.0 >> 16) & 0xFFFF) as i16 as i32, st.dpi);
                    st.pressed = st.hit(x, y);
                    st.mark_anim();
                    handled = Some(LRESULT(0));
                }
                WM_LBUTTONUP => {
                    let x = px_to_dip((lparam.0 & 0xFFFF) as i16 as i32, st.dpi);
                    let y = px_to_dip(((lparam.0 >> 16) & 0xFFFF) as i16 as i32, st.dpi);
                    if let (Some(p), Some(h)) = (st.pressed.take(), st.hit(x, y)) {
                        if p == h {
                            deferred = st.handle_click(hwnd, h);
                        }
                    }
                    st.mark_anim();
                    handled = Some(LRESULT(0));
                }
                WM_CLOSE => {
                    if st.phase != Phase::Installing {
                        st.cancel_flag.store(true, Ordering::Relaxed);
                        deferred = SetupDeferred::Destroy;
                    } else if st.retrying_ffmpeg {
                        st.cancel_flag.store(true, Ordering::Relaxed);
                    }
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

        match deferred {
            SetupDeferred::None => {}
            SetupDeferred::BrowseDir => {
                if let Some(dir) = pick_folder_dialog(hwnd, "Выберите папку установки SeShotRec") {
                    let chosen = if dir
                        .file_name()
                        .map(|n| n.to_string_lossy().eq_ignore_ascii_case("SeShotRec"))
                        .unwrap_or(false)
                    {
                        dir
                    } else {
                        dir.join("SeShotRec")
                    };
                    let found_ff =
                        find_ffmpeg("", Some(&chosen)).map(|p| p.to_string_lossy().into_owned());
                    let st = &mut *ptr;
                    st.options.install_dir = chosen;
                    st.ffmpeg_path = found_ff;
                    st.options.install_ffmpeg_if_missing = st.ffmpeg_path.is_none();
                    st.mark_anim();
                }
            }
            SetupDeferred::Destroy => {
                let _ = DestroyWindow(hwnd);
            }
        }
        if let Some(res) = handled {
            return res;
        }
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}
