#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod dialogs;
mod overlay;
mod platform;
mod recorder;
mod recording_ui;
mod settings_ui;
mod toast;
mod tray;
mod wasapi;

use dialogs::{
    show_confirm_uninstall_dialog, show_ffmpeg_install_dialog, show_update_available_dialog,
    FfmpegDialogOutcome, UpdateDialogOutcome,
};
use overlay::{run_selection_overlay, OverlayOutcome};
use platform::{
    capture_virtual_screen, copy_image_to_clipboard, is_running_as_administrator,
    open_path_in_shell, save_screenshot_dialog, trim_working_set, try_restart_as_administrator,
    virtual_screen_bounds, SingleInstanceGuard, ELEVATED_RESTART_ARG,
};
use recorder::{cleanup_orphaned_temp_dirs, RecordingOptions, VideoRecorder};
use recording_ui::{
    RecordingControlBar, RecordingFrame, REC_ACTION_CANCEL, REC_ACTION_PAUSE_RESUME,
    REC_ACTION_STOP, WM_REC_ACTION,
};
use settings_ui::{show_settings_window, SettingsOutcome};
use ssr_core::hotkeys::{try_parse_hotkey, HotkeyAction, MOD_NOREPEAT};
use ssr_core::image_export::save_frame_to_file;
use ssr_core::region::CaptureRegion;
use ssr_core::settings::{to_wide_null, SettingsService};
use ssr_core::uninstaller::perform_uninstall;
use ssr_core::updater::{
    check_for_update, cleanup_old_executable, ReleaseUpdateInfo, UpdateCheckStatus,
    UPDATED_FROM_ARG, UPDATED_VERSION_ARG,
};
use ssr_ui::win32_window::{module_handle, register_window_class};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Mutex;
use std::thread;
use toast::{close_active_toast, show_toast, ToastKind};
use tray::{
    close_tray_menu, show_tray_menu, TrayIcon, TrayVisualState, MENU_ACTION_CAPTURE,
    MENU_ACTION_EXIT, MENU_ACTION_OPEN_SCREENSHOTS, MENU_ACTION_OPEN_VIDEOS,
    MENU_ACTION_RECORD_FULLSCREEN, MENU_ACTION_SETTINGS, WM_MENU_ACTION, WM_TRAY_CALLBACK,
};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
    GetWindowLongPtrW, KillTimer, PostMessageW, PostQuitMessage, SetTimer, SetWindowLongPtrW,
    TranslateMessage, GWLP_USERDATA, HWND_MESSAGE, MSG, WM_DESTROY, WM_HOTKEY, WM_LBUTTONUP,
    WM_RBUTTONUP, WM_TIMER,
};

const CONTROLLER_CLASS: &str = "SeShotRec_ControllerWindow";
const TIMER_REC_TICK: usize = 101;
const TIMER_UPDATE_STARTUP: usize = 102;
const TIMER_UPDATE_PERIODIC: usize = 103;
const WM_FINALIZE_DONE: u32 = 0x8000 + 21;
const WM_BG_UPDATE_FOUND: u32 = 0x8000 + 22;

const POSTPONE_THREE_DAYS_SECS: i64 = 3 * 24 * 3600;
const TWELVE_HOURS_MS: u32 = 12 * 3600 * 1000;

static FINALIZE_RESULT: Mutex<Option<Result<PathBuf, String>>> = Mutex::new(None);
static BG_UPDATE_INFO: Mutex<Option<ReleaseUpdateInfo>> = Mutex::new(None);

struct ActiveRecording {
    recorder: VideoRecorder,
    frame: Option<RecordingFrame>,
    bar: Option<RecordingControlBar>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DeferredMainTask {
    StartCapture,
    OpenSettings,
    HandleBgUpdate,
}

struct AppController {
    hwnd: HWND,
    settings: SettingsService,
    tray: TrayIcon,
    overlay_active: bool,
    settings_open: bool,
    finalizing: bool,
    active_recording: Option<ActiveRecording>,
    registered_hotkeys: Vec<i32>,
    deferred_tasks: VecDeque<DeferredMainTask>,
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

