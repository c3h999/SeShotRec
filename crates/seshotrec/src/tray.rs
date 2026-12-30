use crate::platform::primary_work_area;
use ssr_core::settings::to_wide_null;
use ssr_ui::d2d::{decode_png_to_premul_bgra, D2dContext};
use ssr_ui::iconoir::{IconCache, IconName};
use ssr_ui::theme;
use ssr_ui::widgets::{
    draw_button_smooth, draw_divider_h, draw_panel_surface, ButtonStyle, SmoothTracker, UiRect,
};
use ssr_ui::win32_window::{
    dip_to_px, exclude_from_capture, load_embedded_app_icon_sized, module_handle, px_to_dip,
    register_window_class, window_dpi, LayeredSurface, VsyncPacer,
};
use std::cell::RefCell;
use std::ffi::c_void;
use std::time::Instant;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{BOOL, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Direct2D::ID2D1RenderTarget;
use windows::Win32::Graphics::Gdi::{
    CreateBitmap, CreateDIBSection, DeleteObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    DIB_RGB_COLORS, HDC,
};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_ESCAPE,
};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateIconIndirect, CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyWindow,
    GetCursorPos, GetSystemMetrics, GetWindowLongPtrW, LoadCursorW, PostMessageW, SetCursor,
    SetForegroundWindow, SetWindowLongPtrW, ShowWindow, GWLP_USERDATA, HICON, ICONINFO,
    IDC_ARROW, IDC_HAND, SM_CXSMICON, SW_SHOW, WM_ACTIVATE, WM_DESTROY, WM_KEYDOWN,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_NCDESTROY, WM_SETCURSOR, WS_EX_LAYERED,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

pub const WM_TRAY_CALLBACK: u32 = 0x8000 + 10;
pub const WM_MENU_ACTION: u32 = 0x8000 + 11;

pub const MENU_ACTION_CAPTURE: usize = 1;
pub const MENU_ACTION_RECORD_FULLSCREEN: usize = 2;
pub const MENU_ACTION_OPEN_SCREENSHOTS: usize = 3;
pub const MENU_ACTION_OPEN_VIDEOS: usize = 4;
pub const MENU_ACTION_SETTINGS: usize = 5;
pub const MENU_ACTION_EXIT: usize = 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayVisualState {
    Idle,
    Recording,
    Paused,
}

const TRAY_REC_PNG: &[u8] = include_bytes!("../../../assets/tray-recording.png");
const TRAY_PAUSED_PNG: &[u8] = include_bytes!("../../../assets/tray-paused.png");

pub struct TrayIcon {
    hwnd: HWND,
    id: u32,
    icon_idle: HICON,
    icon_recording: HICON,
    icon_paused: HICON,
    current_icon: HICON,
    owns_rec_icon: bool,
    owns_paused_icon: bool,
    added: bool,
}

impl TrayIcon {
    pub fn new(hwnd: HWND) -> Self {
        let sz = unsafe { GetSystemMetrics(SM_CXSMICON) }.clamp(16, 64);
        // Idle loads the exact pre-rendered 16/20/24/32px Obsidian Monolith SSR frame from SeShotRec.ico (LR_SHARED)
        let icon_idle = load_embedded_app_icon_sized(sz, sz);
        let (icon_recording, owns_rec_icon) = match create_hicon_from_png(TRAY_REC_PNG, sz) {
            Some(h) => (h, true),
            None => (icon_idle, false),
        };
        let (icon_paused, owns_paused_icon) = match create_hicon_from_png(TRAY_PAUSED_PNG, sz) {
            Some(h) => (h, true),
            None => (icon_idle, false),
        };

        let mut tray = Self {
            hwnd,
            id: 1,
            icon_idle,
            icon_recording,
            icon_paused,
            current_icon: icon_idle,
            owns_rec_icon,
            owns_paused_icon,
            added: false,
        };
        tray.add("SeShotRec");
        tray
    }

