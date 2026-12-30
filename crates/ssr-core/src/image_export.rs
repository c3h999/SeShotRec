use crate::annotations::{
    compute_arrow_geometry, AnnotationItem, AnnotationTool, PointF, RectF, RgbaColor,
};
use crate::region::CaptureRegion;
use std::fs::{self, File};
use std::io::BufWriter;
use std::path::Path;

/// Top-down 32-bit BGRA pixel buffer (4 bytes per pixel: B, G, R, A).
#[derive(Debug, Clone)]
pub struct BgraFrame {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

impl BgraFrame {
    pub fn new_solid(width: u32, height: u32, color: RgbaColor) -> Self {
        let mut pixels = vec![0u8; (width as usize) * (height as usize) * 4];
        for px in pixels.chunks_exact_mut(4) {
            px[0] = color.b;
            px[1] = color.g;
            px[2] = color.r;
            px[3] = color.a;
        }
        Self { width, height, pixels }
    }

    pub fn crop(&self, x: u32, y: u32, w: u32, h: u32) -> Self {
        let sx = x.min(self.width.saturating_sub(1));
        let sy = y.min(self.height.saturating_sub(1));
        let cw = w.max(1).min(self.width - sx);
        let ch = h.max(1).min(self.height - sy);
        let mut out = vec![0u8; (cw as usize) * (ch as usize) * 4];
        let src_stride = (self.width as usize) * 4;
        let dst_stride = (cw as usize) * 4;
        for row in 0..ch as usize {
            let s_off = (sy as usize + row) * src_stride + (sx as usize) * 4;
            let d_off = row * dst_stride;
            out[d_off..d_off + dst_stride]
                .copy_from_slice(&self.pixels[s_off..s_off + dst_stride]);
        }
        Self { width: cw, height: ch, pixels: out }
    }

