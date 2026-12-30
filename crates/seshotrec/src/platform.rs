use ssr_core::image_export::{encode_png_bytes, BgraFrame};
use ssr_core::region::CaptureRegion;
use ssr_core::settings::to_wide_null;
use std::ffi::c_void;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::Duration;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, GlobalFree, ERROR_ALREADY_EXISTS, HANDLE, HGLOBAL, HWND, RECT,
};
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, GetMonitorInfoW,
    MonitorFromRect, ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, CAPTUREBLT,
    DIB_RGB_COLORS, MONITORINFO, MONITOR_DEFAULTTONEAREST, SRCCOPY,
};
use windows::Win32::Security::{
    GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_INPROC_SERVER,
    COINIT_APARTMENTTHREADED,
};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::System::Threading::{
    CreateMutexW, GetCurrentProcess, OpenProcessToken, SetProcessWorkingSetSize,
};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    FileSaveDialog, IFileSaveDialog, ShellExecuteW, DROPFILES, FOS_FORCEFILESYSTEM,
    FOS_OVERWRITEPROMPT, SIGDN_FILESYSPATH,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, SystemParametersInfoW, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN,
    SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SPI_GETWORKAREA, SW_SHOWNORMAL,
    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
};

pub const ELEVATED_RESTART_ARG: &str = "--elevated-restart";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const CF_DIB: u32 = 8;
const CF_HDROP: u32 = 15;

pub struct SingleInstanceGuard(HANDLE);

impl SingleInstanceGuard {
    pub fn acquire() -> Option<Self> {
        let name = to_wide_null("Local\\SeShotRec_SingleInstance_Mutex");
        unsafe {
            let handle = CreateMutexW(None, true, PCWSTR(name.as_ptr())).ok()?;
            if GetLastError() == ERROR_ALREADY_EXISTS {
                let _ = CloseHandle(handle);
                return None;
            }
            Some(Self(handle))
        }
    }
}

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

pub fn is_running_as_administrator() -> bool {
    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return false;
        }
        let mut elev = TOKEN_ELEVATION::default();
        let mut ret_len = 0u32;
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            Some(&mut elev as *mut TOKEN_ELEVATION as *mut c_void),
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut ret_len,
        )
        .is_ok();
        let _ = CloseHandle(token);
        ok && elev.TokenIsElevated != 0
    }
}

/// Relaunches current executable via standard Windows UAC ("runas").
/// Returns true if elevated process launched, false if user cancelled UAC.
pub fn try_restart_as_administrator() -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let verb = to_wide_null("runas");
    let file = to_wide_null(&exe.to_string_lossy());
    let args = to_wide_null(ELEVATED_RESTART_ARG);
    let res = unsafe {
        ShellExecuteW(
            None,
            PCWSTR(verb.as_ptr()),
            PCWSTR(file.as_ptr()),
            PCWSTR(args.as_ptr()),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    (res.0 as isize) > 32
}

pub fn trim_working_set() {
    unsafe {
        let _ = SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
    }
}

pub fn virtual_screen_bounds() -> CaptureRegion {
    unsafe {
        let x = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let y = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let w = GetSystemMetrics(SM_CXVIRTUALSCREEN).max(1);
        let h = GetSystemMetrics(SM_CYVIRTUALSCREEN).max(1);
        CaptureRegion::new(x, y, w, h)
    }
}

pub fn primary_work_area() -> RECT {
    let mut rc = RECT {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1040,
    };
    unsafe {
        let _ = SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some(&mut rc as *mut RECT as *mut c_void),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        );
    }
    rc
}

/// Returns the work area of the monitor containing the majority of `region_px`
/// (falls back to `primary_work_area()`). Ensures multi-monitor floating bars stay on the active screen.
pub fn work_area_for_region(region_px: CaptureRegion) -> RECT {
    let rc = RECT {
        left: region_px.x,
        top: region_px.y,
        right: region_px.right(),
        bottom: region_px.bottom(),
    };
    unsafe {
        let hmon = MonitorFromRect(&rc, MONITOR_DEFAULTTONEAREST);
        if !hmon.is_invalid() {
            let mut mi = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if GetMonitorInfoW(hmon, &mut mi).as_bool() {
                return mi.rcWork;
            }
        }
    }
    primary_work_area()
}

