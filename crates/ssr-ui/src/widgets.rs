use crate::d2d::{set_layout_alignment, D2dContext};
use crate::iconoir::{IconCache, IconName};
use crate::theme;
use windows::Win32::Graphics::Direct2D::Common::{D2D1_COLOR_F, D2D_POINT_2F, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::{
    ID2D1RenderTarget, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE, D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
};
use windows::Foundation::Numerics::Matrix3x2;

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct UiRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl UiRect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }
    pub const fn right(&self) -> f32 {
        self.x + self.w
    }
    pub const fn bottom(&self) -> f32 {
        self.y + self.h
    }
    pub fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && px <= self.right() && py >= self.y && py <= self.bottom()
    }
    pub fn inset(&self, d: f32) -> Self {
        Self {
            x: self.x + d,
            y: self.y + d,
            w: (self.w - d * 2.0).max(0.0),
            h: (self.h - d * 2.0).max(0.0),
        }
    }
    pub fn to_d2d(&self) -> D2D_RECT_F {
        D2D_RECT_F {
            left: self.x,
            top: self.y,
            right: self.right(),
            bottom: self.bottom(),
        }
    }
    pub fn to_rounded(&self, radius: f32) -> D2D1_ROUNDED_RECT {
        D2D1_ROUNDED_RECT {
            rect: self.to_d2d(),
            radiusX: radius,
            radiusY: radius,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ButtonStyle {
    PrimarySatin,
    Secondary,
    Ghost,
    ActivePill,
    RecordDanger,
    DangerSubtle,
    AudioActive,
    AudioMuted,
    PauseAmber,
}

pub fn fill_rounded_rect(rt: &ID2D1RenderTarget, rect: UiRect, radius: f32, color: D2D1_COLOR_F) {
    unsafe {
        if let Ok(brush) = rt.CreateSolidColorBrush(&color, None) {
            rt.FillRoundedRectangle(&rect.to_rounded(radius), &brush);
        }
    }
}

pub fn stroke_rounded_rect(
    rt: &ID2D1RenderTarget,
    rect: UiRect,
    radius: f32,
    color: D2D1_COLOR_F,
    width: f32,
) {
    unsafe {
        if let Ok(brush) = rt.CreateSolidColorBrush(&color, None) {
            rt.DrawRoundedRectangle(&rect.inset(width * 0.5).to_rounded(radius), &brush, width, None);
        }
    }
}

/// Renders a floating Studio Graphite surface with subtle shadow, concentric radius, border, and top specular rim.
pub fn draw_panel_surface(rt: &ID2D1RenderTarget, rect: UiRect, radius: f32, with_shadow: bool) {
    if with_shadow {
        for (i, alpha) in [(3.0, 0.14f32), (2.0, 0.18), (1.0, 0.22)] {
            let shadow_rect = UiRect::new(
                rect.x - i,
                rect.y + i * 1.3,
                rect.w + i * 2.0,
                rect.h + i * 2.0,
            );
            fill_rounded_rect(
                rt,
                shadow_rect,
                radius + i,
                D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: alpha },
            );
        }
    }

    fill_rounded_rect(rt, rect, radius, theme::PANEL_BG);
    stroke_rounded_rect(rt, rect, radius, theme::PANEL_BORDER, 1.0);

    // Subtle top specular highlight rim (1px inside top edge)
    unsafe {
        if let Ok(brush) = rt.CreateSolidColorBrush(&theme::SUBTLE_HIGHLIGHT, None) {
            let y = rect.y + 1.5;
            rt.DrawLine(
                D2D_POINT_2F { x: rect.x + radius, y },
                D2D_POINT_2F { x: rect.right() - radius, y },
                &brush,
                1.0,
                None,
            );
        }
    }
}

pub fn draw_card(rt: &ID2D1RenderTarget, rect: UiRect) {
    fill_rounded_rect(rt, rect, theme::RADIUS_CARD, theme::CARD_BG);
    stroke_rounded_rect(rt, rect, theme::RADIUS_CARD, theme::HAIRLINE_BORDER, 1.0);
}

#[allow(clippy::too_many_arguments)]
pub fn draw_button(
    rt: &ID2D1RenderTarget,
    ctx: &D2dContext,
    icons: &mut IconCache,
    rect: UiRect,
    icon: Option<IconName>,
    label: &str,
    style: ButtonStyle,
    hovered: bool,
    pressed: bool,
    enabled: bool,
    align_left: bool,
) {
    let (bg, border, fg) = button_colors(style, hovered && enabled, pressed && enabled, enabled);

    let mut old_transform = Matrix3x2::identity();
    let did_scale = pressed && enabled;
    if did_scale {
        let cx = rect.x + rect.w * 0.5;
        let cy = rect.y + rect.h * 0.5;
        let s = 0.97f32;
        unsafe {
            rt.GetTransform(&mut old_transform);
            let m = Matrix3x2 {
                M11: s,
                M12: 0.0,
                M21: 0.0,
                M22: s,
                M31: cx * (1.0 - s),
                M32: cy * (1.0 - s),
            };
            rt.SetTransform(&m);
        }
    }

    if bg.a > 0.001 {
        fill_rounded_rect(rt, rect, theme::RADIUS_BUTTON, bg);
    }
    if border.a > 0.001 {
        stroke_rounded_rect(rt, rect, theme::RADIUS_BUTTON, border, 1.0);
    }

    let icon_size = 15.0f32;
    let gap = if icon.is_some() && !label.is_empty() { 7.0 } else { 0.0 };
    let font = if matches!(style, ButtonStyle::PrimarySatin | ButtonStyle::RecordDanger) {
        &ctx.font_12_semi
    } else {
        &ctx.font_12
    };
    let (text_w, _) = if label.is_empty() {
        (0.0, 0.0)
    } else {
        ctx.measure_text(label, font)
    };
    let content_w = (if icon.is_some() { icon_size } else { 0.0 }) + gap + text_w;

    let start_x = if align_left {
        rect.x + 10.0
    } else {
        rect.x + (rect.w - content_w) * 0.5
    };

    if let Some(ic) = icon {
        let iy = rect.y + (rect.h - icon_size) * 0.5;
        icons.draw(rt, ctx, ic, start_x, iy, icon_size, fg, 1.65);
    }

    if !label.is_empty() {
        let tx = start_x + (if icon.is_some() { icon_size + gap } else { 0.0 });
        let tw = (rect.right() - tx - 6.0).max(1.0);
        if let Ok(layout) = ctx.create_text_layout(label, font, tw, rect.h, false) {
            set_layout_alignment(
                &layout,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            );
            unsafe {
                if let Ok(brush) = rt.CreateSolidColorBrush(&fg, None) {
                    rt.DrawTextLayout(
                        D2D_POINT_2F { x: tx, y: rect.y },
                        &layout,
                        &brush,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    );
                }
            }
        }
    }

    if did_scale {
        unsafe {
            rt.SetTransform(&old_transform);
        }
    }
}

fn button_colors(
    style: ButtonStyle,
    hovered: bool,
    pressed: bool,
    enabled: bool,
) -> (D2D1_COLOR_F, D2D1_COLOR_F, D2D1_COLOR_F) {
    let dim = |mut c: D2D1_COLOR_F| -> D2D1_COLOR_F {
        if !enabled {
            c.a *= 0.42;
        }
        c
    };

    match style {
        ButtonStyle::PrimarySatin => {
            let bg = if pressed {
                theme::PRIMARY_CTA_PRESSED
            } else if hovered {
                theme::PRIMARY_CTA_HOVER
            } else {
                theme::PRIMARY_CTA_BG
            };
            (dim(bg), theme::TRANSPARENT, dim(theme::PRIMARY_CTA_FG))
        }
        ButtonStyle::Secondary => {
            let bg = if pressed {
                theme::PRESSED_BG
            } else if hovered {
                theme::HOVER_BG
            } else {
                theme::CONTROL_BG
            };
            let border = if hovered { theme::INPUT_BORDER } else { theme::PANEL_BORDER };
            (dim(bg), dim(border), dim(theme::TEXT_PRIMARY))
        }
        ButtonStyle::Ghost => {
            let bg = if pressed {
                theme::PRESSED_BG
            } else if hovered {
                theme::HOVER_BG
            } else {
                theme::TRANSPARENT
            };
            (bg, theme::TRANSPARENT, dim(theme::TEXT_PRIMARY))
        }
        ButtonStyle::ActivePill => (
            dim(theme::ACTIVE_PILL_BG),
            dim(theme::ACTIVE_PILL_BORDER),
            dim(theme::TEXT_PRIMARY),
        ),
        ButtonStyle::RecordDanger => {
            let bg = if pressed {
                theme::RECORD_ROSE_PRESSED
            } else if hovered {
                theme::RECORD_ROSE_HOVER
            } else {
                theme::RECORD_ROSE
            };
            (dim(bg), theme::TRANSPARENT, dim(theme::WHITE))
        }
        ButtonStyle::DangerSubtle => {
            let bg = if hovered || pressed {
                theme::RECORD_SUBTLE_HOVER
            } else {
                theme::RECORD_SUBTLE_BG
            };
            (dim(bg), dim(theme::RECORD_SUBTLE_BORDER), dim(theme::RECORD_TEXT))
        }
        ButtonStyle::AudioActive => {
            let bg = if hovered || pressed {
                theme::SUCCESS_SUBTLE_HOVER
            } else {
                theme::SUCCESS_SUBTLE_BG
            };
            (dim(bg), dim(theme::SUCCESS_SUBTLE_BORDER), dim(theme::SUCCESS_TEXT))
        }
        ButtonStyle::AudioMuted => {
            let bg = if pressed {
                theme::PRESSED_BG
            } else if hovered {
                theme::HOVER_BG
            } else {
                theme::TRANSPARENT
            };
            (bg, theme::TRANSPARENT, dim(theme::TEXT_MUTED))
        }
        ButtonStyle::PauseAmber => {
            let bg = if hovered || pressed {
                theme::PAUSE_SUBTLE_HOVER
            } else {
                theme::PAUSE_SUBTLE_BG
            };
            (dim(bg), dim(theme::PAUSE_SUBTLE_BORDER), dim(theme::PAUSE_TEXT))
        }
    }
}

/// Studio Graphite Satin Silver toggle switch (matches v1.0.5 `ModernSwitchStyle` 1-to-1).
pub fn draw_toggle_switch(rt: &ID2D1RenderTarget, rect: UiRect, checked: bool, hovered: bool) {
    let track_h = 22.0f32;
    let track_w = 40.0f32;
    let tx = rect.x + (rect.w - track_w) * 0.5;
    let ty = rect.y + (rect.h - track_h) * 0.5;
    let track = UiRect::new(tx, ty, track_w, track_h);

    let track_bg = if checked {
        if hovered {
            theme::PRIMARY_CTA_HOVER
        } else {
            theme::PRIMARY_CTA_BG
        }
    } else if hovered {
        theme::HOVER_BG
    } else {
        theme::CONTROL_BG
    };
    let track_border = if checked {
        theme::PRIMARY_CTA_BG
    } else if hovered {
        theme::INPUT_BORDER
    } else {
        theme::PANEL_BORDER
    };

    fill_rounded_rect(rt, track, track_h * 0.5, track_bg);
    stroke_rounded_rect(rt, track, track_h * 0.5, track_border, 1.0);

    let thumb_r = 7.5f32;
    let cx = if checked {
        tx + track_w - 3.5 - thumb_r
    } else {
        tx + 3.5 + thumb_r
    };
    let cy = ty + track_h * 0.5;
    let thumb_color = if checked {
        theme::CANVAS_BG
    } else {
        theme::TEXT_MUTED
    };
    unsafe {
        if let Ok(brush) = rt.CreateSolidColorBrush(&thumb_color, None) {
            rt.FillEllipse(
                &D2D1_ELLIPSE {
                    point: D2D_POINT_2F { x: cx, y: cy },
                    radiusX: thumb_r,
                    radiusY: thumb_r,
                },
                &brush,
            );
        }
    }
}

/// Square rounded icon badge used in Settings/Setup section headers (`30x30`, radius `8px`).
pub fn draw_icon_badge(
    rt: &ID2D1RenderTarget,
    ctx: &D2dContext,
    icons: &mut IconCache,
    rect: UiRect,
    radius: f32,
    icon: IconName,
    icon_size: f32,
    bg: D2D1_COLOR_F,
    border: D2D1_COLOR_F,
    fg: D2D1_COLOR_F,
) {
    fill_rounded_rect(rt, rect, radius, bg);
    stroke_rounded_rect(rt, rect, radius, border, 1.0);
    let ix = rect.x + (rect.w - icon_size) * 0.5;
    let iy = rect.y + (rect.h - icon_size) * 0.5;
    icons.draw(rt, ctx, icon, ix, iy, icon_size, fg, 1.65);
}

/// Modern Studio Graphite ComboBox control (`ModernComboBoxStyle` 1-to-1).
pub fn draw_combobox(
    rt: &ID2D1RenderTarget,
    ctx: &D2dContext,
    icons: &mut IconCache,
    rect: UiRect,
    value_text: &str,
    open: bool,
    hovered: bool,
) {
    let bg = if open {
        theme::CARD_ELEVATED
    } else if hovered {
        theme::HOVER_BG
    } else {
        theme::CONTROL_BG
    };
    let border = if open {
        theme::FOCUS_BORDER
    } else if hovered {
        theme::INPUT_BORDER
    } else {
        theme::PANEL_BORDER
    };

    fill_rounded_rect(rt, rect, theme::RADIUS_BUTTON, bg);
    stroke_rounded_rect(rt, rect, theme::RADIUS_BUTTON, border, 1.0);

    draw_text(
        rt,
        ctx,
        UiRect::new(rect.x + 12.0, rect.y, (rect.w - 38.0).max(1.0), rect.h),
        value_text,
        &ctx.font_13,
        theme::TEXT_PRIMARY,
        false,
        false,
    );

    icons.draw(
        rt,
        ctx,
        IconName::NavArrowDown,
        rect.right() - 26.0,
        rect.y + (rect.h - 15.0) * 0.5,
        15.0,
        theme::TEXT_SECONDARY,
        1.65,
    );
}

/// Status pill bar (used for FFmpeg status in Settings & Setup).
pub fn draw_status_pill(
    rt: &ID2D1RenderTarget,
    ctx: &D2dContext,
    icons: &mut IconCache,
    rect: UiRect,
    ok: bool,
    text: &str,
) {
    let (bg, border, fg, icon) = if ok {
        (
            theme::SUCCESS_SUBTLE_BG,
            theme::SUCCESS_SUBTLE_BORDER,
            theme::SUCCESS_TEXT,
            IconName::Check,
        )
    } else {
        (
            theme::PAUSE_SUBTLE_BG,
            theme::PAUSE_SUBTLE_BORDER,
            theme::PAUSE_TEXT,
            IconName::WarningCircle,
        )
    };
    fill_rounded_rect(rt, rect, theme::RADIUS_BUTTON, bg);
    stroke_rounded_rect(rt, rect, theme::RADIUS_BUTTON, border, 1.0);
    icons.draw(
        rt,
        ctx,
        icon,
        rect.x + 10.0,
        rect.y + (rect.h - 14.0) * 0.5,
        14.0,
        fg,
        1.65,
    );
    draw_text(
        rt,
        ctx,
        UiRect::new(rect.x + 32.0, rect.y, (rect.w - 42.0).max(1.0), rect.h),
        text,
        &ctx.font_12,
        fg,
        false,
        false,
    );
}

pub fn draw_text(
    rt: &ID2D1RenderTarget,
    ctx: &D2dContext,
    rect: UiRect,
    text: &str,
    font: &windows::Win32::Graphics::DirectWrite::IDWriteTextFormat,
    color: D2D1_COLOR_F,
    center_h: bool,
    wrap: bool,
) {
    if let Ok(layout) = ctx.create_text_layout(text, font, rect.w.max(1.0), rect.h.max(1.0), wrap) {
        set_layout_alignment(
            &layout,
            if center_h {
                DWRITE_TEXT_ALIGNMENT_CENTER
            } else {
                DWRITE_TEXT_ALIGNMENT_LEADING
            },
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
        );
        unsafe {
            if let Ok(brush) = rt.CreateSolidColorBrush(&color, None) {
                rt.DrawTextLayout(
                    D2D_POINT_2F { x: rect.x, y: rect.y },
                    &layout,
                    &brush,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                );
            }
        }
    }
}

pub fn draw_text_field(
    rt: &ID2D1RenderTarget,
    ctx: &D2dContext,
    rect: UiRect,
    text: &str,
    placeholder: &str,
    focused: bool,
    hovered: bool,
) {
    let bg = if focused { theme::CARD_ELEVATED } else { theme::CONTROL_BG };
    let border = if focused {
        theme::FOCUS_BORDER
    } else if hovered {
        theme::INPUT_BORDER
    } else {
        theme::PANEL_BORDER
    };

    fill_rounded_rect(rt, rect, theme::RADIUS_BUTTON, bg);
    stroke_rounded_rect(rt, rect, theme::RADIUS_BUTTON, border, if focused { 1.5 } else { 1.0 });

    let inner = UiRect::new(rect.x + 10.0, rect.y, (rect.w - 20.0).max(1.0), rect.h);
    if text.is_empty() {
        draw_text(rt, ctx, inner, placeholder, &ctx.font_12, theme::TEXT_MUTED, false, false);
    } else {
        draw_text(rt, ctx, inner, text, &ctx.font_12, theme::TEXT_PRIMARY, false, false);
    }
}

pub fn draw_badge(
    rt: &ID2D1RenderTarget,
    ctx: &D2dContext,
    rect: UiRect,
    text: &str,
    bg: D2D1_COLOR_F,
    border: D2D1_COLOR_F,
    fg: D2D1_COLOR_F,
) {
    fill_rounded_rect(rt, rect, rect.h * 0.5, bg);
    stroke_rounded_rect(rt, rect, rect.h * 0.5, border, 1.0);
    draw_text(rt, ctx, rect, text, &ctx.font_11, fg, true, false);
}

pub fn draw_progress_bar(rt: &ID2D1RenderTarget, rect: UiRect, progress: f32) {
    let r = rect.h * 0.5;
    fill_rounded_rect(rt, rect, r, theme::CONTROL_BG);
    let clamped = progress.clamp(0.0, 1.0);
    if clamped > 0.005 {
        let fill = UiRect::new(rect.x, rect.y, (rect.w * clamped).max(rect.h), rect.h);
        fill_rounded_rect(rt, fill, r, theme::PRIMARY_CTA_BG);
    }
}

pub fn draw_divider_h(rt: &ID2D1RenderTarget, x1: f32, x2: f32, y: f32) {
    unsafe {
        if let Ok(brush) = rt.CreateSolidColorBrush(&theme::HAIRLINE_BORDER, None) {
            rt.DrawLine(
                D2D_POINT_2F { x: x1, y },
                D2D_POINT_2F { x: x2, y },
                &brush,
                1.0,
                None,
            );
        }
    }
}

pub fn draw_divider_v(rt: &ID2D1RenderTarget, x: f32, y1: f32, y2: f32) {
    unsafe {
        if let Ok(brush) = rt.CreateSolidColorBrush(&theme::HAIRLINE_BORDER, None) {
            rt.DrawLine(
                D2D_POINT_2F { x, y: y1 },
                D2D_POINT_2F { x, y: y2 },
                &brush,
                1.0,
                None,
            );
        }
    }
}
