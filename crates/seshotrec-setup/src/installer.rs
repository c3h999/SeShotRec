use ssr_core::paths::{
    default_install_folder, desktop_dir, local_app_data_dir, start_menu_programs_dir,
};
use ssr_core::settings::{
    apply_autostart_for_exe, is_autostart_enabled_in_registry, sync_autostart_into_user_settings,
    to_wide_null,
};
use ssr_core::uninstaller::{get_registered_install_location, UNINSTALL_REGISTRY_PATH};
use ssr_core::APP_VERSION;
use std::fs::{self, File};
use std::io::{BufReader, BufWriter};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use windows::core::{Interface, PCWSTR};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, IPersistFile, CLSCTX_INPROC_SERVER,
    COINIT_APARTMENTTHREADED,
};
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_WRITE, REG_DWORD,
    REG_OPTION_NON_VOLATILE, REG_SZ,
};
use windows::Win32::UI::Shell::{IShellLinkW, ShellExecuteW, ShellLink};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[cfg(has_embedded_payload)]
const EMBEDDED_PAYLOAD_ZST: &[u8] = include_bytes!("../payload/SeShotRec.exe.zst");

#[derive(Debug, Clone)]
pub struct InstallOptions {
    pub install_dir: PathBuf,
    pub create_desktop_shortcut: bool,
    pub create_start_menu_shortcut: bool,
    pub enable_autostart: bool,
    pub install_ffmpeg_if_missing: bool,
}

impl Default for InstallOptions {
    fn default() -> Self {
        let remembered_dir = get_registered_install_location()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(default_install_folder);
        Self {
            install_dir: remembered_dir,
            create_desktop_shortcut: true,
            create_start_menu_shortcut: true,
            enable_autostart: is_autostart_enabled_in_registry(),
            install_ffmpeg_if_missing: find_installed_ffmpeg().is_none(),
        }
    }
}

/// Compresses `src_exe` into `dst_zst` using zstd level 19 (called by build-release-v2.ps1).
pub fn pack_payload(src_exe: &Path, dst_zst: &Path) -> Result<(), String> {
    if let Some(parent) = dst_zst.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let input = File::open(src_exe).map_err(|e| format!("open src: {e}"))?;
    let output = File::create(dst_zst).map_err(|e| format!("create zst: {e}"))?;
    let mut reader = BufReader::new(input);
    let mut encoder = zstd::Encoder::new(BufWriter::new(output), 19).map_err(|e| e.to_string())?;
    std::io::copy(&mut reader, &mut encoder).map_err(|e| e.to_string())?;
    encoder.finish().map_err(|e| e.to_string())?;
    Ok(())
}

pub fn find_installed_ffmpeg() -> Option<PathBuf> {
    if let Ok(path_env) = std::env::var("PATH") {
        for dir in path_env.split(';') {
            let d = dir.trim();
            if !d.is_empty() {
                let cand = Path::new(d).join("ffmpeg.exe");
                if cand.is_file() {
                    return Some(cand);
                }
            }
        }
    }

    let local = local_app_data_dir();
    let winget_link = local.join("Microsoft").join("WinGet").join("Links").join("ffmpeg.exe");
    if winget_link.is_file() {
        return Some(winget_link);
    }

    let winget_pkgs = local.join("Microsoft").join("WinGet").join("Packages");
    if let Ok(entries) = fs::read_dir(&winget_pkgs) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                if let Some(name) = p.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()) {
                    if name.contains("ffmpeg") {
                        if let Some(found) = find_file_recursive(&p, "ffmpeg.exe", 4) {
                            return Some(found);
                        }
                    }
                }
            }
        }
    }
    None
}

fn find_file_recursive(dir: &Path, target: &str, depth: usize) -> Option<PathBuf> {
    if depth == 0 {
        return None;
    }
    for entry in fs::read_dir(dir).ok()?.flatten() {
        let p = entry.path();
        if p.is_file() {
            if p.file_name()
                .map(|n| n.to_string_lossy().eq_ignore_ascii_case(target))
                .unwrap_or(false)
            {
                return Some(p);
            }
        } else if p.is_dir() {
            if let Some(found) = find_file_recursive(&p, target, depth - 1) {
                return Some(found);
            }
        }
    }
    None
}

