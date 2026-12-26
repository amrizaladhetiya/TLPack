/// Axis-aligned rectangle in screen pixel coordinates (origin at top-left).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BoundingBox {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl BoundingBox {
    #[inline]
    pub const fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    #[inline]
    pub fn right(&self) -> f32 {
        self.x + self.width
    }

    #[inline]
    pub fn bottom(&self) -> f32 {
        self.y + self.height
    }

    #[inline]
    pub fn center_x(&self) -> f32 {
        self.x + self.width * 0.5
    }

    #[inline]
    pub fn center_y(&self) -> f32 {
        self.y + self.height * 0.5
    }

    #[inline]
    pub fn area(&self) -> f32 {
        self.width.max(0.0) * self.height.max(0.0)
    }

    #[inline]
    pub fn is_valid(&self) -> bool {
        self.x.is_finite()
            && self.y.is_finite()
            && self.width.is_finite()
            && self.height.is_finite()
            && self.width > 0.0
            && self.height > 0.0
    }

    /// Returns the minimal axis-aligned bounding box containing both `self` and `other`.
    #[inline]
    pub fn union(&self, other: &Self) -> Self {
        let min_x = self.x.min(other.x);
        let min_y = self.y.min(other.y);
        let max_x = self.right().max(other.right());
        let max_y = self.bottom().max(other.bottom());
        Self::new(min_x, min_y, (max_x - min_x).max(0.0), (max_y - min_y).max(0.0))
    }

    /// Horizontal overlap in pixels between the X projections of both boxes (`0.0` if disjoint).
    #[inline]
    pub fn horizontal_overlap(&self, other: &Self) -> f32 {
        (self.right().min(other.right()) - self.x.max(other.x)).max(0.0)
    }

    /// Vertical overlap in pixels between the Y projections of both boxes (`0.0` if disjoint).
    #[inline]
    pub fn vertical_overlap(&self, other: &Self) -> f32 {
        (self.bottom().min(other.bottom()) - self.y.max(other.y)).max(0.0)
    }

    /// Non-negative horizontal gap between the X projections (`0.0` if overlapping or touching).
    #[inline]
    pub fn horizontal_gap(&self, other: &Self) -> f32 {
        (self.x.max(other.x) - self.right().min(other.right())).max(0.0)
    }

    /// Non-negative vertical gap between the Y projections (`0.0` if overlapping or touching).
    #[inline]
    pub fn vertical_gap(&self, other: &Self) -> f32 {
        (self.y.max(other.y) - self.bottom().min(other.bottom())).max(0.0)
    }

    /// Overlap ratio along X relative to the narrower box (`0.0..=1.0`).
    #[inline]
    pub fn horizontal_overlap_ratio(&self, other: &Self) -> f32 {
        let min_w = self.width.min(other.width);
        if min_w <= 0.0 {
            return 0.0;
        }
        (self.horizontal_overlap(other) / min_w).clamp(0.0, 1.0)
    }

    /// Overlap ratio along Y relative to the shorter box (`0.0..=1.0`).
    #[inline]
    pub fn vertical_overlap_ratio(&self, other: &Self) -> f32 {
        let min_h = self.height.min(other.height);
        if min_h <= 0.0 {
            return 0.0;
        }
        (self.vertical_overlap(other) / min_h).clamp(0.0, 1.0)
    }
}