    fn make_nid(&self, tip: &str) -> NOTIFYICONDATAW {
        let mut nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: self.id,
            uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
            uCallbackMessage: WM_TRAY_CALLBACK,
            hIcon: self.current_icon,
            ..Default::default()
        };
        let wide: Vec<u16> = tip.encode_utf16().take(nid.szTip.len() - 1).collect();
        nid.szTip[..wide.len()].copy_from_slice(&wide);
        nid
    }

    pub fn add(&mut self, tip: &str) {
        let nid = self.make_nid(tip);
        if unsafe { Shell_NotifyIconW(NIM_ADD, &nid) }.as_bool() {
            self.added = true;
        }
    }

    pub fn set_state(&mut self, state: TrayVisualState, tip: &str) {
        self.current_icon = match state {
            TrayVisualState::Idle => self.icon_idle,
            TrayVisualState::Recording => self.icon_recording,
            TrayVisualState::Paused => self.icon_paused,
        };
        if !self.added {
            return;
        }
        let nid = self.make_nid(tip);
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
        }
    }
}

impl Drop for TrayIcon {
    fn drop(&mut self) {
        if self.added {
            let nid = NOTIFYICONDATAW {
                cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: self.hwnd,
                uID: self.id,
                ..Default::default()
            };
            unsafe {
                let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
            }
            self.added = false;
        }
        unsafe {
            if self.owns_rec_icon {
                let _ = DestroyIcon(self.icon_recording);
            }
            if self.owns_paused_icon {
                let _ = DestroyIcon(self.icon_paused);
            }
        }
    }
}

