//! Full-virtual-screen freeze-frame capture overlay rendered on Direct2D.
//! - Single BGRA32 buffer (dropped immediately on overlay close).
//! - 8 resize handles + full-edge resizing + 18px panel clearance.
//! - Exact 5 annotation tools: Select, Pen, Line, Arrow, Blur + Color/Thickness popover + Undo/Redo.
//! - Exact bottom action bar order:
//!   Запись, Звук, Микрофон | Весь экран, Сохранить, Копировать | Закрыть.

use ssr_core::annotations::{
    compute_arrow_geometry, AnnotationHistory, AnnotationItem, AnnotationTool, PointF, RectF,
    RgbaColor,
};
use ssr_core::image_export::{render_annotated_region, BgraFrame};
use ssr_core::region::CaptureRegion;
use ssr_core::settings::to_wide_null;
use ssr_ui::d2d::{create_bitmap_from_bgra, D2dContext};
use ssr_ui::iconoir::{IconCache, IconName};
use ssr_ui::theme;
use ssr_ui::widgets::{
    draw_button, draw_divider_h, draw_divider_v, draw_panel_surface, draw_text, fill_rounded_rect,
    stroke_rounded_rect, ButtonStyle, UiRect,
};
use ssr_ui::win32_window::{module_handle, px_to_dip, register_window_class, window_dpi};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_END_CLOSED, D2D_POINT_2F, D2D_RECT_F,
};
use windows::Win32::Graphics::Direct2D::{
    ID2D1Bitmap, ID2D1Geometry, ID2D1HwndRenderTarget, ID2D1RenderTarget,
    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, D2D1_ELLIPSE,
};
use windows::Win32::Graphics::Gdi::{InvalidateRect, ValidateRect};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, VK_CONTROL, VK_DELETE, VK_ESCAPE, VK_RETURN,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
    GetWindowLongPtrW, LoadCursorW, PostQuitMessage, SetCursor, SetForegroundWindow,
    SetWindowLongPtrW, ShowWindow, TranslateMessage, GWLP_USERDATA, IDC_ARROW, IDC_CROSS, IDC_HAND,
    IDC_SIZEALL, IDC_SIZENESW, IDC_SIZENS, IDC_SIZENWSE, IDC_SIZEWE, MSG, SW_SHOW, WM_DESTROY,
    WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_NCDESTROY, WM_PAINT,
    WM_RBUTTONUP, WM_SETCURSOR, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

const OVERLAY_CLASS: &str = "SeShotRec_SelectionOverlay";

pub enum OverlayOutcome {
    Cancelled,
    Copy {
        image: BgraFrame,
        record_system_audio: bool,
        record_microphone: bool,
    },
    Save {
        image: BgraFrame,
        quick_save: bool,
        record_system_audio: bool,
        record_microphone: bool,
    },
    StartRecording {
        region_px: CaptureRegion,
        record_system_audio: bool,
        record_microphone: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DragMode {
    None,
    Creating,
    Moving,
    ResizeNW,
    ResizeN,
    ResizeNE,
    ResizeE,
    ResizeSE,
    ResizeS,
    ResizeSW,
    ResizeW,
    Drawing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UiHit {
    Tool(AnnotationTool),
    ColorBtn,
    Undo,
    Redo,
    Record,
    Sound,
    Mic,
    Fullscreen,
    Save,
    Copy,
    Close,
    ColorSwatch(usize),
    ThicknessSwatch(usize),
}

struct OverlayButton {
    hit: UiHit,
    rect: UiRect,
    icon: Option<IconName>,
    label: &'static str,
}

struct OverlayState {
    virtual_bounds: CaptureRegion,
    screen: BgraFrame,
    dpi: f32,
    width_dip: f32,
    height_dip: f32,

    ctx: D2dContext,
    rt: ID2D1HwndRenderTarget,
    bg_bitmap: ID2D1Bitmap,
    icons: IconCache,

    has_selection: bool,
    selection: UiRect, // in DIPs relative to overlay top-left
    drag_mode: DragMode,
    drag_anchor: (f32, f32),
    drag_start_sel: UiRect,

    active_tool: AnnotationTool,
    active_color: RgbaColor,
    active_thickness: f64,
    color_popover_open: bool,

    history: AnnotationHistory,
    active_item: Option<AnnotationItem>,

    record_system_audio: bool,
    record_microphone: bool,
    quick_save_on_ctrl_s: bool,
    on_audio_changed: Option<Box<dyn FnMut(bool, bool)>>,

    // Cached layout rects for hit testing
    tool_panel_rect: UiRect,
    action_panel_rect: UiRect,
    popover_rect: UiRect,
    buttons: Vec<OverlayButton>,
    swatch_rects: Vec<(UiHit, UiRect)>,

    hovered: Option<UiHit>,
    pressed: Option<UiHit>,
    last_mouse: (f32, f32),

    outcome: Option<OverlayOutcome>,
}

/// Runs the freeze-frame capture overlay modally on the UI thread, dropping all GPU/pixel buffers
/// before returning `OverlayOutcome`.
pub fn run_selection_overlay<F>(
    virtual_bounds: CaptureRegion,
    screen: BgraFrame,
    record_system_audio: bool,
    record_microphone: bool,
    quick_save_on_ctrl_s: bool,
    on_audio_changed: F,
) -> OverlayOutcome
where
    F: FnMut(bool, bool) + 'static,
{
    let _ = register_window_class(OVERLAY_CLASS, Some(overlay_wnd_proc));
    let Ok(ctx) = D2dContext::new() else {
        return OverlayOutcome::Cancelled;
    };

    let cls = to_wide_null(OVERLAY_CLASS);
    let hwnd = match unsafe {
        CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            PCWSTR(cls.as_ptr()),
            PCWSTR::null(),
            WS_POPUP,
            virtual_bounds.x,
            virtual_bounds.y,
            virtual_bounds.width,
            virtual_bounds.height,
            None,
            None,
            module_handle(),
            None,
        )
    } {
        Ok(h) => h,
        Err(_) => return OverlayOutcome::Cancelled,
    };

    let dpi = window_dpi(hwnd);
    let Ok(rt) = ctx.create_hwnd_target(
        hwnd,
        virtual_bounds.width as u32,
        virtual_bounds.height as u32,
        dpi,
    ) else {
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
        return OverlayOutcome::Cancelled;
    };

    let base_rt: ID2D1RenderTarget = rt.clone().into();
    let Ok(bg_bitmap) = create_bitmap_from_bgra(&base_rt, screen.width, screen.height, &screen.pixels) else {
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
        return OverlayOutcome::Cancelled;
    };

    let width_dip = px_to_dip(virtual_bounds.width, dpi);
    let height_dip = px_to_dip(virtual_bounds.height, dpi);

    let mut state = Box::new(OverlayState {
        virtual_bounds,
        screen,
        dpi,
        width_dip,
        height_dip,
        ctx,
        rt,
        bg_bitmap,
        icons: IconCache::new(),
        has_selection: false,
        selection: UiRect::default(),
        drag_mode: DragMode::None,
        drag_anchor: (0.0, 0.0),
        drag_start_sel: UiRect::default(),
        active_tool: AnnotationTool::Select,
        active_color: theme::ANNOTATION_COLORS[0],
        active_thickness: theme::ANNOTATION_THICKNESSES[1],
        color_popover_open: false,
        history: AnnotationHistory::default(),
        active_item: None,
        record_system_audio,
        record_microphone,
        quick_save_on_ctrl_s,
        on_audio_changed: Some(Box::new(on_audio_changed)),
        tool_panel_rect: UiRect::default(),
        action_panel_rect: UiRect::default(),
        popover_rect: UiRect::default(),
        buttons: Vec::new(),
        swatch_rects: Vec::new(),
        hovered: None,
        pressed: None,
        last_mouse: (0.0, 0.0),
        outcome: None,
    });

    let ptr: *mut OverlayState = &mut *state;
    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, ptr as isize);
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        let _ = InvalidateRect(hwnd, None, false);

        // Modal message loop strictly scoped to this overlay session
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
    }

