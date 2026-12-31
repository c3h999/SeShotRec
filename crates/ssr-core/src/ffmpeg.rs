//! Zero-dependency FFmpeg detection, direct HTTPS download (WinHTTP),
//! streaming pure-Rust ZIP extraction (only `ffmpeg.exe`), and verification.

use crate::paths::local_app_data_dir;
use crate::settings::to_wide_null;
use crate::APP_VERSION;
use flate2::read::DeflateDecoder;
use serde_json::Value;
use std::ffi::c_void;
use std::fs::{self, File};
use std::io::{BufWriter, Read, Seek, SeekFrom, Write};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};
use windows::core::PCWSTR;
use windows::Win32::Networking::WinHttp::{
    WinHttpCloseHandle, WinHttpConnect, WinHttpCrackUrl, WinHttpOpen, WinHttpOpenRequest,
    WinHttpQueryDataAvailable, WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse,
    WinHttpSendRequest, WinHttpSetOption, WinHttpSetTimeouts, URL_COMPONENTS,
    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_DISABLE_REDIRECTS, WINHTTP_FLAG_SECURE,
    WINHTTP_OPTION_DISABLE_FEATURE, WINHTTP_QUERY_CONTENT_LENGTH, WINHTTP_QUERY_FLAG_NUMBER,
    WINHTTP_QUERY_LOCATION, WINHTTP_QUERY_STATUS_CODE,
};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const TEMP_FFMPEG_DIR_NAME: &str = "SeShotRec_FFmpeg";
const MIN_ARCHIVE_BYTES: u64 = 5 * 1024 * 1024;
const MAX_ARCHIVE_BYTES: u64 = 400 * 1024 * 1024;
const MIN_ZST_BYTES: u64 = 1 * 1024 * 1024;
const MAX_ZST_BYTES: u64 = 50 * 1024 * 1024;
const MIN_FFMPEG_EXE_BYTES: u64 = 2 * 1024 * 1024;
const MAX_API_BYTES: usize = 2 * 1024 * 1024;
const MAX_REDIRECT_HOPS: usize = 6;
const ZSTD_MAGIC: [u8; 4] = [0x28, 0xB5, 0x2F, 0xFD];

pub const MINI_FFMPEG_ZST_URL: &str =
    "https://github.com/c3h999/SeShotRec/releases/download/ffmpeg-runtime/ffmpeg-mini-win-x64.zst";
const GYAN_PRIMARY_URL: &str =
    "https://www.gyan.dev/ffmpeg/builds/ffmpeg-release-essentials.zip";
const GYAN_GITHUB_API_URL: &str =
    "https://api.github.com/repos/GyanD/codexffmpeg/releases/latest";
const BTBN_FALLBACK_URL: &str =
    "https://github.com/FFmpeg-Builds/FFmpeg-Builds/releases/download/latest/ffmpeg-master-latest-win64-gpl.zip";

const TRUSTED_FFMPEG_HOSTS: &[&str] = &[
    "www.gyan.dev",
    "gyan.dev",
    "github.com",
    "api.github.com",
    "objects.githubusercontent.com",
    "release-assets.githubusercontent.com",
    "github-releases.githubusercontent.com",
];

#[derive(Debug, Clone)]
pub struct FfmpegProgress {
    pub percent: u32,
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
    pub status: String,
}

impl FfmpegProgress {
    fn stage(percent: u32, status: impl Into<String>) -> Self {
        Self {
            percent: percent.min(100),
            downloaded_bytes: 0,
            total_bytes: None,
            status: status.into(),
        }
    }
}

pub fn managed_fallback_ffmpeg_dir() -> PathBuf {
    local_app_data_dir().join("SeShotRec").join("ffmpeg")
}

/// Finds an existing `ffmpeg.exe` without requiring winget or modifying the system.
pub fn find_ffmpeg(configured: &str, install_dir_hint: Option<&Path>) -> Option<PathBuf> {
    let trimmed = configured.trim();
    if !trimmed.is_empty() {
        let p = PathBuf::from(trimmed);
        if p.is_file() {
            return Some(p);
        }
    }

    if let Some(dir) = install_dir_hint {
        for cand in [dir.join("ffmpeg").join("ffmpeg.exe"), dir.join("ffmpeg.exe")] {
            if cand.is_file() {
                return Some(cand);
            }
        }
    }

    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            for cand in [dir.join("ffmpeg").join("ffmpeg.exe"), dir.join("ffmpeg.exe")] {
                if cand.is_file() {
                    return Some(cand);
                }
            }
        }
    }

    let fallback_exe = managed_fallback_ffmpeg_dir().join("ffmpeg.exe");
    if fallback_exe.is_file() {
        return Some(fallback_exe);
    }

    if let Ok(path_env) = std::env::var("PATH") {
        for dir in path_env.split(';') {
            let d = dir.trim();
            if d.is_empty() {
                continue;
            }
            let cand = Path::new(d).join("ffmpeg.exe");
            if cand.is_file() {
                return Some(cand);
            }
        }
    }

    // Detection only: reuse an already installed WinGet copy if present.
    let local = local_app_data_dir();
    let winget_link = local
        .join("Microsoft")
        .join("WinGet")
        .join("Links")
        .join("ffmpeg.exe");
    if winget_link.is_file() {
        return Some(winget_link);
    }

    let winget_pkgs = local.join("Microsoft").join("WinGet").join("Packages");
    if let Ok(entries) = fs::read_dir(&winget_pkgs) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                if let Some(name) = p.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase())
                {
                    if name.contains("ffmpeg") {
                        if let Some(found) = find_file_recursive(&p, "ffmpeg.exe", 4) {
                            return Some(found);
                        }
                    }
                }
            }
        }
    }

    for common in [
        r"C:\ffmpeg\bin\ffmpeg.exe",
        r"C:\Program Files\ffmpeg\bin\ffmpeg.exe",
    ] {
        let p = Path::new(common);
        if p.is_file() {
            return Some(p.to_path_buf());
        }
    }

    None
}