    fn trigger_background_update_check(&self) {
        let hwnd_raw = self.hwnd.0 as isize;
        thread::spawn(move || {
            let res = check_for_update();
            if res.status == UpdateCheckStatus::UpdateAvailable {
                if let Some(info) = res.update {
                    if let Ok(mut g) = BG_UPDATE_INFO.lock() {
                        *g = Some(info);
                    }
                    unsafe {
                        let _ = PostMessageW(
                            HWND(hwnd_raw as *mut _),
                            WM_BG_UPDATE_FOUND,
                            WPARAM(0),
                            LPARAM(0),
                        );
                    }
                }
            }
        });
    }

    fn take_bg_update_if_ready(&mut self) -> Option<ReleaseUpdateInfo> {
        if self.overlay_active || self.settings_open || self.active_recording.is_some() {
            return None;
        }
        let info = BG_UPDATE_INFO.lock().ok().and_then(|mut g| g.take())?;
        if self.settings.is_update_postponed(&info.tag_name) {
            return None;
        }
        Some(info)
    }

    fn apply_bg_update_outcome(&mut self, tag: &str, outcome: UpdateDialogOutcome) {
        match outcome {
            UpdateDialogOutcome::Postpone => {
                self.settings.postpone_update(tag, POSTPONE_THREE_DAYS_SECS);
            }
            UpdateDialogOutcome::LaunchedInstaller => unsafe {
                let _ = DestroyWindow(self.hwnd);
            },
            UpdateDialogOutcome::Closed => {}
        }
        trim_working_set();
    }

    fn begin_capture_overlay(
        &mut self,
    ) -> Option<(CaptureRegion, ssr_core::image_export::BgraFrame, bool, bool, bool)> {
        if self.overlay_active
            || self.settings_open
            || self.active_recording.is_some()
            || self.finalizing
        {
            return None;
        }
        self.overlay_active = true;
        // Close any open tray popup or toast before freezing the desktop image
        close_tray_menu();
        close_active_toast();

        let Ok((bounds, screen)) = capture_virtual_screen() else {
            self.overlay_active = false;
            if self.settings.current.show_notifications {
                show_toast(
                    ToastKind::Error,
                    "Ошибка захвата экрана",
                    "Не удалось получить изображение рабочего стола",
                    None,
                );
            }
            return None;
        };

        Some((
            bounds,
            screen,
            self.settings.current.record_system_audio,
            self.settings.current.record_microphone,
            self.settings.current.quick_save_on_ctrl_s,
        ))
    }

