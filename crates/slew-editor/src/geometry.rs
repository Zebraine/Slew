//! Logical-point geometry. Round only when crossing a grid or pixel boundary.
use std::ops::{Add, Div, Mul, Sub};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vec2F {
    pub x: f32,
    pub y: f32,
}

impl Vec2F {
    pub const X: Self = Self::new(1., 0.);
    pub const Y: Self = Self::new(0., 1.);
    pub fn normalized(self) -> Self {
        let length = self.length_sq().sqrt();
        if length > 0. { self / length } else { self }
    }

    pub const fn splat(value: f32) -> Self {
        Self::new(value, value)
    }
    pub fn angled(angle: f32) -> Self {
        Self::new(angle.cos(), angle.sin())
    }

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
    pub fn to_point(self) -> PointF {
        PointF::new(self.x, self.y)
    }
    pub fn length_sq(self) -> f32 {
        self.dot(self)
    }
    pub fn dot(self, other: Self) -> f32 {
        self.x * other.x + self.y * other.y
    }
    pub fn abs(self) -> Self {
        Self::new(self.x.abs(), self.y.abs())
    }
    pub fn min(self, b: Self) -> Self {
        Self::new(self.x.min(b.x), self.y.min(b.y))
    }
    pub fn max(self, b: Self) -> Self {
        Self::new(self.x.max(b.x), self.y.max(b.y))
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
impl std::ops::Neg for Vec2F {
    type Output = Self;
    fn neg(self) -> Self {
        Self::new(-self.x, -self.y)
    }
}
impl Mul for Vec2F {
    type Output = Self;
    fn mul(self, other: Self) -> Self {
        Self::new(self.x * other.x, self.y * other.y)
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
    pub const ZERO: Self = Self::new(0., 0.);
    pub fn distance(self, other: Self) -> f32 {
        (self - other).length()
    }
    pub fn lerp(self, other: Self, t: f32) -> Self {
        (self.to_vec() * (1. - t) + other.to_vec() * t).to_point()
    }

    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }
    pub fn to_vec(self) -> Vec2F {
        Vec2F::new(self.x, self.y)
    }
}
impl Add<Vec2F> for PointF {
    type Output = Self;
    fn add(self, delta: Vec2F) -> Self {
        Self::new(self.x + delta.x, self.y + delta.y)
    }
}
impl Sub<Vec2F> for PointF {
    type Output = Self;
    fn sub(self, delta: Vec2F) -> Self {
        self + -delta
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
    pub const fn from_min_max(min: PointF, max: PointF) -> Self {
        Self { min, max }
    }
    pub fn width(self) -> f32 {
        self.max.x - self.min.x
    }
    pub fn height(self) -> f32 {
        self.max.y - self.min.y
    }
    pub fn left(self) -> f32 {
        self.min.x
    }
    pub fn right(self) -> f32 {
        self.max.x
    }
    pub fn top(self) -> f32 {
        self.min.y
    }
    pub fn bottom(self) -> f32 {
        self.max.y
    }
    pub fn center(self) -> PointF {
        self.min.lerp(self.max, 0.5)
    }
    pub fn left_top(self) -> PointF {
        self.min
    }
    pub fn right_top(self) -> PointF {
        PointF::new(self.max.x, self.min.y)
    }
    pub fn left_bottom(self) -> PointF {
        PointF::new(self.min.x, self.max.y)
    }
    pub fn right_bottom(self) -> PointF {
        self.max
    }
    pub fn left_center(self) -> PointF {
        PointF::new(self.min.x, self.center().y)
    }
    pub fn translate(self, v: Vec2F) -> Self {
        Self::from_min_max(self.min + v, self.max + v)
    }
    pub fn shrink(self, amount: f32) -> Self {
        self.expand(-amount)
    }
    pub fn shrink2(self, v: Vec2F) -> Self {
        Self::from_min_max(self.min + v, self.max - v)
    }
    pub fn union(self, other: Self) -> Self {
        Self::from_min_max(
            self.min.to_vec().min(other.min.to_vec()).to_point(),
            self.max.to_vec().max(other.max.to_vec()).to_point(),
        )
    }
    pub fn intersect(self, other: Self) -> Self {
        Self::from_min_max(
            self.min.to_vec().max(other.min.to_vec()).to_point(),
            self.max.to_vec().min(other.max.to_vec()).to_point(),
        )
    }
    pub fn clamp(self, p: PointF) -> PointF {
        p.to_vec()
            .max(self.min.to_vec())
            .min(self.max.to_vec())
            .to_point()
    }
    pub fn is_finite(self) -> bool {
        self.min.to_vec().is_finite() && self.max.to_vec().is_finite()
    }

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
    pub const EMPTY: Self = Self {
        min: PointF::new(f32::INFINITY, f32::INFINITY),
        max: PointF::new(f32::NEG_INFINITY, f32::NEG_INFINITY),
    };
    pub fn extend_with(&mut self, point: PointF) {
        self.min = self.min.to_vec().min(point.to_vec()).to_point();
        self.max = self.max.to_vec().max(point.to_vec()).to_point();
    }
    pub fn expand(self, amount: f32) -> Self {
        let v = Vec2F::new(amount, amount);
        Self {
            min: self.min - v,
            max: self.max + v,
        }
    }
    pub fn intersects(self, other: Self) -> bool {
        self.min.x <= other.max.x
            && other.min.x <= self.max.x
            && self.min.y <= other.max.y
            && other.min.y <= self.max.y
    }
    pub fn contains_rect(self, other: Self) -> bool {
        self.contains(other.min) && self.contains(other.max)
    }
    pub fn from_min_size(min: PointF, size: Vec2F) -> Self {
        Self {
            min,
            max: min + size,
        }
    }
    pub fn from_center_size(center: PointF, size: Vec2F) -> Self {
        Self::from_min_size(center - size * 0.5, size)
    }
}

/// Wheel deltas retain their platform unit. Pinch factors are multiplicative.
#[derive(Clone, Copy, Debug)]
pub enum ZoomEvent {
    Lines(f32),
    Points(f32),
    Pages(f32),
    Pinch(f32),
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
    pub fn screen(self, origin: PointF, world: Vec2F) -> PointF {
        origin + self.offset + world * self.zoom
    }
    pub fn world(self, origin: PointF, screen: PointF) -> Vec2F {
        self.world_at(screen - origin)
    }
    pub fn set_zoom(&mut self, zoom: f32, size: Vec2F) {
        let anchor = if size.x > 0. && size.y > 0. {
            size * 0.5
        } else {
            Vec2F::ZERO
        };
        self.zoom_at(zoom, anchor);
    }
    pub fn scroll(&mut self, event: ZoomEvent, anchor: Vec2F, invert_wheel: bool) {
        let steps = match event {
            ZoomEvent::Lines(y) => y,
            ZoomEvent::Points(y) => y / 40.,
            ZoomEvent::Pages(y) => y * 5.,
            ZoomEvent::Pinch(factor) => return self.zoom_at(self.zoom * factor, anchor),
        };
        let steps = if invert_wheel { -steps } else { steps };
        self.zoom_at(self.zoom * 1.1_f32.powf(steps.clamp(-8., 8.)), anchor);
    }
    pub fn fit(&mut self, size: Vec2F, bounds: RectF, appearance: bool) {
        if !bounds.min.to_vec().is_finite() || !bounds.max.to_vec().is_finite() || !size.is_finite()
        {
            return;
        }
        let margin = Vec2F::new(40., 40.);
        let available = (size - margin * 2.).max(Vec2F::new(1., 1.));
        let span = bounds.size().max(Vec2F::new(1., 1.));
        self.zoom = (available.x / span.x)
            .min(available.y / span.y)
            .clamp(MIN_ZOOM, if appearance { 3. } else { 1. });
        self.offset = margin - bounds.min.to_vec() * self.zoom;
    }
}

#[cfg(test)]
mod tests;
