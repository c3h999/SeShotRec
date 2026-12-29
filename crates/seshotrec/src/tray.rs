use crate::platform::primary_work_area;
use ssr_core::settings::to_wide_null;
use ssr_ui::d2d::D2dContext;
use ssr_ui::iconoir::{IconCache, IconName};
use ssr_ui::theme;
use ssr_ui::widgets::{
    draw_button_smooth, draw_divider_h, draw_panel_surface, ButtonStyle, SmoothTracker, UiRect,
};
use ssr_ui::win32_window::{
    dip_to_px, load_embedded_app_icon, module_handle, px_to_dip, register_window_class,
    window_dpi, LayeredSurface, VsyncPacer,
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
    GetCursorPos, GetSystemMetrics, GetWindowLongPtrW, PostMessageW, SetForegroundWindow,
    SetWindowLongPtrW, ShowWindow, GWLP_USERDATA, HICON, ICONINFO, SM_CXSMICON, SW_SHOW,
    WM_ACTIVATE, WM_DESTROY, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_NCDESTROY,
    WS_EX_LAYERED, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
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

pub struct TrayIcon {
    hwnd: HWND,
    id: u32,
    icon_idle: HICON,
    icon_recording: HICON,
    icon_paused: HICON,
    current_icon: HICON,
    owns_custom_icons: bool,
    added: bool,
}

impl TrayIcon {
    pub fn new(hwnd: HWND) -> Self {
        let sz = unsafe { GetSystemMetrics(SM_CXSMICON) }.clamp(16, 64);
        let idle = create_optical_tray_icon(sz, TrayVisualState::Idle);
        let rec = create_optical_tray_icon(sz, TrayVisualState::Recording);
        let paused = create_optical_tray_icon(sz, TrayVisualState::Paused);

        let (icon_idle, icon_recording, icon_paused, owns) = match (idle, rec, paused) {
            (Some(i), Some(r), Some(p)) => (i, r, p, true),
            _ => {
                let fallback = load_embedded_app_icon();
                (fallback, fallback, fallback, false)
            }
        };

        let mut tray = Self {
            hwnd,
            id: 1,
            icon_idle,
            icon_recording,
            icon_paused,
            current_icon: icon_idle,
            owns_custom_icons: owns,
            added: false,
        };
        tray.add("SeShotRec — Скриншот и запись экрана");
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
        if self.owns_custom_icons {
            unsafe {
                let _ = DestroyIcon(self.icon_idle);
                let _ = DestroyIcon(self.icon_recording);
                let _ = DestroyIcon(self.icon_paused);
            }
        }
    }
}

/// Renders an ultra-crisp, pixel-grid-aligned optical-size tray icon (Option 1):
/// 4 bright satin titanium corner brackets (`#F3F4F6`) with a 1px dark contrast halo
/// (legible on both dark & light Windows taskbars) + crisp center lens dot
/// (crimson in Idle, vivid pulsing red in Recording, warm amber in Paused).
fn create_optical_tray_icon(size: i32, state: TrayVisualState) -> Option<HICON> {
    let s = size.max(16) as usize;
    let mut bgra = vec![0u8; s * s * 4];

    let set_px = |buf: &mut [u8], x: i32, y: i32, r: u8, g: u8, b: u8, a: u8| {
        if x < 0 || y < 0 || x >= s as i32 || y >= s as i32 {
            return;
        }
        let idx = ((y as usize) * s + (x as usize)) * 4;
        // Alpha-over blend in straight alpha
        let src_a = a as f32 / 255.0;
        let dst_a = buf[idx + 3] as f32 / 255.0;
        let out_a = src_a + dst_a * (1.0 - src_a);
        if out_a > 0.001 {
            let out_b = (b as f32 * src_a + buf[idx] as f32 * dst_a * (1.0 - src_a)) / out_a;
            let out_g = (g as f32 * src_a + buf[idx + 1] as f32 * dst_a * (1.0 - src_a)) / out_a;
            let out_r = (r as f32 * src_a + buf[idx + 2] as f32 * dst_a * (1.0 - src_a)) / out_a;
            buf[idx] = out_b.round().clamp(0.0, 255.0) as u8;
            buf[idx + 1] = out_g.round().clamp(0.0, 255.0) as u8;
            buf[idx + 2] = out_r.round().clamp(0.0, 255.0) as u8;
            buf[idx + 3] = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
        }
    };

    // Grid metrics proportional to icon size (exact integer pixels on 16/20/24/32px!)
    let pad = ((s as f32) * 0.06).round() as i32; // 1px on 16px, 2px on 32px
    let thick = ((s as f32) / 8.0).round().max(2.0) as i32; // 2px on 16px, 3px on 24px, 4px on 32px
    let arm = ((s as f32) * 0.34).round().max(5.0) as i32; // 5px on 16px, 8px on 24px, 11px on 32px
    let max_c = s as i32 - 1 - pad;

    // 1. Subtle dark rounded backing squircle so brackets & dot pop on light AND dark taskbars
    let cx = (s as f32 - 1.0) * 0.5;
    let cy = (s as f32 - 1.0) * 0.5;
    let half = (s as f32) * 0.5 - 0.5;
    let corner_r = (s as f32) * 0.24;
    for y in 0..s as i32 {
        for x in 0..s as i32 {
            let dx = (x as f32 - cx).abs() - (half - corner_r);
            let dy = (y as f32 - cy).abs() - (half - corner_r);
            let dist = dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - corner_r;
            if dist <= 0.5 {
                let cov = (0.5 - dist).clamp(0.0, 1.0);
                set_px(&mut bgra, x, y, 0x16, 0x18, 0x1E, (cov * 235.0) as u8);
            }
        }
    }

    // 2. Four crisp satin-white corner viewfinder brackets (exact pixel-aligned rectangles)
    let fill_rect = |buf: &mut [u8], x0: i32, y0: i32, x1: i32, y1: i32| {
        for yy in y0..=y1 {
            for xx in x0..=x1 {
                set_px(buf, xx, yy, 0xF3, 0xF4, 0xF6, 255);
            }
        }
    };
    let b_pad = pad + 1;
    let b_max = max_c - 1;
    // Top-left
    fill_rect(&mut bgra, b_pad, b_pad, b_pad + arm - 1, b_pad + thick - 1);
    fill_rect(&mut bgra, b_pad, b_pad, b_pad + thick - 1, b_pad + arm - 1);
    // Top-right
    fill_rect(&mut bgra, b_max - arm + 1, b_pad, b_max, b_pad + thick - 1);
    fill_rect(&mut bgra, b_max - thick + 1, b_pad, b_max, b_pad + arm - 1);
    // Bottom-left
    fill_rect(&mut bgra, b_pad, b_max - thick + 1, b_pad + arm - 1, b_max);
    fill_rect(&mut bgra, b_pad, b_max - arm + 1, b_pad + thick - 1, b_max);
    // Bottom-right
    fill_rect(&mut bgra, b_max - arm + 1, b_max - thick + 1, b_max, b_max);
    fill_rect(&mut bgra, b_max - thick + 1, b_max - arm + 1, b_max, b_max);

    // 3. Crisp center lens/status dot (anti-aliased SDF circle)
    let (dr, dg, db, radius) = match state {
        TrayVisualState::Idle => (0xE6u8, 0x45u8, 0x55u8, (s as f32) * 0.195),
        TrayVisualState::Recording => (0xFFu8, 0x3Bu8, 0x4Eu8, (s as f32) * 0.235),
        TrayVisualState::Paused => (0xECu8, 0xB8u8, 0x45u8, (s as f32) * 0.22),
    };
    for y in 0..s as i32 {
        for x in 0..s as i32 {
            let d = (x as f32 - cx).hypot(y as f32 - cy) - radius;
            if d < 0.75 {
                let cov = ((0.75 - d) / 1.5).clamp(0.0, 1.0);
                set_px(&mut bgra, x, y, dr, dg, db, (cov * 255.0) as u8);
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
        let st = &mut *ptr;
        match msg {
            WM_MENU_VSYNC => {
                let now = Instant::now();
                let dt = (now - st.last_tick).as_secs_f32().clamp(0.001, 0.05);
                st.last_tick = now;
                render_tray_menu(hwnd, st, dt);
                return LRESULT(0);
            }
            WM_ACTIVATE => {
                if (wparam.0 & 0xFFFF) == 0 {
                    let _ = DestroyWindow(hwnd);
                }
                return LRESULT(0);
            }
            WM_KEYDOWN if wparam.0 as u16 == VK_ESCAPE.0 => {
                let _ = DestroyWindow(hwnd);
                return LRESULT(0);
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
                return LRESULT(0);
            }
            WM_MOUSELEAVE => {
                st.tracking_mouse = false;
                if st.hovered.is_some() || st.pressed.is_some() {
                    st.hovered = None;
                    st.pressed = None;
                    ensure_menu_pacer(hwnd, st);
                }
                return LRESULT(0);
            }
            WM_LBUTTONDOWN => {
                let x = px_to_dip((lparam.0 & 0xFFFF) as i16 as i32, st.surface.dpi);
                let y = px_to_dip(((lparam.0 >> 16) & 0xFFFF) as i16 as i32, st.surface.dpi);
                st.pressed = st.items.iter().position(|it| it.rect.contains(x, y));
                ensure_menu_pacer(hwnd, st);
                return LRESULT(0);
            }
            WM_LBUTTONUP => {
                let x = px_to_dip((lparam.0 & 0xFFFF) as i16 as i32, st.surface.dpi);
                let y = px_to_dip(((lparam.0 >> 16) & 0xFFFF) as i16 as i32, st.surface.dpi);
                let hit = st.items.iter().position(|it| it.rect.contains(x, y));
                let owner = st.owner_hwnd;
                if let (Some(p), Some(h)) = (st.pressed, hit) {
                    if p == h {
                        let action = st.items[h].action;
                        let _ = DestroyWindow(hwnd);
                        let _ = PostMessageW(owner, WM_MENU_ACTION, WPARAM(action), LPARAM(0));
                        return LRESULT(0);
                    }
                }
                st.pressed = None;
                ensure_menu_pacer(hwnd, st);
                return LRESULT(0);
            }
            WM_DESTROY => {
                st.pacer = None;
                ACTIVE_MENU_HWND.with(|cell| {
                    if *cell.borrow() == Some(hwnd) {
                        *cell.borrow_mut() = None;
                    }
                });
            }
            WM_NCDESTROY => {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                drop(Box::from_raw(ptr));
                return LRESULT(0);
            }
            _ => {}
        }
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}
