use std::path::{Path, PathBuf};
use windows::core::GUID;
use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::SystemInformation::{GetLocalTime, GetSystemTimeAsFileTime};
use windows::Win32::System::Time::FileTimeToSystemTime;
use windows::Win32::UI::Shell::{
    FOLDERID_Desktop, FOLDERID_LocalAppData, FOLDERID_Pictures, FOLDERID_Programs,
    FOLDERID_RoamingAppData, FOLDERID_Videos, SHGetKnownFolderPath, KF_FLAG_DEFAULT,
};

fn known_folder(id: &GUID) -> Option<PathBuf> {
    unsafe {
        let pwstr = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let path_str = pwstr.to_string().ok();
        CoTaskMemFree(Some(pwstr.0 as *const _));
        path_str.map(PathBuf::from)
    }
}

pub fn pictures_dir() -> PathBuf {
    known_folder(&FOLDERID_Pictures).unwrap_or_else(|| {
        std::env::var_os("USERPROFILE")
            .map(|p| PathBuf::from(p).join("Pictures"))
            .unwrap_or_else(|| PathBuf::from("."))
    })
}

pub fn videos_dir() -> PathBuf {
    known_folder(&FOLDERID_Videos).unwrap_or_else(|| {
        std::env::var_os("USERPROFILE")
            .map(|p| PathBuf::from(p).join("Videos"))
            .unwrap_or_else(|| PathBuf::from("."))
    })
}

pub fn roaming_app_data_dir() -> PathBuf {
    known_folder(&FOLDERID_RoamingAppData).unwrap_or_else(|| {
        std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."))
    })
}

pub fn local_app_data_dir() -> PathBuf {
    known_folder(&FOLDERID_LocalAppData).unwrap_or_else(|| {
        std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."))
    })
}

pub fn desktop_dir() -> PathBuf {
    known_folder(&FOLDERID_Desktop).unwrap_or_else(|| {
        std::env::var_os("USERPROFILE")
            .map(|p| PathBuf::from(p).join("Desktop"))
            .unwrap_or_else(|| PathBuf::from("."))
    })
}

pub fn start_menu_programs_dir() -> PathBuf {
    known_folder(&FOLDERID_Programs).unwrap_or_else(|| {
        roaming_app_data_dir()
            .join("Microsoft")
            .join("Windows")
            .join("Start Menu")
            .join("Programs")
    })
}

pub fn default_screenshots_folder() -> String {
    pictures_dir().join("SeShotRec").to_string_lossy().into_owned()
}

pub fn default_videos_folder() -> String {
    videos_dir().join("SeShotRec").to_string_lossy().into_owned()
}

pub fn default_install_folder() -> PathBuf {
    local_app_data_dir().join("Programs").join("SeShotRec")
}

pub fn local_timestamp_filename() -> String {
    let st: SYSTEMTIME = unsafe { GetLocalTime() };
    format!(
        "{:04}-{:02}-{:02}_{:02}-{:02}-{:02}",
        st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute, st.wSecond
    )
}

/// Returns current UTC Unix timestamp in seconds.
pub fn utc_now_secs() -> i64 {
    let ft: FILETIME = unsafe { GetSystemTimeAsFileTime() };
    let ticks = ((ft.dwHighDateTime as u64) << 32) | (ft.dwLowDateTime as u64);
    // Windows FILETIME epoch: 1601-01-01; Unix epoch: 1970-01-01 (11644473600 seconds later)
    const EPOCH_DIFF_SECS: u64 = 11_644_473_600;
    let total_secs = ticks / 10_000_000;
    total_secs.saturating_sub(EPOCH_DIFF_SECS) as i64
}

/// Formats a UTC Unix timestamp as ISO-8601 (`YYYY-MM-DDTHH:MM:SSZ`), compatible with C# DateTime.
pub fn format_iso8601_utc(unix_secs: i64) -> String {
    const EPOCH_DIFF_SECS: u64 = 11_644_473_600;
    let total_secs = (unix_secs.max(0) as u64).saturating_add(EPOCH_DIFF_SECS);
    let ticks = total_secs.saturating_mul(10_000_000);
    let ft = FILETIME {
        dwLowDateTime: (ticks & 0xFFFF_FFFF) as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let mut st = SYSTEMTIME::default();
    if unsafe { FileTimeToSystemTime(&ft, &mut st) }.is_ok() {
        format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
            st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute, st.wSecond
        )
    } else {
        "1970-01-01T00:00:00Z".to_string()
    }
}

/// Parses an ISO-8601 UTC timestamp (`YYYY-MM-DDTHH:MM:SS[.fff...]Z`) into Unix seconds.
pub fn parse_iso8601_utc(s: &str) -> Option<i64> {
    let s = s.trim().strip_suffix('Z').unwrap_or(s.trim());
    let (date_part, time_part) = s.split_once('T')?;
    let mut d = date_part.split('-');
    let year: i64 = d.next()?.parse().ok()?;
    let month: i64 = d.next()?.parse().ok()?;
    let day: i64 = d.next()?.parse().ok()?;

    let time_clean = time_part.split('.').next()?;
    let mut t = time_clean.split(':');
    let hour: i64 = t.next()?.parse().ok()?;
    let min: i64 = t.next()?.parse().ok()?;
    let sec: i64 = t.next()?.parse().ok()?;

    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || !(0..=23).contains(&hour)
        || !(0..=59).contains(&min)
        || !(0..=59).contains(&sec)
    {
        return None;
    }

    // Howard Hinnant's civil-from-days inverse algorithm (exact for all proleptic Gregorian dates)
    let y = year - if month <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let doy = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(days * 86_400 + hour * 3600 + min * 60 + sec)
}

pub fn ensure_unique_path(path: PathBuf) -> PathBuf {
    if !path.exists() {
        return path;
    }
    let dir = path.parent().unwrap_or_else(|| Path::new(""));
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let ext = path
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();

    for i in 1..1000 {
        let candidate = dir.join(format!("{stem}_{i}{ext}"));
        if !candidate.exists() {
            return candidate;
        }
    }
    dir.join(format!("{stem}_{}{ext}", utc_now_secs()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iso8601_roundtrip_and_csharp_fractional_format() {
        let parsed = parse_iso8601_utc("2026-12-29T17:30:45.1234567Z").unwrap();
        assert_eq!(format_iso8601_utc(parsed), "2026-12-29T17:30:45Z");
        assert_eq!(parse_iso8601_utc("1970-01-01T00:00:00Z"), Some(0));
    }
}
