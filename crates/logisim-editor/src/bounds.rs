//! World-space geometry shared by picking, placement and drawing.
use crate::{PointF, RectF, Vec2F};
use logisim_core::{Component, Facing, Point, Wire};

pub fn pos(p: Point) -> PointF {
    PointF::new(p.x as f32, p.y as f32)
}
pub fn local(c: &Component, point: Vec2F) -> Vec2F {
    let p = match c.facing {
        logisim_core::Facing::East => point,
        logisim_core::Facing::South => Vec2F::new(-point.y, point.x),
        logisim_core::Facing::West => -point,
        logisim_core::Facing::North => Vec2F::new(point.y, -point.x),
    };
    pos(c.position).to_vec() + p
}
pub fn text_width(c: &Component) -> f32 {
    c.text_width()
}
pub fn text_origin(c: &Component) -> PointF {
    let (x, y) = c.text_offset();
    pos(c.position) + Vec2F::new(x, y)
}
pub fn pin_width(c: &Component) -> f32 {
    c.pin_width() as f32
}
pub fn half_height(c: &Component) -> f32 {
    c.gate_half_height(&c.local_ports()) as f32
}
pub fn probe_width(c: &Component) -> f32 {
    c.probe_width() as f32
}
pub fn bounds(c: &Component) -> RectF {
    let (min, max) = c.grid_bounds();
    RectF::from_points(pos(min), pos(max))
}
pub fn wire_distance(w: Wire, point: Vec2F) -> f32 {
    let a = pos(w.a).to_vec();
    let b = pos(w.b).to_vec();
    let segment = b - a;
    let t = ((point - a).dot(segment) / segment.length_sq().max(1.0)).clamp(0.0, 1.0);
    (point - (a + segment * t)).length()
}
pub fn sequential_body(c: &Component) -> (Point, Point) {
    c.sequential_body().into()
}
/// World-space controls retain the observed ordering across all four facings.
pub fn dip_bit(c: &Component, world: Vec2F) -> Option<u8> {
    let bounds = bounds(c);
    if !bounds.contains(world.to_point()) {
        return None;
    }
    let offset = if matches!(c.facing, Facing::East | Facing::West) {
        world.y - bounds.min.y
    } else {
        world.x - bounds.min.x
    };
    Some(((offset / 20.0) as u8).min(c.io.switch_count.clamp(1, 32) - 1))
}
pub fn slider_knob(c: &Component) -> Vec2F {
    let min = bounds(c).min;
    let t = c.io.slider_value.min(c.slider_max()) as f64 / f64::from(c.slider_max());
    let t = if c.io.slider_reverse { 1.0 - t } else { t };
    min.to_vec() + Vec2F::new(10.0 + (100.0 * t) as f32, 20.0)
}
pub fn move_slider(c: &mut Component, world: Vec2F) {
    let left = bounds(c).min.x + 10.0;
    let percent = (world.x - left).round().clamp(0.0, 100.0) as u8;
    c.io.slider_value = c.slider_value_at(percent);
}
