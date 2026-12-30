use crate::settings::to_wide_null;
use crate::uninstaller::UNINSTALL_REGISTRY_PATH;
use crate::APP_VERSION;
use serde_json::Value;
use std::ffi::c_void;
use std::fmt;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;
use windows::core::PCWSTR;
use windows::Win32::Networking::WinHttp::{
    WinHttpCloseHandle, WinHttpConnect, WinHttpCrackUrl, WinHttpOpen, WinHttpOpenRequest,
    WinHttpQueryDataAvailable, WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse,
    WinHttpSendRequest, WinHttpSetOption, WinHttpSetTimeouts, URL_COMPONENTS,
    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_DISABLE_REDIRECTS, WINHTTP_FLAG_SECURE,
    WINHTTP_OPTION_DISABLE_FEATURE, WINHTTP_QUERY_CONTENT_LENGTH, WINHTTP_QUERY_FLAG_NUMBER,
    WINHTTP_QUERY_LOCATION, WINHTTP_QUERY_STATUS_CODE,
};
use windows::Win32::System::Registry::{
    RegCloseKey, RegOpenKeyExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE, REG_DWORD,
    REG_SZ,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

pub const LATEST_RELEASE_API_URL: &str =
    "https://api.github.com/repos/c3h999/SeShotRec/releases/latest";
pub const RELEASES_PAGE_FALLBACK_URL: &str =
    "https://github.com/c3h999/SeShotRec/releases/latest";

const MAX_INSTALLER_BYTES: u64 = 350 * 1024 * 1024;
const MIN_INSTALLER_BYTES: u64 = 128 * 1024;

const TRUSTED_HOSTS: &[&str] = &[
    "github.com",
    "api.github.com",
    "objects.githubusercontent.com",
    "release-assets.githubusercontent.com",
    "github-releases.githubusercontent.com",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct SemVer {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
}

impl SemVer {
    pub const fn new(major: u32, minor: u32, patch: u32) -> Self {
        Self { major, minor, patch }
    }

    pub fn current() -> Self {
        try_parse_release_version(APP_VERSION).unwrap_or(Self::new(2, 0, 0))
    }

    pub fn display_tag(&self) -> String {
        format!("v{}.{}.{}", self.major, self.minor, self.patch)
    }
}

impl fmt::Display for SemVer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateCheckStatus {
    UpToDate,
    UpdateAvailable,
    Failed,
}

#[derive(Debug, Clone)]
pub struct ReleaseUpdateInfo {
    pub version: SemVer,
    pub tag_name: String,
    pub release_title: String,
    pub release_notes: String,
    pub html_url: String,
    pub portable_download_url: Option<String>,
    pub portable_file_name: Option<String>,
    pub portable_size_bytes: u64,
    pub installer_download_url: Option<String>,
    pub installer_file_name: Option<String>,
    pub installer_size_bytes: u64,
}

impl ReleaseUpdateInfo {
    pub fn has_direct_update(&self) -> bool {
        self.portable_download_url.is_some()
    }

    pub fn has_any_download(&self) -> bool {
        self.portable_download_url.is_some() || self.installer_download_url.is_some()
    }
}

#[derive(Debug, Clone)]
pub struct UpdateCheckResult {
    pub status: UpdateCheckStatus,
    pub update: Option<ReleaseUpdateInfo>,
    pub error_message: Option<String>,
}

pub fn try_parse_release_version(raw: &str) -> Option<SemVer> {
    let mut cleaned = raw.trim();
    if cleaned.is_empty() {
        return None;
    }
    if let Some(rest) = cleaned.strip_prefix('v').or_else(|| cleaned.strip_prefix('V')) {
        cleaned = rest;
    }
    // Reject pre-releases (-beta, -rc1) and build metadata
    if cleaned.contains('-') || cleaned.contains('+') {
        return None;
    }
    let parts: Vec<&str> = cleaned.split('.').collect();
    if parts.len() < 2 || parts.len() > 4 {
        return None;
    }
    let major: u32 = parts[0].parse().ok()?;
    let minor: u32 = parts[1].parse().ok()?;
    let patch: u32 = if parts.len() >= 3 {
        parts[2].parse().ok()?
    } else {
        0
    };
    Some(SemVer::new(major, minor, patch))
}

pub fn is_trusted_release_url(url: &str) -> bool {
    let trimmed = url.trim();
    if trimmed.contains(['\r', '\n', '\0']) {
        return false;
    }
    let Some(rest) = trimmed.strip_prefix("https://") else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.contains('@') || authority.contains('\\') {
        return false;
    }
    let host = match authority.split_once(':') {
        Some((h, port)) => {
            if port != "443" {
                return false;
            }
            h
        }
        None => authority,
    };
    TRUSTED_HOSTS.iter().any(|h| h.eq_ignore_ascii_case(host))
}

pub fn parse_latest_release_json(json: &str) -> Option<ReleaseUpdateInfo> {
    let root: Value = serde_json::from_str(json).ok()?;
    if root.get("draft").and_then(Value::as_bool) == Some(true) {
        return None;
    }
    if root.get("prerelease").and_then(Value::as_bool) == Some(true) {
        return None;
    }

    let tag_name = root.get("tag_name").and_then(Value::as_str)?.trim().to_string();
    let version = try_parse_release_version(&tag_name)?;

    let release_title = root
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("SeShotRec {tag_name}"));

    let release_notes = root
        .get("body")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();

    let raw_html = root
        .get("html_url")
        .and_then(Value::as_str)
        .unwrap_or(RELEASES_PAGE_FALLBACK_URL);
    let html_url = if is_trusted_release_url(raw_html) {
        raw_html.to_string()
    } else {
        RELEASES_PAGE_FALLBACK_URL.to_string()
    };

    let mut portable_url = None;
    let mut portable_name = None;
    let mut portable_size = 0u64;
    let mut installer_url = None;
    let mut installer_name = None;
    let mut installer_size = 0u64;

    if let Some(assets) = root.get("assets").and_then(Value::as_array) {
        for asset in assets {
            let name = asset.get("name").and_then(Value::as_str).unwrap_or("");
            let dl_url = asset
                .get("browser_download_url")
                .and_then(Value::as_str)
                .unwrap_or("");
            let size = asset.get("size").and_then(Value::as_u64).unwrap_or(0);

            if !is_trusted_release_url(dl_url) {
                continue;
            }
            let lower = name.to_ascii_lowercase();
            if portable_url.is_none()
                && lower.starts_with("seshotrec-portable-")
                && lower.ends_with(".exe")
            {
                portable_url = Some(dl_url.to_string());
                portable_name = Some(name.to_string());
                portable_size = size;
            } else if installer_url.is_none()
                && lower.starts_with("seshotrec-setup-")
                && lower.ends_with(".exe")
            {
                installer_url = Some(dl_url.to_string());
                installer_name = Some(name.to_string());
                installer_size = size;
            }
        }
    }

    Some(ReleaseUpdateInfo {
        version,
        tag_name,
        release_title,
        release_notes,
        html_url,
        portable_download_url: portable_url,
        portable_file_name: portable_name,
        portable_size_bytes: portable_size,
        installer_download_url: installer_url,
        installer_file_name: installer_name,
        installer_size_bytes: installer_size,
    })
}

pub fn sanitize_installer_filename(file_name: Option<&str>, tag_name: &str) -> String {
    if let Some(raw) = file_name {
        let base = Path::new(raw)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let valid = !base.is_empty()
            && base.to_ascii_lowercase().ends_with(".exe")
            && !base.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|']);
        if valid {
            return base;
        }
    }
    let safe_tag: String = tag_name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '.' || *c == '-')
        .collect();
    format!("SeShotRec-Setup-{safe_tag}.exe")
}

