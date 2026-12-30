use std::f64::consts::PI;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AnnotationTool {
    Select,
    Pen,
    Line,
    Arrow,
    Blur,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RgbaColor {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl RgbaColor {
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }
    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct PointF {
    pub x: f64,
    pub y: f64,
}

impl PointF {
    pub const fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct RectF {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl RectF {
    pub const fn new(x: f64, y: f64, width: f64, height: f64) -> Self {
        Self { x, y, width, height }
    }
    pub fn left(&self) -> f64 {
        self.x
    }
    pub fn top(&self) -> f64 {
        self.y
    }
    pub fn right(&self) -> f64 {
        self.x + self.width
    }
    pub fn bottom(&self) -> f64 {
        self.y + self.height
    }
}

#[derive(Debug, Clone)]
pub struct AnnotationItem {
    pub tool: AnnotationTool,
    pub color: RgbaColor,
    pub thickness: f64,
    pub start: PointF,
    pub end: PointF,
    pub points: Vec<PointF>,
}

impl AnnotationItem {
    pub fn new(tool: AnnotationTool, color: RgbaColor, thickness: f64, start: PointF) -> Self {
        let mut points = Vec::new();
        if tool == AnnotationTool::Pen {
            points.push(start);
        }
        Self {
            tool,
            color,
            thickness,
            start,
            end: start,
            points,
        }
    }

    pub fn bounds(&self) -> RectF {
        if self.tool == AnnotationTool::Pen && !self.points.is_empty() {
            let mut min_x = self.points[0].x;
            let mut max_x = self.points[0].x;
            let mut min_y = self.points[0].y;
            let mut max_y = self.points[0].y;
            for p in &self.points[1..] {
                if p.x < min_x {
                    min_x = p.x;
                }
                if p.x > max_x {
                    max_x = p.x;
                }
                if p.y < min_y {
                    min_y = p.y;
                }
                if p.y > max_y {
                    max_y = p.y;
                }
            }
            return RectF::new(min_x, min_y, (max_x - min_x).max(1.0), (max_y - min_y).max(1.0));
        }
        RectF::new(
            self.start.x.min(self.end.x),
            self.start.y.min(self.end.y),
            (self.end.x - self.start.x).abs(),
            (self.end.y - self.start.y).abs(),
        )
    }
}

#[derive(Debug, Default)]
pub struct AnnotationHistory {
    items: Vec<AnnotationItem>,
    redo_stack: Vec<AnnotationItem>,
    revision: u64,
}

impl AnnotationHistory {
    pub fn items(&self) -> &[AnnotationItem] {
        &self.items
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn can_undo(&self) -> bool {
        !self.items.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    pub fn add(&mut self, item: AnnotationItem) {
        self.items.push(item);
        self.redo_stack.clear();
        self.revision = self.revision.wrapping_add(1);
    }

    pub fn undo(&mut self) -> bool {
        if let Some(last) = self.items.pop() {
            self.redo_stack.push(last);
            self.revision = self.revision.wrapping_add(1);
            true
        } else {
            false
        }
    }

    pub fn redo(&mut self) -> bool {
        if let Some(item) = self.redo_stack.pop() {
            self.items.push(item);
            self.revision = self.revision.wrapping_add(1);
            true
        } else {
            false
        }
    }

    pub fn clear(&mut self) {
        self.items.clear();
        self.redo_stack.clear();
        self.revision = self.revision.wrapping_add(1);
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ArrowGeometry {
    pub shaft_end_x: f64,
    pub shaft_end_y: f64,
    pub left_wing_x: f64,
    pub left_wing_y: f64,
    pub right_wing_x: f64,
    pub right_wing_y: f64,
}

const HEAD_HALF_ANGLE_RAD: f64 = PI / 6.5;

pub fn compute_arrow_geometry(
    start_x: f64,
    start_y: f64,
    end_x: f64,
    end_y: f64,
    stroke_width: f64,
    min_head_length: f64,
) -> Option<ArrowGeometry> {
    let dx = end_x - start_x;
    let dy = end_y - start_y;
    let len = dx.hypot(dy);
    if len < 2.0 {
        return None;
    }

    let head_len = min_head_length.max(stroke_width * 4.2);
    let angle = dy.atan2(dx);

    let shaft_end_x = end_x - angle.cos() * (head_len * 0.6);
    let shaft_end_y = end_y - angle.sin() * (head_len * 0.6);

    let left_wing_x = end_x - head_len * (angle - HEAD_HALF_ANGLE_RAD).cos();
    let left_wing_y = end_y - head_len * (angle - HEAD_HALF_ANGLE_RAD).sin();
    let right_wing_x = end_x - head_len * (angle + HEAD_HALF_ANGLE_RAD).cos();
    let right_wing_y = end_y - head_len * (angle + HEAD_HALF_ANGLE_RAD).sin();

    Some(ArrowGeometry {
        shaft_end_x,
        shaft_end_y,
        left_wing_x,
        left_wing_y,
        right_wing_x,
        right_wing_y,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn undo_redo_clears_redo_on_new_item() {
        let mut h = AnnotationHistory::default();
        assert!(!h.can_undo());
        assert!(!h.can_redo());

        let c = RgbaColor::rgb(224, 90, 104);
        h.add(AnnotationItem::new(AnnotationTool::Line, c, 3.0, PointF::new(0.0, 0.0)));
        h.add(AnnotationItem::new(AnnotationTool::Arrow, c, 3.0, PointF::new(10.0, 10.0)));
        assert_eq!(h.items().len(), 2);

        assert!(h.undo());
        assert_eq!(h.items().len(), 1);
        assert!(h.can_redo());

        assert!(h.redo());
        assert_eq!(h.items().len(), 2);
        assert!(!h.can_redo());

        h.undo();
        h.add(AnnotationItem::new(AnnotationTool::Blur, c, 3.0, PointF::new(5.0, 5.0)));
        assert!(!h.can_redo());
        assert_eq!(h.items().len(), 2);
    }

    #[test]
    fn arrow_geometry_rejects_short_strokes_and_computes_symmetric_wings() {
        assert!(compute_arrow_geometry(0.0, 0.0, 1.0, 0.0, 3.0, 12.0).is_none());
        let g = compute_arrow_geometry(0.0, 0.0, 100.0, 0.0, 3.0, 12.0).unwrap();
        assert!(g.shaft_end_x < 100.0 && g.shaft_end_x > 80.0);
        assert!((g.left_wing_y + g.right_wing_y).abs() < 1e-6);
        assert!((g.left_wing_x - g.right_wing_x).abs() < 1e-6);
    }
}
