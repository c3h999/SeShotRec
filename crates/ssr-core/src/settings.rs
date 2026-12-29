use crate::paths::{
    default_screenshots_folder, default_videos_folder, ensure_unique_path, format_iso8601_utc,
    local_timestamp_filename, parse_iso8601_utc, roaming_app_data_dir, utc_now_secs,
};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use windows::core::PCWSTR;
use windows::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_SZ, REG_VALUE_TYPE,
};

pub const RUN_REGISTRY_PATH: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
pub const APP_REGISTRY_NAME: &str = "SeShotRec";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum VideoQualityPreset {
    High,
    Medium,
    Compact,
}

impl Default for VideoQualityPreset {
    fn default() -> Self {
        Self::High
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EncoderPreference {
    Auto,
    CpuX264,
}

impl Default for EncoderPreference {
    fn default() -> Self {
        Self::Auto
    }
}

fn default_image_format() -> String {
    "png".to_string()
}
fn default_true() -> bool {
    true
}
fn default_fps() -> i32 {
    30
}
fn default_capture_hotkey() -> String {
    "PrintScreen".to_string()
}
fn default_capture_fallback() -> String {
    "Ctrl+Shift+1".to_string()
}
fn default_record_fullscreen() -> String {
    "Ctrl+Shift+R".to_string()
}
fn default_pause_hotkey() -> String {
    "Ctrl+Shift+P".to_string()
}
fn default_stop_hotkey() -> String {
    "Ctrl+Shift+S".to_string()
}

/// 100% JSON-compatible with SeShotRec v1.x `%AppData%\SeShotRec\settings.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct AppSettings {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub save_folder: Option<String>,

    #[serde(default = "default_screenshots_folder")]
    pub screenshots_folder: String,

    #[serde(default = "default_videos_folder")]
    pub videos_folder: String,

    #[serde(default = "default_image_format")]
    pub image_format: String,

    #[serde(default = "default_true")]
    pub quick_save_on_ctrl_s: bool,

    #[serde(default = "default_fps")]
    pub video_fps: i32,

    #[serde(default)]
    pub video_quality: VideoQualityPreset,

    #[serde(default)]
    pub encoder_preference: EncoderPreference,

    #[serde(default = "default_true")]
    pub show_cursor_in_video: bool,

    #[serde(default = "default_true")]
    pub record_system_audio: bool,

    #[serde(default = "default_true")]
    pub record_microphone: bool,

    #[serde(default)]
    pub microphone_device_id: String,

    #[serde(default = "default_capture_hotkey")]
    pub capture_hotkey: String,

    #[serde(default = "default_capture_fallback")]
    pub capture_fallback_hotkey: String,

    #[serde(default = "default_record_fullscreen")]
    pub record_fullscreen_hotkey: String,

    #[serde(default = "default_pause_hotkey")]
    pub pause_recording_hotkey: String,

    #[serde(default = "default_stop_hotkey")]
    pub stop_recording_hotkey: String,

    #[serde(default)]
    pub autostart_with_windows: bool,

    #[serde(default)]
    pub run_as_administrator: bool,

    #[serde(default = "default_true")]
    pub show_notifications: bool,

    #[serde(default)]
    pub ffmpeg_path: String,

    #[serde(default)]
    pub postponed_update_version: String,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub postponed_update_until_utc: Option<String>,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            save_folder: None,
            screenshots_folder: default_screenshots_folder(),
            videos_folder: default_videos_folder(),
            image_format: default_image_format(),
            quick_save_on_ctrl_s: true,
            video_fps: 30,
            video_quality: VideoQualityPreset::High,
            encoder_preference: EncoderPreference::Auto,
            show_cursor_in_video: true,
            record_system_audio: true,
            record_microphone: true,
            microphone_device_id: String::new(),
            capture_hotkey: default_capture_hotkey(),
            capture_fallback_hotkey: default_capture_fallback(),
            record_fullscreen_hotkey: default_record_fullscreen(),
            pause_recording_hotkey: default_pause_hotkey(),
            stop_recording_hotkey: default_stop_hotkey(),
            autostart_with_windows: false,
            run_as_administrator: false,
            show_notifications: true,
            ffmpeg_path: String::new(),
            postponed_update_version: String::new(),
            postponed_update_until_utc: None,
        }
    }
}

pub struct SettingsService {
    settings_path: PathBuf,
    is_custom_path: bool,
    pub current: AppSettings,
}

impl SettingsService {
    pub fn load_default() -> Self {
        let dir = roaming_app_data_dir().join("SeShotRec");
        let _ = fs::create_dir_all(&dir);
        let path = dir.join("settings.json");
        Self::new_internal(path, false)
    }

    pub fn load_from_path(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        Self::new_internal(path, true)
    }

    fn new_internal(settings_path: PathBuf, is_custom_path: bool) -> Self {
        let current = load_file(&settings_path);
        let mut svc = Self {
            settings_path,
            is_custom_path,
            current,
        };
        svc.sync_autostart_from_registry();
        svc.ensure_save_folders_exist();
        svc
    }