    #[inline]
    fn blend_pixel(&mut self, x: i32, y: i32, color: RgbaColor, coverage: f64) {
        if x < 0 || y < 0 || x >= self.width as i32 || y >= self.height as i32 {
            return;
        }
        let a = (coverage.clamp(0.0, 1.0) * (color.a as f64 / 255.0)) as f32;
        if a <= 0.001 {
            return;
        }
        let idx = ((y as usize) * (self.width as usize) + (x as usize)) * 4;
        let inv = 1.0 - a;
        self.pixels[idx] = (color.b as f32 * a + self.pixels[idx] as f32 * inv).round() as u8;
        self.pixels[idx + 1] =
            (color.g as f32 * a + self.pixels[idx + 1] as f32 * inv).round() as u8;
        self.pixels[idx + 2] =
            (color.r as f32 * a + self.pixels[idx + 2] as f32 * inv).round() as u8;
        self.pixels[idx + 3] = 255;
    }
}

/// Crops `region_px` from `screen` (whose top-left is at `virtual_origin`) and composites
/// all vector annotations + pixelation blur blocks into a clean physical-pixel `BgraFrame`.
pub fn render_annotated_region(
    screen: &BgraFrame,
    virtual_origin: (i32, i32),
    region_px: CaptureRegion,
    selection_dip: RectF,
    annotations: &[AnnotationItem],
) -> BgraFrame {
    let src_x = (region_px.x - virtual_origin.0).clamp(0, (screen.width as i32 - 1).max(0)) as u32;
    let src_y = (region_px.y - virtual_origin.1).clamp(0, (screen.height as i32 - 1).max(0)) as u32;
    let w = (region_px.width.max(1) as u32).min(screen.width.saturating_sub(src_x).max(1));
    let h = (region_px.height.max(1) as u32).min(screen.height.saturating_sub(src_y).max(1));

    let mut result = screen.crop(src_x, src_y, w, h);

    let scale_x = if selection_dip.width > 0.0 {
        w as f64 / selection_dip.width
    } else {
        1.0
    };
    let scale_y = if selection_dip.height > 0.0 {
        h as f64 / selection_dip.height
    } else {
        1.0
    };
    let scale_avg = (scale_x + scale_y) * 0.5;

    let to_local = |pt: PointF| -> PointF {
        PointF::new(
            (pt.x - selection_dip.left()) * scale_x,
            (pt.y - selection_dip.top()) * scale_y,
        )
    };

    for item in annotations {
        match item.tool {
            AnnotationTool::Select => {}
            AnnotationTool::Blur => {
                apply_pixelate(&mut result, item, selection_dip, scale_x, scale_y);
            }
            AnnotationTool::Pen => {
                if item.points.len() >= 2 {
                    let width = (item.thickness * scale_avg).max(1.0);
                    let pts: Vec<PointF> = item.points.iter().copied().map(to_local).collect();
                    draw_polyline_aa(&mut result, &pts, width, item.color);
                }
            }
            AnnotationTool::Line => {
                let width = (item.thickness * scale_avg).max(1.0);
                draw_capsule_aa(
                    &mut result,
                    to_local(item.start),
                    to_local(item.end),
                    width * 0.5,
                    item.color,
                );
            }
            AnnotationTool::Arrow => {
                let p1 = to_local(item.start);
                let p2 = to_local(item.end);
                let width = (item.thickness * scale_avg).max(1.0);
                if let Some(arrow) =
                    compute_arrow_geometry(p1.x, p1.y, p2.x, p2.y, width, 12.0 * scale_avg)
                {
                    draw_capsule_aa(
                        &mut result,
                        p1,
                        PointF::new(arrow.shaft_end_x, arrow.shaft_end_y),
                        width * 0.5,
                        item.color,
                    );
                    fill_triangle_aa(
                        &mut result,
                        p2,
                        PointF::new(arrow.left_wing_x, arrow.left_wing_y),
                        PointF::new(arrow.right_wing_x, arrow.right_wing_y),
                        item.color,
                    );
                }
            }
        }
    }

    result
}

fn draw_polyline_aa(frame: &mut BgraFrame, pts: &[PointF], width: f64, color: RgbaColor) {
    if pts.len() < 2 {
        return;
    }
    let radius = width * 0.5;
    let pad = (radius + 2.0).ceil() as i32;
    let mut min_x = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for p in pts {
        min_x = min_x.min(p.x);
        max_x = max_x.max(p.x);
        min_y = min_y.min(p.y);
        max_y = max_y.max(p.y);
    }

    let x0 = ((min_x.floor() as i32) - pad).clamp(0, frame.width as i32);
    let y0 = ((min_y.floor() as i32) - pad).clamp(0, frame.height as i32);
    let x1 = ((max_x.ceil() as i32) + pad).clamp(0, frame.width as i32);
    let y1 = ((max_y.ceil() as i32) + pad).clamp(0, frame.height as i32);
    let bw = (x1 - x0).max(0) as usize;
    let bh = (y1 - y0).max(0) as usize;
    if bw == 0 || bh == 0 {
        return;
    }

    // Rasterize each segment only over its tight AABB into a max-coverage mask:
    // preserves exact join anti-aliasing without alpha doubling AND stays O(stroke_len * width).
    let mut cov_mask = vec![0u8; bw * bh];
    for seg in pts.windows(2) {
        let sx0 = ((seg[0].x.min(seg[1].x).floor() as i32) - pad).clamp(x0, x1);
        let sy0 = ((seg[0].y.min(seg[1].y).floor() as i32) - pad).clamp(y0, y1);
        let sx1 = ((seg[0].x.max(seg[1].x).ceil() as i32) + pad).clamp(x0, x1);
        let sy1 = ((seg[0].y.max(seg[1].y).ceil() as i32) + pad).clamp(y0, y1);

        for y in sy0..sy1 {
            let py = y as f64 + 0.5;
            let row = (y - y0) as usize * bw;
            for x in sx0..sx1 {
                let px = x as f64 + 0.5;
                let d = dist_sq_point_segment(px, py, seg[0], seg[1]).sqrt() - radius;
                if d < 0.75 {
                    let c = (((0.75 - d) / 1.5).clamp(0.0, 1.0) * 255.0).round() as u8;
                    let idx = row + (x - x0) as usize;
                    if c > cov_mask[idx] {
                        cov_mask[idx] = c;
                    }
                }
            }
        }
    }

    for dy in 0..bh {
        let row = dy * bw;
        for dx in 0..bw {
            let c = cov_mask[row + dx];
            if c > 0 {
                frame.blend_pixel(x0 + dx as i32, y0 + dy as i32, color, c as f64 / 255.0);
            }
        }
    }
}

fn draw_capsule_aa(frame: &mut BgraFrame, a: PointF, b: PointF, radius: f64, color: RgbaColor) {
    let pad = (radius + 2.0).ceil() as i32;
    let x0 = ((a.x.min(b.x).floor() as i32) - pad).clamp(0, frame.width as i32);
    let y0 = ((a.y.min(b.y).floor() as i32) - pad).clamp(0, frame.height as i32);
    let x1 = ((a.x.max(b.x).ceil() as i32) + pad).clamp(0, frame.width as i32);
    let y1 = ((a.y.max(b.y).ceil() as i32) + pad).clamp(0, frame.height as i32);

    for y in y0..y1 {
        let py = y as f64 + 0.5;
        for x in x0..x1 {
            let px = x as f64 + 0.5;
            let d = dist_sq_point_segment(px, py, a, b).sqrt() - radius;
            if d < 0.75 {
                let cov = (0.75 - d) / 1.5;
                frame.blend_pixel(x, y, color, cov);
            }
        }
    }
}

#[inline]
fn dist_sq_point_segment(px: f64, py: f64, a: PointF, b: PointF) -> f64 {
    let vx = b.x - a.x;
    let vy = b.y - a.y;
    let wx = px - a.x;
    let wy = py - a.y;
    let len2 = vx * vx + vy * vy;
    if len2 <= 1e-9 {
        return wx * wx + wy * wy;
    }
    let t = ((wx * vx + wy * vy) / len2).clamp(0.0, 1.0);
    let dx = px - (a.x + t * vx);
    let dy = py - (a.y + t * vy);
    dx * dx + dy * dy
}

fn fill_triangle_aa(
    frame: &mut BgraFrame,
    a: PointF,
    b: PointF,
    c: PointF,
    color: RgbaColor,
) {
    let x0 = (a.x.min(b.x).min(c.x).floor() as i32 - 1).clamp(0, frame.width as i32);
    let y0 = (a.y.min(b.y).min(c.y).floor() as i32 - 1).clamp(0, frame.height as i32);
    let x1 = (a.x.max(b.x).max(c.x).ceil() as i32 + 1).clamp(0, frame.width as i32);
    let y1 = (a.y.max(b.y).max(c.y).ceil() as i32 + 1).clamp(0, frame.height as i32);

    // 4x4 supersampling inside triangle bounding box for crisp anti-aliased arrowheads
    const SUB: f64 = 4.0;
    let area = edge_fn(a, b, c);
    if area.abs() < 1e-6 {
        return;
    }
    let sign = if area > 0.0 { 1.0 } else { -1.0 };

    for y in y0..y1 {
        for x in x0..x1 {
            let mut hits = 0u32;
            for sy in 0..4 {
                let py = y as f64 + (sy as f64 + 0.5) / SUB;
                for sx in 0..4 {
                    let px = x as f64 + (sx as f64 + 0.5) / SUB;
                    let p = PointF::new(px, py);
                    if edge_fn(a, b, p) * sign >= 0.0
                        && edge_fn(b, c, p) * sign >= 0.0
                        && edge_fn(c, a, p) * sign >= 0.0
                    {
                        hits += 1;
                    }
                }
            }
            if hits > 0 {
                frame.blend_pixel(x, y, color, hits as f64 / 16.0);
            }
        }
    }
}

#[inline]
fn edge_fn(a: PointF, b: PointF, p: PointF) -> f64 {
    (b.x - a.x) * (p.y - a.y) - (b.y - a.y) * (p.x - a.x)
}

fn apply_pixelate(
    target: &mut BgraFrame,
    item: &AnnotationItem,
    selection_dip: RectF,
    scale_x: f64,
    scale_y: f64,
) {
    let b = item.bounds();
    let x = ((b.left() - selection_dip.left()) * scale_x).floor() as i32;
    let y = ((b.top() - selection_dip.top()) * scale_y).floor() as i32;
    let w = (b.width * scale_x).ceil() as i32;
    let h = (b.height * scale_y).ceil() as i32;

    let x0 = x.clamp(0, target.width as i32) as usize;
    let y0 = y.clamp(0, target.height as i32) as usize;
    let x1 = (x + w).clamp(0, target.width as i32) as usize;
    let y1 = (y + h).clamp(0, target.height as i32) as usize;

    let rw = x1.saturating_sub(x0);
    let rh = y1.saturating_sub(y0);
    if rw < 2 || rh < 2 {
        return;
    }

    let block_size = (12.0 * ((scale_x + scale_y) * 0.5)).round().max(8.0) as usize;
    let stride = (target.width as usize) * 4;

    let mut by = y0;
    while by < y1 {
        let bh = block_size.min(y1 - by);
        let mut bx = x0;
        while bx < x1 {
            let bw = block_size.min(x1 - bx);
            let mut sum_b = 0u64;
            let mut sum_g = 0u64;
            let mut sum_r = 0u64;
            let count = (bw * bh) as u64;

            for py in by..(by + bh) {
                let row_off = py * stride;
                for px in bx..(bx + bw) {
                    let idx = row_off + px * 4;
                    sum_b += target.pixels[idx] as u64;
                    sum_g += target.pixels[idx + 1] as u64;
                    sum_r += target.pixels[idx + 2] as u64;
                }
            }

            let avg_b = (sum_b / count) as u8;
            let avg_g = (sum_g / count) as u8;
            let avg_r = (sum_r / count) as u8;

            for py in by..(by + bh) {
                let row_off = py * stride;
                for px in bx..(bx + bw) {
                    let idx = row_off + px * 4;
                    target.pixels[idx] = avg_b;
                    target.pixels[idx + 1] = avg_g;
                    target.pixels[idx + 2] = avg_r;
                    target.pixels[idx + 3] = 255;
                }
            }

            bx += block_size;
        }
        by += block_size;
    }
}

pub fn encode_png_bytes(frame: &BgraFrame) -> Result<Vec<u8>, String> {
    let mut rgba = vec![0u8; (frame.width as usize) * (frame.height as usize) * 4];
    for (src, dst) in frame.pixels.chunks_exact(4).zip(rgba.chunks_exact_mut(4)) {
        dst[0] = src[2];
        dst[1] = src[1];
        dst[2] = src[0];
        dst[3] = 255;
    }

    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, frame.width, frame.height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
        writer.write_image_data(&rgba).map_err(|e| e.to_string())?;
    }
    Ok(out)
}