pub fn check_for_update() -> UpdateCheckResult {
    match winhttp_get_bytes(LATEST_RELEASE_API_URL, 12_000, 2 * 1024 * 1024) {
        Ok((status, body)) => {
            if !(200..300).contains(&status) {
                return UpdateCheckResult {
                    status: UpdateCheckStatus::Failed,
                    update: None,
                    error_message: Some(format!("Сервер GitHub вернул код {status}.")),
                };
            }
            let Ok(json) = String::from_utf8(body) else {
                return UpdateCheckResult {
                    status: UpdateCheckStatus::Failed,
                    update: None,
                    error_message: Some("Некорректная кодировка ответа GitHub.".to_string()),
                };
            };
            let Some(latest) = parse_latest_release_json(&json) else {
                return UpdateCheckResult {
                    status: UpdateCheckStatus::Failed,
                    update: None,
                    error_message: Some("Не удалось разобрать информацию о релизе.".to_string()),
                };
            };
            if latest.version > SemVer::current() {
                UpdateCheckResult {
                    status: UpdateCheckStatus::UpdateAvailable,
                    update: Some(latest),
                    error_message: None,
                }
            } else {
                UpdateCheckResult {
                    status: UpdateCheckStatus::UpToDate,
                    update: Some(latest),
                    error_message: None,
                }
            }
        }
        Err(msg) => UpdateCheckResult {
            status: UpdateCheckStatus::Failed,
            update: None,
            error_message: Some(msg),
        },
    }
}

