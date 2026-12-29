use ssr_core::settings::to_wide_null;
use windows::core::PCWSTR;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Bitmap, ID2D1DCRenderTarget, ID2D1Factory, ID2D1HwndRenderTarget,
    ID2D1RenderTarget, ID2D1StrokeStyle, D2D1_BITMAP_PROPERTIES, D2D1_CAP_STYLE_FLAT,
    D2D1_CAP_STYLE_ROUND, D2D1_DASH_STYLE_DASH, D2D1_DASH_STYLE_SOLID, D2D1_FACTORY_TYPE_SINGLE_THREADED,
    D2D1_HWND_RENDER_TARGET_PROPERTIES, D2D1_LINE_JOIN_ROUND, D2D1_PRESENT_OPTIONS_IMMEDIATELY,
    D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_DEFAULT, D2D1_STROKE_STYLE_PROPERTIES,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, IDWriteTextLayout,
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT, DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_WEIGHT_NORMAL,
    DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_PARAGRAPH_ALIGNMENT, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_WORD_WRAPPING_NO_WRAP,
    DWRITE_WORD_WRAPPING_WRAP,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;

/// Lazily created Direct2D + DirectWrite graphics context.
/// Drop when no windows are visible to keep idle RAM minimal.
pub struct D2dContext {
    pub factory: ID2D1Factory,
    pub dwrite: IDWriteFactory,
    pub stroke_round: ID2D1StrokeStyle,
    pub stroke_flat: ID2D1StrokeStyle,
    pub stroke_dashed: ID2D1StrokeStyle,
    pub font_11: IDWriteTextFormat,
    pub font_12: IDWriteTextFormat,
    pub font_12_semi: IDWriteTextFormat,
    pub font_13: IDWriteTextFormat,
    pub font_13_semi: IDWriteTextFormat,
    pub font_14_semi: IDWriteTextFormat,
    pub font_18_bold: IDWriteTextFormat,
    pub font_mono_12: IDWriteTextFormat,
}

impl D2dContext {
    pub fn new() -> Result<Self, String> {
        unsafe {
            let factory: ID2D1Factory =
                D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)
                    .map_err(|e| format!("D2D1CreateFactory failed: {e}"))?;

            let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)
                .map_err(|e| format!("DWriteCreateFactory failed: {e}"))?;

            let round_props = D2D1_STROKE_STYLE_PROPERTIES {
                startCap: D2D1_CAP_STYLE_ROUND,
                endCap: D2D1_CAP_STYLE_ROUND,
                dashCap: D2D1_CAP_STYLE_ROUND,
                lineJoin: D2D1_LINE_JOIN_ROUND,
                miterLimit: 10.0,
                dashStyle: D2D1_DASH_STYLE_SOLID,
                dashOffset: 0.0,
            };
            let stroke_round = factory
                .CreateStrokeStyle(&round_props, None)
                .map_err(|e| e.to_string())?;

            let flat_props = D2D1_STROKE_STYLE_PROPERTIES {
                startCap: D2D1_CAP_STYLE_ROUND,
                endCap: D2D1_CAP_STYLE_FLAT,
                dashCap: D2D1_CAP_STYLE_FLAT,
                lineJoin: D2D1_LINE_JOIN_ROUND,
                miterLimit: 10.0,
                dashStyle: D2D1_DASH_STYLE_SOLID,
                dashOffset: 0.0,
            };
            let stroke_flat = factory
                .CreateStrokeStyle(&flat_props, None)
                .map_err(|e| e.to_string())?;

            let dash_props = D2D1_STROKE_STYLE_PROPERTIES {
                startCap: D2D1_CAP_STYLE_FLAT,
                endCap: D2D1_CAP_STYLE_FLAT,
                dashCap: D2D1_CAP_STYLE_FLAT,
                lineJoin: D2D1_LINE_JOIN_ROUND,
                miterLimit: 10.0,
                dashStyle: D2D1_DASH_STYLE_DASH,
                dashOffset: 0.0,
            };
            let stroke_dashed = factory
                .CreateStrokeStyle(&dash_props, None)
                .map_err(|e| e.to_string())?;

            let font_11 = create_text_format(&dwrite, "Segoe UI", 11.0, DWRITE_FONT_WEIGHT_NORMAL)?;
            let font_12 = create_text_format(&dwrite, "Segoe UI", 12.0, DWRITE_FONT_WEIGHT_NORMAL)?;
            let font_12_semi =
                create_text_format(&dwrite, "Segoe UI", 12.0, DWRITE_FONT_WEIGHT_SEMI_BOLD)?;
            let font_13 = create_text_format(&dwrite, "Segoe UI", 13.0, DWRITE_FONT_WEIGHT_NORMAL)?;
            let font_13_semi =
                create_text_format(&dwrite, "Segoe UI", 13.0, DWRITE_FONT_WEIGHT_SEMI_BOLD)?;
            let font_14_semi =
                create_text_format(&dwrite, "Segoe UI", 14.0, DWRITE_FONT_WEIGHT_SEMI_BOLD)?;
            let font_18_bold =
                create_text_format(&dwrite, "Segoe UI", 18.0, DWRITE_FONT_WEIGHT_BOLD)?;
            let font_mono_12 =
                create_text_format(&dwrite, "Consolas", 12.5, DWRITE_FONT_WEIGHT_SEMI_BOLD)?;

