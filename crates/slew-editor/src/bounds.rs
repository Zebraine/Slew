//! World-space geometry shared by picking, placement and drawing.
use crate::{PointF, RectF, Vec2F};
use slew_core::{Component, Facing, Point, Wire};

pub fn pos(p: Point) -> PointF {
    PointF::new(p.x as f32, p.y as f32)
}
pub fn local(c: &Component, point: Vec2F) -> Vec2F {
    let p = match c.facing {
        slew_core::Facing::East => point,
        slew_core::Facing::South => Vec2F::new(-point.y, point.x),
        slew_core::Facing::West => -point,
        slew_core::Facing::North => Vec2F::new(point.y, -point.x),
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
    segment_distance(a, b, point)
}

pub(crate) fn segment_distance(a: Vec2F, b: Vec2F, point: Vec2F) -> f32 {
    let segment = b - a;
    let t = ((point - a).dot(segment) / segment.length_sq().max(1.0)).clamp(0.0, 1.0);
    (point - (a + segment * t)).length()
}
/// Shaft and open arrow wings in world coordinates, shared by drawing and picking.
pub(crate) fn callout_segments(c: &Component, badge: Option<RectF>) -> Vec<[Vec2F; 2]> {
    use slew_core::{CalloutArrow, CalloutElbow};
    let head = pos(c.callout.head(c.position)).to_vec();
    // The document anchor and drag handle stay fixed even when the leader moves.
    let tail = badge
        .and_then(|r| {
            [
                r.left_bottom(),
                r.right_bottom(),
                r.left_top(),
                r.right_top(),
            ]
            .into_iter()
            .map(PointF::to_vec)
            .min_by(|a, b| (*a - head).length_sq().total_cmp(&(*b - head).length_sq()))
        })
        .unwrap_or_else(|| pos(c.position).to_vec());
    if tail == head {
        return Vec::new();
    }
    let bend = match c.callout.elbow {
        CalloutElbow::Hv => Vec2F::new(head.x, tail.y),
        CalloutElbow::Vh => Vec2F::new(tail.x, head.y),
        CalloutElbow::Straight => tail,
    };
    let mut segments = Vec::with_capacity(6);
    let elbow = bend != tail && bend != head;
    if elbow {
        segments.extend([[tail, bend], [bend, head]]);
    } else {
        segments.push([tail, head]);
    }
    let mut arrow = |tip: Vec2F, from: Vec2F| {
        let direction = from - tip;
        let back = direction.normalized() * 8_f32.min(direction.length() * 0.65);
        let wing = Vec2F::new(-back.y, back.x) * 0.55;
        segments.extend([[tip, tip + back + wing], [tip, tip + back - wing]]);
    };
    if c.callout.arrow != CalloutArrow::None {
        arrow(head, if elbow { bend } else { tail });
    }
    if c.callout.arrow == CalloutArrow::Both {
        arrow(tail, if elbow { bend } else { head });
    }
    segments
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