pub const UPDATED_FROM_ARG: &str = "--updated-from";
pub const UPDATED_VERSION_ARG: &str = "--updated-version";

fn download_release_binary<F>(
    url: &str,
    file_name: Option<&str>,
    tag_name: &str,
    expected_size: u64,
    on_progress: &mut F,
) -> Result<PathBuf, String>
where
    F: FnMut(f64),
{
    if !is_trusted_release_url(url) {
        return Err("Ссылка на файл обновления не прошла проверку безопасности.".to_string());
    }

    let safe_name = sanitize_installer_filename(file_name, tag_name);
    let update_dir = std::env::temp_dir().join("SeShotRec_Updates");
    fs::create_dir_all(&update_dir).map_err(|e| e.to_string())?;

    let final_path = update_dir.join(safe_name);
    let part_path = update_dir.join(format!(
        "{}.part",
        final_path.file_name().unwrap().to_string_lossy()
    ));

    let res = winhttp_download_to_file(url, &part_path, expected_size, on_progress);

    if let Err(err) = res {
        let _ = fs::remove_file(&part_path);
        return Err(err);
    }

    if let Err(err) = validate_downloaded_executable(&part_path) {
        let _ = fs::remove_file(&part_path);
        return Err(err);
    }

    if fs::rename(&part_path, &final_path).is_err() {
        let _ = fs::remove_file(&final_path);
        fs::rename(&part_path, &final_path).map_err(|e| e.to_string())?;
    }
    on_progress(100.0);
    Ok(final_path)
}

pub fn download_portable_update<F>(
    update: &ReleaseUpdateInfo,
    mut on_progress: F,
) -> Result<PathBuf, String>
where
    F: FnMut(f64),
{
    let url = update
        .portable_download_url
        .as_deref()
        .ok_or_else(|| "В релизе отсутствует файл для быстрого обновления.".to_string())?;
    download_release_binary(
        url,
        update.portable_file_name.as_deref(),
        &update.tag_name,
        update.portable_size_bytes,
        &mut on_progress,
    )
}

pub fn download_installer<F>(update: &ReleaseUpdateInfo, mut on_progress: F) -> Result<PathBuf, String>
where
    F: FnMut(f64),
{
    let url = update
        .installer_download_url
        .as_deref()
        .ok_or_else(|| "Ссылка на установщик не прошла проверку безопасности.".to_string())?;
    download_release_binary(
        url,
        update.installer_file_name.as_deref(),
        &update.tag_name,
        update.installer_size_bytes,
        &mut on_progress,
    )
}

