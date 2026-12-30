use crate::d2d::D2dContext;
use crate::theme::{DWM_BORDER_COLORREF, DWM_CAPTION_COLORREF};
use ssr_core::settings::to_wide_null;
use std::ffi::c_void;
use std::path::PathBuf;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{BOOL, COLORREF, HMODULE, HWND, POINT, RECT, SIZE};
use windows::Win32::Graphics::Direct2D::ID2D1DCRenderTarget;
use windows::Win32::Graphics::Dwm::{
    DwmFlush, DwmSetWindowAttribute, DWMWA_BORDER_COLOR, DWMWA_CAPTION_COLOR,
    DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, SelectObject, AC_SRC_ALPHA,
    AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS, HBITMAP,
    HDC, HGDIOBJ,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_INPROC_SERVER,
    COINIT_APARTMENTTHREADED,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Shell::{
    FileOpenDialog, IFileOpenDialog, FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, SIGDN_FILESYSPATH,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetMessageW, GetSystemMetrics, LoadCursorW, LoadImageW, PeekMessageW,
    RegisterClassExW, SetWindowDisplayAffinity, TranslateMessage, UpdateLayeredWindow, CS_DBLCLKS,
    CS_HREDRAW, CS_VREDRAW, HICON, IDC_ARROW, IMAGE_ICON, LR_DEFAULTSIZE, LR_SHARED, MSG,
    PM_REMOVE, SM_CXSMICON, SM_CYSMICON, ULW_ALPHA, WDA_EXCLUDEFROMCAPTURE, WNDCLASSEXW, WNDPROC,
};

pub fn module_handle() -> HMODULE {
    unsafe { GetModuleHandleW(None).unwrap_or_default() }
}

pub fn load_embedded_app_icon() -> HICON {
    unsafe {
        // winresource puts the main icon at resource ID 1
        let h = LoadImageW(
            module_handle(),
            PCWSTR(1usize as *const u16),
            IMAGE_ICON,
            0,
            0,
            LR_DEFAULTSIZE | LR_SHARED,
        );
        h.map(|v| HICON(v.0)).unwrap_or_default()
    }
}

pub fn load_embedded_app_icon_sized(cx: i32, cy: i32) -> HICON {
    unsafe {
        let h = LoadImageW(
            module_handle(),
            PCWSTR(1usize as *const u16),
            IMAGE_ICON,
            cx,
            cy,
            LR_SHARED,
        );
        h.map(|v| HICON(v.0)).unwrap_or_else(|_| load_embedded_app_icon())
    }
}

pub fn register_window_class(class_name: &str, wnd_proc: WNDPROC) -> Result<(), String> {
    let name_w = to_wide_null(class_name);
    let hinst = module_handle();
    let icon = load_embedded_app_icon();
    let sm_w = unsafe { GetSystemMetrics(SM_CXSMICON) }.clamp(16, 64);
    let sm_h = unsafe { GetSystemMetrics(SM_CYSMICON) }.clamp(16, 64);
    let icon_sm = load_embedded_app_icon_sized(sm_w, sm_h);
    let cursor = unsafe { LoadCursorW(None, IDC_ARROW).unwrap_or_default() };

    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        style: CS_HREDRAW | CS_VREDRAW | CS_DBLCLKS,
        lpfnWndProc: wnd_proc,
        hInstance: hinst.into(),
        hIcon: icon,
        hIconSm: icon_sm,
        hCursor: cursor,
        lpszClassName: PCWSTR(name_w.as_ptr()),
        ..Default::default()
    };

    let atom = unsafe { RegisterClassExW(&wc) };
    if atom == 0 {
        // Class may already be registered in this process; that is fine.
    }
    Ok(())
}

