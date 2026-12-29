#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod overlay;
mod platform;
mod toast;
mod tray;

use overlay::{run_selection_overlay, OverlayOutcome};
use platform::{
    capture_virtual_screen, copy_image_to_clipboard, is_running_as_administrator,
    open_path_in_shell, save_screenshot_dialog, trim_working_set, try_restart_as_administrator,
    SingleInstanceGuard, ELEVATED_RESTART_ARG,
};
use ssr_core::hotkeys::{try_parse_hotkey, HotkeyAction, MOD_NOREPEAT};
use ssr_core::image_export::save_frame_to_file;
use ssr_core::settings::{to_wide_null, SettingsService};
use ssr_core::uninstaller::perform_uninstall;
use ssr_ui::win32_window::{module_handle, register_window_class};
use std::path::PathBuf;
use toast::{show_toast, ToastKind};
use tray::{
    show_tray_menu, TrayIcon, MENU_ACTION_CAPTURE, MENU_ACTION_EXIT, MENU_ACTION_OPEN_SCREENSHOTS,
    MENU_ACTION_OPEN_VIDEOS, MENU_ACTION_RECORD_FULLSCREEN, MENU_ACTION_SETTINGS, WM_MENU_ACTION,
    WM_TRAY_CALLBACK,
};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
    GetWindowLongPtrW, MessageBoxW, PostQuitMessage, SetWindowLongPtrW, TranslateMessage,
    GWLP_USERDATA, HWND_MESSAGE, IDYES, MB_ICONWARNING, MB_YESNO, MSG, WM_DESTROY, WM_HOTKEY,
    WM_LBUTTONUP, WM_RBUTTONUP,
};

const CONTROLLER_CLASS: &str = "SeShotRec_ControllerWindow";

struct AppController {
    hwnd: HWND,
    settings: SettingsService,
    _tray: TrayIcon,
    overlay_active: bool,
    registered_hotkeys: Vec<i32>,
}

impl AppController {
    fn register_hotkeys(&mut self) {
        self.unregister_all_hotkeys();
        let bindings = [
            (HotkeyAction::CaptureRegion, self.settings.current.capture_hotkey.clone()),
            (
                HotkeyAction::CaptureRegionFallback,
                self.settings.current.capture_fallback_hotkey.clone(),
            ),
            (
                HotkeyAction::RecordFullscreen,
                self.settings.current.record_fullscreen_hotkey.clone(),
            ),
            (
                HotkeyAction::PauseRecording,
                self.settings.current.pause_recording_hotkey.clone(),
            ),
            (
                HotkeyAction::StopRecording,
                self.settings.current.stop_recording_hotkey.clone(),
            ),
        ];

        for (action, text) in bindings {
            if let Some(spec) = try_parse_hotkey(&text) {
                let id = action as i32;
                let ok = unsafe {
                    RegisterHotKey(
                        self.hwnd,
                        id,
                        HOT_KEY_MODIFIERS(spec.modifiers | MOD_NOREPEAT),
                        spec.vk,
                    )
                    .is_ok()
                };
                if ok {
                    self.registered_hotkeys.push(id);
                }
            }
        }
    }

    fn unregister_all_hotkeys(&mut self) {
        for id in self.registered_hotkeys.drain(..) {
            unsafe {
                let _ = UnregisterHotKey(self.hwnd, id);
            }
        }
    }

    fn start_capture_overlay(&mut self) {
        if self.overlay_active {
            return;
        }
        self.overlay_active = true;

        let capture = capture_virtual_screen();
        let Ok((bounds, screen)) = capture else {
            self.overlay_active = false;
            if self.settings.current.show_notifications {
                show_toast(
                    ToastKind::Error,
                    "Ошибка захвата экрана",
                    "Не удалось получить изображение рабочего стола",
                    None,
                );
            }
            return;
        };

        let sys_audio = self.settings.current.record_system_audio;
        let mic = self.settings.current.record_microphone;
        let quick_save = self.settings.current.quick_save_on_ctrl_s;

        // Instant audio preference persistence from overlay clicks
        let outcome = run_selection_overlay(
            bounds,
            screen,
            sys_audio,
            mic,
            quick_save,
            |new_sys, new_mic| {
                let mut svc = SettingsService::load_default();
                svc.update_audio_preferences(new_sys, new_mic);
            },
        );

        self.overlay_active = false;
        // Sync in-memory audio preferences with whatever was persisted during overlay
        let refreshed = SettingsService::load_default();
        self.settings.current.record_system_audio = refreshed.current.record_system_audio;
        self.settings.current.record_microphone = refreshed.current.record_microphone;

        match outcome {
            OverlayOutcome::Cancelled => {}
            OverlayOutcome::Copy { image, .. } => {
                match copy_image_to_clipboard(&image) {
                    Ok(()) => {
                        if self.settings.current.show_notifications {
                            show_toast(
                                ToastKind::Success,
                                "Скриншот скопирован",
                                &format!("{} × {} px в буфере обмена", image.width, image.height),
                                None,
                            );
                        }
                    }
                    Err(e) => {
                        if self.settings.current.show_notifications {
                            show_toast(ToastKind::Error, "Ошибка копирования", &e, None);
                        }
                    }
                }
            }
            OverlayOutcome::Save { image, quick_save, .. } => {
                let target_path = if quick_save {
                    Some(self.settings.build_screenshot_path(None))
                } else {
                    let default_p = self.settings.build_screenshot_path(None);
                    let default_name = default_p
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| "screenshot.png".to_string());
                    save_screenshot_dialog(
                        self.hwnd,
                        &default_name,
                        &self.settings.current.image_format,
                    )
                };

                if let Some(path) = target_path {
                    match save_frame_to_file(&image, &path) {
                        Ok(()) => {
                            if self.settings.current.show_notifications {
                                let name = path
                                    .file_name()
                                    .map(|n| n.to_string_lossy().into_owned())
                                    .unwrap_or_default();
                                show_toast(
                                    ToastKind::Success,
                                    "Скриншот сохранён",
                                    &name,
                                    Some(path),
                                );
                            }
                        }
                        Err(e) => {
                            if self.settings.current.show_notifications {
                                show_toast(ToastKind::Error, "Ошибка сохранения", &e, None);
                            }
                        }
                    }
                }
            }
            OverlayOutcome::StartRecording { region_px, .. } => {
                // Stage 4 will attach the live WASAPI + FFmpeg recorder here
                if self.settings.current.show_notifications {
                    show_toast(
                        ToastKind::Video,
                        "Запись области (Этап 4)",
                        &format!("Выбрана область {}", region_px),
                        None,
                    );
                }
            }
        }

