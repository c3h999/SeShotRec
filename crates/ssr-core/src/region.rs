use std::fmt;

/// Screen region in physical screen pixels (matching Win32 VirtualScreen coordinates).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CaptureRegion {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl CaptureRegion {
    pub const fn new(x: i32, y: i32, width: i32, height: i32) -> Self {
        Self { x, y, width, height }
    }

    pub const fn is_empty(&self) -> bool {
        self.width <= 0 || self.height <= 0
    }

    pub const fn right(&self) -> i32 {
        self.x + self.width
    }

    pub const fn bottom(&self) -> i32 {
        self.y + self.height
    }

    /// Aligns width and height to even numbers (>= 2) required by H.264 (yuv420p),
    /// clamping inside the given virtual desktop bounds.
    pub fn to_even_video_region(&self, bounds: CaptureRegion) -> CaptureRegion {
        let max_left = (bounds.right() - 2).max(bounds.x);
        let max_top = (bounds.bottom() - 2).max(bounds.y);
        let left = self.x.clamp(bounds.x, max_left);
        let top = self.y.clamp(bounds.y, max_top);
        let max_w = (bounds.right() - left).max(2);
        let max_h = (bounds.bottom() - top).max(2);

        let mut w = self.width.clamp(2, max_w) & !1;
        let mut h = self.height.clamp(2, max_h) & !1;
        if w < 2 {
            w = 2;
        }
        if h < 2 {
            h = 2;
        }
        CaptureRegion::new(left, top, w, h)
    }
}

impl fmt::Display for CaptureRegion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} × {}", self.width, self.height)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn even_video_region_clamps_and_makes_even() {
        let bounds = CaptureRegion::new(0, 0, 1920, 1080);
        let r = CaptureRegion::new(-50, 10, 301, 205).to_even_video_region(bounds);
        assert_eq!(r, CaptureRegion::new(0, 10, 300, 204));
        assert_eq!(r.width % 2, 0);
        assert_eq!(r.height % 2, 0);
    }

    #[test]
    fn even_video_region_handles_negative_multimonitor_origin() {
        let bounds = CaptureRegion::new(-1920, 0, 3840, 1080);
        let r = CaptureRegion::new(-1000, 100, 501, 333).to_even_video_region(bounds);
        assert_eq!(r, CaptureRegion::new(-1000, 100, 500, 332));
    }

    #[test]
    fn even_video_region_minimum_size_is_2x2() {
        let bounds = CaptureRegion::new(0, 0, 1920, 1080);
        let r = CaptureRegion::new(1919, 1079, 1, 1).to_even_video_region(bounds);
        assert_eq!(r, CaptureRegion::new(1918, 1078, 2, 2));
    }
}
