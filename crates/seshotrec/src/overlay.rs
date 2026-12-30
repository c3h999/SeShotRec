//! Full-virtual-screen freeze-frame capture overlay rendered on Direct2D.
//! Matches SeShotRec v1.0.5 (`SelectionOverlayWindow.xaml` & `overlay.png`) 1-to-1:
//! - Frosted graphite HintBanner with brand logo + `Ctrl+A` / `Esc` keycap pills
//! - `#E2E6EE` 1.75px selection border + 8 rounded-square 9x9 handles (`r=3`) + 18px panel clearance
//! - Live pixelated Blur mosaic sampled directly from the captured screen buffer
//! - 136px DrawingToolbar with 5 tools + Color/Thickness 4x2 & 3-bar popover + Undo/Redo
//! - ActionToolbar with single filled Record CTA, Audio toggles, Expand/Save/Copy Ghost buttons, Close

use ssr_core::annotations::{
    compute_arrow_geometry, AnnotationHistory, AnnotationItem, AnnotationTool, PointF, RectF,
    RgbaColor,
};
use ssr_core::image_export::{render_annotated_region, BgraFrame};
use ssr_core::region::CaptureRegion;
use ssr_core::settings::to_wide_null;
use ssr_ui::d2d::{create_bitmap_from_bgra, decode_png_to_premul_bgra, D2dContext};
use ssr_ui::iconoir::{IconCache, IconName};
use ssr_ui::theme;
use ssr_ui::widgets::{
    draw_button_smooth, draw_divider_h, draw_divider_v, draw_panel_surface, draw_text,
    exp_approach, fill_rounded_rect, stroke_rounded_rect, ButtonStyle, SmoothTracker, UiRect,
};
use ssr_ui::win32_window::{
    module_handle, px_to_dip, register_window_class, run_vsync_modal_loop, window_dpi,
};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_END_CLOSED, D2D_POINT_2F, D2D_RECT_F,
};
use windows::Win32::Graphics::Direct2D::{
    ID2D1Bitmap, ID2D1Geometry, ID2D1HwndRenderTarget, ID2D1RenderTarget,
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, D2D1_ELLIPSE,
};
use windows::Win32::Graphics::Gdi::{InvalidateRect, ValidateRect};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, VK_CONTROL, VK_DELETE, VK_ESCAPE, VK_RETURN, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetWindowLongPtrW, LoadCursorW, SetCursor,
    SetForegroundWindow, SetWindowLongPtrW, ShowWindow, GWLP_USERDATA, IDC_ARROW, IDC_CROSS,
    IDC_HAND, IDC_SIZEALL, IDC_SIZENESW, IDC_SIZENS, IDC_SIZENWSE, IDC_SIZEWE, SW_SHOW,
    WM_CAPTURECHANGED, WM_DESTROY, WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MOUSEMOVE, WM_NCDESTROY, WM_PAINT, WM_RBUTTONUP, WM_SETCURSOR, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP,
};

const OVERLAY_CLASS: &str = "SeShotRec_SelectionOverlay";
const LOGO_SM_PNG_BYTES: &[u8] = include_bytes!("../../../assets/SeShotRec-sm.png");

pub enum OverlayOutcome {
    Cancelled,
    Copy {
        image: BgraFrame,
    },
    Save {
        image: BgraFrame,
        quick_save: bool,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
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
    logo_bitmap: Option<ID2D1Bitmap>,
    icons: IconCache,
    blur_cache: Vec<Vec<(D2D_RECT_F, D2D1_COLOR_F)>>,
    blur_cache_rev: u64,

    has_selection: bool,
    selection: UiRect,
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

    tool_panel_rect: UiRect,
    action_panel_rect: UiRect,
    popover_rect: UiRect,
    buttons: Vec<OverlayButton>,
    swatch_rects: Vec<(UiHit, UiRect)>,

    hovered: Option<UiHit>,
    pressed: Option<UiHit>,
    smooth: SmoothTracker<UiHit>,
    intro_t: f32,
    toolbar_t: f32,
    popover_t: f32,
    needs_anim: bool,
    dirty: bool,
    last_mouse: (f32, f32),

    closed: bool,
    pending_destroy: bool,
    outcome: Option<OverlayOutcome>,
}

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
    let Ok(bg_bitmap) =
        create_bitmap_from_bgra(&base_rt, screen.width, screen.height, &screen.pixels)
    else {
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
        return OverlayOutcome::Cancelled;
    };

    let logo_bitmap = decode_png_to_premul_bgra(LOGO_SM_PNG_BYTES)
        .ok()
        .and_then(|(w, h, px)| create_bitmap_from_bgra(&base_rt, w, h, &px).ok());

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
        logo_bitmap,
        icons: IconCache::new(),
        blur_cache: Vec::new(),
        blur_cache_rev: u64::MAX,
        has_selection: false,
        selection: UiRect::default(),
        drag_mode: DragMode::None,
        drag_anchor: (0.0, 0.0),
        drag_start_sel: UiRect::default(),
        active_tool: AnnotationTool::Select,
        active_color: theme::ANNOTATION_COLORS[0],
        active_thickness: theme::ANNOTATION_THICKNESSES[1], // 4.0px medium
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
        smooth: SmoothTracker::new(),
        intro_t: 0.0,
        toolbar_t: 0.0,
        popover_t: 0.0,
        needs_anim: true,
        dirty: true,
        last_mouse: (0.0, 0.0),
        closed: false,
        pending_destroy: false,
        outcome: None,
    });

    let ptr: *mut OverlayState = &mut *state;
    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, ptr as isize);
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        let _ = InvalidateRect(hwnd, None, false);

        run_vsync_modal_loop(
            || (*ptr).closed,
            || (*ptr).needs_anim || (*ptr).dirty,
            |dt| {
                let st = &mut *ptr;
                st.step_animations(dt);
                st.render();
                st.dirty = false;
            },
        );
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
    }

    state.outcome.take().unwrap_or(OverlayOutcome::Cancelled)
}

impl OverlayState {
    fn step_animations(&mut self, dt: f32) {
        let mut active = self.smooth.step(self.hovered, self.pressed, dt);

        let (ni, m1) = exp_approach(self.intro_t, 1.0, 22.0, dt, 0.004);
        self.intro_t = ni;
        active |= m1;

        let tb_target = if self.has_selection && self.drag_mode != DragMode::Creating { 1.0 } else { 0.0 };
        let (nt, m2) = exp_approach(self.toolbar_t, tb_target, 24.0, dt, 0.004);
        self.toolbar_t = nt;
        active |= m2;

        let pop_target = if self.color_popover_open { 1.0 } else { 0.0 };
        let (np, m3) = exp_approach(self.popover_t, pop_target, 26.0, dt, 0.004);
        self.popover_t = np;
        active |= m3;

        self.needs_anim = active;
    }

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