fn find_file_recursive(dir: &Path, target: &str, depth: usize) -> Option<PathBuf> {
    if depth == 0 {
        return None;
    }
    let entries = fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_file() {
            if let Some(n) = p.file_name() {
                if n.to_string_lossy().eq_ignore_ascii_case(target) {
                    return Some(p);
                }
            }
        } else if p.is_dir() {
            if let Some(found) = find_file_recursive(&p, target, depth - 1) {
                return Some(found);
            }
        }
    }
    None
}

pub fn is_trusted_ffmpeg_url(url: &str) -> bool {
    let trimmed = url.trim();
    if trimmed.contains(['\r', '\n', '\0']) {
        return false;
    }
    let Some(rest) = trimmed.strip_prefix("https://") else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.contains('@') || authority.contains('\\') || authority.is_empty() {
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
    TRUSTED_FFMPEG_HOSTS
        .iter()
        .any(|h| h.eq_ignore_ascii_case(host))
}

pub fn parse_gyan_release_zip_url(json: &str) -> Option<String> {
    let root: Value = serde_json::from_str(json).ok()?;
    if root.get("draft").and_then(Value::as_bool) == Some(true) {
        return None;
    }
    if root.get("prerelease").and_then(Value::as_bool) == Some(true) {
        return None;
    }
    let assets = root.get("assets").and_then(Value::as_array)?;
    for asset in assets {
        let name = asset
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_ascii_lowercase();
        let url = asset
            .get("browser_download_url")
            .and_then(Value::as_str)
            .unwrap_or("");
        if name.ends_with("essentials_build.zip") && is_trusted_ffmpeg_url(url) {
            return Some(url.to_string());
        }
    }
    None
}

pub fn resolve_writable_ffmpeg_dir(preferred_base_dir: &Path) -> Result<PathBuf, String> {
    let preferred = preferred_base_dir.join("ffmpeg");
    if try_probe_writable_dir(&preferred) {
        return Ok(preferred);
    }
    let fallback = managed_fallback_ffmpeg_dir();
    if try_probe_writable_dir(&fallback) {
        return Ok(fallback);
    }
    Err("Нет прав на запись для установки FFmpeg.".to_string())
}

fn try_probe_writable_dir(dir: &Path) -> bool {
    if fs::create_dir_all(dir).is_err() {
        return false;
    }
    let probe = dir.join(".ssr_write_test");
    match File::create(&probe) {
        Ok(mut f) => {
            let ok = f.write_all(b"ok").is_ok();
            drop(f);
            let _ = fs::remove_file(&probe);
            ok
        }
        Err(_) => false,
    }
}

struct TempFileGuard {
    path: PathBuf,
}

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

fn temp_ffmpeg_dir() -> PathBuf {
    std::env::temp_dir().join(TEMP_FFMPEG_DIR_NAME)
}

/// Decompresses an embedded zstd-compressed `ffmpeg.exe` directly into
/// `<preferred_base_dir>\ffmpeg\ffmpeg.exe` (falling back to `%LocalAppData%\SeShotRec\ffmpeg`),
/// with zero network access required.
pub fn install_embedded_ffmpeg_zst<F>(
    zst_bytes: &[u8],
    preferred_base_dir: &Path,
    cancel: &AtomicBool,
    mut on_progress: F,
) -> Result<PathBuf, String>
where
    F: FnMut(FfmpegProgress),
{
    if cancel.load(Ordering::Relaxed) {
        return Err("Установка отменена.".to_string());
    }
    if zst_bytes.len() < 4 || zst_bytes[..4] != ZSTD_MAGIC {
        return Err("Встроенный архив FFmpeg повреждён (неверный заголовок zstd).".to_string());
    }

    on_progress(FfmpegProgress::stage(10, "Распаковка встроенного FFmpeg…"));
    let target_dir = resolve_writable_ffmpeg_dir(preferred_base_dir)?;
    let final_exe = target_dir.join("ffmpeg.exe");
    let dest_part = target_dir.join("ffmpeg.exe.part");
    let _part_guard = TempFileGuard {
        path: dest_part.clone(),
    };

    let decoder = zstd::Decoder::new(std::io::Cursor::new(zst_bytes))
        .map_err(|e| format!("Ошибка инициализации zstd для FFmpeg: {e}"))?;
    copy_zst_stream_to_file(decoder, &dest_part, cancel)?;

    on_progress(FfmpegProgress::stage(80, "Проверка FFmpeg…"));
    verify_ffmpeg_executable(&dest_part)?;

    if final_exe.exists() {
        let _ = fs::remove_file(&final_exe);
    }
    fs::rename(&dest_part, &final_exe)
        .map_err(|e| format!("Не удалось сохранить ffmpeg.exe: {e}"))?;

    on_progress(FfmpegProgress::stage(100, "FFmpeg установлен"));
    Ok(final_exe)
}

/// Validates zstd magic bytes and streams a `.zst` file to `dest_part`.
pub fn decompress_zst_file_to_part(
    zst_path: &Path,
    dest_part: &Path,
    cancel: &AtomicBool,
) -> Result<(), String> {
    let mut f = File::open(zst_path).map_err(|e| format!("Ошибка открытия архива FFmpeg: {e}"))?;
    let mut magic = [0u8; 4];
    if f.read(&mut magic).unwrap_or(0) < 4 || magic != ZSTD_MAGIC {
        return Err("Скачанный файл не является корректным архивом zstd.".to_string());
    }
    f.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
    let decoder = zstd::Decoder::new(f)
        .map_err(|e| format!("Ошибка инициализации zstd для FFmpeg: {e}"))?;
    copy_zst_stream_to_file(decoder, dest_part, cancel)
}

fn copy_zst_stream_to_file<R: Read>(
    mut reader: R,
    dest_part: &Path,
    cancel: &AtomicBool,
) -> Result<(), String> {
    let mut out = BufWriter::new(
        File::create(dest_part)
            .map_err(|e| format!("Не удалось создать {}: {e}", dest_part.display()))?,
    );
    let mut buf = [0u8; 65536];
    let mut written = 0u64;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err("Загрузка отменена.".to_string());
        }
        let n = reader
            .read(&mut buf)
            .map_err(|e| format!("Ошибка распаковки ffmpeg.exe: {e}"))?;
        if n == 0 {
            break;
        }
        written += n as u64;
        if written > MAX_ARCHIVE_BYTES {
            return Err("Распакованный ffmpeg.exe превышает допустимый предел.".to_string());
        }
        out.write_all(&buf[..n])
            .map_err(|e| format!("Ошибка записи ffmpeg.exe: {e}"))?;
    }
    out.flush().map_err(|e| e.to_string())?;
    Ok(())
}

