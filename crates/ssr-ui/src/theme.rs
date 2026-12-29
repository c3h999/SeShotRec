use ssr_core::annotations::RgbaColor;
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;

#[inline]
pub const fn color_argb(argb: u32) -> D2D1_COLOR_F {
    let a = ((argb >> 24) & 0xFF) as f32 / 255.0;
    let r = ((argb >> 16) & 0xFF) as f32 / 255.0;
    let g = ((argb >> 8) & 0xFF) as f32 / 255.0;
    let b = (argb & 0xFF) as f32 / 255.0;
    D2D1_COLOR_F { r, g, b, a }
}

#[inline]
pub const fn color_rgb(rgb: u32) -> D2D1_COLOR_F {
    color_argb(0xFF00_0000 | rgb)
}

#[inline]
pub fn color_from_rgba(c: RgbaColor) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: c.r as f32 / 255.0,
        g: c.g as f32 / 255.0,
        b: c.b as f32 / 255.0,
        a: c.a as f32 / 255.0,
    }
}

// Studio Graphite Design System (verified WCAG AA contrast pairs)
pub const CANVAS_BG: D2D1_COLOR_F = color_rgb(0x121316);
pub const CARD_BG: D2D1_COLOR_F = color_rgb(0x191B1F);
pub const CARD_ELEVATED: D2D1_COLOR_F = color_rgb(0x202329);
pub const PANEL_BG: D2D1_COLOR_F = color_argb(0xF21E2026);
pub const PANEL_BG_SOLID: D2D1_COLOR_F = color_rgb(0x1E2026);
pub const CONTROL_BG: D2D1_COLOR_F = color_rgb(0x252830);
pub const HOVER_BG: D2D1_COLOR_F = color_rgb(0x2E323C);
pub const PRESSED_BG: D2D1_COLOR_F = color_rgb(0x373C48);

pub const HAIRLINE_BORDER: D2D1_COLOR_F = color_rgb(0x2A2E37);
pub const PANEL_BORDER: D2D1_COLOR_F = color_rgb(0x3D424F);
pub const INPUT_BORDER: D2D1_COLOR_F = color_rgb(0x5F6678);
pub const FOCUS_BORDER: D2D1_COLOR_F = color_rgb(0x8D96A8);
pub const SUBTLE_HIGHLIGHT: D2D1_COLOR_F = color_argb(0x16FFFFFF);
pub const SHADOW_COLOR: D2D1_COLOR_F = color_argb(0x5A000000);

pub const ACTIVE_PILL_BG: D2D1_COLOR_F = color_rgb(0x353A46);
pub const ACTIVE_PILL_BORDER: D2D1_COLOR_F = color_rgb(0x5F6678);

// Primary CTA: Satin Silver
pub const PRIMARY_CTA_BG: D2D1_COLOR_F = color_rgb(0xECEEF2);
pub const PRIMARY_CTA_HOVER: D2D1_COLOR_F = color_rgb(0xF6F7F9);
pub const PRIMARY_CTA_PRESSED: D2D1_COLOR_F = color_rgb(0xD4D8E0);
pub const PRIMARY_CTA_FG: D2D1_COLOR_F = color_rgb(0x121316);

// Semantic Status: Success / Active Audio
pub const SUCCESS_EMERALD: D2D1_COLOR_F = color_rgb(0x47A885);
pub const SUCCESS_SUBTLE_BG: D2D1_COLOR_F = color_argb(0x2447A885);
pub const SUCCESS_SUBTLE_HOVER: D2D1_COLOR_F = color_argb(0x3847A885);
pub const SUCCESS_SUBTLE_BORDER: D2D1_COLOR_F = color_argb(0x5847A885);
pub const SUCCESS_TEXT: D2D1_COLOR_F = color_rgb(0x7BD4B3);

// Semantic Status: Record / Destructive (CR 5.02:1 with white)
pub const RECORD_ROSE: D2D1_COLOR_F = color_rgb(0xC93A49);
pub const RECORD_ROSE_HOVER: D2D1_COLOR_F = color_rgb(0xB83240);
pub const RECORD_ROSE_PRESSED: D2D1_COLOR_F = color_rgb(0xA22936);
pub const RECORD_SUBTLE_BG: D2D1_COLOR_F = color_argb(0x24D94857);
pub const RECORD_SUBTLE_HOVER: D2D1_COLOR_F = color_argb(0x3AD94857);
pub const RECORD_SUBTLE_BORDER: D2D1_COLOR_F = color_argb(0x58D94857);
pub const RECORD_TEXT: D2D1_COLOR_F = color_rgb(0xF28B95);

// Semantic Status: Pause / Warning
pub const PAUSE_AMBER: D2D1_COLOR_F = color_rgb(0xDBA03B);
pub const PAUSE_SUBTLE_BG: D2D1_COLOR_F = color_argb(0x24DBA03B);
pub const PAUSE_SUBTLE_HOVER: D2D1_COLOR_F = color_argb(0x38DBA03B);
pub const PAUSE_SUBTLE_BORDER: D2D1_COLOR_F = color_argb(0x58DBA03B);
pub const PAUSE_TEXT: D2D1_COLOR_F = color_rgb(0xECC06E);

// Typography
pub const TEXT_PRIMARY: D2D1_COLOR_F = color_rgb(0xF3F4F6);
pub const TEXT_SECONDARY: D2D1_COLOR_F = color_rgb(0xC8CDD8);
pub const TEXT_MUTED: D2D1_COLOR_F = color_rgb(0x949AA8);
pub const WHITE: D2D1_COLOR_F = color_rgb(0xFFFFFF);
pub const TRANSPARENT: D2D1_COLOR_F = color_argb(0x00000000);

// Overlay dim scrim (#88101114 from SelectionOverlayWindow.xaml)
pub const OVERLAY_SCRIM: D2D1_COLOR_F = color_argb(0x88101114);
pub const SELECTION_BORDER: D2D1_COLOR_F = color_rgb(0xE2E6EE);
pub const ACCENT_PRIMARY_HOVER: D2D1_COLOR_F = color_rgb(0xA5AEBF);

// Concentric Radii (outer = inner + pad)
pub const RADIUS_PANEL: f32 = 14.0;
pub const RADIUS_CARD: f32 = 14.0;
pub const RADIUS_BUTTON: f32 = 8.0;
pub const RADIUS_SMALL: f32 = 6.0;

// Exact 8-color swatch palette from SelectionOverlayWindow.xaml (4x2 grid)
pub const ANNOTATION_COLORS: [RgbaColor; 8] = [
    RgbaColor::rgb(0xE0, 0x5A, 0x68), // Coral Red
    RgbaColor::rgb(0xE5, 0xA9, 0x3C), // Warm Amber
    RgbaColor::rgb(0x47, 0xA8, 0x85), // Sage Emerald
    RgbaColor::rgb(0x5B, 0x9B, 0xD5), // Slate Blue
    RgbaColor::rgb(0x8C, 0x82, 0xD8), // Soft Violet
    RgbaColor::rgb(0x9C, 0xA3, 0xAF), // Cool Gray
    RgbaColor::rgb(0xF3, 0xF4, 0xF6), // Chalk White
    RgbaColor::rgb(0x18, 0x1A, 0x1F), // Ink Black
];

pub const ANNOTATION_THICKNESSES: [f64; 3] = [2.0, 4.0, 7.0];

// DWM caption color (COLORREF is 0x00BBGGRR)
pub const DWM_CAPTION_COLORREF: u32 = 0x0016_1312; // #121316
pub const DWM_BORDER_COLORREF: u32 = 0x0037_2E2A; // #2A2E37