    pub fn normalize(s: &mut AppSettings) {
        if let Some(legacy) = s.save_folder.take() {
            let trimmed = legacy.trim();
            if !trimmed.is_empty() {
                if s.screenshots_folder.trim().is_empty()
                    || s.screenshots_folder == default_screenshots_folder()
                {
                    s.screenshots_folder = trimmed.to_string();
                }
                if s.videos_folder.trim().is_empty()
                    || s.videos_folder == default_videos_folder()
                {
                    s.videos_folder = trimmed.to_string();
                }
            }
        }

        if s.screenshots_folder.trim().is_empty() {
            s.screenshots_folder = default_screenshots_folder();
        }
        if s.videos_folder.trim().is_empty() {
            s.videos_folder = default_videos_folder();
        }

        s.video_fps = if s.video_fps >= 60 { 60 } else { 30 };
        let fmt = s.image_format.trim().to_ascii_lowercase();
        s.image_format = if fmt == "jpg" || fmt == "jpeg" {
            "jpg".to_string()
        } else {
            "png".to_string()
        };
    }

    pub fn save(&mut self, mut updated: AppSettings) {
        Self::normalize(&mut updated);
        self.current = updated;
        self.ensure_save_folders_exist();
        let _ = self.write_settings_atomically();
        if !self.is_custom_path {
            apply_autostart_for_current_exe(self.current.autostart_with_windows);
        }
    }

    pub fn update_audio_preferences(&mut self, record_system_audio: bool, record_microphone: bool) {
        if self.current.record_system_audio == record_system_audio
            && self.current.record_microphone == record_microphone
        {
            return;
        }
        self.current.record_system_audio = record_system_audio;
        self.current.record_microphone = record_microphone;
        let _ = self.write_settings_atomically();
    }

    pub fn postpone_update(&mut self, version_tag: &str, duration_secs: i64) {
        self.current.postponed_update_version = version_tag.to_string();
        self.current.postponed_update_until_utc =
            Some(format_iso8601_utc(utc_now_secs() + duration_secs.max(0)));
        let _ = self.write_settings_atomically();
    }

    pub fn is_update_postponed(&self, version_tag: &str) -> bool {
        if version_tag.trim().is_empty() {
            return false;
        }
        if !self
            .current
            .postponed_update_version
            .eq_ignore_ascii_case(version_tag)
        {
            return false;
        }
        let Some(until_str) = self.current.postponed_update_until_utc.as_deref() else {
            return false;
        };
        let Some(until_secs) = parse_iso8601_utc(until_str) else {
            return false;
        };
        utc_now_secs() < until_secs
    }

    pub fn sync_autostart_from_registry(&mut self) {
        if self.is_custom_path {
            return;
        }
        let reg_enabled = is_autostart_enabled_in_registry();
        if self.current.autostart_with_windows != reg_enabled {
            self.current.autostart_with_windows = reg_enabled;
            let _ = self.write_settings_atomically();
        }
    }

    pub fn ensure_save_folders_exist(&mut self) {
        if fs::create_dir_all(&self.current.screenshots_folder).is_err() {
            self.current.screenshots_folder = default_screenshots_folder();
            let _ = fs::create_dir_all(&self.current.screenshots_folder);
        }
        if fs::create_dir_all(&self.current.videos_folder).is_err() {
            self.current.videos_folder = default_videos_folder();
            let _ = fs::create_dir_all(&self.current.videos_folder);
        }
    }

    pub fn build_screenshot_path(&mut self, extension_override: Option<&str>) -> PathBuf {
        self.ensure_save_folders_exist();
        let raw_ext = extension_override
            .unwrap_or(&self.current.image_format)
            .trim_start_matches('.')
            .to_ascii_lowercase();
        let ext = match raw_ext.as_str() {
            "jpg" | "jpeg" => "jpg",
            _ => "png",
        };
        let stamp = local_timestamp_filename();
        let p = Path::new(&self.current.screenshots_folder).join(format!("shot_{stamp}.{ext}"));
        ensure_unique_path(p)
    }

    pub fn build_video_path(&mut self) -> PathBuf {
        self.ensure_save_folders_exist();
        let stamp = local_timestamp_filename();
        let p = Path::new(&self.current.videos_folder).join(format!("rec_{stamp}.mp4"));
        ensure_unique_path(p)
    }

    fn write_settings_atomically(&self) -> Result<(), String> {
        let json = serde_json::to_string_pretty(&self.current).map_err(|e| e.to_string())?;
        let tmp_path = self.settings_path.with_extension("json.tmp");
        fs::write(&tmp_path, json).map_err(|e| e.to_string())?;
        if fs::rename(&tmp_path, &self.settings_path).is_err() {
            // Windows rename may fail if target exists; remove then rename.
            let _ = fs::remove_file(&self.settings_path);
            fs::rename(&tmp_path, &self.settings_path).map_err(|e| e.to_string())?;
        }
        Ok(())
    }
}