/// Downloads compact mini-FFmpeg (`ffmpeg-mini-win-x64.zst`, ~3–4 MB) from GitHub Releases first,
/// falling back to official Windows ZIP builds (`gyan.dev` -> `GyanD/codexffmpeg` -> `FFmpeg-Builds`).
/// Verifies with `ffmpeg.exe -version` and moves into `<preferred_base_dir>\ffmpeg\ffmpeg.exe`.
pub fn install_ffmpeg<F>(
    preferred_base_dir: &Path,
    cancel: &AtomicBool,
    mut on_progress: F,
) -> Result<PathBuf, String>
where
    F: FnMut(FfmpegProgress),
{
    if cancel.load(Ordering::Relaxed) {
        return Err("Загрузка отменена.".to_string());
    }

    on_progress(FfmpegProgress::stage(1, "Подготовка к загрузке FFmpeg…"));
    let target_dir = resolve_writable_ffmpeg_dir(preferred_base_dir)?;
    let final_exe = target_dir.join("ffmpeg.exe");
    let dest_part = target_dir.join("ffmpeg.exe.part");
    let _part_guard = TempFileGuard {
        path: dest_part.clone(),
    };

    let tmp_dir = temp_ffmpeg_dir();
    fs::create_dir_all(&tmp_dir)
        .map_err(|e| format!("Не удалось создать временную папку: {e}"))?;
    let dl_part = tmp_dir.join("download.part");
    let _dl_guard = TempFileGuard {
        path: dl_part.clone(),
    };

    let format = download_from_mirrors(&dl_part, cancel, &mut on_progress)?;

    if cancel.load(Ordering::Relaxed) {
        return Err("Загрузка отменена.".to_string());
    }

    on_progress(FfmpegProgress::stage(85, "Распаковка ffmpeg.exe…"));
    match format {
        DownloadedFormat::Zst => {
            decompress_zst_file_to_part(&dl_part, &dest_part, cancel)?;
            on_progress(FfmpegProgress::stage(95, "Распаковка ffmpeg.exe…"));
        }
        DownloadedFormat::Zip => {
            extract_ffmpeg_from_zip(&dl_part, &dest_part, cancel, &mut |frac| {
                let pct = 85 + (frac.clamp(0.0, 1.0) * 10.0).round() as u32;
                on_progress(FfmpegProgress::stage(pct.min(95), "Распаковка ffmpeg.exe…"));
            })?;
        }
    }

    // Remove downloaded archive immediately after extraction to free disk space.
    let _ = fs::remove_file(&dl_part);

    if cancel.load(Ordering::Relaxed) {
        return Err("Загрузка отменена.".to_string());
    }

    on_progress(FfmpegProgress::stage(96, "Проверка FFmpeg…"));
    verify_ffmpeg_executable(&dest_part)?;

    if final_exe.exists() {
        let _ = fs::remove_file(&final_exe);
    }
    fs::rename(&dest_part, &final_exe)
        .map_err(|e| format!("Не удалось сохранить ffmpeg.exe: {e}"))?;

    on_progress(FfmpegProgress::stage(100, "FFmpeg установлен"));
    Ok(final_exe)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DownloadedFormat {
    Zst,
    Zip,
}

enum MirrorSource {
    DirectZst { label: &'static str, url: &'static str },
    DirectZip { label: &'static str, url: &'static str },
    GyanGitHubApi { label: &'static str },
}

fn download_from_mirrors<F>(
    dest_file: &Path,
    cancel: &AtomicBool,
    on_progress: &mut F,
) -> Result<DownloadedFormat, String>
where
    F: FnMut(FfmpegProgress),
{
    let mirrors = [
        MirrorSource::DirectZst {
            label: "GitHub (SeShotRec mini)",
            url: MINI_FFMPEG_ZST_URL,
        },
        MirrorSource::DirectZip {
            label: "gyan.dev",
            url: GYAN_PRIMARY_URL,
        },
        MirrorSource::GyanGitHubApi {
            label: "GitHub (GyanD)",
        },
        MirrorSource::DirectZip {
            label: "GitHub (FFmpeg-Builds)",
            url: BTBN_FALLBACK_URL,
        },
    ];

    let mut last_err = String::from("Не удалось скачать FFmpeg.");

    for (idx, mirror) in mirrors.iter().enumerate() {
        let label = match mirror {
            MirrorSource::DirectZst { label, .. }
            | MirrorSource::DirectZip { label, .. }
            | MirrorSource::GyanGitHubApi { label } => *label,
        };

        for attempt in 1..=2 {
            if cancel.load(Ordering::Relaxed) {
                return Err("Загрузка отменена.".to_string());
            }

            if idx > 0 || attempt > 1 {
                on_progress(FfmpegProgress::stage(
                    2,
                    format!("Подключение к зеркалу {label} (попытка {attempt})…"),
                ));
            } else {
                on_progress(FfmpegProgress::stage(
                    2,
                    format!("Подключение к {label}…"),
                ));
            }

            let (url, fmt) = match mirror {
                MirrorSource::DirectZst { url, .. } => ((*url).to_string(), DownloadedFormat::Zst),
                MirrorSource::DirectZip { url, .. } => ((*url).to_string(), DownloadedFormat::Zip),
                MirrorSource::GyanGitHubApi { .. } => match fetch_gyan_github_zip_url() {
                    Ok(u) => (u, DownloadedFormat::Zip),
                    Err(e) => {
                        last_err = format!("{label}: {e}");
                        if attempt == 1 && !sleep_cancellable(cancel, Duration::from_secs(1)) {
                            return Err("Загрузка отменена.".to_string());
                        }
                        continue;
                    }
                },
            };

            match winhttp_download_binary(&url, dest_file, fmt, cancel, on_progress) {
                Ok(()) => return Ok(fmt),
                Err(e) => {
                    let _ = fs::remove_file(dest_file);
                    if cancel.load(Ordering::Relaxed) {
                        return Err("Загрузка отменена.".to_string());
                    }
                    last_err = format!("{label}: {e}");
                    if attempt == 1 && !sleep_cancellable(cancel, Duration::from_secs(1)) {
                        return Err("Загрузка отменена.".to_string());
                    }
                }
            }
        }
    }

    Err(format!(
        "Не удалось скачать FFmpeg ни с одного зеркала. Проверьте подключение к интернету. ({last_err})"
    ))
}

fn sleep_cancellable(cancel: &AtomicBool, dur: Duration) -> bool {
    let deadline = Instant::now() + dur;
    while Instant::now() < deadline {
        if cancel.load(Ordering::Relaxed) {
            return false;
        }
        thread::sleep(Duration::from_millis(80));
    }
    !cancel.load(Ordering::Relaxed)
}

fn fetch_gyan_github_zip_url() -> Result<String, String> {
    let (status, body) = winhttp_get_bytes(GYAN_GITHUB_API_URL, MAX_API_BYTES)?;
    if !(200..300).contains(&status) {
        return Err(format!("GitHub API вернул код {status}."));
    }
    let json = String::from_utf8(body).map_err(|_| "Некорректная кодировка ответа GitHub.")?;
    parse_gyan_release_zip_url(&json)
        .ok_or_else(|| "В последнем релизе GyanD не найден essentials_build.zip.".to_string())
}

fn verify_ffmpeg_executable(exe_path: &Path) -> Result<(), String> {
    let meta = fs::metadata(exe_path)
        .map_err(|_| "Распакованный файл ffmpeg.exe не найден.".to_string())?;
    if meta.len() < MIN_FFMPEG_EXE_BYTES {
        return Err("Распакованный ffmpeg.exe повреждён (слишком малый размер).".to_string());
    }
    let mut f = File::open(exe_path).map_err(|e| e.to_string())?;
    let mut mz = [0u8; 2];
    if f.read(&mut mz).unwrap_or(0) < 2 || mz != *b"MZ" {
        return Err("Распакованный ffmpeg.exe не является корректным файлом Windows.".to_string());
    }
    drop(f);

    let mut child = Command::new(exe_path)
        .arg("-version")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| format!("Не удалось запустить ffmpeg.exe для проверки: {e}"))?;

    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                if status.success() {
                    return Ok(());
                }
                return Err(format!(
                    "Проверка ffmpeg.exe -version завершилась с кодом {:?}.",
                    status.code()
                ));
            }
            Ok(None) if Instant::now() < deadline => {
                thread::sleep(Duration::from_millis(30));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("Превышено время ожидания проверки ffmpeg.exe.".to_string());
            }
        }
    }
}