    fn finish_capture_overlay(&mut self, outcome: OverlayOutcome) {
        self.overlay_active = false;
        let refreshed = SettingsService::load_default();
        self.settings.current.record_system_audio = refreshed.current.record_system_audio;
        self.settings.current.record_microphone = refreshed.current.record_microphone;

        match outcome {
            OverlayOutcome::Cancelled => {}
            OverlayOutcome::Copy { image, .. } => match copy_image_to_clipboard(&image) {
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
            },
            OverlayOutcome::Save { image, quick_save, .. } => {
                let target_path = if quick_save {
                    Some(self.settings.build_screenshot_path(None))
                } else {
                    let default_p = self.settings.build_screenshot_path(None);
                    let default_name = default_p
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| "screenshot.png".to_string());
                    // Pass ownerless HWND::default() because self.hwnd is HWND_MESSAGE
                    save_screenshot_dialog(
                        HWND::default(),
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
            OverlayOutcome::StartRecording {
                region_px,
                record_system_audio,
                record_microphone,
            } => {
                self.start_recording(region_px, record_system_audio, record_microphone);
            }
        }

        trim_working_set();
    }

    fn begin_settings(&mut self) -> Option<ssr_core::settings::AppSettings> {
        if self.settings_open || self.overlay_active {
            return None;
        }
        self.settings.sync_autostart_from_registry();
        self.settings_open = true;
        Some(self.settings.current.clone())
    }

    fn finish_settings(&mut self, outcome: SettingsOutcome) {
        self.settings_open = false;

        match outcome {
            SettingsOutcome::Cancelled => {
                // Keep in-memory postpone state synced if user postponed an update inside Settings
                let refreshed = SettingsService::load_default();
                self.settings.current.postponed_update_version =
                    refreshed.current.postponed_update_version;
                self.settings.current.postponed_update_until_utc =
                    refreshed.current.postponed_update_until_utc;
            }
            SettingsOutcome::Saved(updated) => {
                let updated = *updated;
                let want_admin = updated.run_as_administrator;
                self.settings.save(updated);
                self.register_hotkeys();
                if want_admin && !is_running_as_administrator() && try_restart_as_administrator() {
                    unsafe {
                        let _ = DestroyWindow(self.hwnd);
                    }
                    return;
                }
            }
            SettingsOutcome::RequestUninstall { remove_user_settings } => {
                if self.active_recording.is_some() {
                    self.cancel_recording();
                }
                perform_uninstall(remove_user_settings);
                unsafe {
                    let _ = DestroyWindow(self.hwnd);
                }
                return;
            }
            SettingsOutcome::ExitForInstaller => unsafe {
                let _ = DestroyWindow(self.hwnd);
                return;
            },
        }
        trim_working_set();
    }

    fn start_recording(&mut self, region_px: CaptureRegion, sys_audio: bool, mic_audio: bool) {
        if self.active_recording.is_some() || self.finalizing {
            return;
        }
        if ssr_core::ffmpeg::find_ffmpeg(&self.settings.current.ffmpeg_path, None).is_none() {
            match show_ffmpeg_install_dialog(false) {
                FfmpegDialogOutcome::Installed(_) => {}
                FfmpegDialogOutcome::Cancelled => return,
            }
        }
        let bounds = virtual_screen_bounds();
        let even_region = region_px.to_even_video_region(bounds);
        let output_path = self.settings.build_video_path();

        let opts = RecordingOptions {
            region: even_region,
            output_path,
            fps: self.settings.current.video_fps,
            quality: self.settings.current.video_quality,
            encoder: self.settings.current.encoder_preference,
            show_cursor: self.settings.current.show_cursor_in_video,
            record_system_audio: sys_audio,
            record_microphone: mic_audio,
            microphone_device_id: self.settings.current.microphone_device_id.clone(),
        };

        match VideoRecorder::start(opts, &self.settings.current.ffmpeg_path) {
            Ok(recorder) => {
                let frame = RecordingFrame::show(even_region);
                let bar = RecordingControlBar::show(self.hwnd, even_region, sys_audio, mic_audio);
                self.active_recording = Some(ActiveRecording {
                    recorder,
                    frame,
                    bar,
                });
                self.tray.set_state(TrayVisualState::Recording, "SeShotRec — Идёт запись видео…");
                unsafe {
                    SetTimer(self.hwnd, TIMER_REC_TICK, 250, None);
                }
            }
            Err(err) => {
                show_toast(ToastKind::Error, "Не удалось начать запись", &err, None);
            }
        }
    }

    fn toggle_pause_recording(&mut self) {
        let Some(active) = &mut self.active_recording else {
            return;
        };
        if active.recorder.is_paused() {
            if let Err(err) = active.recorder.resume() {
                show_toast(ToastKind::Error, "Ошибка продолжения записи", &err, None);
                return;
            }
            if let Some(f) = &mut active.frame {
                f.set_paused(false);
            }
            if let Some(b) = &active.bar {
                b.update(active.recorder.elapsed().as_secs(), false);
            }
            self.tray.set_state(TrayVisualState::Recording, "SeShotRec — Идёт запись видео…");
        } else {
            active.recorder.pause();
            if let Some(f) = &mut active.frame {
                f.set_paused(true);
            }
            if let Some(b) = &active.bar {
                b.update(active.recorder.elapsed().as_secs(), true);
            }
            self.tray.set_state(TrayVisualState::Paused, "SeShotRec — Запись на паузе");
        }
    }

    fn stop_recording(&mut self) {
        let Some(active) = self.active_recording.take() else {
            return;
        };
        unsafe {
            let _ = KillTimer(self.hwnd, TIMER_REC_TICK);
        }
        drop(active.frame);
        drop(active.bar);

        self.finalizing = true;
        self.tray.set_state(TrayVisualState::Idle, "SeShotRec — Сохранение видео…");
        let job = active.recorder.finish_capture();
        let hwnd_raw = self.hwnd.0 as isize;

        thread::spawn(move || {
            let res = job.run();
            if let Ok(mut guard) = FINALIZE_RESULT.lock() {
                *guard = Some(res);
            }
            unsafe {
                let _ = PostMessageW(
                    HWND(hwnd_raw as *mut _),
                    WM_FINALIZE_DONE,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        });
    }

    fn cancel_recording(&mut self) {
        let Some(active) = self.active_recording.take() else {
            return;
        };
        unsafe {
            let _ = KillTimer(self.hwnd, TIMER_REC_TICK);
        }
        drop(active.frame);
        drop(active.bar);
        active.recorder.cancel();
        self.tray.set_state(TrayVisualState::Idle, "SeShotRec");
        trim_working_set();
    }

    fn on_finalize_done(&mut self) {
        self.finalizing = false;
        self.tray.set_state(TrayVisualState::Idle, "SeShotRec");

        let res = FINALIZE_RESULT.lock().ok().and_then(|mut g| g.take());
        if let Some(outcome) = res {
            match outcome {
                Ok(path) => {
                    if self.settings.current.show_notifications {
                        let name = path
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default();
                        show_toast(ToastKind::Video, "Видео сохранено", &name, Some(path));
                    }
                }
                Err(err) => {
                    show_toast(ToastKind::Error, "Ошибка сохранения видео", &err, None);
                }
            }
        }
        trim_working_set();
    }

    fn handle_menu_action(&mut self, action: usize) {
        match action {
            MENU_ACTION_CAPTURE => self.deferred_tasks.push_back(DeferredMainTask::StartCapture),
            MENU_ACTION_RECORD_FULLSCREEN => {
                let bounds = virtual_screen_bounds();
                self.start_recording(
                    bounds,
                    self.settings.current.record_system_audio,
                    self.settings.current.record_microphone,
                );
            }
            MENU_ACTION_OPEN_SCREENSHOTS => {
                self.settings.ensure_save_folders_exist();
                open_path_in_shell(&PathBuf::from(&self.settings.current.screenshots_folder));
            }
            MENU_ACTION_OPEN_VIDEOS => {
                self.settings.ensure_save_folders_exist();
                open_path_in_shell(&PathBuf::from(&self.settings.current.videos_folder));
            }
            MENU_ACTION_SETTINGS => self.deferred_tasks.push_back(DeferredMainTask::OpenSettings),
            MENU_ACTION_EXIT => {
                if self.active_recording.is_some() {
                    self.cancel_recording();
                }
                unsafe {
                    let _ = DestroyWindow(self.hwnd);
                }
            }
            _ => {}
        }
    }
}

fn drain_deferred_tasks(cell: &RefCell<AppController>) {
    loop {
        let task = cell.borrow_mut().deferred_tasks.pop_front();
        let Some(t) = task else {
            break;
        };
        // Never hold RefCell borrow across modal windows so live recording timers/controls stay responsive!
        match t {
            DeferredMainTask::StartCapture => {
                let prep = cell.borrow_mut().begin_capture_overlay();
                if let Some((bounds, screen, sys_audio, mic, quick_save)) = prep {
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
                    cell.borrow_mut().finish_capture_overlay(outcome);
                }
            }
            DeferredMainTask::OpenSettings => {
                let current = cell.borrow_mut().begin_settings();
                if let Some(cfg) = current {
                    let outcome = show_settings_window(&cfg);
                    cell.borrow_mut().finish_settings(outcome);
                }
            }
            DeferredMainTask::HandleBgUpdate => {
                let info_opt = cell.borrow_mut().take_bg_update_if_ready();
                if let Some(info) = info_opt {
                    let tag = info.tag_name.clone();
                    let outcome = show_update_available_dialog(info);
                    cell.borrow_mut().apply_bg_update_outcome(&tag, outcome);
                }
            }
        }
    }
}

fn arg_value(args: &[String], flag: &str) -> Option<String> {
    args.windows(2)
        .find(|w| w[0].eq_ignore_ascii_case(flag))
        .map(|w| w[1].clone())
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a.eq_ignore_ascii_case("--uninstall")) {
        if let Some(remove_settings) = show_confirm_uninstall_dialog() {
            perform_uninstall(remove_settings);
        }
        return;
    }

    let updated_from = arg_value(&args, UPDATED_FROM_ARG).map(PathBuf::from);
    let updated_version = arg_value(&args, UPDATED_VERSION_ARG);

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

    // After an in-place update the previous process is exiting; wait briefly for its mutex to release.
    let mut guard = SingleInstanceGuard::acquire();
    if guard.is_none() && updated_from.is_some() {
        for _ in 0..50 {
            thread::sleep(std::time::Duration::from_millis(100));
            guard = SingleInstanceGuard::acquire();
            if guard.is_some() {
                break;
            }
        }
    }
    let Some(_guard) = guard else {
        return;
    };

    if let Some(old_path) = updated_from {
        thread::spawn(move || {
            cleanup_old_executable(&old_path);
        });
    }

    cleanup_orphaned_temp_dirs();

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

    let show_updated_toast = settings.current.show_notifications;
    let tray = TrayIcon::new(hwnd);
    let ctrl = Box::new(RefCell::new(AppController {
        hwnd,
        settings,
        tray,
        overlay_active: false,
        settings_open: false,
        finalizing: false,
        active_recording: None,
        registered_hotkeys: Vec::new(),
        deferred_tasks: VecDeque::new(),
    }));
    ctrl.borrow_mut().register_hotkeys();

    if let Some(ver) = updated_version {
        if show_updated_toast {
            show_toast(
                ToastKind::Success,
                "SeShotRec обновлён",
                &format!("Установлена версия {ver}"),
                None,
            );
        }
    }

    let ptr: *const RefCell<AppController> = &*ctrl;
    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, ptr as isize);
        SetTimer(hwnd, TIMER_UPDATE_STARTUP, 4000, None);
        SetTimer(hwnd, TIMER_UPDATE_PERIODIC, TWELVE_HOURS_MS, None);
        trim_working_set();

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
            drain_deferred_tasks(&ctrl);
        }
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
    }
    ctrl.borrow_mut().unregister_all_hotkeys();
}

unsafe extern "system" fn controller_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<AppController>;
    if !ptr.is_null() {
        if msg == WM_DESTROY {
            PostQuitMessage(0);
            return LRESULT(0);
        }
        // Safe non-aliasing borrow: if a modal overlay/settings window is currently pumping messages
        // while AppController is borrowed on the stack, try_borrow_mut() cleanly skips re-entry (zero UB).
        if let Ok(mut ctrl) = (*ptr).try_borrow_mut() {
            match msg {
                WM_HOTKEY => {
                    if let Some(action) = HotkeyAction::from_id(wparam.0 as i32) {
                        match action {
                            HotkeyAction::CaptureRegion | HotkeyAction::CaptureRegionFallback => {
                                ctrl.deferred_tasks.push_back(DeferredMainTask::StartCapture);
                            }
                            HotkeyAction::RecordFullscreen => {
                                if ctrl.active_recording.is_none() {
                                    ctrl.handle_menu_action(MENU_ACTION_RECORD_FULLSCREEN);
                                }
                            }
                            HotkeyAction::PauseRecording => ctrl.toggle_pause_recording(),
                            HotkeyAction::StopRecording => ctrl.stop_recording(),
                        }
                    }
                    return LRESULT(0);
                }
                WM_TRAY_CALLBACK => {
                    let mouse_msg = (lparam.0 & 0xFFFF) as u32;
                    if mouse_msg == WM_LBUTTONUP {
                        ctrl.deferred_tasks.push_back(DeferredMainTask::StartCapture);
                    } else if mouse_msg == WM_RBUTTONUP {
                        show_tray_menu(hwnd);
                    }
                    return LRESULT(0);
                }
                WM_MENU_ACTION => {
                    ctrl.handle_menu_action(wparam.0);
                    return LRESULT(0);
                }
                WM_REC_ACTION => {
                    match wparam.0 {
                        REC_ACTION_PAUSE_RESUME => ctrl.toggle_pause_recording(),
                        REC_ACTION_STOP => ctrl.stop_recording(),
                        REC_ACTION_CANCEL => ctrl.cancel_recording(),
                        _ => {}
                    }
                    return LRESULT(0);
                }
                WM_TIMER => {
                    if wparam.0 == TIMER_REC_TICK {
                        if let Some(active) = &ctrl.active_recording {
                            if let Some(bar) = &active.bar {
                                bar.update(
                                    active.recorder.elapsed().as_secs(),
                                    active.recorder.is_paused(),
                                );
                            }
                        }
                    } else if wparam.0 == TIMER_UPDATE_STARTUP {
                        let _ = KillTimer(hwnd, TIMER_UPDATE_STARTUP);
                        ctrl.trigger_background_update_check();
                    } else if wparam.0 == TIMER_UPDATE_PERIODIC {
                        ctrl.trigger_background_update_check();
                    }
                    return LRESULT(0);
                }
                WM_FINALIZE_DONE => {
                    ctrl.on_finalize_done();
                    return LRESULT(0);
                }
                WM_BG_UPDATE_FOUND => {
                    ctrl.deferred_tasks.push_back(DeferredMainTask::HandleBgUpdate);
                    return LRESULT(0);
                }
                _ => {}
            }
        }
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}
