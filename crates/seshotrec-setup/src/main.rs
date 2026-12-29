#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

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
    draw_badge, draw_button, draw_card, draw_divider_h, draw_progress_bar, draw_text,
    draw_text_field, draw_toggle_switch, ButtonStyle, UiRect,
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
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
    GetMessageW, GetWindowLongPtrW, PostMessageW, PostQuitMessage, SetForegroundWindow,
    SetWindowLongPtrW, SetWindowPos, ShowWindow, SystemParametersInfoW, TranslateMessage,
    GWLP_USERDATA, MSG, SPI_GETWORKAREA, SWP_NOZORDER, SW_SHOW, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
    WM_CLOSE, WM_DESTROY, WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
    WM_PAINT, WS_CAPTION, WS_EX_APPWINDOW, WS_MINIMIZEBOX, WS_SYSMENU,
};

const LOGO_PNG_BYTES: &[u8] = include_bytes!("../../../assets/SeShotRec-logo.png");
const SETUP_CLASS: &str = "SeShotRec_SetupWindow";
const WM_INSTALL_PROGRESS: u32 = 0x8000 + 50;
const WM_INSTALL_DONE: u32 = 0x8000 + 51;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SetupHit {
    BrowseDir,
    ToggleDesktop,
    ToggleStartMenu,
    ToggleAutostart,
    ToggleFfmpeg,
    Cancel,
    Install,
    LaunchAndClose,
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
    ffmpeg_already_installed: bool,
    phase: Phase,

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
    // Helper CLI used by scripts/build-release-v2.ps1 to compress SeShotRec.exe with zstd-19
    if args.len() == 4 && args[1] == "--pack-payload" {
        if let Err(e) = pack_payload(&PathBuf::from(&args[2]), &PathBuf::from(&args[3])) {
            eprintln!("pack-payload failed: {e}");
            std::process::exit(1);
        }
        return;
    }

    let _ = register_window_class(SETUP_CLASS, Some(setup_wnd_proc));
    let Ok(ctx) = D2dContext::new() else {
        return;
    };

    let w_dip = 540.0f32;
    let h_dip = 460.0f32;
    let style = WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
    let ex_style = WS_EX_APPWINDOW;

    let cls = to_wide_null(SETUP_CLASS);
    let title = to_wide_null(&format!("Установка SeShotRec v{APP_VERSION}"));
    let Ok(hwnd) = (unsafe {
        CreateWindowExW(
            ex_style,
            PCWSTR(cls.as_ptr()),
            PCWSTR(title.as_ptr()),
            style,
            0,
            0,
            560,
            500,
            None,
            None,
            module_handle(),
            None,
        )
    }) else {
        return;
    };

    apply_dark_titlebar(hwnd);
    let dpi = window_dpi(hwnd);
    let cw_px = dip_to_px(w_dip, dpi);
    let ch_px = dip_to_px(h_dip, dpi);

    let mut wa = RECT {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1040,
    };
    let mut wr = RECT {
        left: 0,
        top: 0,
        right: cw_px,
        bottom: ch_px,
    };
    unsafe {
        let _ = SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some(&mut wa as *mut RECT as *mut _),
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
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
        return;
    };

    let base_rt: ID2D1RenderTarget = rt.clone().into();
    let logo = decode_png_to_premul_bgra(LOGO_PNG_BYTES)
        .ok()
        .and_then(|(w, h, px)| create_bitmap_from_bgra(&base_rt, w, h, &px).ok());

    let ffmpeg_already_installed = find_installed_ffmpeg().is_some();
    let mut state = Box::new(SetupState {
        ctx,
        rt,
        icons: IconCache::new(),
        logo,
        dpi,
        w_dip,
        h_dip,
        options: InstallOptions::default(),
        ffmpeg_already_installed,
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
    fn hit(&self, x: f32, y: f32) -> Option<SetupHit> {
        for &(id, r) in &self.hits {
            if r.contains(x, y) {
                return Some(id);
            }
        }
        None
    }

    fn start_install(&mut self, hwnd: HWND) {
        if self.phase == Phase::Installing {
            return;
        }
        self.phase = Phase::Installing;
        if let Ok(mut g) = self.progress_state.lock() {
            *g = (5, "Подготовка к установке…".to_string());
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
                    let _ = PostMessageW(
                        HWND(hwnd_raw as *mut _),
                        WM_INSTALL_PROGRESS,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            });
            if let Ok(mut g) = res_slot.lock() {
                *g = Some(res);
            }
            unsafe {
                let _ = PostMessageW(
                    HWND(hwnd_raw as *mut _),
                    WM_INSTALL_DONE,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        });
    }

    fn handle_click(&mut self, hwnd: HWND, id: SetupHit) {
        match id {
            SetupHit::BrowseDir if self.phase == Phase::Configure => {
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
                    self.options.install_dir = chosen;
                }
            }
            SetupHit::ToggleDesktop if self.phase == Phase::Configure => {
                self.options.create_desktop_shortcut = !self.options.create_desktop_shortcut;
            }
            SetupHit::ToggleStartMenu if self.phase == Phase::Configure => {
                self.options.create_start_menu_shortcut = !self.options.create_start_menu_shortcut;
            }
            SetupHit::ToggleAutostart if self.phase == Phase::Configure => {
                self.options.enable_autostart = !self.options.enable_autostart;
            }
            SetupHit::ToggleFfmpeg if self.phase == Phase::Configure && !self.ffmpeg_already_installed => {
                self.options.install_ffmpeg_if_missing = !self.options.install_ffmpeg_if_missing;
            }
            SetupHit::Install if self.phase == Phase::Configure || self.phase == Phase::Error => {
                self.start_install(hwnd);
            }
            SetupHit::LaunchAndClose => {
                if let Some(exe) = &self.installed_exe {
                    launch_installed_exe(exe);
                }
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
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

        unsafe {
            rt.BeginDraw();
            rt.Clear(Some(&theme::CANVAS_BG));

            // Header with Brand Logo
            if let Some(bmp) = &self.logo {
                let rc = D2D_RECT_F {
                    left: 22.0,
                    top: 18.0,
                    right: 66.0,
                    bottom: 62.0,
                };
                rt.DrawBitmap(bmp, Some(&rc), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
            }
            draw_text(
                &rt,
                &self.ctx,
                UiRect::new(80.0, 18.0, 260.0, 24.0),
                "Установка SeShotRec",
                &self.ctx.font_18_bold,
                theme::TEXT_PRIMARY,
                false,
                false,
            );
            draw_text(
                &rt,
                &self.ctx,
                UiRect::new(80.0, 44.0, 360.0, 18.0),
                &format!("Лёгкий скриншотер и запись экрана · v{APP_VERSION} (Rust)"),
                &self.ctx.font_12,
                theme::TEXT_MUTED,
                false,
                false,
            );
            draw_divider_h(&rt, 0.0, self.w_dip, 78.0);

            // Install path card
            let path_card = UiRect::new(22.0, 94.0, self.w_dip - 44.0, 82.0);
            draw_card(&rt, path_card);
            draw_text(
                &rt,
                &self.ctx,
                UiRect::new(path_card.x + 14.0, path_card.y + 10.0, 300.0, 20.0),
                "Папка установки",
                &self.ctx.font_12_semi,
                theme::TEXT_PRIMARY,
                false,
                false,
            );
            let field_r = UiRect::new(path_card.x + 14.0, path_card.y + 38.0, path_card.w - 128.0, 32.0);
            draw_text_field(
                &rt,
                &self.ctx,
                field_r,
                &self.options.install_dir.to_string_lossy(),
                "",
                false,
                false,
            );
            let browse_r = UiRect::new(path_card.right() - 14.0 - 94.0, path_card.y + 38.0, 94.0, 32.0);
            draw_button(
                &rt,
                &self.ctx,
                &mut self.icons,
                browse_r,
                Some(IconName::Folder),
                "Обзор…",
                ButtonStyle::Secondary,
                self.hovered == Some(SetupHit::BrowseDir),
                self.pressed == Some(SetupHit::BrowseDir),
                self.phase == Phase::Configure,
                false,
            );
            self.hits.push((SetupHit::BrowseDir, browse_r));

            // Options card
            let opt_card = UiRect::new(22.0, 188.0, self.w_dip - 44.0, 154.0);
            draw_card(&rt, opt_card);
            let rows = [
                ("Создать ярлык на рабочем столе", self.options.create_desktop_shortcut, SetupHit::ToggleDesktop),
                ("Добавить ярлык в меню «Пуск»", self.options.create_start_menu_shortcut, SetupHit::ToggleStartMenu),
                ("Запускать SeShotRec вместе с Windows", self.options.enable_autostart, SetupHit::ToggleAutostart),
            ];
            let mut ry = opt_card.y + 12.0;
            for (lbl, checked, hit) in rows {
                draw_text(&rt, &self.ctx, UiRect::new(opt_card.x + 14.0, ry, opt_card.w - 76.0, 30.0), lbl, &self.ctx.font_12, theme::TEXT_SECONDARY, false, false);
                let sw = UiRect::new(opt_card.right() - 14.0 - 44.0, ry, 44.0, 30.0);
                draw_toggle_switch(&rt, sw, checked, self.hovered == Some(hit) && self.phase == Phase::Configure);
                self.hits.push((hit, sw));
                ry += 34.0;
            }

            // FFmpeg row
            draw_text(
                &rt,
                &self.ctx,
                UiRect::new(opt_card.x + 14.0, ry, opt_card.w - 150.0, 30.0),
                "Установить FFmpeg для записи видео",
                &self.ctx.font_12,
                theme::TEXT_SECONDARY,
                false,
                false,
            );
            if self.ffmpeg_already_installed {
                draw_badge(
                    &rt,
                    &self.ctx,
                    UiRect::new(opt_card.right() - 14.0 - 118.0, ry + 4.0, 118.0, 22.0),
                    "Уже установлен",
                    theme::SUCCESS_SUBTLE_BG,
                    theme::SUCCESS_SUBTLE_BORDER,
                    theme::SUCCESS_TEXT,
                );
            } else {
                let sw = UiRect::new(opt_card.right() - 14.0 - 44.0, ry, 44.0, 30.0);
                draw_toggle_switch(
                    &rt,
                    sw,
                    self.options.install_ffmpeg_if_missing,
                    self.hovered == Some(SetupHit::ToggleFfmpeg) && self.phase == Phase::Configure,
                );
                self.hits.push((SetupHit::ToggleFfmpeg, sw));
            }

            // Status / Progress area
            match self.phase {
                Phase::Configure => {}
                Phase::Installing => {
                    let (pct, status) = self
                        .progress_state
                        .lock()
                        .map(|g| g.clone())
                        .unwrap_or((0, String::new()));
                    draw_text(
                        &rt,
                        &self.ctx,
                        UiRect::new(22.0, 354.0, self.w_dip - 44.0, 18.0),
                        &format!("{status} ({pct}%)"),
                        &self.ctx.font_12,
                        theme::TEXT_SECONDARY,
                        false,
                        false,
                    );
                    draw_progress_bar(&rt, UiRect::new(22.0, 376.0, self.w_dip - 44.0, 7.0), pct as f32 / 100.0);
                }
                Phase::Done => {
                    draw_text(
                        &rt,
                        &self.ctx,
                        UiRect::new(22.0, 354.0, self.w_dip - 44.0, 20.0),
                        "SeShotRec успешно установлен!",
                        &self.ctx.font_13_semi,
                        theme::SUCCESS_TEXT,
                        false,
                        false,
                    );
                    draw_progress_bar(&rt, UiRect::new(22.0, 378.0, self.w_dip - 44.0, 6.0), 1.0);
                }
                Phase::Error => {
                    draw_text(
                        &rt,
                        &self.ctx,
                        UiRect::new(22.0, 350.0, self.w_dip - 44.0, 42.0),
                        &self.error_message,
                        &self.ctx.font_12,
                        theme::RECORD_TEXT,
                        false,
                        true,
                    );
                }
            }

            // Footer Buttons
            draw_divider_h(&rt, 0.0, self.w_dip, self.h_dip - 62.0);
            let btn_y = self.h_dip - 48.0;
            if self.phase == Phase::Done {
                let launch_r = UiRect::new(self.w_dip - 22.0 - 178.0, btn_y, 178.0, 36.0);
                let close_r = UiRect::new(launch_r.x - 10.0 - 96.0, btn_y, 96.0, 36.0);
                draw_button(&rt, &self.ctx, &mut self.icons, close_r, None, "Закрыть", ButtonStyle::Secondary, self.hovered == Some(SetupHit::Cancel), self.pressed == Some(SetupHit::Cancel), true, false);
                draw_button(&rt, &self.ctx, &mut self.icons, launch_r, Some(IconName::Play), "Запустить SeShotRec", ButtonStyle::PrimarySatin, self.hovered == Some(SetupHit::LaunchAndClose), self.pressed == Some(SetupHit::LaunchAndClose), true, false);
                self.hits.push((SetupHit::Cancel, close_r));
                self.hits.push((SetupHit::LaunchAndClose, launch_r));
            } else {
                let inst_r = UiRect::new(self.w_dip - 22.0 - 144.0, btn_y, 144.0, 36.0);
                let cancel_r = UiRect::new(inst_r.x - 10.0 - 96.0, btn_y, 96.0, 36.0);
                draw_button(&rt, &self.ctx, &mut self.icons, cancel_r, None, "Отмена", ButtonStyle::Secondary, self.hovered == Some(SetupHit::Cancel), self.pressed == Some(SetupHit::Cancel), self.phase != Phase::Installing, false);
                draw_button(&rt, &self.ctx, &mut self.icons, inst_r, Some(IconName::Download), if self.phase == Phase::Installing { "Установка…" } else { "Установить" }, ButtonStyle::PrimarySatin, self.hovered == Some(SetupHit::Install), self.pressed == Some(SetupHit::Install), self.phase != Phase::Installing, false);
                self.hits.push((SetupHit::Cancel, cancel_r));
                self.hits.push((SetupHit::Install, inst_r));
            }

            let _ = rt.EndDraw(None, None);
        }
    }
}

unsafe extern "system" fn setup_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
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
            WM_INSTALL_PROGRESS => {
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
            WM_KEYDOWN => {
                if wparam.0 as u16 == VK_ESCAPE.0 && st.phase != Phase::Installing {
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
                PostQuitMessage(0);
                return LRESULT(0);
            }
            _ => {}
        }
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}