pub fn save_frame_to_file(frame: &BgraFrame, path: &Path) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();

    if ext == "jpg" || ext == "jpeg" {
        let mut rgb = vec![0u8; (frame.width as usize) * (frame.height as usize) * 3];
        for (src, dst) in frame.pixels.chunks_exact(4).zip(rgb.chunks_exact_mut(3)) {
            dst[0] = src[2];
            dst[1] = src[1];
            dst[2] = src[0];
        }
        let jw = u16::try_from(frame.width)
            .map_err(|_| "Ширина изображения превышает предел JPEG (65535 px)".to_string())?;
        let jh = u16::try_from(frame.height)
            .map_err(|_| "Высота изображения превышает предел JPEG (65535 px)".to_string())?;
        let file = File::create(path).map_err(|e| e.to_string())?;
        let writer = BufWriter::new(file);
        let encoder = jpeg_encoder::Encoder::new(writer, 95);
        encoder
            .encode(&rgb, jw, jh, jpeg_encoder::ColorType::Rgb)
            .map_err(|e| e.to_string())?;
    } else {
        let png_bytes = encode_png_bytes(frame)?;
        fs::write(path, png_bytes).map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_annotations_and_exports_png_and_jpeg() {
        let screen = BgraFrame::new_solid(200, 150, RgbaColor::rgb(20, 22, 26));
        let mut arrow = AnnotationItem::new(
            AnnotationTool::Arrow,
            RgbaColor::rgb(224, 90, 104),
            4.0,
            PointF::new(10.0, 10.0),
        );
        arrow.end = PointF::new(90.0, 50.0);

        let mut blur = AnnotationItem::new(
            AnnotationTool::Blur,
            RgbaColor::rgb(0, 0, 0),
            3.0,
            PointF::new(20.0, 20.0),
        );
        blur.end = PointF::new(60.0, 60.0);

        let out = render_annotated_region(
            &screen,
            (0, 0),
            CaptureRegion::new(0, 0, 120, 100),
            RectF::new(0.0, 0.0, 120.0, 100.0),
            &[arrow, blur],
        );
        assert_eq!(out.width, 120);
        assert_eq!(out.height, 100);

        let png = encode_png_bytes(&out).unwrap();
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");

        let tmp_jpg = std::env::temp_dir().join("ssr_core_export_test.jpg");
        save_frame_to_file(&out, &tmp_jpg).unwrap();
        let jpg_bytes = fs::read(&tmp_jpg).unwrap();
        assert_eq!(&jpg_bytes[..2], &[0xFF, 0xD8]);
        let _ = fs::remove_file(&tmp_jpg);
    }
}