    state.outcome.take().unwrap_or(OverlayOutcome::Cancelled)
}

impl OverlayState {
    fn selection_to_px(&self) -> CaptureRegion {
        let sx = self.virtual_bounds.width as f64 / self.width_dip.max(1.0) as f64;
        let sy = self.virtual_bounds.height as f64 / self.height_dip.max(1.0) as f64;
        let x = self.virtual_bounds.x + (self.selection.x as f64 * sx).round() as i32;
        let y = self.virtual_bounds.y + (self.selection.y as f64 * sy).round() as i32;
        let w = (self.selection.w as f64 * sx).round().max(1.0) as i32;
        let h = (self.selection.h as f64 * sy).round().max(1.0) as i32;
        CaptureRegion::new(x, y, w, h)
    }

    fn export_annotated(&self) -> BgraFrame {
        let region_px = self.selection_to_px();
        let sel_dip = RectF::new(
            self.selection.x as f64,
            self.selection.y as f64,
            self.selection.w as f64,
            self.selection.h as f64,
        );
        render_annotated_region(
            &self.screen,
            (self.virtual_bounds.x, self.virtual_bounds.y),
            region_px,
            sel_dip,
            self.history.items(),
        )
    }

    fn select_fullscreen(&mut self) {
        self.has_selection = true;
        self.selection = UiRect::new(0.0, 0.0, self.width_dip, self.height_dip);
        self.color_popover_open = false;
        self.recompute_layout();
    }

    fn finish(&mut self, hwnd: HWND, outcome: OverlayOutcome) {
        self.outcome = Some(outcome);
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
    }

    fn finish_copy(&mut self, hwnd: HWND) {
        if !self.has_selection || self.selection.w < 2.0 || self.selection.h < 2.0 {
            return;
        }
        let image = self.export_annotated();
        self.finish(
            hwnd,
            OverlayOutcome::Copy {
                image,
                record_system_audio: self.record_system_audio,
                record_microphone: self.record_microphone,
            },
        );
    }

    fn finish_save(&mut self, hwnd: HWND, quick_save: bool) {
        if !self.has_selection || self.selection.w < 2.0 || self.selection.h < 2.0 {
            return;
        }
        let image = self.export_annotated();
        self.finish(
            hwnd,
            OverlayOutcome::Save {
                image,
                quick_save,
                record_system_audio: self.record_system_audio,
                record_microphone: self.record_microphone,
            },
        );
    }

    fn finish_record(&mut self, hwnd: HWND) {
        if !self.has_selection || self.selection.w < 2.0 || self.selection.h < 2.0 {
            return;
        }
        let region_px = self.selection_to_px().to_even_video_region(self.virtual_bounds);
        self.finish(
            hwnd,
            OverlayOutcome::StartRecording {
                region_px,
                record_system_audio: self.record_system_audio,
                record_microphone: self.record_microphone,
            },
        );
    }

