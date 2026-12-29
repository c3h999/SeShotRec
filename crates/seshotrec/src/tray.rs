use crate::platform::primary_work_area;
use ssr_core::settings::to_wide_null;
use ssr_ui::d2d::D2dContext;
use ssr_ui::iconoir::{IconCache, IconName};
use ssr_ui::theme;
use ssr_ui::widgets::{draw_button, draw_divider_h, draw_panel_surface, ButtonStyle, UiRect};
use ssr_ui::win32_window::{
    dip_to_px, load_embedded_app_icon, module_handle, px_to_dip, register_window_class,
    window_dpi, LayeredSurface,
};
use std::cell::RefCell;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Direct2D::ID2D1RenderTarget;
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NOTIFYICONDATAW,
};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_ESCAPE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetCursorPos, GetWindowLongPtrW, PostMessageW,
    SetForegroundWindow, SetWindowLongPtrW, ShowWindow, GWLP_USERDATA, HICON, SW_SHOW, WM_ACTIVATE,
    WM_DESTROY, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
    WM_NCDESTROY, WS_EX_LAYERED, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

pub const WM_TRAY_CALLBACK: u32 = 0x8000 + 10; // WM_APP + 10
pub const WM_MENU_ACTION: u32 = 0x8000 + 11;

pub const MENU_ACTION_CAPTURE: usize = 1;
pub const MENU_ACTION_RECORD_FULLSCREEN: usize = 2;
pub const MENU_ACTION_OPEN_SCREENSHOTS: usize = 3;
pub const MENU_ACTION_OPEN_VIDEOS: usize = 4;
pub const MENU_ACTION_SETTINGS: usize = 5;
pub const MENU_ACTION_EXIT: usize = 6;

pub struct TrayIcon {
    hwnd: HWND,
    id: u32,
    icon: HICON,
    added: bool,
}

impl TrayIcon {
    pub fn new(hwnd: HWND) -> Self {
        let icon = load_embedded_app_icon();
        let mut tray = Self {
            hwnd,
            id: 1,
            icon,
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
            hIcon: self.icon,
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

    pub fn set_tooltip(&mut self, tip: &str) {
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
    }
}

// ============================================================
// Custom Studio Graphite Floating Tray Menu (Direct2D Layered)
// ============================================================

const TRAY_MENU_CLASS: &str = "SeShotRec_TrayMenuWindow";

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

    let pad = 12.0f32; // shadow margin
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
            0,
            0,
            10,
            10,
            None,
            None,
            module_handle(),
            None,
        )
    } {
        Ok(h) => h,
        Err(_) => return,
    };

    let dpi = window_dpi(hwnd);
    let w_px = dip_to_px(total_w, dpi);
    let h_px = dip_to_px(total_h, dpi);

    let Ok(surface) = LayeredSurface::new(&ctx, w_px, h_px, dpi) else {
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
        return;
    };

    let wa = primary_work_area();
    let mut x_px = cursor.x - w_px + dip_to_px(18.0, dpi);
    let mut y_px = cursor.y - h_px + dip_to_px(8.0, dpi);
    if x_px < wa.left {
        x_px = wa.left + 6;
    }
    if x_px + w_px > wa.right {
        x_px = wa.right - w_px - 6;
    }
    if y_px < wa.top {
        y_px = cursor.y + 4;
    }
    if y_px + h_px > wa.bottom {
        y_px = wa.bottom - h_px - 4;
    }

    let state = Box::new(TrayMenuState {
        owner_hwnd,
        ctx,
        icons: IconCache::new(),
        surface,
        panel_rect,
        items,
        dividers,
        hovered: None,
        pressed: None,
        tracking_mouse: false,
    });

    let state_ptr = Box::into_raw(state);
    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, state_ptr as isize);
        render_tray_menu(hwnd, &mut *state_ptr, Some(POINT { x: x_px, y: y_px }));
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
    }

    ACTIVE_MENU_HWND.with(|cell| {
        *cell.borrow_mut() = Some(hwnd);
    });
}

fn render_tray_menu(hwnd: HWND, st: &mut TrayMenuState, pos: Option<POINT>) {
    let panel = st.panel_rect;
    let items = &st.items;
    let dividers = &st.dividers;
    let hovered = st.hovered;
    let pressed = st.pressed;
    let ctx = &st.ctx;
    let icons = &mut st.icons;

    let _ = st.surface.draw_and_present(hwnd, pos, |dc_rt| {
        let rt: ID2D1RenderTarget = dc_rt.clone().into();
        unsafe {
            rt.Clear(Some(&theme::TRANSPARENT));
        }
        draw_panel_surface(&rt, panel, theme::RADIUS_PANEL, true);

        for &dy in dividers {
            draw_divider_h(&rt, panel.x + 12.0, panel.right() - 12.0, dy);
        }

        for (idx, item) in items.iter().enumerate() {
            let is_hov = hovered == Some(idx);
            let is_prs = pressed == Some(idx);
            let style = if item.danger {
                if is_hov || is_prs {
                    ButtonStyle::DangerSubtle
                } else {
                    ButtonStyle::Ghost
                }
            } else {
                ButtonStyle::Ghost
            };
            draw_button(
                &rt,
                ctx,
                icons,
                item.rect,
                Some(item.icon),
                item.label,
                style,
                is_hov,
                is_prs,
                true,
                true,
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
            WM_ACTIVATE => {
                if (wparam.0 & 0xFFFF) == 0 {
                    let _ = DestroyWindow(hwnd);
                }
                return LRESULT(0);
            }
            WM_KEYDOWN => {
                if wparam.0 as u16 == VK_ESCAPE.0 {
                    let _ = DestroyWindow(hwnd);
                    return LRESULT(0);
                }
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
                    render_tray_menu(hwnd, st, None);
                }
                return LRESULT(0);
            }
            WM_MOUSELEAVE => {
                st.tracking_mouse = false;
                if st.hovered.is_some() || st.pressed.is_some() {
                    st.hovered = None;
                    st.pressed = None;
                    render_tray_menu(hwnd, st, None);
                }
                return LRESULT(0);
            }
            WM_LBUTTONDOWN => {
                let x = px_to_dip((lparam.0 & 0xFFFF) as i16 as i32, st.surface.dpi);
                let y = px_to_dip(((lparam.0 >> 16) & 0xFFFF) as i16 as i32, st.surface.dpi);
                st.pressed = st.items.iter().position(|it| it.rect.contains(x, y));
                render_tray_menu(hwnd, st, None);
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
                render_tray_menu(hwnd, st, None);
                return LRESULT(0);
            }
            WM_DESTROY => {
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