    fn finish(&mut self, outcome: OverlayOutcome) {
        self.outcome = Some(outcome);
        self.pending_destroy = true;
    }

    fn finish_copy(&mut self) {
        if !self.has_selection || self.selection.w < 2.0 || self.selection.h < 2.0 {
            return;
        }
        let image = self.export_annotated();
        self.finish(OverlayOutcome::Copy { image });
    }

    fn finish_save(&mut self, quick_save: bool) {
        if !self.has_selection || self.selection.w < 2.0 || self.selection.h < 2.0 {
            return;
        }
        let image = self.export_annotated();
        self.finish(OverlayOutcome::Save { image, quick_save });
    }

    fn finish_record(&mut self) {
        if !self.has_selection || self.selection.w < 2.0 || self.selection.h < 2.0 {
            return;
        }
        let region_px = self.selection_to_px().to_even_video_region(self.virtual_bounds);
        self.finish(OverlayOutcome::StartRecording {
            region_px,
            record_system_audio: self.record_system_audio,
            record_microphone: self.record_microphone,
        });
    }

    fn clear_panel_layout(&mut self) {
        self.buttons.clear();
        self.swatch_rects.clear();
        self.tool_panel_rect = UiRect::default();
        self.action_panel_rect = UiRect::default();
        self.popover_rect = UiRect::default();
        self.hovered = None;
        self.pressed = None;
    }

