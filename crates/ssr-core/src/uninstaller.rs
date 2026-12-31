use crate::paths::{
    default_install_folder, desktop_dir, roaming_app_data_dir, start_menu_programs_dir,
};
use crate::settings::{to_wide_null, APP_REGISTRY_NAME, RUN_REGISTRY_PATH};
use std::collections::HashSet;
use std::fs;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use windows::core::PCWSTR;
use windows::Win32::System::Registry::{
    RegCloseKey, RegDeleteTreeW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, HKEY,
    HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_VALUE_TYPE,
};

pub const UNINSTALL_REGISTRY_PATH: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Uninstall\SeShotRec";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub fn get_registered_install_location() -> Option<PathBuf> {
    unsafe {
        let mut hkey = HKEY::default();
        let subkey = to_wide_null(UNINSTALL_REGISTRY_PATH);
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            0,
            KEY_READ,
            &mut hkey,
        )
        .is_err()
        {
            return None;
        }
        let name = to_wide_null("InstallLocation");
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
            return None;
        }
        let slice = std::slice::from_raw_parts(buf.as_ptr() as *const u16, (size as usize) / 2);
        let text = String::from_utf16_lossy(slice)
            .trim_end_matches('\0')
            .trim()
            .to_string();
        if text.is_empty() {
            None
        } else {
            Some(PathBuf::from(text))
        }
    }
}

pub fn is_safe_install_directory(dir: &Path) -> bool {
    let raw = dir.to_string_lossy();
    let trimmed = raw.trim().trim_end_matches(['\\', '/']);
    if trimmed.len() <= 3 {
        return false; // Never drive root like C:\
    }

    let lower = trimmed.to_ascii_lowercase();
    if lower.contains(r"\bin\release")
        || lower.contains(r"\bin\debug")
        || lower.contains(r"\target\release")
        || lower.contains(r"\target\debug")
    {
        return false;
    }

    let path = Path::new(trimmed);
    if path.exists() {
        // Never delete a source repository directory (C# or Rust)
        if path.join("Cargo.toml").exists() || path.join(".git").exists() {
            return false;
        }
        if let Ok(entries) = fs::read_dir(path) {
            for entry in entries.flatten() {
                if let Some(ext) = entry.path().extension() {
                    let e = ext.to_string_lossy().to_ascii_lowercase();
                    if e == "csproj" || e == "sln" {
                        return false;
                    }
                }
            }
        }
    }

    path.file_name()
        .map(|n| n.to_string_lossy().eq_ignore_ascii_case("SeShotRec"))
        .unwrap_or(false)
}

pub fn perform_uninstall(remove_user_settings: bool) {
    let registered_dir = get_registered_install_location();

    // 1. Remove Windows Autostart entry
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
        .is_ok()
        {
            let name = to_wide_null(APP_REGISTRY_NAME);
            let _ = RegDeleteValueW(hkey, PCWSTR(name.as_ptr()));
            let _ = RegCloseKey(hkey);
        }

        // 2. Remove Installed Apps registry key
        let uninst = to_wide_null(UNINSTALL_REGISTRY_PATH);
        let _ = RegDeleteTreeW(HKEY_CURRENT_USER, PCWSTR(uninst.as_ptr()));
    }

    // 3. Remove Desktop shortcut
    let _ = fs::remove_file(desktop_dir().join("SeShotRec.lnk"));

    // 4. Remove Start Menu shortcut folder
    let _ = fs::remove_dir_all(start_menu_programs_dir().join("SeShotRec"));

    // 5. Clean orphaned temp folders
    if let Ok(entries) = fs::read_dir(std::env::temp_dir()) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                if let Some(name) = p.file_name().map(|n| n.to_string_lossy()) {
                    if name.starts_with("SeShotRec_") {
                        let _ = fs::remove_dir_all(&p);
                    }
                }
            }
        }
    }

    // 6. Optionally remove %AppData%\SeShotRec
    if remove_user_settings {
        let _ = fs::remove_dir_all(roaming_app_data_dir().join("SeShotRec"));
    }

    // 6b. Remove fallback managed FFmpeg directory (%LocalAppData%\SeShotRec\ffmpeg)
    let fallback_ff = crate::ffmpeg::managed_fallback_ffmpeg_dir();
    if fallback_ff.exists() {
        let _ = fs::remove_dir_all(&fallback_ff);
        if let Some(parent) = fallback_ff.parent() {
            let _ = fs::remove_dir(parent); // succeeds only if empty
        }
    }

    // 7. Clean safe install directories (delayed self-delete if running from inside)
    let current_exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf));

    let mut folders = HashSet::<String>::new();
    let candidates = [
        registered_dir,
        Some(default_install_folder()),
        current_exe_dir.clone(),
    ];
    for cand in candidates.into_iter().flatten() {
        if is_safe_install_directory(&cand) && cand.exists() {
            folders.insert(cand.to_string_lossy().trim_end_matches('\\').to_string());
        }
    }

    let current_norm = current_exe_dir
        .as_ref()
        .map(|p| p.to_string_lossy().trim_end_matches('\\').to_ascii_lowercase());

    for folder in folders {
        let is_self = current_norm
            .as_deref()
            .map(|c| c == folder.to_ascii_lowercase())
            .unwrap_or(false);
        if is_self {
            schedule_delayed_directory_delete(&folder);
        } else {
            let _ = fs::remove_dir_all(&folder);
        }
    }
}

fn schedule_delayed_directory_delete(folder_path: &str) {
    let sys_root = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    let ps_exe = sys_root
        .join("System32")
        .join("WindowsPowerShell")
        .join("v1.0")
        .join("powershell.exe");
    let _ = Command::new(ps_exe)
        .env("SESHOTREC_UNINSTALL_DIR", folder_path)
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-WindowStyle",
            "Hidden",
            "-Command",
            "Start-Sleep -Seconds 2; if ($env:SESHOTREC_UNINSTALL_DIR) { Remove-Item -LiteralPath $env:SESHOTREC_UNINSTALL_DIR -Recurse -Force -ErrorAction SilentlyContinue }",
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .spawn();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_install_dir_blocks_roots_and_dev_repos() {
        let workspace_root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(|p| p.parent())
            .expect("workspace root");
        assert!(!is_safe_install_directory(Path::new(r"C:\")));
        assert!(!is_safe_install_directory(workspace_root)); // has Cargo.toml / .git
        assert!(!is_safe_install_directory(&workspace_root.join(r"target\release\SeShotRec")));
        assert!(!is_safe_install_directory(Path::new(r"C:\Users\test\OtherApp")));
        assert!(is_safe_install_directory(Path::new(
            r"C:\Users\test\AppData\Local\Programs\SeShotRec"
        )));
    }
}