/// Replaces the currently running executable in-place (keeping its exact directory and drive),
/// updates the Uninstall registry metadata if already registered, and launches the new binary.
pub fn apply_in_place_update(downloaded_exe: &Path, new_version_tag: &str) -> Result<(), String> {
    validate_downloaded_executable(downloaded_exe)?;

    let current_exe = std::env::current_exe()
        .map_err(|e| format!("Не удалось определить путь текущей программы: {e}"))?;
    let install_dir = current_exe
        .parent()
        .ok_or_else(|| "Не удалось определить папку установки.".to_string())?;
    let exe_name = current_exe
        .file_name()
        .ok_or_else(|| "Некорректное имя исполняемого файла.".to_string())?
        .to_string_lossy();
    let old_exe = install_dir.join(format!("{exe_name}.old"));

    if old_exe.exists() {
        let _ = fs::remove_file(&old_exe);
    }

    // Windows allows renaming a running executable even while it is executing.
    fs::rename(&current_exe, &old_exe).map_err(|e| {
        if e.kind() == std::io::ErrorKind::PermissionDenied {
            "Нет прав на обновление в этой папке. Запустите SeShotRec от имени администратора."
                .to_string()
        } else {
            format!("Не удалось подготовить замену файла: {e}")
        }
    })?;

    // Copy works reliably across different drives (e.g. %Temp% on C:\ -> D:\SeShotRec).
    if let Err(copy_err) = fs::copy(downloaded_exe, &current_exe) {
        let _ = fs::rename(&old_exe, &current_exe);
        return Err(format!(
            "Не удалось записать обновлённый файл (изменения отменены): {copy_err}"
        ));
    }

    let _ = fs::remove_file(downloaded_exe);

    update_registered_install_metadata(install_dir, &current_exe, new_version_tag);

    Command::new(&current_exe)
        .args([
            UPDATED_FROM_ARG,
            &old_exe.to_string_lossy(),
            UPDATED_VERSION_ARG,
            new_version_tag,
        ])
        .spawn()
        .map_err(|e| format!("Обновление записано, но не удалось перезапустить SeShotRec: {e}"))?;

    Ok(())
}

/// Safely removes the `.old` backup left behind by an in-place update once the previous process exits.
/// Strictly requires that `old_path` ends with `.old` and resides in the same folder as `current_exe`.
pub fn cleanup_old_executable(old_path: &Path) -> bool {
    let Ok(cur_exe) = std::env::current_exe() else {
        return false;
    };
    if !is_valid_old_backup_path(&cur_exe, old_path) {
        return false;
    }
    for _ in 0..25 {
        if !old_path.exists() {
            return true;
        }
        if fs::remove_file(old_path).is_ok() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(150));
    }
    !old_path.exists()
}

fn is_valid_old_backup_path(current_exe: &Path, candidate: &Path) -> bool {
    let Some(cur_dir) = current_exe.parent() else {
        return false;
    };
    let Some(cand_dir) = candidate.parent() else {
        return false;
    };
    if !cur_dir
        .to_string_lossy()
        .eq_ignore_ascii_case(&cand_dir.to_string_lossy())
    {
        return false;
    }
    let Some(name) = candidate.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()) else {
        return false;
    };
    name.ends_with(".exe.old")
}

/// If SeShotRec is already registered in HKCU Uninstall, keep its DisplayVersion & InstallLocation accurate.
fn update_registered_install_metadata(install_dir: &Path, exe_path: &Path, new_version_tag: &str) {
    let clean_ver = new_version_tag
        .trim()
        .trim_start_matches(['v', 'V']);
    let bytes = fs::metadata(exe_path).map(|m| m.len()).unwrap_or(1_000_000);
    let size_kb = ((bytes / 1024).max(1)) as u32;

    unsafe {
        let mut hkey = HKEY::default();
        let subkey = to_wide_null(UNINSTALL_REGISTRY_PATH);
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

        let set_sz = |name: &str, val: &str| {
            let n = to_wide_null(name);
            let v = to_wide_null(val);
            let b = std::slice::from_raw_parts(v.as_ptr() as *const u8, v.len() * 2);
            let _ = RegSetValueExW(hkey, PCWSTR(n.as_ptr()), 0, REG_SZ, Some(b));
        };
        let set_dw = |name: &str, val: u32| {
            let n = to_wide_null(name);
            let _ = RegSetValueExW(hkey, PCWSTR(n.as_ptr()), 0, REG_DWORD, Some(&val.to_le_bytes()));
        };

        let exe_s = exe_path.to_string_lossy();
        if !clean_ver.is_empty() {
            set_sz("DisplayVersion", clean_ver);
        }
        set_sz("InstallLocation", &install_dir.to_string_lossy());
        set_sz("DisplayIcon", &format!("\"{exe_s}\",0"));
        set_sz("UninstallString", &format!("\"{exe_s}\" --uninstall"));
        set_dw("EstimatedSize", size_kb);
        let _ = RegCloseKey(hkey);
    }
}