pub fn perform_install<F>(options: &InstallOptions, mut report: F) -> Result<PathBuf, String>
where
    F: FnMut(u32, &str),
{
    let target_dir = options.install_dir.clone();
    fs::create_dir_all(&target_dir)
        .map_err(|e| format!("Не удалось создать папку установки: {e}"))?;

    report(10, "Остановка запущенных копий SeShotRec…");
    stop_running_seshotrec();

    report(35, "Распаковка SeShotRec.exe…");
    let installed_exe = target_dir.join("SeShotRec.exe");
    deploy_payload(&installed_exe)?;

    report(62, "Создание ярлыков…");
    if options.create_desktop_shortcut {
        let lnk = desktop_dir().join("SeShotRec.lnk");
        let _ = create_shortcut(
            &lnk,
            &installed_exe,
            &target_dir,
            "SeShotRec",
        );
    }
    if options.create_start_menu_shortcut {
        let lnk = start_menu_programs_dir().join("SeShotRec").join("SeShotRec.lnk");
        let _ = create_shortcut(
            &lnk,
            &installed_exe,
            &target_dir,
            "SeShotRec",
        );
    }

    report(78, "Регистрация в Windows и синхронизация автозапуска…");
    register_in_windows(&target_dir, &installed_exe, options.enable_autostart)?;

    if options.install_ffmpeg_if_missing && find_installed_ffmpeg().is_none() {
        report(86, "Установка FFmpeg через winget…");
        let _ = Command::new("winget")
            .args([
                "install",
                "--id",
                "Gyan.FFmpeg.Essentials",
                "--exact",
                "--silent",
                "--accept-package-agreements",
                "--accept-source-agreements",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .status();
    }

    report(100, "Установка успешно завершена!");
    Ok(installed_exe)
}

fn stop_running_seshotrec() {
    let taskkill = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
        .join("System32")
        .join("taskkill.exe");
    for proc_name in ["SeShotRec.exe", "seshotrec.exe"] {
        let _ = Command::new(&taskkill)
            .args(["/F", "/IM", proc_name])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .status();
    }
    std::thread::sleep(std::time::Duration::from_millis(250));
}

fn deploy_payload(dest_exe: &Path) -> Result<(), String> {
    #[cfg(has_embedded_payload)]
    {
        let mut decoder = zstd::Decoder::new(std::io::Cursor::new(EMBEDDED_PAYLOAD_ZST))
            .map_err(|e| format!("Ошибка инициализации zstd: {e}"))?;
        let mut out = File::create(dest_exe)
            .map_err(|e| format!("Не удалось записать SeShotRec.exe (возможно, файл занят): {e}"))?;
        std::io::copy(&mut decoder, &mut out)
            .map_err(|e| format!("Ошибка распаковки SeShotRec.exe: {e}"))?;
        Ok(())
    }

    #[cfg(not(has_embedded_payload))]
    {
        // Local dev fallback: look next to setup exe or in cargo target/release
        if let Ok(cur) = std::env::current_exe() {
            if let Some(dir) = cur.parent() {
                for cand in [dir.join("SeShotRec.exe"), dir.join("seshotrec.exe")] {
                    if cand.is_file() {
                        fs::copy(&cand, dest_exe).map_err(|e| e.to_string())?;
                        return Ok(());
                    }
                }
            }
        }
        Err("В установщик не встроен пакет SeShotRec.exe. Соберите релиз через scripts\\build-release-v2.ps1.".to_string())
    }
}

fn create_shortcut(
    lnk_path: &Path,
    target_exe: &Path,
    working_dir: &Path,
    description: &str,
) -> Result<(), String> {
    if let Some(parent) = lnk_path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    unsafe {
        let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let should_uninit = hr.is_ok();

        let res = (|| -> Result<(), String> {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)
                .map_err(|e| e.to_string())?;
            let target_w = to_wide_null(&target_exe.to_string_lossy());
            let dir_w = to_wide_null(&working_dir.to_string_lossy());
            let desc_w = to_wide_null(description);

            link.SetPath(PCWSTR(target_w.as_ptr())).map_err(|e| e.to_string())?;
            link.SetWorkingDirectory(PCWSTR(dir_w.as_ptr())).map_err(|e| e.to_string())?;
            link.SetDescription(PCWSTR(desc_w.as_ptr())).map_err(|e| e.to_string())?;
            link.SetIconLocation(PCWSTR(target_w.as_ptr()), 0)
                .map_err(|e| e.to_string())?;

            let pf: IPersistFile = link.cast().map_err(|e| e.to_string())?;
            let lnk_w = to_wide_null(&lnk_path.to_string_lossy());
            pf.Save(PCWSTR(lnk_w.as_ptr()), true).map_err(|e| e.to_string())?;
            Ok(())
        })();

        if should_uninit {
            CoUninitialize();
        }
        res
    }
}

fn register_in_windows(install_dir: &Path, exe_path: &Path, enable_autostart: bool) -> Result<(), String> {
    let bytes = fs::metadata(exe_path).map(|m| m.len()).unwrap_or(4_000_000);
    let size_kb = ((bytes / 1024).max(1)) as u32;

    unsafe {
        let mut hkey = HKEY::default();
        let subkey = to_wide_null(UNINSTALL_REGISTRY_PATH);
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            0,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            None,
            &mut hkey,
            None,
        )
        .ok()
        .map_err(|e| format!("RegCreateKeyExW: {e}"))?;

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
        set_sz("DisplayName", "SeShotRec");
        set_sz("DisplayVersion", APP_VERSION);
        set_sz("Publisher", "SeShotRec");
        set_sz("DisplayIcon", &format!("\"{exe_s}\",0"));
        set_sz("InstallLocation", &install_dir.to_string_lossy());
        set_sz("UninstallString", &format!("\"{exe_s}\" --uninstall"));
        set_dw("EstimatedSize", size_kb);
        set_dw("NoModify", 1);
        set_dw("NoRepair", 1);
        let _ = RegCloseKey(hkey);
    }

    // Sync BOTH Registry HKCU\...\Run AND %AppData%\SeShotRec\settings.json
    apply_autostart_for_exe(enable_autostart, exe_path);
    sync_autostart_into_user_settings(enable_autostart);
    Ok(())
}

pub fn launch_installed_exe(exe_path: &Path) {
    let verb = to_wide_null("open");
    let file = to_wide_null(&exe_path.to_string_lossy());
    unsafe {
        let _ = ShellExecuteW(
            None,
            PCWSTR(verb.as_ptr()),
            PCWSTR(file.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}