// ============================================================
// Pure-Rust streaming ZIP extractor (STORE + DEFLATE + ZIP64)
// ============================================================

const EOCD_SIG: u32 = 0x0605_4B50;
const CD_SIG: u32 = 0x0201_4B50;
const LFH_SIG: u32 = 0x0403_4B50;

struct ZipEntry {
    name: String,
    method: u16,
    crc32: u32,
    compressed_size: u64,
    uncompressed_size: u64,
    local_header_offset: u64,
}

fn read_u16_le(b: &[u8]) -> u16 {
    u16::from_le_bytes([b[0], b[1]])
}

fn read_u32_le(b: &[u8]) -> u32 {
    u32::from_le_bytes([b[0], b[1], b[2], b[3]])
}

fn read_u64_le(b: &[u8]) -> u64 {
    u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]])
}

fn normalize_zip_entry_name(raw: &str) -> Option<String> {
    let norm = raw.replace('\\', "/");
    if norm.starts_with('/') || norm.contains(':') {
        return None;
    }
    for seg in norm.split('/') {
        if seg == ".." {
            return None;
        }
    }
    Some(norm.to_ascii_lowercase())
}

fn locate_eocd(file: &mut File, file_len: u64) -> Result<(u64, u64, u16), String> {
    let tail_len = file_len.min(65_557) as usize;
    if tail_len < 22 {
        return Err("ZIP-архив повреждён (слишком малый размер).".to_string());
    }
    let start_pos = file_len - tail_len as u64;
    file.seek(SeekFrom::Start(start_pos))
        .map_err(|e| e.to_string())?;
    let mut tail = vec![0u8; tail_len];
    file.read_exact(&mut tail).map_err(|e| e.to_string())?;

    for i in (0..=(tail.len() - 22)).rev() {
        if read_u32_le(&tail[i..i + 4]) == EOCD_SIG {
            let comment_len = read_u16_le(&tail[i + 20..i + 22]) as usize;
            if i + 22 + comment_len == tail.len() {
                let total_entries = read_u16_le(&tail[i + 10..i + 12]);
                let cd_size = read_u32_le(&tail[i + 12..i + 16]) as u64;
                let cd_offset = read_u32_le(&tail[i + 16..i + 20]) as u64;
                return Ok((cd_offset, cd_size, total_entries));
            }
        }
    }
    Err("Не найден заголовок каталога в ZIP-архиве FFmpeg.".to_string())
}

fn parse_zip64_extra(
    extra: &[u8],
    mut uncomp: u64,
    mut comp: u64,
    mut lfh_off: u64,
) -> (u64, u64, u64) {
    let need_uncomp = uncomp == u32::MAX as u64;
    let need_comp = comp == u32::MAX as u64;
    let need_off = lfh_off == u32::MAX as u64;
    if !need_uncomp && !need_comp && !need_off {
        return (uncomp, comp, lfh_off);
    }

    let mut pos = 0usize;
    while pos + 4 <= extra.len() {
        let header_id = read_u16_le(&extra[pos..pos + 2]);
        let data_size = read_u16_le(&extra[pos + 2..pos + 4]) as usize;
        pos += 4;
        if pos + data_size > extra.len() {
            break;
        }
        if header_id == 0x0001 {
            let field = &extra[pos..pos + data_size];
            let mut fpos = 0usize;
            if need_uncomp && fpos + 8 <= field.len() {
                uncomp = read_u64_le(&field[fpos..fpos + 8]);
                fpos += 8;
            }
            if need_comp && fpos + 8 <= field.len() {
                comp = read_u64_le(&field[fpos..fpos + 8]);
                fpos += 8;
            }
            if need_off && fpos + 8 <= field.len() {
                lfh_off = read_u64_le(&field[fpos..fpos + 8]);
            }
            break;
        }
        pos += data_size;
    }
    (uncomp, comp, lfh_off)
}