/// Decodes an embedded compact Obsidian Monolith PNG (`tray-recording.png` / `tray-paused.png`),
/// area-resamples to `size x size` in premultiplied space, and converts to a crisp 32-bit `HICON`.
fn create_hicon_from_png(png_bytes: &[u8], size: i32) -> Option<HICON> {
    let (src_w, src_h, src_bgra) = decode_png_to_premul_bgra(png_bytes).ok()?;
    let dst = size.max(16) as usize;
    let sw = src_w as usize;
    let sh = src_h as usize;
    let mut bgra = vec![0u8; dst * dst * 4];

    for y in 0..dst {
        let sy0 = (y as f32 * sh as f32) / dst as f32;
        let sy1 = ((y + 1) as f32 * sh as f32) / dst as f32;
        let iy0 = (sy0.floor() as usize).min(sh - 1);
        let iy1 = (sy1.ceil() as usize).clamp(iy0 + 1, sh);
        for x in 0..dst {
            let sx0 = (x as f32 * sw as f32) / dst as f32;
            let sx1 = ((x + 1) as f32 * sw as f32) / dst as f32;
            let ix0 = (sx0.floor() as usize).min(sw - 1);
            let ix1 = (sx1.ceil() as usize).clamp(ix0 + 1, sw);

            let (mut sb, mut sg, mut sr, mut sa, mut wsum) = (0.0f32, 0.0f32, 0.0f32, 0.0f32, 0.0f32);
            for iy in iy0..iy1 {
                let wy = ((iy + 1) as f32).min(sy1) - (iy as f32).max(sy0);
                if wy <= 0.0 {
                    continue;
                }
                for ix in ix0..ix1 {
                    let wx = ((ix + 1) as f32).min(sx1) - (ix as f32).max(sx0);
                    let w = wx * wy;
                    if w <= 0.0 {
                        continue;
                    }
                    let idx = (iy * sw + ix) * 4;
                    sb += src_bgra[idx] as f32 * w;
                    sg += src_bgra[idx + 1] as f32 * w;
                    sr += src_bgra[idx + 2] as f32 * w;
                    sa += src_bgra[idx + 3] as f32 * w;
                    wsum += w;
                }
            }
            if wsum > 0.0 {
                let a = (sa / wsum).clamp(0.0, 255.0);
                let out = (y * dst + x) * 4;
                if a > 0.5 {
                    // Un-premultiply for Win32 32-bit DIB HICON
                    let inv = 255.0 / a;
                    bgra[out] = ((sb / wsum) * inv).round().clamp(0.0, 255.0) as u8;
                    bgra[out + 1] = ((sg / wsum) * inv).round().clamp(0.0, 255.0) as u8;
                    bgra[out + 2] = ((sr / wsum) * inv).round().clamp(0.0, 255.0) as u8;
                    bgra[out + 3] = a.round() as u8;
                }
            }
        }
    }

    unsafe {
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size,
                biHeight: -size, // top-down
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut c_void = std::ptr::null_mut();
        let hcolor = CreateDIBSection(HDC::default(), &bmi, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
        if !bits.is_null() {
            std::ptr::copy_nonoverlapping(bgra.as_ptr(), bits as *mut u8, bgra.len());
        }
        let hmask = CreateBitmap(size, size, 1, 1, None);
        let ii = ICONINFO {
            fIcon: BOOL(1),
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: hmask,
            hbmColor: hcolor,
        };
        let hicon = CreateIconIndirect(&ii).ok();
        let _ = DeleteObject(hcolor);
        let _ = DeleteObject(hmask);
        hicon
    }
}

// ============================================================
// Custom Studio Graphite Floating Tray Menu (Smooth Fade + Slide)
// ============================================================

const TRAY_MENU_CLASS: &str = "SeShotRec_TrayMenuWindow";
const WM_MENU_VSYNC: u32 = 0x8000 + 61;

#[derive(Clone, Copy)]
struct MenuItemDef {
    action: usize,
    icon: IconName,
    label: &'static str,
    danger: bool,
    rect: UiRect,
}

struct TrayMenuState {
    owner_hwnd: HWND,
    ctx: D2dContext,
    icons: IconCache,
    surface: LayeredSurface,
    panel_rect: UiRect,
    items: Vec<MenuItemDef>,
    dividers: Vec<f32>,
    target_pos: POINT,
    anim_start: Instant,
    last_tick: Instant,
    pacer: Option<VsyncPacer>,
    smooth: SmoothTracker<usize>,
    hovered: Option<usize>,
    pressed: Option<usize>,
    tracking_mouse: bool,
}

thread_local! {
    static ACTIVE_MENU_HWND: RefCell<Option<HWND>> = const { RefCell::new(None) };
}

pub fn close_tray_menu() {
    ACTIVE_MENU_HWND.with(|cell| {
        if let Some(hwnd) = cell.borrow_mut().take() {
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
        }
    });
}

pub fn show_tray_menu(owner_hwnd: HWND) {
    close_tray_menu();
    let _ = register_window_class(TRAY_MENU_CLASS, Some(tray_menu_wnd_proc));

    let Ok(ctx) = D2dContext::new() else {
        return;
    };

    let pad = 12.0f32;
    let panel_w = 264.0f32;
    let inner_pad = 6.0f32;
    let row_h = 34.0f32;
    let row_w = panel_w - inner_pad * 2.0;

    let mut y = pad + inner_pad;
    let mut items = Vec::new();
    let mut dividers = Vec::new();

    let defs: [Option<(usize, IconName, &'static str, bool)>; 8] = [
        Some((MENU_ACTION_CAPTURE, IconName::Screenshot, "Скриншот / Выделить область", false)),
        Some((MENU_ACTION_RECORD_FULLSCREEN, IconName::VideoCamera, "Записать весь экран", false)),
        None,
        Some((MENU_ACTION_OPEN_SCREENSHOTS, IconName::MediaImageFolder, "Папка скриншотов", false)),
        Some((MENU_ACTION_OPEN_VIDEOS, IconName::MediaVideoFolder, "Папка видео", false)),
        Some((MENU_ACTION_SETTINGS, IconName::Settings, "Настройки…", false)),
        None,
        Some((MENU_ACTION_EXIT, IconName::LogOut, "Выход", true)),
    ];

    for entry in defs {
        if let Some((action, icon, label, danger)) = entry {
            items.push(MenuItemDef {
                action,
                icon,
                label,
                danger,
                rect: UiRect::new(pad + inner_pad, y, row_w, row_h),
            });
            y += row_h + 2.0;
        } else {
            dividers.push(y + 4.0);
            y += 10.0;
        }
    }

    let panel_h = (y - 2.0 + inner_pad) - pad;
    let total_w = panel_w + pad * 2.0;
    let total_h = panel_h + pad * 2.0;
    let panel_rect = UiRect::new(pad, pad, panel_w, panel_h);

    let mut cursor = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut cursor);
    }

    let cls = to_wide_null(TRAY_MENU_CLASS);
    let hwnd = match unsafe {
        CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            PCWSTR(cls.as_ptr()),
            PCWSTR::null(),
            WS_POPUP,
            0, 0, 10, 10,
            None, None, module_handle(), None,
        )
    } {
        Ok(h) => h,
        Err(_) => return,
    };

    exclude_from_capture(hwnd);
    let dpi = window_dpi(hwnd);
    let w_px = dip_to_px(total_w, dpi);
    let h_px = dip_to_px(total_h, dpi);

    let Ok(surface) = LayeredSurface::new(&ctx, w_px, h_px, dpi) else {
        unsafe { let _ = DestroyWindow(hwnd); }
        return;
    };

    let wa = primary_work_area();
    let mut x_px = cursor.x - w_px + dip_to_px(18.0, dpi);
    let mut y_px = cursor.y - h_px + dip_to_px(8.0, dpi);
    if x_px < wa.left { x_px = wa.left + 6; }
    if x_px + w_px > wa.right { x_px = wa.right - w_px - 6; }
    if y_px < wa.top { y_px = cursor.y + 4; }
    if y_px + h_px > wa.bottom { y_px = wa.bottom - h_px - 4; }

    let target_pos = POINT { x: x_px, y: y_px };
    let state = Box::new(TrayMenuState {
        owner_hwnd,
        ctx,
        icons: IconCache::new(),
        surface,
        panel_rect,
        items,
        dividers,
        target_pos,
        anim_start: Instant::now(),
        last_tick: Instant::now(),
        pacer: Some(VsyncPacer::start(hwnd, WM_MENU_VSYNC)),
        smooth: SmoothTracker::new(),
        hovered: None,
        pressed: None,
        tracking_mouse: false,
    });

    let state_ptr = Box::into_raw(state);
    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, state_ptr as isize);
        render_tray_menu(hwnd, &mut *state_ptr, 0.008);
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
    }

    ACTIVE_MENU_HWND.with(|cell| {
        *cell.borrow_mut() = Some(hwnd);
    });
}