        // Release overlay buffers and hand freed pages back to OS immediately
        trim_working_set();
    }

    fn handle_menu_action(&mut self, action: usize) {
        match action {
            MENU_ACTION_CAPTURE => self.start_capture_overlay(),
            MENU_ACTION_RECORD_FULLSCREEN => {
                if self.settings.current.show_notifications {
                    show_toast(
                        ToastKind::Video,
                        "Запись экрана (Этап 4)",
                        "Видео-движок WASAPI + FFmpeg подключается на следующем этапе",
                        None,
                    );
                }
            }
            MENU_ACTION_OPEN_SCREENSHOTS => {
                self.settings.ensure_save_folders_exist();
                open_path_in_shell(&PathBuf::from(&self.settings.current.screenshots_folder));
            }
            MENU_ACTION_OPEN_VIDEOS => {
                self.settings.ensure_save_folders_exist();
                open_path_in_shell(&PathBuf::from(&self.settings.current.videos_folder));
            }
            MENU_ACTION_SETTINGS => {
                // Stage 5 replaces this with the native Studio Graphite SettingsWindow
                if self.settings.current.show_notifications {
                    show_toast(
                        ToastKind::Success,
                        "Настройки (Этап 5)",
                        "Окно настроек Studio Graphite будет добавлено на Этапе 5",
                        None,
                    );
                }
            }
            MENU_ACTION_EXIT => unsafe {
                let _ = DestroyWindow(self.hwnd);
            },
            _ => {}
        }
    }
}

fn handle_uninstall_cli() {
    let text = to_wide_null("Удалить SeShotRec с этого компьютера?\nСкриншоты и видео останутся нетронутыми.");
    let cap = to_wide_null("Удаление SeShotRec");
    let res = unsafe {
        MessageBoxW(
            HWND::default(),
            PCWSTR(text.as_ptr()),
            PCWSTR(cap.as_ptr()),
            MB_YESNO | MB_ICONWARNING,
        )
    };
    if res == IDYES {
        perform_uninstall(false);
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a.eq_ignore_ascii_case("--uninstall")) {
        handle_uninstall_cli();
        return;
    }

    let settings = SettingsService::load_default();
    let is_elevated_restart = args
        .iter()
        .any(|a| a.eq_ignore_ascii_case(ELEVATED_RESTART_ARG));

    if settings.current.run_as_administrator
        && !is_elevated_restart
        && !is_running_as_administrator()
        && try_restart_as_administrator()
    {
        return;
    }

    let Some(_guard) = SingleInstanceGuard::acquire() else {
        return;
    };

    let _ = register_window_class(CONTROLLER_CLASS, Some(controller_wnd_proc));
    let cls = to_wide_null(CONTROLLER_CLASS);
    let hwnd = match unsafe {
        CreateWindowExW(
            Default::default(),
            PCWSTR(cls.as_ptr()),
            PCWSTR::null(),
            Default::default(),
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            None,
            module_handle(),
            None,
        )
    } {
        Ok(h) => h,
        Err(_) => return,
    };

    let tray = TrayIcon::new(hwnd);
    let mut ctrl = Box::new(AppController {
        hwnd,
        settings,
        _tray: tray,
        overlay_active: false,
        registered_hotkeys: Vec::new(),
    });
    ctrl.register_hotkeys();

    let ptr: *mut AppController = &mut *ctrl;
    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, ptr as isize);
        trim_working_set();

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
    }
    ctrl.unregister_all_hotkeys();
}

unsafe extern "system" fn controller_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut AppController;
    if !ptr.is_null() {
        let ctrl = &mut *ptr;
        match msg {
            WM_HOTKEY => {
                if let Some(action) = HotkeyAction::from_id(wparam.0 as i32) {
                    match action {
                        HotkeyAction::CaptureRegion | HotkeyAction::CaptureRegionFallback => {
                            ctrl.start_capture_overlay();
                        }
                        HotkeyAction::RecordFullscreen => {
                            ctrl.handle_menu_action(MENU_ACTION_RECORD_FULLSCREEN);
                        }
                        HotkeyAction::PauseRecording | HotkeyAction::StopRecording => {}
                    }
                }
                return LRESULT(0);
            }
            WM_TRAY_CALLBACK => {
                let mouse_msg = (lparam.0 & 0xFFFF) as u32;
                if mouse_msg == WM_LBUTTONUP {
                    ctrl.start_capture_overlay();
                } else if mouse_msg == WM_RBUTTONUP {
                    show_tray_menu(hwnd);
                }
                return LRESULT(0);
            }
            WM_MENU_ACTION => {
                ctrl.handle_menu_action(wparam.0);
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