/// Extracts ONLY `ffmpeg.exe` from a ZIP archive into `dest_part`, verifying CRC32 and exact size.
pub fn extract_ffmpeg_from_zip<F>(
    zip_path: &Path,
    dest_part: &Path,
    cancel: &AtomicBool,
    on_progress: &mut F,
) -> Result<(), String>
where
    F: FnMut(f32),
{
    let mut file = File::open(zip_path).map_err(|e| format!("Ошибка открытия архива: {e}"))?;
    let file_len = file.metadata().map_err(|e| e.to_string())?.len();
    let (cd_offset, cd_size, total_entries) = locate_eocd(&mut file, file_len)?;

    file.seek(SeekFrom::Start(cd_offset))
        .map_err(|e| e.to_string())?;
    let cd_bytes_to_read = cd_size.min(file_len.saturating_sub(cd_offset));
    if cd_bytes_to_read > 16 * 1024 * 1024 {
        return Err("Каталог ZIP-архива превышает допустимый размер.".to_string());
    }
    let mut cd_buf = vec![0u8; cd_bytes_to_read as usize];
    file.read_exact(&mut cd_buf).map_err(|e| e.to_string())?;

    let mut preferred_entry: Option<ZipEntry> = None;
    let mut fallback_entry: Option<ZipEntry> = None;

    let mut pos = 0usize;
    let mut count = 0u32;
    while pos + 46 <= cd_buf.len() && (total_entries == u16::MAX || count < total_entries as u32) {
        if read_u32_le(&cd_buf[pos..pos + 4]) != CD_SIG {
            break;
        }
        let method = read_u16_le(&cd_buf[pos + 10..pos + 12]);
        let crc32 = read_u32_le(&cd_buf[pos + 16..pos + 20]);
        let raw_comp = read_u32_le(&cd_buf[pos + 20..pos + 24]) as u64;
        let raw_uncomp = read_u32_le(&cd_buf[pos + 24..pos + 28]) as u64;
        let name_len = read_u16_le(&cd_buf[pos + 28..pos + 30]) as usize;
        let extra_len = read_u16_le(&cd_buf[pos + 30..pos + 32]) as usize;
        let comment_len = read_u16_le(&cd_buf[pos + 32..pos + 34]) as usize;
        let raw_lfh_off = read_u32_le(&cd_buf[pos + 42..pos + 46]) as u64;

        let entry_end = pos + 46 + name_len + extra_len + comment_len;
        if entry_end > cd_buf.len() {
            return Err("Повреждённая запись в каталоге ZIP-архива.".to_string());
        }

        let name_slice = &cd_buf[pos + 46..pos + 46 + name_len];
        let extra_slice = &cd_buf[pos + 46 + name_len..pos + 46 + name_len + extra_len];
        let raw_name = String::from_utf8_lossy(name_slice);

        if let Some(norm) = normalize_zip_entry_name(&raw_name) {
            let is_bin_ffmpeg = norm == "bin/ffmpeg.exe" || norm.ends_with("/bin/ffmpeg.exe");
            let is_any_ffmpeg = norm == "ffmpeg.exe" || norm.ends_with("/ffmpeg.exe");
            if is_bin_ffmpeg || is_any_ffmpeg {
                let (uncompressed_size, compressed_size, local_header_offset) =
                    parse_zip64_extra(extra_slice, raw_uncomp, raw_comp, raw_lfh_off);
                let entry = ZipEntry {
                    name: raw_name.into_owned(),
                    method,
                    crc32,
                    compressed_size,
                    uncompressed_size,
                    local_header_offset,
                };
                if is_bin_ffmpeg && preferred_entry.is_none() {
                    preferred_entry = Some(entry);
                } else if fallback_entry.is_none() {
                    fallback_entry = Some(entry);
                }
            }
        }

        pos = entry_end;
        count += 1;
    }

    let entry = preferred_entry
        .or(fallback_entry)
        .ok_or_else(|| "В скачанном архиве не найден файл ffmpeg.exe.".to_string())?;

    if entry.uncompressed_size > MAX_ARCHIVE_BYTES {
        return Err("Размер ffmpeg.exe в архиве превышает допустимый предел.".to_string());
    }

    file.seek(SeekFrom::Start(entry.local_header_offset))
        .map_err(|e| e.to_string())?;
    let mut lfh = [0u8; 30];
    file.read_exact(&mut lfh)
        .map_err(|e| format!("Ошибка чтения локального заголовка ZIP: {e}"))?;
    if read_u32_le(&lfh[0..4]) != LFH_SIG {
        return Err("Повреждённый локальный заголовок ZIP для ffmpeg.exe.".to_string());
    }
    let local_name_len = read_u16_le(&lfh[26..28]) as i64;
    let local_extra_len = read_u16_le(&lfh[28..30]) as i64;
    file.seek(SeekFrom::Current(local_name_len + local_extra_len))
        .map_err(|e| e.to_string())?;

    let limited = (&mut file).take(entry.compressed_size);
    let mut out = BufWriter::new(
        File::create(dest_part)
            .map_err(|e| format!("Не удалось создать {}: {e}", dest_part.display()))?,
    );

    let mut hasher = crc32fast::Hasher::new();
    let mut written = 0u64;
    let mut buf = [0u8; 65536];
    let mut last_report = Instant::now();

    let copy_res = match entry.method {
        0 => copy_stream(
            limited,
            &mut out,
            &mut hasher,
            &mut written,
            entry.uncompressed_size,
            &mut buf,
            cancel,
            &mut last_report,
            on_progress,
        ),
        8 => {
            let decoder = DeflateDecoder::new(limited);
            copy_stream(
                decoder,
                &mut out,
                &mut hasher,
                &mut written,
                entry.uncompressed_size,
                &mut buf,
                cancel,
                &mut last_report,
                on_progress,
            )
        }
        other => Err(format!(
            "Неподдерживаемый метод сжатия ZIP ({other}) для {}.",
            entry.name
        )),
    };
    copy_res?;

    out.flush().map_err(|e| e.to_string())?;
    drop(out);

    if written != entry.uncompressed_size {
        return Err("Размер распакованного ffmpeg.exe не совпадает с архивом.".to_string());
    }
    let actual_crc = hasher.finalize();
    if actual_crc != entry.crc32 {
        return Err("Контрольная сумма CRC32 ffmpeg.exe не совпадает (архив повреждён).".to_string());
    }
    on_progress(1.0);
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn copy_stream<R: Read, W: Write, F: FnMut(f32)>(
    mut reader: R,
    writer: &mut W,
    hasher: &mut crc32fast::Hasher,
    written: &mut u64,
    expected_total: u64,
    buf: &mut [u8],
    cancel: &AtomicBool,
    last_report: &mut Instant,
    on_progress: &mut F,
) -> Result<(), String> {
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err("Загрузка отменена.".to_string());
        }
        let n = reader
            .read(buf)
            .map_err(|e| format!("Ошибка распаковки ffmpeg.exe: {e}"))?;
        if n == 0 {
            break;
        }
        let next = *written + n as u64;
        if next > MAX_ARCHIVE_BYTES {
            return Err("Распакованный файл превышает допустимый предел.".to_string());
        }
        hasher.update(&buf[..n]);
        writer
            .write_all(&buf[..n])
            .map_err(|e| format!("Ошибка записи ffmpeg.exe: {e}"))?;
        *written = next;

        if expected_total > 0 && last_report.elapsed() >= Duration::from_millis(80) {
            on_progress((*written as f32 / expected_total as f32).clamp(0.0, 1.0));
            *last_report = Instant::now();
        }
    }
    Ok(())
}