fn ensure_menu_pacer(hwnd: HWND, st: &mut TrayMenuState) {
    if st.pacer.is_none() {
        st.last_tick = Instant::now();
        st.pacer = Some(VsyncPacer::start(hwnd, WM_MENU_VSYNC));
    }
}

fn render_tray_menu(hwnd: HWND, st: &mut TrayMenuState, dt: f32) {
    let hover_active = st.smooth.step(st.hovered, st.pressed, dt);
    let raw_t = (st.anim_start.elapsed().as_secs_f32() / 0.14).clamp(0.0, 1.0);
    let eased = 1.0 - (1.0 - raw_t).powi(3);
    if raw_t >= 1.0 && !hover_active {
        st.pacer = None;
    }

    let slide_px = ((1.0 - eased) * dip_to_px(9.0, st.surface.dpi) as f32).round() as i32;
    let pos = Some(POINT {
        x: st.target_pos.x,
        y: st.target_pos.y + slide_px,
    });
    let alpha = (eased * 255.0).round().clamp(1.0, 255.0) as u8;

    let panel = st.panel_rect;
    let items = &st.items;
    let dividers = &st.dividers;
    let smooth = &st.smooth;
    let ctx = &st.ctx;
    let icons = &mut st.icons;

    let _ = st.surface.draw_and_present_alpha(hwnd, pos, alpha, |dc_rt| {
        let rt: ID2D1RenderTarget = dc_rt.clone().into();
        unsafe {
            rt.Clear(Some(&theme::TRANSPARENT));
        }
        draw_panel_surface(&rt, panel, theme::RADIUS_PANEL, true);

        for &dy in dividers {
            draw_divider_h(&rt, panel.x + 12.0, panel.right() - 12.0, dy);
        }

        for (idx, item) in items.iter().enumerate() {
            let ht = smooth.hover_t(idx);
            let pt = smooth.press_t(idx);
            let style = if item.danger {
                if ht > 0.05 || pt > 0.05 { ButtonStyle::DangerSubtle } else { ButtonStyle::Ghost }
            } else {
                ButtonStyle::Ghost
            };
            draw_button_smooth(
                &rt, ctx, icons, item.rect, Some(item.icon), item.label, style,
                ht, pt, true, true,
            );
        }
    });
}