pub fn validate_downloaded_executable(path: &Path) -> Result<(), String> {
    let meta = fs::metadata(path).map_err(|_| "Файл установщика не найден.".to_string())?;
    if meta.len() < MIN_INSTALLER_BYTES || meta.len() > MAX_INSTALLER_BYTES {
        return Err("Загруженный файл установщика повреждён или имеет недопустимый размер.".to_string());
    }
    let mut f = File::open(path).map_err(|e| e.to_string())?;
    let mut header = [0u8; 2];
    if f.read(&mut header).unwrap_or(0) < 2 || header != *b"MZ" {
        return Err("Загруженный файл не является корректным установщиком Windows.".to_string());
    }
    Ok(())
}

pub fn launch_installer(path: &Path) -> Result<(), String> {
    if !path.exists() {
        return Err("Файл установщика не найден.".to_string());
    }
    shell_open(&path.to_string_lossy())
}

pub fn open_release_page(html_url: Option<&str>) {
    let target = html_url
        .filter(|u| is_trusted_release_url(u))
        .unwrap_or(RELEASES_PAGE_FALLBACK_URL);
    let _ = shell_open(target);
}

fn shell_open(target: &str) -> Result<(), String> {
    let verb = to_wide_null("open");
    let file = to_wide_null(target);
    let res = unsafe {
        ShellExecuteW(
            None,
            PCWSTR(verb.as_ptr()),
            PCWSTR(file.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    if (res.0 as isize) <= 32 {
        Err("Не удалось запустить внешний процесс или браузер.".to_string())
    } else {
        Ok(())
    }
}

struct WinHttpHandle(*mut c_void);
impl Drop for WinHttpHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = WinHttpCloseHandle(self.0);
            }
        }
    }
}

struct ParsedUrl {
    host: String,
    port: u16,
    path_and_query: String,
}

fn crack_https_url(url: &str) -> Result<ParsedUrl, String> {
    if !is_trusted_release_url(url) {
        return Err("Перенаправление на недоверенный хост заблокировано.".to_string());
    }
    let wide = to_wide_null(url);
    let mut host_buf = vec![0u16; 256];
    let mut path_buf = vec![0u16; 2048];
    let mut extra_buf = vec![0u16; 2048];

    let mut comps = URL_COMPONENTS {
        dwStructSize: std::mem::size_of::<URL_COMPONENTS>() as u32,
        lpszHostName: windows::core::PWSTR(host_buf.as_mut_ptr()),
        dwHostNameLength: host_buf.len() as u32,
        lpszUrlPath: windows::core::PWSTR(path_buf.as_mut_ptr()),
        dwUrlPathLength: path_buf.len() as u32,
        lpszExtraInfo: windows::core::PWSTR(extra_buf.as_mut_ptr()),
        dwExtraInfoLength: extra_buf.len() as u32,
        ..Default::default()
    };

    unsafe {
        WinHttpCrackUrl(&wide[..wide.len() - 1], 0, &mut comps)
            .map_err(|_| "Некорректный URL обновления.".to_string())?;
    }

    let host = String::from_utf16_lossy(&host_buf[..comps.dwHostNameLength as usize]);
    let path = String::from_utf16_lossy(&path_buf[..comps.dwUrlPathLength as usize]);
    let extra = String::from_utf16_lossy(&extra_buf[..comps.dwExtraInfoLength as usize]);
    let mut path_and_query = if path.is_empty() { "/".to_string() } else { path };
    path_and_query.push_str(&extra);

    Ok(ParsedUrl {
        host,
        port: if comps.nPort == 0 { 443 } else { comps.nPort },
        path_and_query,
    })
}