            Ok(Self {
                factory,
                dwrite,
                stroke_round,
                stroke_flat,
                stroke_dashed,
                font_11,
                font_12,
                font_12_semi,
                font_13,
                font_13_semi,
                font_14_semi,
                font_18_bold,
                font_mono_12,
            })
        }
    }

    pub fn create_hwnd_target(
        &self,
        hwnd: HWND,
        width_px: u32,
        height_px: u32,
        dpi: f32,
    ) -> Result<ID2D1HwndRenderTarget, String> {
        let rt_props = D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: dpi,
            dpiY: dpi,
            ..Default::default()
        };
        let hwnd_props = D2D1_HWND_RENDER_TARGET_PROPERTIES {
            hwnd,
            pixelSize: D2D_SIZE_U {
                width: width_px.max(1),
                height: height_px.max(1),
            },
            presentOptions: D2D1_PRESENT_OPTIONS_IMMEDIATELY,
        };
        unsafe {
            self.factory
                .CreateHwndRenderTarget(&rt_props, &hwnd_props)
                .map_err(|e| format!("CreateHwndRenderTarget failed: {e}"))
        }
    }

    pub fn create_dc_target(&self, dpi: f32) -> Result<ID2D1DCRenderTarget, String> {
        let rt_props = D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: dpi,
            dpiY: dpi,
            ..Default::default()
        };
        unsafe {
            self.factory
                .CreateDCRenderTarget(&rt_props)
                .map_err(|e| format!("CreateDCRenderTarget failed: {e}"))
        }
    }

    pub fn create_text_layout(
        &self,
        text: &str,
        format: &IDWriteTextFormat,
        max_w: f32,
        max_h: f32,
        wrap: bool,
    ) -> Result<IDWriteTextLayout, String> {
        let wide: Vec<u16> = text.encode_utf16().collect();
        unsafe {
            let layout = self
                .dwrite
                .CreateTextLayout(&wide, format, max_w.max(1.0), max_h.max(1.0))
                .map_err(|e| e.to_string())?;
            let _ = layout.SetWordWrapping(if wrap {
                DWRITE_WORD_WRAPPING_WRAP
            } else {
                DWRITE_WORD_WRAPPING_NO_WRAP
            });
            Ok(layout)
        }
    }

    pub fn measure_text(&self, text: &str, format: &IDWriteTextFormat) -> (f32, f32) {
        let Ok(layout) = self.create_text_layout(text, format, 4096.0, 200.0, false) else {
            return (0.0, 16.0);
        };
        let mut metrics = Default::default();
        if unsafe { layout.GetMetrics(&mut metrics) }.is_ok() {
            (metrics.widthIncludingTrailingWhitespace, metrics.height)
        } else {
            (0.0, 16.0)
        }
    }
}

fn create_text_format(
    dwrite: &IDWriteFactory,
    family: &str,
    size: f32,
    weight: DWRITE_FONT_WEIGHT,
) -> Result<IDWriteTextFormat, String> {
    let family_w = to_wide_null(family);
    let locale_w = to_wide_null("ru-RU");
    unsafe {
        let fmt = dwrite
            .CreateTextFormat(
                PCWSTR(family_w.as_ptr()),
                None,
                weight,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                PCWSTR(locale_w.as_ptr()),
            )
            .map_err(|e| e.to_string())?;
        let _ = fmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
        let _ = fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        let _ = fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
        Ok(fmt)
    }
}

pub fn set_layout_alignment(
    layout: &IDWriteTextLayout,
    h_align: DWRITE_TEXT_ALIGNMENT,
    v_align: DWRITE_PARAGRAPH_ALIGNMENT,
) {
    unsafe {
        let _ = layout.SetTextAlignment(h_align);
        let _ = layout.SetParagraphAlignment(v_align);
    }
}

/// Uploads a top-down BGRA32 (premultiplied) buffer to a Direct2D bitmap.
pub fn create_bitmap_from_bgra(
    rt: &ID2D1RenderTarget,
    width: u32,
    height: u32,
    bgra: &[u8],
) -> Result<ID2D1Bitmap, String> {
    let props = D2D1_BITMAP_PROPERTIES {
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
        },
        dpiX: 96.0,
        dpiY: 96.0,
    };
    unsafe {
        rt.CreateBitmap(
            D2D_SIZE_U { width, height },
            Some(bgra.as_ptr() as *const _),
            width * 4,
            &props,
        )
        .map_err(|e| format!("CreateBitmap failed: {e}"))
    }
}

/// Decodes embedded PNG bytes into premultiplied BGRA32 pixels `(width, height, bgra)`.
pub fn decode_png_to_premul_bgra(png_bytes: &[u8]) -> Result<(u32, u32, Vec<u8>), String> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(png_bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().map_err(|e| e.to_string())?;
    let mut buf = vec![0u8; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).map_err(|e| e.to_string())?;
    let raw = &buf[..info.buffer_size()];
    let mut bgra = vec![0u8; (info.width as usize) * (info.height as usize) * 4];

    match info.color_type {
        png::ColorType::Rgba => {
            for (src, dst) in raw.chunks_exact(4).zip(bgra.chunks_exact_mut(4)) {
                let a = src[3] as u32;
                dst[0] = ((src[2] as u32 * a + 127) / 255) as u8;
                dst[1] = ((src[1] as u32 * a + 127) / 255) as u8;
                dst[2] = ((src[0] as u32 * a + 127) / 255) as u8;
                dst[3] = src[3];
            }
        }
        png::ColorType::Rgb => {
            for (src, dst) in raw.chunks_exact(3).zip(bgra.chunks_exact_mut(4)) {
                dst[0] = src[2];
                dst[1] = src[1];
                dst[2] = src[0];
                dst[3] = 255;
            }
        }
        _ => return Err("Unsupported PNG color type".to_string()),
    }
    Ok((info.width, info.height, bgra))
}