pub fn apply_dark_titlebar(hwnd: HWND) {
    unsafe {
        let dark: BOOL = BOOL(1);
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &dark as *const BOOL as *const c_void,
            std::mem::size_of::<BOOL>() as u32,
        );
        let caption = DWM_CAPTION_COLORREF;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_CAPTION_COLOR,
            &caption as *const u32 as *const c_void,
            std::mem::size_of::<u32>() as u32,
        );
        let border = DWM_BORDER_COLORREF;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR,
            &border as *const u32 as *const c_void,
            std::mem::size_of::<u32>() as u32,
        );
        let pref = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &pref as *const _ as *const c_void,
            std::mem::size_of_val(&pref) as u32,
        );
    }
}

pub fn exclude_from_capture(hwnd: HWND) {
    unsafe {
        let _ = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
    }
}

pub fn window_dpi(hwnd: HWND) -> f32 {
    let dpi = unsafe { GetDpiForWindow(hwnd) };
    if dpi == 0 {
        96.0
    } else {
        dpi as f32
    }
}

#[inline]
pub fn dip_to_px(dip: f32, dpi: f32) -> i32 {
    (dip * dpi / 96.0).round() as i32
}

#[inline]
pub fn px_to_dip(px: i32, dpi: f32) -> f32 {
    (px as f32) * 96.0 / dpi.max(1.0)
}

/// Per-pixel-alpha surface backed by a 32-bit premultiplied DIB + Direct2D DC render target.
/// Used for crisp translucent floating panels (`TrayMenu`, `ResultToast`, `RecordingControlBar`, `RecordingFrame`).
pub struct LayeredSurface {
    hdc: HDC,
    hbmp: HBITMAP,
    old_obj: HGDIOBJ,
    pub rt: ID2D1DCRenderTarget,
    pub width_px: i32,
    pub height_px: i32,
    pub dpi: f32,
}

impl LayeredSurface {
    pub fn new(ctx: &D2dContext, width_px: i32, height_px: i32, dpi: f32) -> Result<Self, String> {
        let w = width_px.max(1);
        let h = height_px.max(1);
        let rt = ctx.create_dc_target(dpi)?;

        unsafe {
            let hdc = CreateCompatibleDC(HDC::default());
            if hdc.is_invalid() {
                return Err("CreateCompatibleDC failed".to_string());
            }

            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h, // top-down
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };

            let mut bits: *mut c_void = std::ptr::null_mut();
            let hbmp = CreateDIBSection(hdc, &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
                .map_err(|e| format!("CreateDIBSection failed: {e}"))?;
            let old_obj = SelectObject(hdc, hbmp);

            Ok(Self {
                hdc,
                hbmp,
                old_obj,
                rt,
                width_px: w,
                height_px: h,
                dpi,
            })
        }
    }

    pub fn draw_and_present<F>(&self, hwnd: HWND, pos: Option<POINT>, draw_fn: F) -> Result<(), String>
    where
        F: FnOnce(&ID2D1DCRenderTarget),
    {
        self.draw_and_present_alpha(hwnd, pos, 255, draw_fn)
    }

    pub fn draw_and_present_alpha<F>(
        &self,
        hwnd: HWND,
        pos: Option<POINT>,
        master_alpha: u8,
        draw_fn: F,
    ) -> Result<(), String>
    where
        F: FnOnce(&ID2D1DCRenderTarget),
    {
        let rc = RECT {
            left: 0,
            top: 0,
            right: self.width_px,
            bottom: self.height_px,
        };
        unsafe {
            self.rt
                .BindDC(self.hdc, &rc)
                .map_err(|e| format!("BindDC failed: {e}"))?;
            self.rt.BeginDraw();
            draw_fn(&self.rt);
            self.rt
                .EndDraw(None, None)
                .map_err(|e| format!("EndDraw failed: {e}"))?;

            let pt_src = POINT { x: 0, y: 0 };
            let sz = SIZE {
                cx: self.width_px,
                cy: self.height_px,
            };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: master_alpha,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };

            let dst_ptr = pos.as_ref().map(|p| p as *const POINT);
            UpdateLayeredWindow(
                hwnd,
                HDC::default(),
                dst_ptr,
                Some(&sz),
                self.hdc,
                Some(&pt_src),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            )
            .map_err(|e| format!("UpdateLayeredWindow failed: {e}"))?;
        }
        Ok(())
    }
}