/// Captures the entire virtual desktop into a single top-down BGRA32 buffer (zero duplicate copies).
pub fn capture_virtual_screen() -> Result<(CaptureRegion, BgraFrame), String> {
    let bounds = virtual_screen_bounds();
    let w = bounds.width as u32;
    let h = bounds.height as u32;

    unsafe {
        let screen_dc = GetDC(HWND::default());
        if screen_dc.is_invalid() {
            return Err("GetDC failed".to_string());
        }
        let mem_dc = CreateCompatibleDC(screen_dc);
        if mem_dc.is_invalid() {
            ReleaseDC(HWND::default(), screen_dc);
            return Err("CreateCompatibleDC failed".to_string());
        }

        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w as i32,
                biHeight: -(h as i32), // top-down
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };

        let mut bits: *mut c_void = std::ptr::null_mut();
        let hbmp = match CreateDIBSection(mem_dc, &bmi, DIB_RGB_COLORS, &mut bits, None, 0) {
            Ok(b) => b,
            Err(e) => {
                let _ = DeleteDC(mem_dc);
                ReleaseDC(HWND::default(), screen_dc);
                return Err(format!("CreateDIBSection failed: {e}"));
            }
        };

        let old = SelectObject(mem_dc, hbmp);
        let blt_res = BitBlt(
            mem_dc,
            0,
            0,
            w as i32,
            h as i32,
            screen_dc,
            bounds.x,
            bounds.y,
            SRCCOPY | CAPTUREBLT,
        );

        let byte_len = (w as usize) * (h as usize) * 4;
        let mut pixels = vec![0u8; byte_len];
        if blt_res.is_ok() && !bits.is_null() {
            std::ptr::copy_nonoverlapping(bits as *const u8, pixels.as_mut_ptr(), byte_len);
            // Force opaque alpha = 255 (BitBlt leaves alpha byte 0 on some drivers)
            for px in pixels.chunks_exact_mut(4) {
                px[3] = 255;
            }
        }

        SelectObject(mem_dc, old);
        let _ = DeleteObject(hbmp);
        let _ = DeleteDC(mem_dc);
        ReleaseDC(HWND::default(), screen_dc);

        blt_res.map_err(|e| format!("BitBlt failed: {e}"))?;
        Ok((bounds, BgraFrame { width: w, height: h, pixels }))
    }
}

