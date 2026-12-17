//! Logical-point geometry. Round only when crossing a grid or pixel boundary.
use std::ops::{Add, Div, Mul, Sub};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vec2F {
    pub x: f32,
    pub y: f32,
}

impl Vec2F {
    pub const ZERO: Self = Self::new(0., 0.);
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }
    pub fn is_finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite()
    }
    pub fn length(self) -> f32 {
        self.x.hypot(self.y)
    }
    pub fn clamp(self, min: f32, max: f32) -> Self {
        Self::new(self.x.clamp(min, max), self.y.clamp(min, max))
    }
}
impl Add for Vec2F {
    type Output = Self;
    fn add(self, rhs: Self) -> Self {
        Self::new(self.x + rhs.x, self.y + rhs.y)
    }
}
impl Sub for Vec2F {
    type Output = Self;
    fn sub(self, rhs: Self) -> Self {
        Self::new(self.x - rhs.x, self.y - rhs.y)
    }
}
impl Mul<f32> for Vec2F {
    type Output = Self;
    fn mul(self, scale: f32) -> Self {
        Self::new(self.x * scale, self.y * scale)
    }
}
impl Div<f32> for Vec2F {
    type Output = Self;
    fn div(self, scale: f32) -> Self {
        Self::new(self.x / scale, self.y / scale)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PointF {
    pub x: f32,
    pub y: f32,
}
impl PointF {
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }
}
impl Add<Vec2F> for PointF {
    type Output = Self;
    fn add(self, delta: Vec2F) -> Self {
        Self::new(self.x + delta.x, self.y + delta.y)
    }
}
impl Sub for PointF {
    type Output = Vec2F;
    fn sub(self, other: Self) -> Vec2F {
        Vec2F::new(self.x - other.x, self.y - other.y)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RectF {
    pub min: PointF,
    pub max: PointF,
}
impl RectF {
    pub fn from_points(a: PointF, b: PointF) -> Self {
        Self {
            min: PointF::new(a.x.min(b.x), a.y.min(b.y)),
            max: PointF::new(a.x.max(b.x), a.y.max(b.y)),
        }
    }
    pub fn contains(self, point: PointF) -> bool {
        self.min.x <= point.x
            && point.x <= self.max.x
            && self.min.y <= point.y
            && point.y <= self.max.y
    }
    pub fn size(self) -> Vec2F {
        self.max - self.min
    }
}

pub const MIN_ZOOM: f32 = 0.2;
pub const MAX_ZOOM: f32 = 4.0;

#[derive(Clone, Copy, Debug)]
pub struct Camera {
    pub zoom: f32,
    pub offset: Vec2F,
}

impl Default for Camera {
    fn default() -> Self {
        Self {
            zoom: 1.0,
            offset: Vec2F::new(24.0, 24.0),
        }
    }
}

impl Camera {
    pub fn world_at(self, local: Vec2F) -> Vec2F {
        (local - self.offset) / self.zoom
    }

    pub fn zoom_at(&mut self, zoom: f32, anchor: Vec2F) {
        if !zoom.is_finite() || !anchor.is_finite() {
            return;
        }
        let world = self.world_at(anchor);
        self.zoom = zoom.clamp(MIN_ZOOM, MAX_ZOOM);
        self.offset = anchor - world * self.zoom;
    }

    pub fn pan(&mut self, delta: Vec2F) {
        if delta.is_finite() {
            self.offset = (self.offset + delta).clamp(-1e6, 1e6);
        }
    }
}

#[cfg(test)]
mod tests;