    fn recompute_layout(&mut self) {
        self.buttons.clear();
        self.swatch_rects.clear();
        if !self.has_selection
            || self.drag_mode == DragMode::Creating
            || self.selection.w < 4.0
            || self.selection.h < 4.0
        {
            self.tool_panel_rect = UiRect::default();
            self.action_panel_rect = UiRect::default();
            self.popover_rect = UiRect::default();
            return;
        }

        const PAD: f32 = 6.0;

        // 1. Measure DrawingToolbar (`MinWidth=136`, matching overlay.png 1-to-1)
        let tool_w = 136.0f32;
        let row_h = 32.0f32;
        let row_gap = 2.0f32;
        let tool_h = PAD * 2.0 + 8.0 * row_h + 7.0 * row_gap + 13.0;

        // 2. Measure ActionToolbar (exact order & Expand icon from overlay.png)
        // Запись | Звук | Микрофон | Весь экран | Сохранить | Копировать | Закрыть
        let action_defs: [(UiHit, IconName, &'static str, f32, bool); 7] = [
            (UiHit::Record, IconName::VideoCamera, "Запись", 88.0, false),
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
            (UiHit::Fullscreen, IconName::Expand, "Весь экран", 106.0, false),
            (UiHit::Save, IconName::FloppyDisk, "Сохранить", 104.0, false),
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
        let action_h = btn_h + 10.0; // Padding="6,5"

        let layout = compute_overlay_panel_layout(
            self.selection,
            self.width_dip,
            self.height_dip,
            (tool_w, tool_h),
            (action_w, action_h),
            self.color_popover_open,
        );
        self.tool_panel_rect = layout.tool_panel;
        self.action_panel_rect = layout.action_panel;
        self.popover_rect = layout.popover;

        let tx = self.tool_panel_rect.x;
        let ty = self.tool_panel_rect.y;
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
                cy += 13.0;
            }
        }

        let ax = self.action_panel_rect.x;
        let ay = self.action_panel_rect.y;
        let mut cx = ax + PAD;
        for (hit, icon, label, bw, divider_after) in action_defs {
            self.buttons.push(OverlayButton {
                hit,
                rect: UiRect::new(cx, ay + 5.0, bw, btn_h),
                icon: Some(icon),
                label,
            });
            cx += bw + btn_gap;
            if divider_after {
                cx += div_w;
            }
        }

        // 3. Color & Thickness Popover swatches (4x2 colors + 3 thickness bars)
        if self.color_popover_open && self.popover_rect.w > 0.0 {
            let px = self.popover_rect.x;
            let py = self.popover_rect.y;

            let cell = 32.0f32;
            let gap = 4.0f32;
            let gx0 = px + 12.0;
            let gy0 = py + 32.0;
            for i in 0..theme::ANNOTATION_COLORS.len() {
                let col = (i % 4) as f32;
                let row = (i / 4) as f32;
                self.swatch_rects.push((
                    UiHit::ColorSwatch(i),
                    UiRect::new(gx0 + col * (cell + gap), gy0 + row * (cell + gap), cell, cell),
                ));
            }

            let th_w = 42.0f32;
            let th_h = 28.0f32;
            let th_gap = 7.0f32;
            let tx0 = px + 12.0;
            let ty0 = py + 134.0;
            for i in 0..theme::ANNOTATION_THICKNESSES.len() {
                self.swatch_rects.push((
                    UiHit::ThicknessSwatch(i),
                    UiRect::new(tx0 + i as f32 * (th_w + th_gap), ty0, th_w, th_h),
                ));
            }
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

        const R: f32 = 11.0;
        const EDGE: f32 = 5.5;

        let near = |px: f32, py: f32| (x - px).hypot(y - py) <= R;
        if near(s.x, s.y) { return DragMode::ResizeNW; }
        if near(s.right(), s.y) { return DragMode::ResizeNE; }
        if near(s.right(), s.bottom()) { return DragMode::ResizeSE; }
        if near(s.x, s.bottom()) { return DragMode::ResizeSW; }
        if near(mx, s.y) { return DragMode::ResizeN; }
        if near(mx, s.bottom()) { return DragMode::ResizeS; }
        if near(s.x, my) { return DragMode::ResizeW; }
        if near(s.right(), my) { return DragMode::ResizeE; }

        if y >= s.y - EDGE && y <= s.y + EDGE && x >= s.x && x <= s.right() { return DragMode::ResizeN; }
        if y >= s.bottom() - EDGE && y <= s.bottom() + EDGE && x >= s.x && x <= s.right() { return DragMode::ResizeS; }
        if x >= s.x - EDGE && x <= s.x + EDGE && y >= s.y && y <= s.bottom() { return DragMode::ResizeW; }
        if x >= s.right() - EDGE && x <= s.right() + EDGE && y >= s.y && y <= s.bottom() { return DragMode::ResizeE; }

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
                _ => IDC_CROSS,
            }
        };
        unsafe {
            if let Ok(cur) = LoadCursorW(None, id) {
                SetCursor(cur);
            }
        }
    }

    fn handle_ui_click(&mut self, hit: UiHit) {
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
                    if self.active_tool == AnnotationTool::Select
                        || self.active_tool == AnnotationTool::Blur
                    {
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
            UiHit::Fullscreen => self.select_fullscreen(),
            UiHit::Save => self.finish_save(false),
            UiHit::Copy => self.finish_copy(),
            UiHit::Record => self.finish_record(),
            UiHit::Close => self.finish(OverlayOutcome::Cancelled),
        }
    }

    fn draw_hint_banner(&self, rt: &ID2D1RenderTarget) {
        // Exact v1.0.5 HintBanner with smooth ease-out drop-in on open
        let hint_w = 468.0f32;
        let hint_h = 42.0f32;
        let slide = (1.0 - self.intro_t) * -10.0;
        let hint = UiRect::new((self.width_dip - hint_w) * 0.5, 22.0 + slide, hint_w, hint_h);
        draw_panel_surface(rt, hint, theme::RADIUS_PANEL, true);

        let mut x = hint.x + 14.0;
        let cy = hint.y + hint_h * 0.5;

        // Crisp optical-size Obsidian Monolith SSR badge (48px source rendered at 22x22)
        if let Some(bmp) = &self.logo_bitmap {
            let dest = D2D_RECT_F {
                left: x,
                top: cy - 11.0,
                right: x + 22.0,
                bottom: cy + 11.0,
            };
            unsafe {
                rt.DrawBitmap(
                    bmp,
                    Some(&dest),
                    1.0,
                    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                    None,
                );
            }
        }
        x += 32.0;

        let t1 = "Выделите область мышью";
        let (w1, _) = self.ctx.measure_text(t1, &self.ctx.font_12_semi);
        draw_text(rt, &self.ctx, UiRect::new(x, hint.y, w1 + 4.0, hint_h), t1, &self.ctx.font_12_semi, theme::TEXT_PRIMARY, false, false);
        x += w1 + 12.0;

        // Dot
        draw_dot(rt, x, cy, 1.5, theme::TEXT_MUTED);
        x += 12.0;

        // Keycap [Ctrl+A]
        let k1 = UiRect::new(x, cy - 11.0, 54.0, 22.0);
        fill_rounded_rect(rt, k1, 6.0, theme::CONTROL_BG);
        stroke_rounded_rect(rt, k1, 6.0, theme::PANEL_BORDER, 1.0);
        draw_text(rt, &self.ctx, k1, "Ctrl+A", &self.ctx.font_11, theme::TEXT_PRIMARY, true, false);
        x += 61.0;

        let t2 = "весь экран";
        let (w2, _) = self.ctx.measure_text(t2, &self.ctx.font_12);
        draw_text(rt, &self.ctx, UiRect::new(x, hint.y, w2 + 4.0, hint_h), t2, &self.ctx.font_12, theme::TEXT_SECONDARY, false, false);
        x += w2 + 12.0;

        // Dot
        draw_dot(rt, x, cy, 1.5, theme::TEXT_MUTED);
        x += 12.0;

        // Keycap [Esc]
        let k2 = UiRect::new(x, cy - 11.0, 34.0, 22.0);
        fill_rounded_rect(rt, k2, 6.0, theme::CONTROL_BG);
        stroke_rounded_rect(rt, k2, 6.0, theme::PANEL_BORDER, 1.0);
        draw_text(rt, &self.ctx, k2, "Esc", &self.ctx.font_11, theme::TEXT_SECONDARY, true, false);
        x += 41.0;

        draw_text(rt, &self.ctx, UiRect::new(x, hint.y, 64.0, hint_h), "отмена", &self.ctx.font_12, theme::TEXT_MUTED, false, false);
    }

    fn render(&mut self) {
        let rt: ID2D1RenderTarget = self.rt.clone().into();
        unsafe {
            rt.BeginDraw();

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

            // Dim veil (#88101114) smoothly fades in on overlay launch
            let mut scrim_col = theme::OVERLAY_SCRIM;
            scrim_col.a *= self.intro_t;
            if let Ok(scrim) = rt.CreateSolidColorBrush(&scrim_col, None) {
                if !self.has_selection {
                    rt.FillRectangle(&full_rect, &scrim);
                } else {
                    let s = self.selection;
                    rt.FillRectangle(&D2D_RECT_F { left: 0.0, top: 0.0, right: self.width_dip, bottom: s.y }, &scrim);
                    rt.FillRectangle(&D2D_RECT_F { left: 0.0, top: s.bottom(), right: self.width_dip, bottom: self.height_dip }, &scrim);
                    rt.FillRectangle(&D2D_RECT_F { left: 0.0, top: s.y, right: s.x, bottom: s.bottom() }, &scrim);
                    rt.FillRectangle(&D2D_RECT_F { left: s.right(), top: s.y, right: self.width_dip, bottom: s.bottom() }, &scrim);
                }
            }

            if !self.has_selection {
                self.draw_hint_banner(&rt);
            } else {
                // Keep blur block cache synchronized with history length (zero CPU work during mouse moves)
                self.sync_blur_cache();

                // Live annotations clipped to selection
                let clip_rect = self.selection.to_d2d();
                rt.PushAxisAlignedClip(&clip_rect, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                for (idx, item) in self.history.items().iter().enumerate() {
                    if item.tool == AnnotationTool::Blur {
                        if let Some(blocks) = self.blur_cache.get(idx) {
                            draw_cached_blur(&rt, blocks);
                        }
                    } else {
                        self.draw_annotation_preview(&rt, item);
                    }
                }
                if let Some(active) = &self.active_item {
                    self.draw_annotation_preview(&rt, active);
                }
                rt.PopAxisAlignedClip();

                // Crisp Silver-Ash Selection Border (#E2E6EE, 1.75px)
                let s = self.selection;
                if let Ok(border_brush) = rt.CreateSolidColorBrush(&theme::SELECTION_BORDER, None) {
                    rt.DrawRectangle(&s.to_d2d(), &border_brush, 1.75, None);
                }

                // 8 refined rounded-square handles (9x9, Radius=3, #F6F7F9 fill, #3D424F 1.5px stroke)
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
                for (hx, hy) in handles {
                    let hr = UiRect::new(hx - 4.5, hy - 4.5, 9.0, 9.0);
                    fill_rounded_rect(&rt, hr, 3.0, theme::PRIMARY_CTA_HOVER);
                    stroke_rounded_rect(&rt, hr, 3.0, theme::PANEL_BORDER, 1.5);
                }

                // Dimension badge (dot + monospace W × H, CornerRadius 8), avoiding toolbar overlap
                let reg_px = self.selection_to_px();
                let dim_text = format!("{} × {}", reg_px.width, reg_px.height);
                let (tw, _) = self.ctx.measure_text(&dim_text, &self.ctx.font_mono_12);
                let bw = tw + 30.0;
                let bh = 26.0;
                let badge_rect = compute_badge_rect(
                    s,
                    self.width_dip,
                    self.height_dip,
                    (bw, bh),
                    self.action_panel_rect,
                    self.tool_panel_rect,
                );
                fill_rounded_rect(&rt, badge_rect, 8.0, theme::PANEL_BG);
                stroke_rounded_rect(&rt, badge_rect, 8.0, theme::PANEL_BORDER, 1.0);
                draw_dot(&rt, badge_rect.x + 11.5, badge_rect.y + bh * 0.5, 2.5, theme::ACCENT_PRIMARY_HOVER);
                draw_text(
                    &rt,
                    &self.ctx,
                    UiRect::new(badge_rect.x + 21.0, badge_rect.y, tw + 6.0, bh),
                    &dim_text,
                    &self.ctx.font_mono_12,
                    theme::TEXT_PRIMARY,
                    false,
                    false,
                );

                if self.toolbar_t > 0.02 && self.tool_panel_rect.w > 0.0 {
                    self.draw_toolbars(&rt);
                }
            }

            let _ = rt.EndDraw(None, None);
        }
    }

    fn sync_blur_cache(&mut self) {
        let rev = self.history.revision();
        if rev == self.blur_cache_rev {
            return;
        }
        self.blur_cache.clear();
        for item in self.history.items() {
            if item.tool == AnnotationTool::Blur {
                self.blur_cache.push(self.compute_blur_blocks(item));
            } else {
                self.blur_cache.push(Vec::new());
            }
        }
        self.blur_cache_rev = rev;
    }

    fn compute_blur_blocks(&self, item: &AnnotationItem) -> Vec<(D2D_RECT_F, D2D1_COLOR_F)> {
        let b = item.bounds();
        let (rx, ry, rw, rh) = (b.x as f32, b.y as f32, b.width as f32, b.height as f32);
        if rw < 2.0 || rh < 2.0 {
            return Vec::new();
        }
        let sx = self.screen.width as f32 / self.width_dip.max(1.0);
        let sy = self.screen.height as f32 / self.height_dip.max(1.0);
        let block = 12.0f32;
        let stride = (self.screen.width as usize) * 4;
        let mut out = Vec::new();

        let mut by = ry;
        while by < ry + rh {
            let bh = block.min(ry + rh - by);
            let mut bx = rx;
            while bx < rx + rw {
                let bw = block.min(rx + rw - bx);
                let px0 = ((bx * sx) as i32).clamp(0, self.screen.width as i32 - 1) as usize;
                let py0 = ((by * sy) as i32).clamp(0, self.screen.height as i32 - 1) as usize;
                let px1 = (((bx + bw) * sx) as i32).clamp(px0 as i32 + 1, self.screen.width as i32) as usize;
                let py1 = (((by + bh) * sy) as i32).clamp(py0 as i32 + 1, self.screen.height as i32) as usize;

                let mut sb = 0u64;
                let mut sg = 0u64;
                let mut sr = 0u64;
                let mut cnt = 0u64;
                let step_x = ((px1 - px0) / 4).max(1);
                let step_y = ((py1 - py0) / 4).max(1);
                let mut py = py0;
                while py < py1 {
                    let row = py * stride;
                    let mut px = px0;
                    while px < px1 {
                        let idx = row + px * 4;
                        sb += self.screen.pixels[idx] as u64;
                        sg += self.screen.pixels[idx + 1] as u64;
                        sr += self.screen.pixels[idx + 2] as u64;
                        cnt += 1;
                        px += step_x;
                    }
                    py += step_y;
                }
                if cnt > 0 {
                    out.push((
                        D2D_RECT_F {
                            left: bx,
                            top: by,
                            right: bx + bw + 0.5,
                            bottom: by + bh + 0.5,
                        },
                        D2D1_COLOR_F {
                            r: (sr / cnt) as f32 / 255.0,
                            g: (sg / cnt) as f32 / 255.0,
                            b: (sb / cnt) as f32 / 255.0,
                            a: 1.0,
                        },
                    ));
                }
                bx += block;
            }
            by += block;
        }
        out
    }

    fn draw_annotation_preview(&self, rt: &ID2D1RenderTarget, item: &AnnotationItem) {
        let color = theme::color_from_rgba(item.color);
        let stroke = item.thickness as f32;

        unsafe {
            match item.tool {
                AnnotationTool::Select => {}
                AnnotationTool::Blur => {
                    let blocks = self.compute_blur_blocks(item);
                    draw_cached_blur(rt, &blocks);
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

        if let Some(blur_btn) = self.buttons.get(4) {
            draw_divider_h(
                rt,
                self.tool_panel_rect.x + 12.0,
                self.tool_panel_rect.right() - 12.0,
                blur_btn.rect.bottom() + 7.0,
            );
        }

        for idx in [10usize, 13usize] {
            if let Some(b) = self.buttons.get(idx) {
                let dx = b.rect.right() + 8.5;
                draw_divider_v(
                    rt,
                    dx,
                    self.action_panel_rect.y + 11.0,
                    self.action_panel_rect.bottom() - 11.0,
                );
            }
        }

        for b in &self.buttons {
            let ht = self.smooth.hover_t(b.hit);
            let pt = self.smooth.press_t(b.hit);
            let is_hov = self.hovered == Some(b.hit);
            let is_prs = self.pressed == Some(b.hit);
            let mut enabled = true;
            let mut align_left = false;

            let style = match b.hit {
                UiHit::Tool(t) => {
                    align_left = true;
                    if self.active_tool == t { ButtonStyle::ActivePill } else { ButtonStyle::Ghost }
                }
                UiHit::ColorBtn => {
                    align_left = true;
                    if self.color_popover_open { ButtonStyle::ActivePill } else { ButtonStyle::Ghost }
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
                    if self.record_system_audio { ButtonStyle::AudioActive } else { ButtonStyle::AudioMuted }
                }
                UiHit::Mic => {
                    if self.record_microphone { ButtonStyle::AudioActive } else { ButtonStyle::AudioMuted }
                }
                UiHit::Fullscreen | UiHit::Save | UiHit::Copy => ButtonStyle::Ghost,
                UiHit::Close => {
                    if is_hov || is_prs || ht > 0.05 { ButtonStyle::DangerSubtle } else { ButtonStyle::Ghost }
                }
                _ => ButtonStyle::Ghost,
            };

            if b.hit == UiHit::ColorBtn {
                draw_button_smooth(rt, &self.ctx, &mut self.icons, b.rect, None, "", style, ht, pt, true, true);
                let cx = b.rect.x + 17.5;
                let cy = b.rect.y + b.rect.h * 0.5;
                let col = theme::color_from_rgba(self.active_color);
                unsafe {
                    if let (Ok(fill), Ok(ring)) = (
                        rt.CreateSolidColorBrush(&col, None),
                        rt.CreateSolidColorBrush(&theme::TEXT_SECONDARY, None),
                    ) {
                        rt.DrawEllipse(
                            &D2D1_ELLIPSE { point: D2D_POINT_2F { x: cx, y: cy }, radiusX: 7.2, radiusY: 7.2 },
                            &ring,
                            1.4,
                            None,
                        );
                        rt.FillEllipse(
                            &D2D1_ELLIPSE { point: D2D_POINT_2F { x: cx, y: cy }, radiusX: 4.8, radiusY: 4.8 },
                            &fill,
                        );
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
                draw_button_smooth(rt, &self.ctx, &mut self.icons, b.rect, b.icon, b.label, style, ht, pt, enabled, align_left);
            }
        }

        // Color & Thickness Popover (exact SelectionOverlayWindow.xaml layout)
        if self.color_popover_open {
            draw_panel_surface(rt, self.popover_rect, theme::RADIUS_PANEL, true);
            let px = self.popover_rect.x;
            let py = self.popover_rect.y;
            draw_text(
                rt,
                &self.ctx,
                UiRect::new(px + 14.0, py + 11.0, 120.0, 16.0),
                "ЦВЕТ ЛИНИИ",
                &self.ctx.font_11,
                theme::TEXT_MUTED,
                false,
                false,
            );
            draw_divider_h(rt, px + 12.0, self.popover_rect.right() - 12.0, py + 106.0);
            draw_text(
                rt,
                &self.ctx,
                UiRect::new(px + 14.0, py + 114.0, 120.0, 16.0),
                "ТОЛЩИНА",
                &self.ctx.font_11,
                theme::TEXT_MUTED,
                false,
                false,
            );

            for &(hit, r) in &self.swatch_rects {
                let is_hov = self.hovered == Some(hit);
                match hit {
                    UiHit::ColorSwatch(i) => {
                        let c = theme::ANNOTATION_COLORS[i];
                        let selected = c == self.active_color;
                        if selected || is_hov {
                            fill_rounded_rect(rt, r, 8.0, if selected { theme::ACTIVE_PILL_BG } else { theme::HOVER_BG });
                            if selected {
                                stroke_rounded_rect(rt, r, 8.0, theme::FOCUS_BORDER, 1.0);
                            }
                        }
                        let cx = r.x + r.w * 0.5;
                        let cy = r.y + r.h * 0.5;
                        unsafe {
                            if let (Ok(fill), Ok(ring)) = (
                                rt.CreateSolidColorBrush(&theme::color_from_rgba(c), None),
                                rt.CreateSolidColorBrush(&theme::color_argb(0x66FFFFFF), None),
                            ) {
                                let e = D2D1_ELLIPSE { point: D2D_POINT_2F { x: cx, y: cy }, radiusX: 8.5, radiusY: 8.5 };
                                rt.FillEllipse(&e, &fill);
                                rt.DrawEllipse(&e, &ring, 1.0, None);
                            }
                        }
                    }
                    UiHit::ThicknessSwatch(i) => {
                        let th = theme::ANNOTATION_THICKNESSES[i] as f32;
                        let selected = (th as f64 - self.active_thickness).abs() < 0.2;
                        let bg = if selected {
                            theme::ACTIVE_PILL_BG
                        } else if is_hov {
                            theme::HOVER_BG
                        } else {
                            theme::TRANSPARENT
                        };
                        if bg.a > 0.01 {
                            fill_rounded_rect(rt, r, 8.0, bg);
                        }
                        if selected {
                            stroke_rounded_rect(rt, r, 8.0, theme::FOCUS_BORDER, 1.0);
                        }
                        // Exact horizontal thickness bars (16x2, 16x4, 16x7)
                        let bar = UiRect::new(r.x + (r.w - 16.0) * 0.5, r.y + (r.h - th) * 0.5, 16.0, th);
                        fill_rounded_rect(rt, bar, th * 0.5, theme::TEXT_PRIMARY);
                    }
                    _ => {}
                }
            }
        }
    }
}

fn draw_cached_blur(rt: &ID2D1RenderTarget, blocks: &[(D2D_RECT_F, D2D1_COLOR_F)]) {
    unsafe {
        if let Ok(br) = rt.CreateSolidColorBrush(&theme::WHITE, None) {
            for &(rect, color) in blocks {
                br.SetColor(&color);
                rt.FillRectangle(&rect, &br);
            }
        }
    }
}

fn draw_dot(rt: &ID2D1RenderTarget, cx: f32, cy: f32, r: f32, color: D2D1_COLOR_F) {
    unsafe {
        if let Ok(b) = rt.CreateSolidColorBrush(&color, None) {
            rt.FillEllipse(
                &D2D1_ELLIPSE {
                    point: D2D_POINT_2F { x: cx, y: cy },
                    radiusX: r,
                    radiusY: r,
                },
                &b,
            );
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
        let mut set_capture = false;
        let mut release_capture = false;
        let mut destroy_win = false;
        let mut handled: Option<LRESULT> = None;

        {
            let st = &mut *ptr;
            match msg {
                WM_ERASEBKGND => handled = Some(LRESULT(1)),
                WM_PAINT => {
                    st.render();
                    let _ = ValidateRect(hwnd, None);
                    handled = Some(LRESULT(0));
                }
                WM_SETCURSOR => {
                    st.update_cursor();
                    handled = Some(LRESULT(1));
                }
                WM_KEYDOWN => {
                    let vk = wparam.0 as u16;
                    let ctrl = (GetKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0;
                    let shift = (GetKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000) != 0;
                    if vk == VK_ESCAPE.0 {
                        st.finish(OverlayOutcome::Cancelled);
                        handled = Some(LRESULT(0));
                    } else if ctrl && vk == b'A' as u16 {
                        st.select_fullscreen();
                        st.needs_anim = true;
                        st.dirty = true;
                        handled = Some(LRESULT(0));
                    } else if (ctrl && vk == b'C' as u16) || vk == VK_RETURN.0 {
                        st.finish_copy();
                        handled = Some(LRESULT(0));
                    } else if ctrl && vk == b'S' as u16 {
                        let quick = if shift { false } else { st.quick_save_on_ctrl_s };
                        st.finish_save(quick);
                        handled = Some(LRESULT(0));
                    } else if ctrl && vk == b'Z' as u16 {
                        st.history.undo();
                        st.dirty = true;
                        handled = Some(LRESULT(0));
                    } else if ctrl && vk == b'Y' as u16 {
                        st.history.redo();
                        st.dirty = true;
                        handled = Some(LRESULT(0));
                    } else if !ctrl && st.has_selection {
                        let tool_opt = match vk {
                            x if x == b'V' as u16 => Some(AnnotationTool::Select),
                            x if x == b'P' as u16 => Some(AnnotationTool::Pen),
                            x if x == b'L' as u16 => Some(AnnotationTool::Line),
                            x if x == b'A' as u16 => Some(AnnotationTool::Arrow),
                            x if x == b'B' as u16 => Some(AnnotationTool::Blur),
                            _ => None,
                        };
                        if let Some(t) = tool_opt {
                            st.active_tool = t;
                            st.color_popover_open = false;
                            st.recompute_layout();
                            st.needs_anim = true;
                            st.dirty = true;
                            handled = Some(LRESULT(0));
                        }
                    } else if vk == VK_DELETE.0 {
                        st.has_selection = false;
                        st.history.clear();
                        st.color_popover_open = false;
                        st.recompute_layout();
                        st.needs_anim = true;
                        st.dirty = true;
                        handled = Some(LRESULT(0));
                    }
                    if handled.is_none() && vk == VK_DELETE.0 {
                        st.has_selection = false;
                        st.history.clear();
                        st.color_popover_open = false;
                        st.recompute_layout();
                        st.needs_anim = true;
                        st.dirty = true;
                        handled = Some(LRESULT(0));
                    }
                }
                WM_RBUTTONUP => {
                    if st.color_popover_open {
                        st.color_popover_open = false;
                        st.recompute_layout();
                        st.needs_anim = true;
                        st.dirty = true;
                    } else {
                        st.finish(OverlayOutcome::Cancelled);
                    }
                    handled = Some(LRESULT(0));
                }
                WM_LBUTTONDOWN => {
                    let x = px_to_dip((lparam.0 & 0xFFFF) as i16 as i32, st.dpi);
                    let y = px_to_dip(((lparam.0 >> 16) & 0xFFFF) as i16 as i32, st.dpi);
                    st.last_mouse = (x, y);

                    if let Some(hit) = st.hit_test_ui(x, y) {
                        st.pressed = Some(hit);
                        st.needs_anim = true;
                        st.dirty = true;
                        handled = Some(LRESULT(0));
                    } else if st.is_point_on_any_panel(x, y) {
                        handled = Some(LRESULT(0));
                    } else {
                        if st.color_popover_open {
                            st.color_popover_open = false;
                            st.recompute_layout();
                            st.needs_anim = true;
                        }

                        set_capture = true;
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
                            st.toolbar_t = 0.0;
                            st.clear_panel_layout();
                        }
                        st.needs_anim = true;
                        st.dirty = true;
                        handled = Some(LRESULT(0));
                    }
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
                                st.needs_anim = true;
                                st.dirty = true;
                            }
                            st.update_cursor();
                        }
                        DragMode::Creating => {
                            let (ax, ay) = st.drag_anchor;
                            st.selection =
                                UiRect::new(ax.min(x), ay.min(y), (x - ax).abs(), (y - ay).abs());
                            st.dirty = true;
                        }
                        DragMode::Moving => {
                            let dx = x - st.drag_anchor.0;
                            let dy = y - st.drag_anchor.1;
                            let s = st.drag_start_sel;
                            let nx = (s.x + dx).clamp(0.0, (st.width_dip - s.w).max(0.0));
                            let ny = (s.y + dy).clamp(0.0, (st.height_dip - s.h).max(0.0));
                            st.selection = UiRect::new(nx, ny, s.w, s.h);
                            st.recompute_layout();
                            st.dirty = true;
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
                                st.dirty = true;
                            }
                        }
                        mode => {
                            let s = st.drag_start_sel;
                            let (mut l, mut t, mut r, mut b) =
                                (s.x, s.y, s.right(), s.bottom());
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
                            st.selection =
                                UiRect::new(l, t, (r - l).max(MIN_SZ), (b - t).max(MIN_SZ));
                            st.recompute_layout();
                            st.dirty = true;
                        }
                    }
                    handled = Some(LRESULT(0));
                }
                WM_LBUTTONUP => {
                    let x = px_to_dip((lparam.0 & 0xFFFF) as i16 as i32, st.dpi);
                    let y = px_to_dip(((lparam.0 >> 16) & 0xFFFF) as i16 as i32, st.dpi);

                    if let Some(pressed) = st.pressed.take() {
                        if st.hit_test_ui(x, y) == Some(pressed) {
                            st.handle_ui_click(pressed);
                        }
                        st.needs_anim = true;
                        st.dirty = true;
                        handled = Some(LRESULT(0));
                    } else if st.drag_mode != DragMode::None {
                        // IMPORTANT: Commit state BEFORE releasing capture!
                        // ReleaseCapture() synchronously dispatches WM_CAPTURECHANGED.
                        let finished = st.drag_mode;
                        st.drag_mode = DragMode::None;
                        release_capture = true;

                        if finished == DragMode::Creating {
                            if st.selection.w < 8.0 || st.selection.h < 8.0 {
                                st.has_selection = false;
                            }
                            st.recompute_layout();
                        } else if finished == DragMode::Drawing {
                            if let Some(mut item) = st.active_item.take() {
                                commit_drawn_annotation(&mut item, st.selection, x, y, &mut st.history);
                            }
                        }
                        st.needs_anim = true;
                        st.dirty = true;
                        handled = Some(LRESULT(0));
                    } else {
                        handled = Some(LRESULT(0));
                    }
                }
                WM_CAPTURECHANGED => {
                    if st.drag_mode != DragMode::None || st.pressed.is_some() {
                        if st.drag_mode == DragMode::Creating
                            && (st.selection.w < 8.0 || st.selection.h < 8.0)
                        {
                            st.has_selection = false;
                        }
                        st.drag_mode = DragMode::None;
                        st.active_item = None;
                        st.pressed = None;
                        st.recompute_layout();
                        st.needs_anim = true;
                        st.dirty = true;
                    }
                    handled = Some(LRESULT(0));
                }
                WM_DESTROY => {
                    st.closed = true;
                    handled = Some(LRESULT(0));
                }
                WM_NCDESTROY => handled = Some(LRESULT(0)),
                _ => {}
            }
            if st.pending_destroy {
                st.pending_destroy = false;
                destroy_win = true;
            }
        }

        // Perform Win32 calls that synchronously re-enter wnd_proc ONLY after `&mut OverlayState` is dropped!
        if set_capture {
            SetCapture(hwnd);
        }
        if release_capture {
            let _ = ReleaseCapture();
        }
        if destroy_win {
            let _ = DestroyWindow(hwnd);
        }
        if let Some(res) = handled {
            return res;
        }
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

fn commit_drawn_annotation(
    item: &mut AnnotationItem,
    selection: UiRect,
    up_x: f32,
    up_y: f32,
    history: &mut AnnotationHistory,
) -> bool {
    let cx = up_x.clamp(selection.x, selection.right()) as f64;
    let cy = up_y.clamp(selection.y, selection.bottom()) as f64;
    let pt = PointF::new(cx, cy);
    item.end = pt;
    if item.tool == AnnotationTool::Pen {
        if let Some(last) = item.points.last() {
            if (last.x - cx).hypot(last.y - cy) >= 0.5 {
                item.points.push(pt);
            }
        }
    }
    let b = item.bounds();
    let valid = if item.tool == AnnotationTool::Pen {
        item.points.len() >= 2
    } else {
        b.width >= 2.0 || b.height >= 2.0
    };
    if valid {
        history.add(item.clone());
    }
    valid
}

#[derive(Debug, Clone, Copy)]
struct OverlayPanelLayout {
    tool_panel: UiRect,
    action_panel: UiRect,
    popover: UiRect,
}

fn rects_overlap_with_gap(a: UiRect, b: UiRect, gap: f32) -> bool {
    if a.w <= 0.0 || a.h <= 0.0 || b.w <= 0.0 || b.h <= 0.0 {
        return false;
    }
    a.x < b.right() + gap
        && a.right() + gap > b.x
        && a.y < b.bottom() + gap
        && a.bottom() + gap > b.y
}

fn compute_overlay_panel_layout(
    sel: UiRect,
    screen_w: f32,
    screen_h: f32,
    tool_size: (f32, f32),
    action_size: (f32, f32),
    popover_open: bool,
) -> OverlayPanelLayout {
    // 18px clearance from selection border so 8 resize handles are never obscured
    const GAP: f32 = 18.0;
    const PANEL_GAP: f32 = 10.0;
    const MARGIN: f32 = 12.0;

    let (tool_w, tool_h) = tool_size;
    let (action_w, action_h) = action_size;

    // 1. Position horizontal ActionToolbar first (primary wide bar)
    let ax = (sel.right() - action_w).clamp(MARGIN, (screen_w - action_w - MARGIN).max(MARGIN));
    let mut ay = sel.bottom() + GAP;
    if ay + action_h + MARGIN > screen_h {
        ay = sel.y - GAP - action_h;
    }
    if ay < MARGIN {
        ay = (sel.bottom() - action_h - MARGIN)
            .clamp(MARGIN, (screen_h - action_h - MARGIN).max(MARGIN));
    }
    let action_panel = UiRect::new(ax, ay, action_w, action_h);

    // 2. Position vertical DrawingToolbar without ever overlapping ActionToolbar
    let mut inside_right = false;
    let mut tx = sel.right() + GAP;
    if tx + tool_w + MARGIN > screen_w {
        tx = sel.x - GAP - tool_w;
    }
    if tx < MARGIN {
        inside_right = true;
        tx = (sel.right() - tool_w - MARGIN)
            .clamp(MARGIN, (screen_w - tool_w - MARGIN).max(MARGIN));
    }
    let mut ty = (sel.bottom().min(screen_h - MARGIN) - tool_h)
        .clamp(MARGIN, (screen_h - tool_h - MARGIN).max(MARGIN));

    let mut tool_panel = UiRect::new(tx, ty, tool_w, tool_h);
    if rects_overlap_with_gap(tool_panel, action_panel, PANEL_GAP) {
        // When both panels sit inside the right edge, share the exact same crisp right alignment
        if inside_right && (action_panel.right() - tool_panel.right()).abs() <= 16.0 {
            tx = (action_panel.right() - tool_w)
                .clamp(MARGIN, (screen_w - tool_w - MARGIN).max(MARGIN));
        }

        let above_y = action_panel.y - PANEL_GAP - tool_h;
        let below_y = action_panel.bottom() + PANEL_GAP;
        if above_y >= MARGIN {
            ty = above_y;
        } else if below_y + tool_h + MARGIN <= screen_h {
            ty = below_y;
        } else {
            // Ultra-short screen fallback: place beside ActionToolbar horizontally
            let left_x = action_panel.x - PANEL_GAP - tool_w;
            let right_x = action_panel.right() + PANEL_GAP;
            if left_x >= MARGIN {
                tx = left_x;
            } else if right_x + tool_w + MARGIN <= screen_w {
                tx = right_x;
            }
        }
        tool_panel = UiRect::new(tx, ty, tool_w, tool_h);
    }

    // 3. Position Color & Thickness Popover avoiding both DrawingToolbar and ActionToolbar
    let popover = if popover_open {
        let pop_w = 164.0f32;
        let pop_h = 176.0f32;
        let mut px = tool_panel.x - PANEL_GAP - pop_w;
        if px < MARGIN {
            px = (tool_panel.right() + PANEL_GAP)
                .clamp(MARGIN, (screen_w - pop_w - MARGIN).max(MARGIN));
        }
        let mut py = (tool_panel.y + 130.0)
            .clamp(MARGIN, (screen_h - pop_h - MARGIN).max(MARGIN));
        let mut pop = UiRect::new(px, py, pop_w, pop_h);
        if rects_overlap_with_gap(pop, action_panel, PANEL_GAP) {
            let above_y = action_panel.y - PANEL_GAP - pop_h;
            let below_y = action_panel.bottom() + PANEL_GAP;
            if above_y >= MARGIN {
                py = above_y;
            } else if below_y + pop_h + MARGIN <= screen_h {
                py = below_y;
            }
            pop = UiRect::new(px, py, pop_w, pop_h);
        }
        pop
    } else {
        UiRect::default()
    };

    OverlayPanelLayout {
        tool_panel,
        action_panel,
        popover,
    }
}

fn compute_badge_rect(
    sel: UiRect,
    screen_w: f32,
    screen_h: f32,
    badge_size: (f32, f32),
    action_panel: UiRect,
    tool_panel: UiRect,
) -> UiRect {
    const MARGIN: f32 = 12.0;
    const GAP: f32 = 6.0;
    let (bw, bh) = badge_size;
    let bx = sel.x.clamp(MARGIN, (screen_w - bw - MARGIN).max(MARGIN));
    let in_x = (sel.x + 10.0).clamp(MARGIN, (screen_w - bw - MARGIN).max(MARGIN));

    let mut candidates = Vec::with_capacity(4);
    if sel.y >= bh + MARGIN {
        candidates.push(UiRect::new(bx, sel.y - bh - 8.0, bw, bh));
    }
    candidates.push(UiRect::new(in_x, (sel.y + 10.0).clamp(MARGIN, (screen_h - bh - MARGIN).max(MARGIN)), bw, bh));
    if action_panel.y >= bh + MARGIN + GAP {
        candidates.push(UiRect::new(bx, action_panel.y - bh - 8.0, bw, bh));
    }
    candidates.push(UiRect::new(
        in_x,
        (sel.bottom() - bh - 10.0).clamp(MARGIN, (screen_h - bh - MARGIN).max(MARGIN)),
        bw,
        bh,
    ));

    for cand in &candidates {
        if !rects_overlap_with_gap(*cand, action_panel, GAP)
            && !rects_overlap_with_gap(*cand, tool_panel, GAP)
        {
            return *cand;
        }
    }
    candidates[0]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_no_overlap(sel: UiRect, sw: f32, sh: f32) {
        let layout = compute_overlay_panel_layout(sel, sw, sh, (136.0, 295.0), (744.0, 42.0), true);
        assert!(
            !rects_overlap_with_gap(layout.tool_panel, layout.action_panel, 0.0),
            "tool {:?} overlaps action {:?} for sel {:?} on {}x{}",
            layout.tool_panel, layout.action_panel, sel, sw, sh
        );
        assert!(
            !rects_overlap_with_gap(layout.popover, layout.action_panel, 0.0),
            "popover {:?} overlaps action {:?} for sel {:?} on {}x{}",
            layout.popover, layout.action_panel, sel, sw, sh
        );
        assert!(
            !rects_overlap_with_gap(layout.popover, layout.tool_panel, 0.0),
            "popover {:?} overlaps tool {:?} for sel {:?} on {}x{}",
            layout.popover, layout.tool_panel, sel, sw, sh
        );
        let badge = compute_badge_rect(sel, sw, sh, (110.0, 26.0), layout.action_panel, layout.tool_panel);
        assert!(
            !rects_overlap_with_gap(badge, layout.action_panel, 0.0),
            "badge {:?} overlaps action {:?} for sel {:?} on {}x{}",
            badge, layout.action_panel, sel, sw, sh
        );
    }

    #[test]
    fn panels_never_overlap_across_all_screen_edges() {
        // Fullscreen (Ctrl+A) at 1080p, 150% DPI (1280x720), and 1366x768
        assert_no_overlap(UiRect::new(0.0, 0.0, 1920.0, 1080.0), 1920.0, 1080.0);
        assert_no_overlap(UiRect::new(0.0, 0.0, 1280.0, 720.0), 1280.0, 720.0);
        assert_no_overlap(UiRect::new(0.0, 0.0, 1366.0, 768.0), 1366.0, 768.0);

        // Bottom-right corner drag (exact user screenshot scenario)
        assert_no_overlap(UiRect::new(400.0, 200.0, 1520.0, 880.0), 1920.0, 1080.0);
        // Bottom-left narrow selection (action flips above, tool sits right)
        assert_no_overlap(UiRect::new(20.0, 700.0, 300.0, 370.0), 1920.0, 1080.0);
        // Top-right small selection
        assert_no_overlap(UiRect::new(1650.0, 10.0, 260.0, 220.0), 1920.0, 1080.0);
        // Top-wide strip touching both left & right
        assert_no_overlap(UiRect::new(0.0, 0.0, 1920.0, 200.0), 1920.0, 1080.0);
        // Tiny top-left selection
        assert_no_overlap(UiRect::new(0.0, 0.0, 100.0, 80.0), 1920.0, 1080.0);
        // Short bottom-left selection
        assert_no_overlap(UiRect::new(10.0, 900.0, 200.0, 160.0), 1920.0, 1080.0);
        // Bottom strip touching right edge
        assert_no_overlap(UiRect::new(1200.0, 920.0, 720.0, 160.0), 1920.0, 1080.0);
        // Centered standard selection
        assert_no_overlap(UiRect::new(300.0, 200.0, 800.0, 500.0), 1920.0, 1080.0);
    }

    #[test]
    fn all_drawing_tools_commit_on_mouse_up() {
        let sel = UiRect::new(100.0, 100.0, 500.0, 400.0);
        let col = RgbaColor::rgb(224, 90, 104);
        let mut history = AnnotationHistory::default();

        for tool in [
            AnnotationTool::Pen,
            AnnotationTool::Line,
            AnnotationTool::Arrow,
            AnnotationTool::Blur,
        ] {
            let mut item = AnnotationItem::new(tool, col, 4.0, PointF::new(120.0, 130.0));
            assert!(
                commit_drawn_annotation(&mut item, sel, 260.0, 240.0, &mut history),
                "tool {:?} failed to commit",
                tool
            );
        }
        assert_eq!(history.items().len(), 4);
    }
}