pub fn open_path_in_shell(path: &Path) {
    if !path.exists() {
        return;
    }
    let verb = to_wide_null("open");
    let target = to_wide_null(&path.to_string_lossy());
    unsafe {
        let _ = ShellExecuteW(
            None,
            PCWSTR(verb.as_ptr()),
            PCWSTR(target.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}

pub fn reveal_file_in_explorer(path: &Path) {
    if !path.exists() {
        return;
    }
    let clean: String = path
        .to_string_lossy()
        .chars()
        .filter(|c| !matches!(c, '"' | '\r' | '\n' | '\0'))
        .collect();
    let explorer = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
        .join("explorer.exe");
    let arg = format!("/select,\"{clean}\"");
    let _ = Command::new(explorer)
        .raw_arg(arg)
        .creation_flags(CREATE_NO_WINDOW)
        .spawn();
}

/// Copies a BGRA32 screenshot to the Windows clipboard as both `CF_DIB` and `"PNG"`.
pub fn copy_image_to_clipboard(frame: &BgraFrame) -> Result<(), String> {
    let png_bytes = encode_png_bytes(frame)?;

    // Build bottom-up 32-bit BI_RGB DIB for CF_DIB (maximum compatibility across all Win32 apps)
    let hdr_size = std::mem::size_of::<BITMAPINFOHEADER>();
    let row_bytes = (frame.width as usize) * 4;
    let img_bytes = row_bytes * (frame.height as usize);
    let mut dib = vec![0u8; hdr_size + img_bytes];

    let bmi = BITMAPINFOHEADER {
        biSize: hdr_size as u32,
        biWidth: frame.width as i32,
        biHeight: frame.height as i32, // bottom-up
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB.0,
        biSizeImage: img_bytes as u32,
        ..Default::default()
    };
    unsafe {
        std::ptr::copy_nonoverlapping(
            &bmi as *const BITMAPINFOHEADER as *const u8,
            dib.as_mut_ptr(),
            hdr_size,
        );
    }
    for y in 0..frame.height as usize {
        let src_row = (frame.height as usize - 1 - y) * row_bytes;
        let dst_row = hdr_size + y * row_bytes;
        dib[dst_row..dst_row + row_bytes]
            .copy_from_slice(&frame.pixels[src_row..src_row + row_bytes]);
    }

    let png_fmt_name = to_wide_null("PNG");
    let cf_png = unsafe { RegisterClipboardFormatW(PCWSTR(png_fmt_name.as_ptr())) };

    with_clipboard_retry(|| unsafe {
        let _ = EmptyClipboard();
        set_clipboard_bytes(CF_DIB, &dib)?;
        if cf_png != 0 {
            let _ = set_clipboard_bytes(cf_png, &png_bytes);
        }
        Ok(())
    })
}

/// Copies a file path to the clipboard as `CF_HDROP` so it can be pasted in Explorer/Telegram/etc.
pub fn copy_file_to_clipboard(path: &Path) -> Result<(), String> {
    if !path.exists() {
        return Err("Файл не найден".to_string());
    }
    let mut wide: Vec<u16> = path.to_string_lossy().encode_utf16().collect();
    wide.push(0);
    wide.push(0); // double null-terminated

    let hdr_size = std::mem::size_of::<DROPFILES>();
    let mut buf = vec![0u8; hdr_size + wide.len() * 2];
    let df = DROPFILES {
        pFiles: hdr_size as u32,
        pt: Default::default(),
        fNC: windows::Win32::Foundation::BOOL(0),
        fWide: windows::Win32::Foundation::BOOL(1),
    };
    unsafe {
        std::ptr::copy_nonoverlapping(&df as *const DROPFILES as *const u8, buf.as_mut_ptr(), hdr_size);
        std::ptr::copy_nonoverlapping(
            wide.as_ptr() as *const u8,
            buf.as_mut_ptr().add(hdr_size),
            wide.len() * 2,
        );
    }

    with_clipboard_retry(|| unsafe {
        let _ = EmptyClipboard();
        set_clipboard_bytes(CF_HDROP, &buf)
    })
}

unsafe fn set_clipboard_bytes(format: u32, data: &[u8]) -> Result<(), String> {
    let hglobal: HGLOBAL =
        GlobalAlloc(GMEM_MOVEABLE, data.len()).map_err(|e| format!("GlobalAlloc: {e}"))?;
    let ptr = GlobalLock(hglobal);
    if ptr.is_null() {
        let _ = GlobalFree(hglobal);
        return Err("GlobalLock returned null".to_string());
    }
    std::ptr::copy_nonoverlapping(data.as_ptr(), ptr as *mut u8, data.len());
    let _ = GlobalUnlock(hglobal);
    if let Err(e) = SetClipboardData(format, HANDLE(hglobal.0)) {
        let _ = GlobalFree(hglobal);
        return Err(format!("SetClipboardData: {e}"));
    }
    Ok(())
}

fn with_clipboard_retry<F>(mut f: F) -> Result<(), String>
where
    F: FnMut() -> Result<(), String>,
{
    for attempt in 0..5 {
        unsafe {
            if OpenClipboard(HWND::default()).is_ok() {
                let res = f();
                let _ = CloseClipboard();
                return res;
            }
        }
        if attempt < 4 {
            thread::sleep(Duration::from_millis(35));
        }
    }
    Err("Не удалось открыть буфер обмена".to_string())
}

/// Modern Windows Save As dialog (`IFileSaveDialog`) for screenshots when QuickSave is off.
pub fn save_screenshot_dialog(owner: HWND, default_name: &str, default_ext: &str) -> Option<PathBuf> {
    unsafe {
        let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let should_uninit = hr.is_ok();
        let result = (|| -> Option<PathBuf> {
            let dialog: IFileSaveDialog =
                CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER).ok()?;
            let opts = dialog.GetOptions().ok()?;
            let _ = dialog.SetOptions(opts | FOS_OVERWRITEPROMPT | FOS_FORCEFILESYSTEM);

            let png_name = to_wide_null("PNG изображение (*.png)");
            let png_spec = to_wide_null("*.png");
            let jpg_name = to_wide_null("JPEG изображение (*.jpg)");
            let jpg_spec = to_wide_null("*.jpg");
            let filters = [
                COMDLG_FILTERSPEC {
                    pszName: PCWSTR(png_name.as_ptr()),
                    pszSpec: PCWSTR(png_spec.as_ptr()),
                },
                COMDLG_FILTERSPEC {
                    pszName: PCWSTR(jpg_name.as_ptr()),
                    pszSpec: PCWSTR(jpg_spec.as_ptr()),
                },
            ];
            let _ = dialog.SetFileTypes(&filters);
            let is_jpg =
                default_ext.eq_ignore_ascii_case("jpg") || default_ext.eq_ignore_ascii_case("jpeg");
            let _ = dialog.SetFileTypeIndex(if is_jpg { 2 } else { 1 });
            let ext_w = to_wide_null(if is_jpg { "jpg" } else { "png" });
            let _ = dialog.SetDefaultExtension(PCWSTR(ext_w.as_ptr()));
            let fname_w = to_wide_null(default_name);
            let _ = dialog.SetFileName(PCWSTR(fname_w.as_ptr()));

            dialog.Show(owner).ok()?;
            let item = dialog.GetResult().ok()?;
            let pwstr = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
            let path = pwstr.to_string().ok().map(PathBuf::from);
            CoTaskMemFree(Some(pwstr.0 as *const _));
            path
        })();
        if should_uninit {
            CoUninitialize();
        }
        result
    }
}

/// Modern Windows Open File dialog (`IFileOpenDialog`) for selecting `ffmpeg.exe`.
pub fn pick_ffmpeg_exe_dialog(owner: HWND) -> Option<PathBuf> {
    use windows::Win32::UI::Shell::{FileOpenDialog, IFileOpenDialog};
    unsafe {
        let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let should_uninit = hr.is_ok();
        let result = (|| -> Option<PathBuf> {
            let dialog: IFileOpenDialog =
                CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
            let opts = dialog.GetOptions().ok()?;
            let _ = dialog.SetOptions(opts | FOS_FORCEFILESYSTEM);

            let title_w = to_wide_null("Укажите ffmpeg.exe");
            let _ = dialog.SetTitle(PCWSTR(title_w.as_ptr()));
            let exe_name = to_wide_null("FFmpeg (ffmpeg.exe)");
            let exe_spec = to_wide_null("ffmpeg.exe;*.exe");
            let filters = [COMDLG_FILTERSPEC {
                pszName: PCWSTR(exe_name.as_ptr()),
                pszSpec: PCWSTR(exe_spec.as_ptr()),
            }];
            let _ = dialog.SetFileTypes(&filters);

            dialog.Show(owner).ok()?;
            let item = dialog.GetResult().ok()?;
            let pwstr = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
            let path = pwstr.to_string().ok().map(PathBuf::from);
            CoTaskMemFree(Some(pwstr.0 as *const _));
            path
        })();
        if should_uninit {
            CoUninitialize();
        }
        result
    }
}