fn load_file(path: &Path) -> AppSettings {
    if let Ok(text) = fs::read_to_string(path) {
        if let Ok(mut loaded) = serde_json::from_str::<AppSettings>(&text) {
            SettingsService::normalize(&mut loaded);
            return loaded;
        }
    }
    AppSettings::default()
}

pub fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn is_autostart_enabled_in_registry() -> bool {
    unsafe {
        let mut hkey = HKEY::default();
        let subkey = to_wide_null(RUN_REGISTRY_PATH);
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            0,
            KEY_READ,
            &mut hkey,
        )
        .is_err()
        {
            return false;
        }
        let name = to_wide_null(APP_REGISTRY_NAME);
        let mut data_type = REG_VALUE_TYPE::default();
        let mut buf = [0u8; 1024];
        let mut size = buf.len() as u32;
        let ok = RegQueryValueExW(
            hkey,
            PCWSTR(name.as_ptr()),
            None,
            Some(&mut data_type),
            Some(buf.as_mut_ptr()),
            Some(&mut size),
        )
        .is_ok();
        let _ = RegCloseKey(hkey);

        if !ok || size < 4 {
            return false;
        }
        let u16_slice = std::slice::from_raw_parts(buf.as_ptr() as *const u16, (size as usize) / 2);
        let text = String::from_utf16_lossy(u16_slice)
            .trim_end_matches('\0')
            .trim()
            .to_string();
        !text.is_empty()
    }
}

pub fn apply_autostart_for_exe(enable: bool, exe_path: &Path) {
    unsafe {
        let mut hkey = HKEY::default();
        let subkey = to_wide_null(RUN_REGISTRY_PATH);
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            0,
            KEY_SET_VALUE,
            &mut hkey,
        )
        .is_err()
        {
            return;
        }
        let name = to_wide_null(APP_REGISTRY_NAME);
        if enable {
            let quoted = format!("\"{}\"", exe_path.to_string_lossy());
            let val = to_wide_null(&quoted);
            let bytes =
                std::slice::from_raw_parts(val.as_ptr() as *const u8, val.len() * 2);
            let _ = RegSetValueExW(hkey, PCWSTR(name.as_ptr()), 0, REG_SZ, Some(bytes));
        } else {
            let _ = RegDeleteValueW(hkey, PCWSTR(name.as_ptr()));
        }
        let _ = RegCloseKey(hkey);
    }
}

pub fn apply_autostart_for_current_exe(enable: bool) {
    if let Ok(exe) = std::env::current_exe() {
        apply_autostart_for_exe(enable, &exe);
    }
}

/// Persists `AutostartWithWindows` in `%AppData%\SeShotRec\settings.json` (used by installer).
pub fn sync_autostart_into_user_settings(enable: bool) {
    let mut svc = SettingsService::load_default();
    if svc.current.autostart_with_windows != enable {
        svc.current.autostart_with_windows = enable;
        let _ = svc.write_settings_atomically();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_settings_path(tag: &str) -> PathBuf {
        std::env::temp_dir()
            .join(format!("ssr_core_test_{}_{}", tag, utc_now_secs()))
            .join("settings.json")
    }

    #[test]
    fn loads_v1_csharp_json_and_migrates_legacy_save_folder() {
        let p = temp_settings_path("legacy");
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        let csharp_json = r#"{
            "SaveFolder": "C:\\Temp\\OldFolder",
            "ImageFormat": "JPEG",
            "VideoFps": 120,
            "VideoQuality": "Compact",
            "EncoderPreference": "CpuX264",
            "RecordSystemAudio": false,
            "RecordMicrophone": true,
            "ShowNotifications": false
        }"#;
        fs::write(&p, csharp_json).unwrap();

        let svc = SettingsService::load_from_path(&p);
        assert_eq!(svc.current.image_format, "jpg");
        assert_eq!(svc.current.video_fps, 60);
        assert_eq!(svc.current.video_quality, VideoQualityPreset::Compact);
        assert_eq!(svc.current.encoder_preference, EncoderPreference::CpuX264);
        assert!(!svc.current.record_system_audio);
        assert!(svc.current.record_microphone);
        assert!(!svc.current.show_notifications);
        assert!(svc.current.save_folder.is_none());

        let _ = fs::remove_dir_all(p.parent().unwrap());
    }

    #[test]
    fn audio_preferences_and_postpone_persist() {
        let p = temp_settings_path("persist");
        let mut svc = SettingsService::load_from_path(&p);
        svc.update_audio_preferences(false, false);
        svc.postpone_update("v2.1.0", 3600);
        assert!(svc.is_update_postponed("v2.1.0"));
        assert!(!svc.is_update_postponed("v2.2.0"));

        let reloaded = SettingsService::load_from_path(&p);
        assert!(!reloaded.current.record_system_audio);
        assert!(!reloaded.current.record_microphone);
        assert!(reloaded.is_update_postponed("v2.1.0"));

        let _ = fs::remove_dir_all(p.parent().unwrap());
    }
}