// ============================================================
// WinHTTP streaming client (with trusted redirect validation)
// ============================================================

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
    if !is_trusted_ffmpeg_url(url) {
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
            .map_err(|_| "Некорректный URL загрузки FFmpeg.".to_string())?;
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
    accept_header: &str,
) -> Result<(WinHttpHandle, WinHttpHandle, u32, u64), String> {
    let mut current_url = initial_url.to_string();
    let get_verb = to_wide_null("GET");
    let headers = to_wide_null(accept_header);

    for _hop in 0..MAX_REDIRECT_HOPS {
        let parsed = crack_https_url(&current_url)?;
        let host_w = to_wide_null(&parsed.host);
        let path_w = to_wide_null(&parsed.path_and_query);

        let conn_raw = unsafe { WinHttpConnect(session, PCWSTR(host_w.as_ptr()), parsed.port, 0) };
        if conn_raw.is_null() {
            return Err("Нет подключения к серверу загрузки FFmpeg.".to_string());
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
            let _ = WinHttpSetTimeouts(req.0, 15_000, 15_000, 30_000, 45_000);
            let disable = WINHTTP_DISABLE_REDIRECTS;
            let _ = WinHttpSetOption(
                Some(req.0),
                WINHTTP_OPTION_DISABLE_FEATURE,
                Some(&disable.to_ne_bytes()),
            );

            WinHttpSendRequest(req.0, Some(&headers[..headers.len() - 1]), None, 0, 0, 0)
                .map_err(|_| "Не удалось отправить запрос (проверьте интернет).".to_string())?;

            WinHttpReceiveResponse(req.0, std::ptr::null_mut())
                .map_err(|_| "Превышено время ожидания ответа сервера.".to_string())?;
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
                let raw_next = String::from_utf16_lossy(&loc_buf[..(loc_bytes as usize) / 2])
                    .trim_end_matches('\0')
                    .trim()
                    .to_string();
                let next = if raw_next.starts_with('/') {
                    format!("https://{}{raw_next}", parsed.host)
                } else {
                    raw_next
                };
                if is_trusted_ffmpeg_url(&next) {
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

    Err("Слишком много перенаправлений при загрузке FFmpeg.".to_string())
}

fn open_session() -> Result<WinHttpHandle, String> {
    let ua = to_wide_null(&format!("SeShotRec/{APP_VERSION}"));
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
    Ok(WinHttpHandle(session_raw))
}

fn winhttp_get_bytes(url: &str, max_bytes: usize) -> Result<(u32, Vec<u8>), String> {
    let session = open_session()?;
    let (_conn, req, status, _) =
        open_trusted_request(session.0, url, "Accept: application/vnd.github+json\r\n")?;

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

fn winhttp_download_binary<F>(
    url: &str,
    dest_path: &Path,
    format: DownloadedFormat,
    cancel: &AtomicBool,
    on_progress: &mut F,
) -> Result<(), String>
where
    F: FnMut(FfmpegProgress),
{
    let (min_bytes, max_bytes, expected_magic, bad_magic_err) = match format {
        DownloadedFormat::Zst => (
            MIN_ZST_BYTES,
            MAX_ZST_BYTES,
            ZSTD_MAGIC,
            "Сервер вернул не архив zstd.",
        ),
        DownloadedFormat::Zip => (
            MIN_ARCHIVE_BYTES,
            MAX_ARCHIVE_BYTES,
            *b"PK\x03\x04",
            "Сервер вернул не ZIP-архив.",
        ),
    };

    let session = open_session()?;
    let (_conn, req, status, content_len) =
        open_trusted_request(session.0, url, "Accept: */*\r\n")?;
    if !(200..300).contains(&status) {
        return Err(format!("Сервер вернул код HTTP {status}."));
    }

    if content_len > max_bytes {
        return Err("Размер архива FFmpeg превышает допустимый предел.".to_string());
    }

    let mut file = BufWriter::new(File::create(dest_path).map_err(|e| e.to_string())?);
    let mut buf = [0u8; 65536];
    let mut downloaded = 0u64;
    let mut header_checked = false;
    let mut header_buf = [0u8; 4];
    let mut header_len = 0usize;
    let mut last_report = Instant::now();
    let mut last_reported_bytes = 0u64;

    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err("Загрузка отменена.".to_string());
        }
        let mut avail = 0u32;
        unsafe {
            WinHttpQueryDataAvailable(req.0, &mut avail)
                .map_err(|_| "Ошибка сети при загрузке архива.".to_string())?;
        }
        if avail == 0 {
            break;
        }
        let to_read = (avail as usize).min(buf.len()) as u32;
        let mut read = 0u32;
        unsafe {
            WinHttpReadData(req.0, buf.as_mut_ptr() as *mut c_void, to_read, &mut read)
                .map_err(|_| "Ошибка чтения данных при загрузке архива.".to_string())?;
        }
        if read == 0 {
            break;
        }

        let chunk = &buf[..read as usize];
        if !header_checked {
            let need = (4 - header_len).min(chunk.len());
            header_buf[header_len..header_len + need].copy_from_slice(&chunk[..need]);
            header_len += need;
            if header_len == 4 {
                if header_buf != expected_magic {
                    return Err(bad_magic_err.to_string());
                }
                header_checked = true;
            }
        }

        downloaded += read as u64;
        if downloaded > max_bytes {
            return Err("Размер архива FFmpeg превышает допустимый предел.".to_string());
        }
        file.write_all(chunk).map_err(|e| e.to_string())?;

        if last_report.elapsed() >= Duration::from_millis(80)
            || downloaded.saturating_sub(last_reported_bytes) >= 128 * 1024
        {
            let total_opt = if content_len > 0 {
                Some(content_len)
            } else {
                None
            };
            let dl_mb = downloaded as f64 / (1024.0 * 1024.0);
            let (pct, status_txt) = match total_opt {
                Some(total) => {
                    let tot_mb = total as f64 / (1024.0 * 1024.0);
                    let p = ((downloaded as f64 / total as f64) * 82.0).round() as u32 + 2;
                    (
                        p.min(84),
                        format!("Скачивание FFmpeg… {dl_mb:.1} / {tot_mb:.1} МБ"),
                    )
                }
                None => (40, format!("Скачивание FFmpeg… {dl_mb:.1} МБ")),
            };
            on_progress(FfmpegProgress {
                percent: pct,
                downloaded_bytes: downloaded,
                total_bytes: total_opt,
                status: status_txt,
            });
            last_report = Instant::now();
            last_reported_bytes = downloaded;
        }
    }

    file.flush().map_err(|e| e.to_string())?;
    drop(file);

    if downloaded < min_bytes {
        return Err("Архив FFmpeg загружен не полностью.".to_string());
    }
    if content_len > 0 && downloaded != content_len {
        return Err("Загруженный архив FFmpeg повреждён (неполная передача).".to_string());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::write::DeflateEncoder;
    use flate2::Compression;

    fn build_test_zip(entries: &[(&str, &[u8], u16, bool)]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut cd = Vec::new();

        for &(name, data, method, corrupt_crc) in entries {
            let lfh_offset = out.len() as u32;
            let mut hasher = crc32fast::Hasher::new();
            hasher.update(data);
            let mut crc = hasher.finalize();
            if corrupt_crc {
                crc ^= 0xDEAD_BEEF;
            }

            let compressed = if method == 8 {
                let mut enc = DeflateEncoder::new(Vec::new(), Compression::default());
                enc.write_all(data).unwrap();
                enc.finish().unwrap()
            } else {
                data.to_vec()
            };

            let name_bytes = name.as_bytes();
            // Local file header
            out.extend_from_slice(&LFH_SIG.to_le_bytes());
            out.extend_from_slice(&20u16.to_le_bytes()); // version needed
            out.extend_from_slice(&0u16.to_le_bytes()); // flags
            out.extend_from_slice(&method.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes()); // mod time
            out.extend_from_slice(&0u16.to_le_bytes()); // mod date
            out.extend_from_slice(&crc.to_le_bytes());
            out.extend_from_slice(&(compressed.len() as u32).to_le_bytes());
            out.extend_from_slice(&(data.len() as u32).to_le_bytes());
            out.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes()); // extra len
            out.extend_from_slice(name_bytes);
            out.extend_from_slice(&compressed);

            // Central directory header
            cd.extend_from_slice(&CD_SIG.to_le_bytes());
            cd.extend_from_slice(&20u16.to_le_bytes()); // version made by
            cd.extend_from_slice(&20u16.to_le_bytes()); // version needed
            cd.extend_from_slice(&0u16.to_le_bytes()); // flags
            cd.extend_from_slice(&method.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes()); // time
            cd.extend_from_slice(&0u16.to_le_bytes()); // date
            cd.extend_from_slice(&crc.to_le_bytes());
            cd.extend_from_slice(&(compressed.len() as u32).to_le_bytes());
            cd.extend_from_slice(&(data.len() as u32).to_le_bytes());
            cd.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes()); // extra len
            cd.extend_from_slice(&0u16.to_le_bytes()); // comment len
            cd.extend_from_slice(&0u16.to_le_bytes()); // disk start
            cd.extend_from_slice(&0u16.to_le_bytes()); // internal attrs
            cd.extend_from_slice(&0u32.to_le_bytes()); // external attrs
            cd.extend_from_slice(&lfh_offset.to_le_bytes());
            cd.extend_from_slice(name_bytes);
        }

        let cd_offset = out.len() as u32;
        let cd_size = cd.len() as u32;
        out.extend_from_slice(&cd);

        // EOCD
        let count = entries.len() as u16;
        out.extend_from_slice(&EOCD_SIG.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&cd_size.to_le_bytes());
        out.extend_from_slice(&cd_offset.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    #[test]
    fn trusted_ffmpeg_hosts_allow_mirrors_and_reject_untrusted() {
        assert!(is_trusted_ffmpeg_url(GYAN_PRIMARY_URL));
        assert!(is_trusted_ffmpeg_url(GYAN_GITHUB_API_URL));
        assert!(is_trusted_ffmpeg_url(BTBN_FALLBACK_URL));
        assert!(is_trusted_ffmpeg_url(
            "https://release-assets.githubusercontent.com/some/path.zip"
        ));
        assert!(is_trusted_ffmpeg_url(
            "https://www.gyan.dev:443/ffmpeg/builds/packages/ffmpeg.zip"
        ));
        assert!(!is_trusted_ffmpeg_url("http://www.gyan.dev/ffmpeg/builds/ffmpeg.zip"));
        assert!(!is_trusted_ffmpeg_url("https://evil.example.com/ffmpeg.zip"));
        assert!(!is_trusted_ffmpeg_url("https://www.gyan.dev@evil.com/ffmpeg.zip"));
        assert!(!is_trusted_ffmpeg_url("https://www.gyan.dev:8443/ffmpeg.zip"));
        assert!(!is_trusted_ffmpeg_url("https://gyan.dev\\evil.com/ffmpeg.zip"));
    }

    #[test]
    fn parse_gyan_github_release_picks_essentials_zip() {
        let json = r#"{
            "draft": false,
            "prerelease": false,
            "assets": [
                {
                    "name": "ffmpeg-9.1-full_build-shared.zip",
                    "browser_download_url": "https://github.com/GyanD/codexffmpeg/releases/download/9.1/ffmpeg-9.1-full_build-shared.zip"
                },
                {
                    "name": "ffmpeg-9.1-essentials_build.zip",
                    "browser_download_url": "https://github.com/GyanD/codexffmpeg/releases/download/9.1/ffmpeg-9.1-essentials_build.zip"
                }
            ]
        }"#;
        assert_eq!(
            parse_gyan_release_zip_url(json).as_deref(),
            Some("https://github.com/GyanD/codexffmpeg/releases/download/9.1/ffmpeg-9.1-essentials_build.zip")
        );

        let untrusted = r#"{
            "draft": false,
            "prerelease": false,
            "assets": [
                {
                    "name": "ffmpeg-9.1-essentials_build.zip",
                    "browser_download_url": "https://evil.example.com/ffmpeg-9.1-essentials_build.zip"
                }
            ]
        }"#;
        assert!(parse_gyan_release_zip_url(untrusted).is_none());
    }

    #[test]
    fn extract_ffmpeg_from_zip_handles_store_deflate_and_bad_crc() {
        let tmp = std::env::temp_dir().join(format!(
            "ssr_zip_test_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();
        let cancel = AtomicBool::new(false);

        let payload = b"MZ-fake-ffmpeg-payload-1234567890-repeated-data-repeated-data".repeat(128);
        let probe = b"ffprobe-should-be-skipped";

        // 1. DEFLATE + skip ffprobe.exe
        let zip_deflate = build_test_zip(&[
            ("ffmpeg-9.1-essentials_build/bin/ffprobe.exe", probe, 8, false),
            ("ffmpeg-9.1-essentials_build/bin/ffmpeg.exe", &payload, 8, false),
        ]);
        let z1 = tmp.join("deflate.zip");
        let o1 = tmp.join("out_deflate.exe");
        fs::write(&z1, &zip_deflate).unwrap();
        extract_ffmpeg_from_zip(&z1, &o1, &cancel, &mut |_| {}).unwrap();
        assert_eq!(fs::read(&o1).unwrap(), payload);

        // 2. STORE
        let zip_store = build_test_zip(&[
            ("ffmpeg-9.1/bin/ffmpeg.exe", &payload, 0, false),
        ]);
        let z2 = tmp.join("store.zip");
        let o2 = tmp.join("out_store.exe");
        fs::write(&z2, &zip_store).unwrap();
        extract_ffmpeg_from_zip(&z2, &o2, &cancel, &mut |_| {}).unwrap();
        assert_eq!(fs::read(&o2).unwrap(), payload);

        // 3. Corrupted CRC32 rejected
        let zip_bad = build_test_zip(&[
            ("ffmpeg-9.1/bin/ffmpeg.exe", &payload, 8, true),
        ]);
        let z3 = tmp.join("bad_crc.zip");
        let o3 = tmp.join("out_bad.exe");
        fs::write(&z3, &zip_bad).unwrap();
        assert!(extract_ffmpeg_from_zip(&z3, &o3, &cancel, &mut |_| {}).is_err());

        // 4. Path traversal entry ignored
        let zip_trav = build_test_zip(&[
            ("../bin/ffmpeg.exe", &payload, 0, false),
        ]);
        let z4 = tmp.join("trav.zip");
        let o4 = tmp.join("out_trav.exe");
        fs::write(&z4, &zip_trav).unwrap();
        assert!(extract_ffmpeg_from_zip(&z4, &o4, &cancel, &mut |_| {}).is_err());

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn decompress_zst_roundtrip_and_rejects_corrupt_magic() {
        let tmp = std::env::temp_dir().join(format!("ssr_zst_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();
        let cancel = AtomicBool::new(false);

        let payload = b"MZ-mini-ffmpeg-zstd-payload-0123456789".repeat(256);
        let compressed = zstd::encode_all(std::io::Cursor::new(&payload), 3).unwrap();
        let zst_path = tmp.join("ok.zst");
        let out_path = tmp.join("out.exe");
        fs::write(&zst_path, &compressed).unwrap();

        decompress_zst_file_to_part(&zst_path, &out_path, &cancel).unwrap();
        assert_eq!(fs::read(&out_path).unwrap(), payload);

        let bad_path = tmp.join("bad.zst");
        let bad_out = tmp.join("bad.exe");
        fs::write(&bad_path, b"not-a-zstd-file").unwrap();
        assert!(decompress_zst_file_to_part(&bad_path, &bad_out, &cancel).is_err());

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    #[ignore = "Downloads mini FFmpeg (~3-4 MB) from GitHub ffmpeg-runtime release"]
    fn live_download_and_extract_ffmpeg() {
        let tmp = std::env::temp_dir().join(format!("ssr_live_ffmpeg_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();
        let cancel = AtomicBool::new(false);
        let exe = install_ffmpeg(&tmp, &cancel, |p| {
            println!("{}% - {}", p.percent, p.status);
        })
        .expect("live install_ffmpeg failed");
        assert!(exe.is_file());
        assert!(!temp_ffmpeg_dir().join("download.part").exists());
        let status = Command::new(&exe)
            .arg("-version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap();
        assert!(status.success());
        let _ = fs::remove_dir_all(&tmp);
    }
}