    fn recompute_layout(&mut self) {
        self.buttons.clear();
        self.swatch_rects.clear();
        if !self.has_selection || self.selection.w < 4.0 || self.selection.h < 4.0 {
            self.tool_panel_rect = UiRect::default();
            self.action_panel_rect = UiRect::default();
            self.popover_rect = UiRect::default();
            return;
        }

        // Exact 18px clearance from selection border so resize handles never collide with toolbars!
        const GAP: f32 = 18.0;
        const MARGIN: f32 = 12.0;
        const PAD: f32 = 6.0;

        // 1. Vertical Tool Panel (right of selection, flips left or inside if off-screen)
        let tool_w = 124.0f32;
        let row_h = 30.0f32;
        let row_gap = 2.0f32;
        let tool_h = PAD * 2.0 + 8.0 * row_h + 7.0 * row_gap + 10.0; // +10 for divider

        let mut tx = self.selection.right() + GAP;
        if tx + tool_w + MARGIN > self.width_dip {
            tx = self.selection.x - GAP - tool_w;
        }
        if tx < MARGIN {
            tx = (self.selection.right() - tool_w - 10.0).clamp(MARGIN, self.width_dip - tool_w - MARGIN);
        }
        let ty = self
            .selection
            .bottom()
            .min(self.height_dip - MARGIN)
            - tool_h;
        let ty = ty.clamp(MARGIN, (self.height_dip - tool_h - MARGIN).max(MARGIN));
        self.tool_panel_rect = UiRect::new(tx, ty, tool_w, tool_h);

        let tool_defs: [(UiHit, Option<IconName>, &'static str, bool); 8] = [
            (UiHit::Tool(AnnotationTool::Select), Some(IconName::CursorPointer), "Курсор", false),
            (UiHit::Tool(AnnotationTool::Pen), Some(IconName::EditPencil), "Кисть", false),
            (UiHit::Tool(AnnotationTool::Line), Some(IconName::Slash), "Линия", false),
            (UiHit::Tool(AnnotationTool::Arrow), Some(IconName::ArrowUpRight), "Стрелка", false),
            (UiHit::Tool(AnnotationTool::Blur), Some(IconName::DotsGrid3x3), "Размытие", true),
            (UiHit::ColorBtn, None, "Цвет", false),
            (UiHit::Undo, Some(IconName::Undo), "Назад", false),
            (UiHit::Redo, Some(IconName::Redo), "Вперёд", false),
        ];

        let mut cy = ty + PAD;
        for (hit, icon, label, divider_after) in tool_defs {
            self.buttons.push(OverlayButton {
                hit,
                rect: UiRect::new(tx + PAD, cy, tool_w - PAD * 2.0, row_h),
                icon,
                label,
            });
            cy += row_h + row_gap;
            if divider_after {
                cy += 10.0;
            }
        }

        // 2. Horizontal Action Bar (below selection, exact button order!)
        // Order: Запись, Звук, Микрофон | Весь экран, Сохранить, Копировать | Закрыть
        let action_defs: [(UiHit, IconName, &'static str, f32, bool); 7] = [
            (UiHit::Record, IconName::VideoCamera, "Запись", 86.0, false),
            (
                UiHit::Sound,
                if self.record_system_audio { IconName::SoundHigh } else { IconName::SoundOff },
                "Звук",
                76.0,
                false,
            ),
            (
                UiHit::Mic,
                if self.record_microphone { IconName::Microphone } else { IconName::MicrophoneMute },
                "Микрофон",
                104.0,
                true,
            ),
            (UiHit::Fullscreen, IconName::Maximize, "Весь экран", 108.0, false),
            (UiHit::Save, IconName::FloppyDisk, "Сохранить", 106.0, false),
            (UiHit::Copy, IconName::Copy, "Копировать", 112.0, true),
            (UiHit::Close, IconName::Xmark, "Закрыть", 92.0, false),
        ];

        let btn_h = 32.0f32;
        let btn_gap = 4.0f32;
        let div_w = 13.0f32;
        let total_btns_w: f32 = action_defs.iter().map(|d| d.3).sum::<f32>()
            + (action_defs.len() as f32 - 1.0) * btn_gap
            + 2.0 * div_w;
        let action_w = total_btns_w + PAD * 2.0;
        let action_h = btn_h + PAD * 2.0;

        let ax = (self.selection.right() - action_w).clamp(MARGIN, (self.width_dip - action_w - MARGIN).max(MARGIN));
        let mut ay = self.selection.bottom() + GAP;
        if ay + action_h + MARGIN > self.height_dip {
            ay = self.selection.y - GAP - action_h;
        }
        if ay < MARGIN {
            ay = (self.height_dip - action_h - MARGIN).max(MARGIN);
        }
        self.action_panel_rect = UiRect::new(ax, ay, action_w, action_h);

        let mut cx = ax + PAD;
        for (hit, icon, label, bw, divider_after) in action_defs {
            self.buttons.push(OverlayButton {
                hit,
                rect: UiRect::new(cx, ay + PAD, bw, btn_h),
                icon: Some(icon),
                label,
            });
            cx += bw + btn_gap;
            if divider_after {
                cx += div_w;
            }
        }

        // 3. Color & Thickness Popover (anchored beside Tool Panel when open)
        if self.color_popover_open {
            let pop_w = 216.0f32;
            let pop_h = 96.0f32;
            let mut px = self.tool_panel_rect.x - 10.0 - pop_w;
            if px < MARGIN {
                px = self.tool_panel_rect.right() + 10.0;
            }
            let py = (self.tool_panel_rect.y + 165.0)
                .clamp(MARGIN, (self.height_dip - pop_h - MARGIN).max(MARGIN));
            self.popover_rect = UiRect::new(px, py, pop_w, pop_h);

            // 7 color circles row
            let sw_size = 24.0f32;
            let sw_gap = 4.0f32;
            let sw_total = 7.0 * sw_size + 6.0 * sw_gap;
            let sw_x0 = px + (pop_w - sw_total) * 0.5;
            let sw_y = py + 14.0;
            for i in 0..theme::ANNOTATION_COLORS.len() {
                self.swatch_rects.push((
                    UiHit::ColorSwatch(i),
                    UiRect::new(sw_x0 + i as f32 * (sw_size + sw_gap), sw_y, sw_size, sw_size),
                ));
            }

            // 4 thickness pills row
            let th_w = 42.0f32;
            let th_h = 28.0f32;
            let th_gap = 6.0f32;
            let th_total = 4.0 * th_w + 3.0 * th_gap;
            let th_x0 = px + (pop_w - th_total) * 0.5;
            let th_y = py + 54.0;
            for i in 0..theme::ANNOTATION_THICKNESSES.len() {
                self.swatch_rects.push((
                    UiHit::ThicknessSwatch(i),
                    UiRect::new(th_x0 + i as f32 * (th_w + th_gap), th_y, th_w, th_h),
                ));
            }
        } else {
            self.popover_rect = UiRect::default();
        }
    }

    fn hit_test_ui(&self, x: f32, y: f32) -> Option<UiHit> {
        if self.color_popover_open && self.popover_rect.contains(x, y) {
            for (hit, r) in &self.swatch_rects {
                if r.contains(x, y) {
                    return Some(*hit);
                }
            }
            return None;
        }
        for b in &self.buttons {
            if b.rect.contains(x, y) {
                return Some(b.hit);
            }
        }
        None
    }

    fn is_point_on_any_panel(&self, x: f32, y: f32) -> bool {
        if !self.has_selection {
            return false;
        }
        self.tool_panel_rect.contains(x, y)
            || self.action_panel_rect.contains(x, y)
            || (self.color_popover_open && self.popover_rect.contains(x, y))
    }

    fn hit_test_resize(&self, x: f32, y: f32) -> DragMode {
        if !self.has_selection || self.selection.w < 4.0 || self.selection.h < 4.0 {
            return DragMode::None;
        }
        let s = self.selection;
        let mx = s.x + s.w * 0.5;
        let my = s.y + s.h * 0.5;

        // Generous 11px handle hit radius + 5.5px edge strip (matches v1.0.5 bugfix!)
        const R: f32 = 11.0;
        const EDGE: f32 = 5.5;

        let near = |px: f32, py: f32| (x - px).hypot(y - py) <= R;
        if near(s.x, s.y) {
            return DragMode::ResizeNW;
        }
        if near(s.right(), s.y) {
            return DragMode::ResizeNE;
        }
        if near(s.right(), s.bottom()) {
            return DragMode::ResizeSE;
        }
        if near(s.x, s.bottom()) {
            return DragMode::ResizeSW;
        }
        if near(mx, s.y) {
            return DragMode::ResizeN;
        }
        if near(mx, s.bottom()) {
            return DragMode::ResizeS;
        }
        if near(s.x, my) {
            return DragMode::ResizeW;
        }
        if near(s.right(), my) {
            return DragMode::ResizeE;
        }

        if y >= s.y - EDGE && y <= s.y + EDGE && x >= s.x && x <= s.right() {
            return DragMode::ResizeN;
        }
        if y >= s.bottom() - EDGE && y <= s.bottom() + EDGE && x >= s.x && x <= s.right() {
            return DragMode::ResizeS;
        }
        if x >= s.x - EDGE && x <= s.x + EDGE && y >= s.y && y <= s.bottom() {
            return DragMode::ResizeW;
        }
        if x >= s.right() - EDGE && x <= s.right() + EDGE && y >= s.y && y <= s.bottom() {
            return DragMode::ResizeE;
        }

        if s.contains(x, y) && self.active_tool == AnnotationTool::Select {
            return DragMode::Moving;
        }
        DragMode::None
    }

    fn update_cursor(&self) {
        let (x, y) = self.last_mouse;
        let id = if self.hit_test_ui(x, y).is_some() {
            IDC_HAND
        } else if self.is_point_on_any_panel(x, y) {
            IDC_ARROW
        } else if !self.has_selection {
            IDC_CROSS
        } else {
            match self.hit_test_resize(x, y) {
                DragMode::ResizeNW | DragMode::ResizeSE => IDC_SIZENWSE,
                DragMode::ResizeNE | DragMode::ResizeSW => IDC_SIZENESW,
                DragMode::ResizeN | DragMode::ResizeS => IDC_SIZENS,
                DragMode::ResizeE | DragMode::ResizeW => IDC_SIZEWE,
                DragMode::Moving => IDC_SIZEALL,
                _ => {
                    if self.active_tool != AnnotationTool::Select && self.selection.contains(x, y) {
                        IDC_CROSS
                    } else {
                        IDC_CROSS
                    }
                }
            }
        };
        unsafe {
            if let Ok(cur) = LoadCursorW(None, id) {
                SetCursor(cur);
            }
        }
    }

    fn handle_ui_click(&mut self, hwnd: HWND, hit: UiHit) {
        match hit {
            UiHit::Tool(t) => {
                self.active_tool = t;
                self.color_popover_open = false;
                self.recompute_layout();
            }
            UiHit::ColorBtn => {
                self.color_popover_open = !self.color_popover_open;
                self.recompute_layout();
            }
            UiHit::ColorSwatch(i) => {
                if let Some(&c) = theme::ANNOTATION_COLORS.get(i) {
                    self.active_color = c;
                    if self.active_tool == AnnotationTool::Select || self.active_tool == AnnotationTool::Blur {
                        self.active_tool = AnnotationTool::Pen;
                    }
                }
            }
            UiHit::ThicknessSwatch(i) => {
                if let Some(&th) = theme::ANNOTATION_THICKNESSES.get(i) {
                    self.active_thickness = th;
                }
            }
            UiHit::Undo => {
                self.history.undo();
            }
            UiHit::Redo => {
                self.history.redo();
            }
            UiHit::Sound => {
                self.record_system_audio = !self.record_system_audio;
                if let Some(cb) = &mut self.on_audio_changed {
                    cb(self.record_system_audio, self.record_microphone);
                }
                self.recompute_layout();
            }
            UiHit::Mic => {
                self.record_microphone = !self.record_microphone;
                if let Some(cb) = &mut self.on_audio_changed {
                    cb(self.record_system_audio, self.record_microphone);
                }
                self.recompute_layout();
            }
            UiHit::Fullscreen => {
                self.select_fullscreen();
            }
            UiHit::Save => {
                self.finish_save(hwnd, false);
            }
            UiHit::Copy => {
                self.finish_copy(hwnd);
            }
            UiHit::Record => {
                self.finish_record(hwnd);
            }
            UiHit::Close => {
                self.finish(hwnd, OverlayOutcome::Cancelled);
            }
        }
    }

    fn render(&mut self) {
        let rt: ID2D1RenderTarget = self.rt.clone().into();
        unsafe {
            rt.BeginDraw();

            // 1. Draw frozen desktop screenshot
            let full_rect = D2D_RECT_F {
                left: 0.0,
                top: 0.0,
                right: self.width_dip,
                bottom: self.height_dip,
            };
            rt.DrawBitmap(
                &self.bg_bitmap,
                Some(&full_rect),
                1.0,
                D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                None,
            );

            // 2. Draw dim scrim around selection (4 strips — avoids path clip overhead!)
            if let Ok(scrim) = rt.CreateSolidColorBrush(&theme::OVERLAY_SCRIM, None) {
                if !self.has_selection {
                    rt.FillRectangle(&full_rect, &scrim);
                } else {
                    let s = self.selection;
                    // Top
                    rt.FillRectangle(
                        &D2D_RECT_F { left: 0.0, top: 0.0, right: self.width_dip, bottom: s.y },
                        &scrim,
                    );
                    // Bottom
                    rt.FillRectangle(
                        &D2D_RECT_F { left: 0.0, top: s.bottom(), right: self.width_dip, bottom: self.height_dip },
                        &scrim,
                    );
                    // Left
                    rt.FillRectangle(
                        &D2D_RECT_F { left: 0.0, top: s.y, right: s.x, bottom: s.bottom() },
                        &scrim,
                    );
                    // Right
                    rt.FillRectangle(
                        &D2D_RECT_F { left: s.right(), top: s.y, right: self.width_dip, bottom: s.bottom() },
                        &scrim,
                    );
                }
            }

            if !self.has_selection {
                // Top centered hint pill
                let hint_w = 430.0f32;
                let hint_h = 40.0f32;
                let hint = UiRect::new((self.width_dip - hint_w) * 0.5, 22.0, hint_w, hint_h);
                draw_panel_surface(&rt, hint, 12.0, true);
                self.icons.draw(
                    &rt,
                    &self.ctx,
                    IconName::Camera,
                    hint.x + 14.0,
                    hint.y + 12.0,
                    16.0,
                    theme::TEXT_SECONDARY,
                    1.65,
                );
                draw_text(
                    &rt,
                    &self.ctx,
                    UiRect::new(hint.x + 38.0, hint.y, hint.w - 48.0, hint.h),
                    "Выделите область мышью  ·  Ctrl+A весь экран  ·  Esc отмена",
                    &self.ctx.font_12_semi,
                    theme::TEXT_PRIMARY,
                    false,
                    false,
                );
            } else {
                // 3. Draw live annotations clipped to selection
                let clip_rect = self.selection.to_d2d();
                rt.PushAxisAlignedClip(&clip_rect, windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                for item in self.history.items() {
                    self.draw_annotation_preview(&rt, item);
                }
                if let Some(active) = &self.active_item {
                    self.draw_annotation_preview(&rt, active);
                }
                rt.PopAxisAlignedClip();

                // 4. Crisp selection frame + 8 handles
                let s = self.selection;
                if let Ok(border_brush) = rt.CreateSolidColorBrush(&theme::PRIMARY_CTA_BG, None) {
                    rt.DrawRectangle(&s.to_d2d(), &border_brush, 1.5, None);
                }
                let mx = s.x + s.w * 0.5;
                let my = s.y + s.h * 0.5;
                let handles = [
                    (s.x, s.y),
                    (mx, s.y),
                    (s.right(), s.y),
                    (s.right(), my),
                    (s.right(), s.bottom()),
                    (mx, s.bottom()),
                    (s.x, s.bottom()),
                    (s.x, my),
                ];
                if let (Ok(fill_b), Ok(stroke_b)) = (
                    rt.CreateSolidColorBrush(&theme::WHITE, None),
                    rt.CreateSolidColorBrush(&theme::CANVAS_BG, None),
                ) {
                    for (hx, hy) in handles {
                        let e = D2D1_ELLIPSE {
                            point: D2D_POINT_2F { x: hx, y: hy },
                            radiusX: 4.5,
                            radiusY: 4.5,
                        };
                        rt.FillEllipse(&e, &fill_b);
                        rt.DrawEllipse(&e, &stroke_b, 1.5, None);
                    }
                }

                // 5. Dimensions badge above selection
                let reg_px = self.selection_to_px();
                let dim_text = format!("{} × {}", reg_px.width, reg_px.height);
                let (tw, _) = self.ctx.measure_text(&dim_text, &self.ctx.font_mono_12);
                let bw = tw + 22.0;
                let bh = 26.0;
                let bx = s.x.clamp(12.0, (self.width_dip - bw - 12.0).max(12.0));
                let by = if s.y >= bh + 12.0 { s.y - bh - 8.0 } else { s.y + 8.0 };
                let badge_rect = UiRect::new(bx, by, bw, bh);
                draw_panel_surface(&rt, badge_rect, 8.0, false);
                draw_text(
                    &rt,
                    &self.ctx,
                    badge_rect,
                    &dim_text,
                    &self.ctx.font_mono_12,
                    theme::TEXT_PRIMARY,
                    true,
                    false,
                );

                // 6. Floating Tool Panel & Action Bar (hidden only while actively creating selection)
                if self.drag_mode != DragMode::Creating {
                    self.draw_toolbars(&rt);
                }
            }

            let _ = rt.EndDraw(None, None);
        }
    }

    fn draw_annotation_preview(&self, rt: &ID2D1RenderTarget, item: &AnnotationItem) {
        let color = theme::color_from_rgba(item.color);
        let stroke = item.thickness as f32;

        unsafe {
            match item.tool {
                AnnotationTool::Select => {}
                AnnotationTool::Blur => {
                    let b = item.bounds();
                    let r = UiRect::new(b.x as f32, b.y as f32, b.width as f32, b.height as f32);
                    if r.w >= 2.0 && r.h >= 2.0 {
                        // Fast crisp mosaic preview matching final pixelation block grid
                        fill_rounded_rect(rt, r, 2.0, theme::color_argb(0xCC1E2026));
                        if let Ok(grid_b) = rt.CreateSolidColorBrush(&theme::color_argb(0x44FFFFFF), None) {
                            let step = 12.0f32;
                            let mut gx = r.x + step;
                            while gx < r.right() {
                                rt.DrawLine(
                                    D2D_POINT_2F { x: gx, y: r.y },
                                    D2D_POINT_2F { x: gx, y: r.bottom() },
                                    &grid_b,
                                    1.0,
                                    None,
                                );
                                gx += step;
                            }
                            let mut gy = r.y + step;
                            while gy < r.bottom() {
                                rt.DrawLine(
                                    D2D_POINT_2F { x: r.x, y: gy },
                                    D2D_POINT_2F { x: r.right(), y: gy },
                                    &grid_b,
                                    1.0,
                                    None,
                                );
                                gy += step;
                            }
                        }
                        stroke_rounded_rect(rt, r, 2.0, theme::PANEL_BORDER, 1.0);
                    }
                }
                AnnotationTool::Pen => {
                    if item.points.len() >= 2 {
                        if let Ok(brush) = rt.CreateSolidColorBrush(&color, None) {
                            for seg in item.points.windows(2) {
                                rt.DrawLine(
                                    D2D_POINT_2F { x: seg[0].x as f32, y: seg[0].y as f32 },
                                    D2D_POINT_2F { x: seg[1].x as f32, y: seg[1].y as f32 },
                                    &brush,
                                    stroke,
                                    &self.ctx.stroke_round,
                                );
                            }
                        }
                    }
                }
                AnnotationTool::Line => {
                    if let Ok(brush) = rt.CreateSolidColorBrush(&color, None) {
                        rt.DrawLine(
                            D2D_POINT_2F { x: item.start.x as f32, y: item.start.y as f32 },
                            D2D_POINT_2F { x: item.end.x as f32, y: item.end.y as f32 },
                            &brush,
                            stroke,
                            &self.ctx.stroke_round,
                        );
                    }
                }
                AnnotationTool::Arrow => {
                    if let Some(g) = compute_arrow_geometry(
                        item.start.x,
                        item.start.y,
                        item.end.x,
                        item.end.y,
                        item.thickness,
                        12.0,
                    ) {
                        if let Ok(brush) = rt.CreateSolidColorBrush(&color, None) {
                            rt.DrawLine(
                                D2D_POINT_2F { x: item.start.x as f32, y: item.start.y as f32 },
                                D2D_POINT_2F { x: g.shaft_end_x as f32, y: g.shaft_end_y as f32 },
                                &brush,
                                stroke,
                                &self.ctx.stroke_flat,
                            );
                            if let Ok(path) = self.ctx.factory.CreatePathGeometry() {
                                if let Ok(sink) = path.Open() {
                                    sink.BeginFigure(
                                        D2D_POINT_2F { x: item.end.x as f32, y: item.end.y as f32 },
                                        D2D1_FIGURE_BEGIN_FILLED,
                                    );
                                    sink.AddLine(D2D_POINT_2F {
                                        x: g.left_wing_x as f32,
                                        y: g.left_wing_y as f32,
                                    });
                                    sink.AddLine(D2D_POINT_2F {
                                        x: g.right_wing_x as f32,
                                        y: g.right_wing_y as f32,
                                    });
                                    sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                                    if sink.Close().is_ok() {
                                        let geo: ID2D1Geometry = path.into();
                                        rt.FillGeometry(&geo, &brush, None);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    fn draw_toolbars(&mut self, rt: &ID2D1RenderTarget) {
        draw_panel_surface(rt, self.tool_panel_rect, theme::RADIUS_PANEL, true);
        draw_panel_surface(rt, self.action_panel_rect, theme::RADIUS_PANEL, true);

        // Divider inside tool panel (after Blur)
        if let Some(blur_btn) = self.buttons.get(4) {
            draw_divider_h(
                rt,
                self.tool_panel_rect.x + 10.0,
                self.tool_panel_rect.right() - 10.0,
                blur_btn.rect.bottom() + 6.0,
            );
        }

        // Dividers inside action bar (after Mic and after Copy)
        for idx in [10usize, 13usize] {
            if let Some(b) = self.buttons.get(idx) {
                let dx = b.rect.right() + 8.5;
                draw_divider_v(
                    rt,
                    dx,
                    self.action_panel_rect.y + 10.0,
                    self.action_panel_rect.bottom() - 10.0,
                );
            }
        }

        for b in &self.buttons {
            let is_hov = self.hovered == Some(b.hit);
            let is_prs = self.pressed == Some(b.hit);
            let mut enabled = true;
            let mut align_left = false;

            let style = match b.hit {
                UiHit::Tool(t) => {
                    align_left = true;
                    if self.active_tool == t {
                        ButtonStyle::ActivePill
                    } else {
                        ButtonStyle::Ghost
                    }
                }
                UiHit::ColorBtn => {
                    align_left = true;
                    if self.color_popover_open {
                        ButtonStyle::ActivePill
                    } else {
                        ButtonStyle::Ghost
                    }
                }
                UiHit::Undo => {
                    align_left = true;
                    enabled = self.history.can_undo();
                    ButtonStyle::Ghost
                }
                UiHit::Redo => {
                    align_left = true;
                    enabled = self.history.can_redo();
                    ButtonStyle::Ghost
                }
                UiHit::Record => ButtonStyle::RecordDanger,
                UiHit::Sound => {
                    if self.record_system_audio {
                        ButtonStyle::AudioActive
                    } else {
                        ButtonStyle::AudioMuted
                    }
                }
                UiHit::Mic => {
                    if self.record_microphone {
                        ButtonStyle::AudioActive
                    } else {
                        ButtonStyle::AudioMuted
                    }
                }
                UiHit::Copy => ButtonStyle::PrimarySatin,
                UiHit::Close => {
                    if is_hov || is_prs {
                        ButtonStyle::DangerSubtle
                    } else {
                        ButtonStyle::Ghost
                    }
                }
                _ => ButtonStyle::Ghost,
            };

            if b.hit == UiHit::ColorBtn {
                // Draw button background + custom color dot aligned with tool icons!
                draw_button(
                    rt,
                    &self.ctx,
                    &mut self.icons,
                    b.rect,
                    None,
                    "",
                    style,
                    is_hov,
                    is_prs,
                    true,
                    true,
                );
                let cx = b.rect.x + 17.5;
                let cy = b.rect.y + b.rect.h * 0.5;
                let col = theme::color_from_rgba(self.active_color);
                unsafe {
                    if let (Ok(fill), Ok(ring)) = (
                        rt.CreateSolidColorBrush(&col, None),
                        rt.CreateSolidColorBrush(&theme::TEXT_SECONDARY, None),
                    ) {
                        let e = D2D1_ELLIPSE {
                            point: D2D_POINT_2F { x: cx, y: cy },
                            radiusX: 6.5,
                            radiusY: 6.5,
                        };
                        rt.FillEllipse(&e, &fill);
                        rt.DrawEllipse(&e, &ring, 1.4, None);
                    }
                }
                draw_text(
                    rt,
                    &self.ctx,
                    UiRect::new(b.rect.x + 32.0, b.rect.y, b.rect.w - 36.0, b.rect.h),
                    b.label,
                    &self.ctx.font_12,
                    theme::TEXT_PRIMARY,
                    false,
                    false,
                );
            } else {
                draw_button(
                    rt,
                    &self.ctx,
                    &mut self.icons,
                    b.rect,
                    b.icon,
                    b.label,
                    style,
                    is_hov,
                    is_prs,
                    enabled,
                    align_left,
                );
            }
        }

        // Color & Thickness Popover
        if self.color_popover_open {
            draw_panel_surface(rt, self.popover_rect, theme::RADIUS_PANEL, true);
            for &(hit, r) in &self.swatch_rects {
                let is_hov = self.hovered == Some(hit);
                match hit {
                    UiHit::ColorSwatch(i) => {
                        let c = theme::ANNOTATION_COLORS[i];
                        let selected = c == self.active_color;
                        let cx = r.x + r.w * 0.5;
                        let cy = r.y + r.h * 0.5;
                        unsafe {
                            if selected || is_hov {
                                let ring_col = if selected { theme::WHITE } else { theme::FOCUS_BORDER };
                                if let Ok(ring) = rt.CreateSolidColorBrush(&ring_col, None) {
                                    rt.DrawEllipse(
                                        &D2D1_ELLIPSE {
                                            point: D2D_POINT_2F { x: cx, y: cy },
                                            radiusX: 10.5,
                                            radiusY: 10.5,
                                        },
                                        &ring,
                                        1.8,
                                        None,
                                    );
                                }
                            }
                            if let Ok(fill) = rt.CreateSolidColorBrush(&theme::color_from_rgba(c), None) {
                                rt.FillEllipse(
                                    &D2D1_ELLIPSE {
                                        point: D2D_POINT_2F { x: cx, y: cy },
                                        radiusX: 7.5,
                                        radiusY: 7.5,
                                    },
                                    &fill,
                                );
                            }
                        }
                    }
                    UiHit::ThicknessSwatch(i) => {
                        let th = theme::ANNOTATION_THICKNESSES[i];
                        let selected = (th - self.active_thickness).abs() < 0.2;
                        let bg = if selected {
                            theme::ACTIVE_PILL_BG
                        } else if is_hov {
                            theme::HOVER_BG
                        } else {
                            theme::CONTROL_BG
                        };
                        let border = if selected {
                            theme::FOCUS_BORDER
                        } else {
                            theme::HAIRLINE_BORDER
                        };
                        fill_rounded_rect(rt, r, 7.0, bg);
                        stroke_rounded_rect(rt, r, 7.0, border, 1.0);
                        let dot_r = (th as f32 * 0.65).clamp(2.0, 6.0);
                        unsafe {
                            if let Ok(dot) = rt.CreateSolidColorBrush(&theme::TEXT_PRIMARY, None) {
                                rt.FillEllipse(
                                    &D2D1_ELLIPSE {
                                        point: D2D_POINT_2F {
                                            x: r.x + r.w * 0.5,
                                            y: r.y + r.h * 0.5,
                                        },
                                        radiusX: dot_r,
                                        radiusY: dot_r,
                                    },
                                    &dot,
                                );
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
    }
}

unsafe extern "system" fn overlay_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut OverlayState;
    if !ptr.is_null() {
        let st = &mut *ptr;
        match msg {
            WM_ERASEBKGND => return LRESULT(1),
            WM_PAINT => {
                st.render();
                let _ = ValidateRect(hwnd, None);
                return LRESULT(0);
            }
            WM_SETCURSOR => {
                st.update_cursor();
                return LRESULT(1);
            }
            WM_KEYDOWN => {
                let vk = wparam.0 as u16;
                let ctrl = (GetKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0;
                if vk == VK_ESCAPE.0 {
                    st.finish(hwnd, OverlayOutcome::Cancelled);
                    return LRESULT(0);
                } else if ctrl && vk == b'A' as u16 {
                    st.select_fullscreen();
                    let _ = InvalidateRect(hwnd, None, false);
                    return LRESULT(0);
                } else if (ctrl && vk == b'C' as u16) || vk == VK_RETURN.0 {
                    st.finish_copy(hwnd);
                    return LRESULT(0);
                } else if ctrl && vk == b'S' as u16 {
                    st.finish_save(hwnd, st.quick_save_on_ctrl_s);
                    return LRESULT(0);
                } else if ctrl && vk == b'Z' as u16 {
                    st.history.undo();
                    let _ = InvalidateRect(hwnd, None, false);
                    return LRESULT(0);
                } else if ctrl && vk == b'Y' as u16 {
                    st.history.redo();
                    let _ = InvalidateRect(hwnd, None, false);
                    return LRESULT(0);
                } else if vk == VK_DELETE.0 {
                    st.has_selection = false;
                    st.history.clear();
                    st.color_popover_open = false;
                    st.recompute_layout();
                    let _ = InvalidateRect(hwnd, None, false);
                    return LRESULT(0);
                }
            }
            WM_RBUTTONUP => {
                if st.color_popover_open {
                    st.color_popover_open = false;
                    st.recompute_layout();
                    let _ = InvalidateRect(hwnd, None, false);
                } else {
                    st.finish(hwnd, OverlayOutcome::Cancelled);
                }
                return LRESULT(0);
            }
            WM_LBUTTONDOWN => {
                let x = px_to_dip((lparam.0 & 0xFFFF) as i16 as i32, st.dpi);
                let y = px_to_dip(((lparam.0 >> 16) & 0xFFFF) as i16 as i32, st.dpi);
                st.last_mouse = (x, y);

                if let Some(hit) = st.hit_test_ui(x, y) {
                    st.pressed = Some(hit);
                    let _ = InvalidateRect(hwnd, None, false);
                    return LRESULT(0);
                }

                if st.is_point_on_any_panel(x, y) {
                    return LRESULT(0);
                }

                if st.color_popover_open {
                    st.color_popover_open = false;
                    st.recompute_layout();
                }

                SetCapture(hwnd);
                st.drag_anchor = (x, y);
                st.drag_start_sel = st.selection;

                let resize_hit = st.hit_test_resize(x, y);
                if resize_hit != DragMode::None {
                    st.drag_mode = resize_hit;
                } else if st.has_selection
                    && st.active_tool != AnnotationTool::Select
                    && st.selection.contains(x, y)
                {
                    st.drag_mode = DragMode::Drawing;
                    st.active_item = Some(AnnotationItem::new(
                        st.active_tool,
                        st.active_color,
                        st.active_thickness,
                        PointF::new(x as f64, y as f64),
                    ));
                } else {
                    st.has_selection = true;
                    st.history.clear();
                    st.selection = UiRect::new(x, y, 0.0, 0.0);
                    st.drag_mode = DragMode::Creating;
                }
                let _ = InvalidateRect(hwnd, None, false);
                return LRESULT(0);
            }
            WM_MOUSEMOVE => {
                let x = px_to_dip((lparam.0 & 0xFFFF) as i16 as i32, st.dpi)
                    .clamp(0.0, st.width_dip);
                let y = px_to_dip(((lparam.0 >> 16) & 0xFFFF) as i16 as i32, st.dpi)
                    .clamp(0.0, st.height_dip);
                st.last_mouse = (x, y);

                match st.drag_mode {
                    DragMode::None => {
                        let new_hov = st.hit_test_ui(x, y);
                        if new_hov != st.hovered {
                            st.hovered = new_hov;
                            let _ = InvalidateRect(hwnd, None, false);
                        }
                        st.update_cursor();
                    }
                    DragMode::Creating => {
                        let (ax, ay) = st.drag_anchor;
                        st.selection = UiRect::new(
                            ax.min(x),
                            ay.min(y),
                            (x - ax).abs(),
                            (y - ay).abs(),
                        );
                        let _ = InvalidateRect(hwnd, None, false);
                    }
                    DragMode::Moving => {
                        let dx = x - st.drag_anchor.0;
                        let dy = y - st.drag_anchor.1;
                        let s = st.drag_start_sel;
                        let nx = (s.x + dx).clamp(0.0, (st.width_dip - s.w).max(0.0));
                        let ny = (s.y + dy).clamp(0.0, (st.height_dip - s.h).max(0.0));
                        st.selection = UiRect::new(nx, ny, s.w, s.h);
                        st.recompute_layout();
                        let _ = InvalidateRect(hwnd, None, false);
                    }
                    DragMode::Drawing => {
                        if let Some(item) = &mut st.active_item {
                            let cx = x.clamp(st.selection.x, st.selection.right()) as f64;
                            let cy = y.clamp(st.selection.y, st.selection.bottom()) as f64;
                            let pt = PointF::new(cx, cy);
                            item.end = pt;
                            if item.tool == AnnotationTool::Pen {
                                if let Some(last) = item.points.last() {
                                    if (last.x - cx).hypot(last.y - cy) >= 1.5 {
                                        item.points.push(pt);
                                    }
                                }
                            }
                            let _ = InvalidateRect(hwnd, None, false);
                        }
                    }
                    mode => {
                        let s = st.drag_start_sel;
                        let mut l = s.x;
                        let mut t = s.y;
                        let mut r = s.right();
                        let mut b = s.bottom();
                        const MIN_SZ: f32 = 16.0;

                        match mode {
                            DragMode::ResizeNW => {
                                l = x.min(r - MIN_SZ);
                                t = y.min(b - MIN_SZ);
                            }
                            DragMode::ResizeN => t = y.min(b - MIN_SZ),
                            DragMode::ResizeNE => {
                                r = x.max(l + MIN_SZ);
                                t = y.min(b - MIN_SZ);
                            }
                            DragMode::ResizeE => r = x.max(l + MIN_SZ),
                            DragMode::ResizeSE => {
                                r = x.max(l + MIN_SZ);
                                b = y.max(t + MIN_SZ);
                            }
                            DragMode::ResizeS => b = y.max(t + MIN_SZ),
                            DragMode::ResizeSW => {
                                l = x.min(r - MIN_SZ);
                                b = y.max(t + MIN_SZ);
                            }
                            DragMode::ResizeW => l = x.min(r - MIN_SZ),
                            _ => {}
                        }
                        st.selection = UiRect::new(l, t, (r - l).max(MIN_SZ), (b - t).max(MIN_SZ));
                        st.recompute_layout();
                        let _ = InvalidateRect(hwnd, None, false);
                    }
                }
                return LRESULT(0);
            }
            WM_LBUTTONUP => {
                let x = px_to_dip((lparam.0 & 0xFFFF) as i16 as i32, st.dpi);
                let y = px_to_dip(((lparam.0 >> 16) & 0xFFFF) as i16 as i32, st.dpi);

                if let Some(pressed) = st.pressed.take() {
                    if st.hit_test_ui(x, y) == Some(pressed) {
                        st.handle_ui_click(hwnd, pressed);
                    }
                    let _ = InvalidateRect(hwnd, None, false);
                    return LRESULT(0);
                }

                if st.drag_mode != DragMode::None {
                    let _ = ReleaseCapture();
                    let finished = st.drag_mode;
                    st.drag_mode = DragMode::None;

                    if finished == DragMode::Creating {
                        if st.selection.w < 8.0 || st.selection.h < 8.0 {
                            st.has_selection = false;
                        }
                        st.recompute_layout();
                    } else if finished == DragMode::Drawing {
                        if let Some(item) = st.active_item.take() {
                            let b = item.bounds();
                            let valid = if item.tool == AnnotationTool::Pen {
                                item.points.len() >= 2
                            } else {
                                b.width >= 2.0 || b.height >= 2.0
                            };
                            if valid {
                                st.history.add(item);
                            }
                        }
                    }
                    let _ = InvalidateRect(hwnd, None, false);
                }
                return LRESULT(0);
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                return LRESULT(0);
            }
            WM_NCDESTROY => {
                return LRESULT(0);
            }
            _ => {}
        }
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}