unsafe extern "system" fn tray_menu_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut TrayMenuState;
    if !ptr.is_null() {
        if msg == WM_NCDESTROY {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            drop(Box::from_raw(ptr));
            return LRESULT(0);
        }

        let mut destroy_win = false;
        let mut post_action: Option<(HWND, usize)> = None;
        let mut handled: Option<LRESULT> = None;

        {
            let st = &mut *ptr;
            match msg {
                WM_MENU_VSYNC => {
                    let now = Instant::now();
                    let dt = (now - st.last_tick).as_secs_f32().clamp(0.001, 0.05);
                    st.last_tick = now;
                    render_tray_menu(hwnd, st, dt);
                    handled = Some(LRESULT(0));
                }
                WM_SETCURSOR => {
                    let id = if st.hovered.is_some() { IDC_HAND } else { IDC_ARROW };
                    if let Ok(cur) = LoadCursorW(None, id) {
                        SetCursor(cur);
                    }
                    handled = Some(LRESULT(1));
                }
                WM_ACTIVATE => {
                    if (wparam.0 & 0xFFFF) == 0 {
                        destroy_win = true;
                    }
                    handled = Some(LRESULT(0));
                }
                WM_KEYDOWN if wparam.0 as u16 == VK_ESCAPE.0 => {
                    destroy_win = true;
                    handled = Some(LRESULT(0));
                }
                WM_MOUSEMOVE => {
                    if !st.tracking_mouse {
                        let mut tme = TRACKMOUSEEVENT {
                            cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                            dwFlags: TME_LEAVE,
                            hwndTrack: hwnd,
                            dwHoverTime: 0,
                        };
                        let _ = TrackMouseEvent(&mut tme);
                        st.tracking_mouse = true;
                    }
                    let x = px_to_dip((lparam.0 & 0xFFFF) as i16 as i32, st.surface.dpi);
                    let y = px_to_dip(((lparam.0 >> 16) & 0xFFFF) as i16 as i32, st.surface.dpi);
                    let new_hov = st.items.iter().position(|it| it.rect.contains(x, y));
                    if new_hov != st.hovered {
                        st.hovered = new_hov;
                        ensure_menu_pacer(hwnd, st);
                    }
                    handled = Some(LRESULT(0));
                }
                WM_MOUSELEAVE => {
                    st.tracking_mouse = false;
                    if st.hovered.is_some() || st.pressed.is_some() {
                        st.hovered = None;
                        st.pressed = None;
                        ensure_menu_pacer(hwnd, st);
                    }
                    handled = Some(LRESULT(0));
                }
                WM_LBUTTONDOWN => {
                    let x = px_to_dip((lparam.0 & 0xFFFF) as i16 as i32, st.surface.dpi);
                    let y = px_to_dip(((lparam.0 >> 16) & 0xFFFF) as i16 as i32, st.surface.dpi);
                    st.pressed = st.items.iter().position(|it| it.rect.contains(x, y));
                    ensure_menu_pacer(hwnd, st);
                    handled = Some(LRESULT(0));
                }
                WM_LBUTTONUP => {
                    let x = px_to_dip((lparam.0 & 0xFFFF) as i16 as i32, st.surface.dpi);
                    let y = px_to_dip(((lparam.0 >> 16) & 0xFFFF) as i16 as i32, st.surface.dpi);
                    let hit = st.items.iter().position(|it| it.rect.contains(x, y));
                    if let (Some(p), Some(h)) = (st.pressed.take(), hit) {
                        if p == h {
                            post_action = Some((st.owner_hwnd, st.items[h].action));
                            destroy_win = true;
                        }
                    }
                    if !destroy_win {
                        ensure_menu_pacer(hwnd, st);
                    }
                    handled = Some(LRESULT(0));
                }
                WM_DESTROY => {
                    st.pacer = None;
                    ACTIVE_MENU_HWND.with(|cell| {
                        if *cell.borrow() == Some(hwnd) {
                            *cell.borrow_mut() = None;
                        }
                    });
                }
                _ => {}
            }
        }

        // DestroyWindow synchronously invokes WM_NCDESTROY (which frees `ptr`), so run strictly after `&mut` drops
        if destroy_win {
            let _ = DestroyWindow(hwnd);
        }
        if let Some((owner, action)) = post_action {
            let _ = PostMessageW(owner, WM_MENU_ACTION, WPARAM(action), LPARAM(0));
        }
        if let Some(res) = handled {
            return res;
        }
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}