fn open_trusted_request(
    session: *mut c_void,
    initial_url: &str,
    timeout_ms: i32,
) -> Result<(WinHttpHandle, WinHttpHandle, u32, u64), String> {
    let mut current_url = initial_url.to_string();
    let get_verb = to_wide_null("GET");
    let headers = to_wide_null("Accept: application/vnd.github+json\r\n");

    for _hop in 0..5 {
        let parsed = crack_https_url(&current_url)?;
        let host_w = to_wide_null(&parsed.host);
        let path_w = to_wide_null(&parsed.path_and_query);

        let conn_raw = unsafe { WinHttpConnect(session, PCWSTR(host_w.as_ptr()), parsed.port, 0) };
        if conn_raw.is_null() {
            return Err("Нет подключения к GitHub. Проверьте интернет.".to_string());
        }
        let conn = WinHttpHandle(conn_raw);

        let req_raw = unsafe {
            WinHttpOpenRequest(
                conn.0,
                PCWSTR(get_verb.as_ptr()),
                PCWSTR(path_w.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                std::ptr::null(),
                WINHTTP_FLAG_SECURE,
            )
        };
        if req_raw.is_null() {
            return Err("Не удалось создать HTTPS-запрос.".to_string());
        }
        let req = WinHttpHandle(req_raw);

        unsafe {
            let _ = WinHttpSetTimeouts(req.0, timeout_ms, timeout_ms, timeout_ms, timeout_ms);
            let disable = WINHTTP_DISABLE_REDIRECTS;
            let _ = WinHttpSetOption(
                Some(req.0),
                WINHTTP_OPTION_DISABLE_FEATURE,
                Some(&disable.to_ne_bytes()),
            );

            WinHttpSendRequest(
                req.0,
                Some(&headers[..headers.len() - 1]),
                None,
                0,
                0,
                0,
            )
            .map_err(|_| "Нет подключения к GitHub. Проверьте интернет.".to_string())?;

            WinHttpReceiveResponse(req.0, std::ptr::null_mut())
                .map_err(|_| "Превышено время ожидания ответа GitHub.".to_string())?;
        }

        let mut status_code = 0u32;
        let mut status_len = std::mem::size_of::<u32>() as u32;
        unsafe {
            WinHttpQueryHeaders(
                req.0,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                PCWSTR::null(),
                Some(&mut status_code as *mut u32 as *mut c_void),
                &mut status_len,
                std::ptr::null_mut(),
            )
            .map_err(|_| "Не удалось прочитать HTTP-статус ответа.".to_string())?;
        }

        if (300..=399).contains(&status_code) {
            let mut loc_buf = vec![0u16; 2048];
            let mut loc_bytes = (loc_buf.len() * 2) as u32;
            let ok = unsafe {
                WinHttpQueryHeaders(
                    req.0,
                    WINHTTP_QUERY_LOCATION,
                    PCWSTR::null(),
                    Some(loc_buf.as_mut_ptr() as *mut c_void),
                    &mut loc_bytes,
                    std::ptr::null_mut(),
                )
                .is_ok()
            };
            if ok && loc_bytes >= 2 {
                let next = String::from_utf16_lossy(&loc_buf[..(loc_bytes as usize) / 2])
                    .trim_end_matches('\0')
                    .trim()
                    .to_string();
                if is_trusted_release_url(&next) {
                    current_url = next;
                    continue;
                }
            }
            return Err("Перенаправление на недоверенный адрес заблокировано.".to_string());
        }

        let mut content_len_str = vec![0u16; 64];
        let mut cl_bytes = (content_len_str.len() * 2) as u32;
        let content_length = unsafe {
            if WinHttpQueryHeaders(
                req.0,
                WINHTTP_QUERY_CONTENT_LENGTH,
                PCWSTR::null(),
                Some(content_len_str.as_mut_ptr() as *mut c_void),
                &mut cl_bytes,
                std::ptr::null_mut(),
            )
            .is_ok()
            {
                String::from_utf16_lossy(&content_len_str[..(cl_bytes as usize) / 2])
                    .trim_end_matches('\0')
                    .trim()
                    .parse::<u64>()
                    .unwrap_or(0)
            } else {
                0
            }
        };

        return Ok((conn, req, status_code, content_length));
    }

    Err("Слишком много перенаправлений при обращении к GitHub.".to_string())
}

fn winhttp_get_bytes(url: &str, timeout_ms: i32, max_bytes: usize) -> Result<(u32, Vec<u8>), String> {
    let ua = to_wide_null(&format!("SeShotRec/{}", SemVer::current()));
    let session_raw = unsafe {
        WinHttpOpen(
            PCWSTR(ua.as_ptr()),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        )
    };
    if session_raw.is_null() {
        return Err("Не удалось инициализировать WinHTTP.".to_string());
    }
    let session = WinHttpHandle(session_raw);
    let (_conn, req, status, _) = open_trusted_request(session.0, url, timeout_ms)?;

    let mut body = Vec::new();
    let mut chunk = [0u8; 16384];
    loop {
        let mut avail = 0u32;
        unsafe {
            WinHttpQueryDataAvailable(req.0, &mut avail)
                .map_err(|_| "Ошибка чтения ответа GitHub.".to_string())?;
        }
        if avail == 0 {
            break;
        }
        let to_read = (avail as usize).min(chunk.len()) as u32;
        let mut read = 0u32;
        unsafe {
            WinHttpReadData(req.0, chunk.as_mut_ptr() as *mut c_void, to_read, &mut read)
                .map_err(|_| "Ошибка чтения ответа GitHub.".to_string())?;
        }
        if read == 0 {
            break;
        }
        if body.len() + (read as usize) > max_bytes {
            return Err("Ответ сервера превышает допустимый размер.".to_string());
        }
        body.extend_from_slice(&chunk[..read as usize]);
    }
    Ok((status, body))
}

fn winhttp_download_to_file<F>(
    url: &str,
    dest_path: &Path,
    expected_size: u64,
    on_progress: &mut F,
) -> Result<(), String>
where
    F: FnMut(f64),
{
    let ua = to_wide_null(&format!("SeShotRec/{}", SemVer::current()));
    let session_raw = unsafe {
        WinHttpOpen(
            PCWSTR(ua.as_ptr()),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        )
    };
    if session_raw.is_null() {
        return Err("Не удалось инициализировать WinHTTP.".to_string());
    }
    let session = WinHttpHandle(session_raw);
    let (_conn, req, status, content_len) = open_trusted_request(session.0, url, 60_000)?;
    if !(200..300).contains(&status) {
        return Err(format!("Сервер вернул ошибку загрузки HTTP {status}."));
    }

    let total = if content_len > 0 { content_len } else { expected_size };
    if total > MAX_INSTALLER_BYTES {
        return Err("Размер загружаемого файла превышает допустимый предел.".to_string());
    }

    let mut file = File::create(dest_path).map_err(|e| e.to_string())?;
    let mut buf = [0u8; 65536];
    let mut downloaded = 0u64;

    loop {
        let mut avail = 0u32;
        unsafe {
            WinHttpQueryDataAvailable(req.0, &mut avail)
                .map_err(|_| "Ошибка загрузки установщика.".to_string())?;
        }
        if avail == 0 {
            break;
        }
        let to_read = (avail as usize).min(buf.len()) as u32;
        let mut read = 0u32;
        unsafe {
            WinHttpReadData(req.0, buf.as_mut_ptr() as *mut c_void, to_read, &mut read)
                .map_err(|_| "Ошибка загрузки установщика.".to_string())?;
        }
        if read == 0 {
            break;
        }
        downloaded += read as u64;
        if downloaded > MAX_INSTALLER_BYTES {
            return Err("Размер загружаемого файла превышает допустимый предел.".to_string());
        }
        file.write_all(&buf[..read as usize]).map_err(|e| e.to_string())?;
        if total > 0 {
            on_progress(((downloaded as f64) * 100.0 / (total as f64)).clamp(0.0, 100.0));
        }
    }
    file.flush().map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_valid_semver_and_rejects_prereleases() {
        assert_eq!(try_parse_release_version("v2.0.1"), Some(SemVer::new(2, 0, 1)));
        assert_eq!(try_parse_release_version("1.5"), Some(SemVer::new(1, 5, 0)));
        assert_eq!(try_parse_release_version("v2.1.0-beta.1"), None);
        assert_eq!(try_parse_release_version("invalid"), None);
    }

    #[test]
    fn enforces_trusted_github_https_urls() {
        assert!(is_trusted_release_url("https://github.com/c3h999/SeShotRec/releases/tag/v2.0.0"));
        assert!(is_trusted_release_url("https://objects.githubusercontent.com/file.exe"));
        assert!(!is_trusted_release_url("http://github.com/c3h999/SeShotRec"));
        assert!(!is_trusted_release_url("https://evil.example.com/SeShotRec-Setup.exe"));
        assert!(!is_trusted_release_url("https://github.com@evil.com/file.exe"));
        assert!(!is_trusted_release_url("https://github.com\\evil.com/file.exe"));
        assert!(!is_trusted_release_url("https://github.com:8443/file.exe"));
        assert!(is_trusted_release_url("https://github.com:443/c3h999/SeShotRec"));
    }

    #[test]
    fn parses_release_json_and_picks_setup_asset() {
        let json = r#"{
            "tag_name": "v2.1.0",
            "name": "SeShotRec v2.1.0",
            "body": "- Faster capture",
            "html_url": "https://github.com/c3h999/SeShotRec/releases/tag/v2.1.0",
            "draft": false,
            "prerelease": false,
            "assets": [
                {
                    "name": "SeShotRec-Portable-2.1.0-win-x64.exe",
                    "browser_download_url": "https://github.com/c3h999/SeShotRec/releases/download/v2.1.0/SeShotRec-Portable-2.1.0-win-x64.exe",
                    "size": 3000000
                },
                {
                    "name": "SeShotRec-Setup-2.1.0-win-x64.exe",
                    "browser_download_url": "https://github.com/c3h999/SeShotRec/releases/download/v2.1.0/SeShotRec-Setup-2.1.0-win-x64.exe",
                    "size": 4200000
                }
            ]
        }"#;
        let info = parse_latest_release_json(json).unwrap();
        assert_eq!(info.version, SemVer::new(2, 1, 0));
        assert_eq!(
            info.portable_file_name.as_deref(),
            Some("SeShotRec-Portable-2.1.0-win-x64.exe")
        );
        assert_eq!(info.portable_size_bytes, 3_000_000);
        assert_eq!(
            info.installer_file_name.as_deref(),
            Some("SeShotRec-Setup-2.1.0-win-x64.exe")
        );
        assert_eq!(info.installer_size_bytes, 4_200_000);
    }

    #[test]
    fn old_backup_cleanup_validates_same_dir_and_suffix() {
        let cur = Path::new(r"D:\SeShotRec\SeShotRec.exe");
        assert!(is_valid_old_backup_path(cur, Path::new(r"D:\SeShotRec\SeShotRec.exe.old")));
        assert!(!is_valid_old_backup_path(cur, Path::new(r"D:\SeShotRec\SeShotRec.exe")));
        assert!(!is_valid_old_backup_path(cur, Path::new(r"C:\Windows\notepad.exe.old")));
        assert!(!is_valid_old_backup_path(cur, Path::new(r"D:\SeShotRec\settings.json")));
    }

    #[test]
    fn skips_draft_and_prerelease_json() {
        let draft = r#"{"tag_name":"v2.1.0","draft":true,"prerelease":false}"#;
        let pre = r#"{"tag_name":"v2.1.0","draft":false,"prerelease":true}"#;
        assert!(parse_latest_release_json(draft).is_none());
        assert!(parse_latest_release_json(pre).is_none());
    }
}