impl Drop for LayeredSurface {
    fn drop(&mut self) {
        unsafe {
            if !self.hdc.is_invalid() {
                SelectObject(self.hdc, self.old_obj);
                let _ = DeleteObject(self.hbmp);
                let _ = DeleteDC(self.hdc);
            }
        }
    }
}

/// Synchronizes cleanly with the Windows DWM compositor VBlank (60 / 120 / 144 / 240 Hz native!).
pub fn wait_vblank() {
    unsafe {
        if DwmFlush().is_err() {
            std::thread::sleep(std::time::Duration::from_millis(8));
        }
    }
}

/// Native monitor-refresh-rate modal event + animation loop.
/// - While `needs_frame()` is true: drains input via `PeekMessageW`, advances animations with exact `dt`,
///   renders immediately, and locks pacing to `DwmFlush()` (silky 60/120/144/240 FPS with zero stutter).
/// - When idle (`!needs_frame()`): sleeps inside `GetMessageW` at 0.0% CPU.
pub fn run_vsync_modal_loop<C, N, S>(mut is_closed: C, mut needs_frame: N, mut step_and_render: S)
where
    C: FnMut() -> bool,
    N: FnMut() -> bool,
    S: FnMut(f32),
{
    let mut msg = MSG::default();
    let mut last_tick = std::time::Instant::now();

    unsafe {
        while !is_closed() {
            if needs_frame() {
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                    if is_closed() {
                        return;
                    }
                }
                let now = std::time::Instant::now();
                let dt = (now - last_tick).as_secs_f32().clamp(0.001, 0.05);
                last_tick = now;
                step_and_render(dt);
                wait_vblank();
            } else {
                if !GetMessageW(&mut msg, None, 0, 0).as_bool() {
                    break;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
                last_tick = std::time::Instant::now();
                if !is_closed() && needs_frame() {
                    step_and_render(0.008);
                }
            }
        }
    }
}

/// On-demand DWM VSync pacer for non-modal windows (TrayMenu, Toast, RecordingControlBar).
/// Posts `tick_msg` to `hwnd` once per monitor refresh while active; exits immediately when stopped (0% idle CPU).
pub struct VsyncPacer {
    active: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl VsyncPacer {
    pub fn start(hwnd: HWND, tick_msg: u32) -> Self {
        let active = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
        let flag = active.clone();
        let raw = hwnd.0 as isize;
        std::thread::spawn(move || {
            while flag.load(std::sync::atomic::Ordering::Relaxed) {
                wait_vblank();
                if !flag.load(std::sync::atomic::Ordering::Relaxed) {
                    break;
                }
                unsafe {
                    if windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                        HWND(raw as *mut _),
                        tick_msg,
                        windows::Win32::Foundation::WPARAM(0),
                        windows::Win32::Foundation::LPARAM(0),
                    )
                    .is_err()
                    {
                        break;
                    }
                }
            }
        });
        Self { active }
    }

    pub fn stop(&self) {
        self.active
            .store(false, std::sync::atomic::Ordering::Relaxed);
    }
}

impl Drop for VsyncPacer {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Opens the modern Windows folder picker dialog (`IFileOpenDialog` + `FOS_PICKFOLDERS`).
pub fn pick_folder_dialog(owner: HWND, title: &str) -> Option<PathBuf> {
    unsafe {
        let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let should_uninit = hr.is_ok();
        let result = (|| -> Option<PathBuf> {
            let dialog: IFileOpenDialog =
                CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
            let opts = dialog.GetOptions().ok()?;
            let _ = dialog.SetOptions(opts | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM);
            let title_w = to_wide_null(title);
            let _ = dialog.SetTitle(PCWSTR(title_w.as_ptr()));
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
