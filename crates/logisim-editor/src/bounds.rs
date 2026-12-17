//! World-space geometry shared by picking, placement and drawing.
use crate::{PointF, RectF, Vec2F, i18n::tr};
use logisim_core::{Component, Facing, Kind, Point, Radix, Wire};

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
    (if c.kind == Kind::Tunnel && c.label.is_empty() {
        tr("(unnamed)")
    } else {
        &c.label
    }
    .lines()
    .map(|l| l.chars().count())
    .max()
    .unwrap_or(0)
    .max(1) as f32
        * f32::from(c.font.size)
        * 0.62)
        .max(24.0)
}
pub fn text_origin(c: &Component) -> PointF {
    use logisim_core::{HorizontalAlign as H, VerticalAlign as V};
    let width = text_width(c);
    let height = f32::from(c.font.size) * 1.35 * c.label.lines().count().max(1) as f32;
    pos(c.position)
        - Vec2F::new(
            match c.text_horizontal {
                H::Left => 0.0,
                H::Center => width / 2.0,
                H::Right => width,
            },
            match c.text_vertical {
                V::Top => 0.0,
                V::Center => height / 2.0,
                V::Baseline => f32::from(c.font.size),
                V::Bottom => height,
            },
        )
}
pub fn pin_width(c: &Component) -> f32 {
    if c.bits <= 1 {
        32.0
    } else {
        (f32::from(c.bits.clamp(1, 32).div_ceil(4)) * 8.0 + 22.0).max(40.0)
    }
}
pub fn half_height(c: &Component) -> f32 {
    (c.gate_width() as f32 * 0.5)
        .max(c.local_ports().iter().map(|p| p.y.abs()).max().unwrap_or(0) as f32 + 5.0)
}
pub fn probe_width(c: &Component) -> f32 {
    match c.radix {
        Radix::Binary => 136.0,
        Radix::Octal => 100.0,
        Radix::Signed | Radix::Unsigned => 108.0,
        Radix::Hex => 84.0,
    }
}
pub fn bounds(c: &Component) -> RectF {
    if c.kind == Kind::Plugin {
        if let Some(p) = &c.plugin {
            let [a, b] = p.tool.bounds;
            return RectF::from_points(
                pos(c.position + c.facing.transform(Point::new(a[0], a[1]))),
                pos(c.position + c.facing.transform(Point::new(b[0], b[1]))),
            );
        }
        return RectF::from_center_size(pos(c.position), Vec2F::new(20.0, 20.0));
    }
    if c.kind == Kind::PullResistor || c.kind.is_controlled() || c.kind.is_transistor() {
        let (depth, half_height) = if c.kind == Kind::PullResistor {
            (46, 7)
        } else if c.kind.is_transistor() {
            (40, 21)
        } else {
            (c.gate_width(), 11)
        };
        return RectF::from_points(
            pos(c.position + c.facing.transform(Point::new(-depth, -half_height))),
            pos(c.position + c.facing.transform(Point::new(0, half_height))),
        );
    }
    if c.kind.is_io() {
        let [min, max] = c.io_body();
        return RectF::from_points(
            pos(c.position + c.facing.transform(min)),
            pos(c.position + c.facing.transform(max)),
        );
    }

    if c.kind == Kind::PlaRom {
        return RectF::from_points(
            pos(c.position + Point::new(0, -30)),
            pos(c.position + Point::new(60, 30)),
        );
    }
    if c.kind.is_memory() {
        return RectF::from_points(
            pos(c.position + Point::new(-140, -40)),
            pos(c.position + Point::new(0, 40)),
        );
    }
    if matches!(c.kind, Kind::Arithmetic(_)) {
        let [min, max] = c.arithmetic_body();
        return RectF::from_points(pos(c.position + min), pos(c.position + max));
    }
    if matches!(c.kind, Kind::Plexer(_)) {
        let mut r = RectF::EMPTY;
        for point in c.plexer_body().into_iter().chain(c.local_ports()) {
            r.extend_with(local(c, pos(point).to_vec()).to_point());
        }
        return r;
    }
    if c.kind.is_sequential() {
        let (min, max) = sequential_body(c);
        let mut r = RectF::EMPTY;
        for p in [min, max, Point::new(min.x, max.y), Point::new(max.x, min.y)]
            .into_iter()
            .chain(c.local_ports())
        {
            r.extend_with(local(c, pos(p).to_vec()).to_point());
        }
        return r;
    }
    if matches!(c.kind, Kind::Subcircuit(_)) {
        let mut rect = RectF::EMPTY;
        for p in [
            c.interface.min,
            c.interface.max,
            Point::new(c.interface.min.x, c.interface.max.y),
            Point::new(c.interface.max.x, c.interface.min.y),
        ] {
            rect.extend_with(local(c, pos(p).to_vec()).to_point());
        }
        return rect;
    }

    if matches!(c.kind, Kind::Parity(_)) {
        let mut rect = RectF::EMPTY;
        let w = c.gate_width();
        let h = c.parity_half_height();
        for point in [
            Point::new(-w, -h),
            Point::new(0, -h),
            Point::new(-w, h),
            Point::new(0, h),
        ]
        .into_iter()
        .chain(c.local_ports())
        {
            rect.extend_with(local(c, pos(point).to_vec()).to_point());
        }
        return rect;
    }
    if c.kind == Kind::Splitter {
        let mut rect = RectF::from_points(pos(c.position), pos(c.position));
        for point in c.ports() {
            rect.extend_with(pos(point));
        }
        return rect.expand(4.0);
    }
    if matches!(c.kind, Kind::Power | Kind::Ground) {
        let mut rect = RectF::EMPTY;
        for p in [
            Vec2F::new(0.0, -10.0),
            Vec2F::new(20.0, 10.0),
            Vec2F::new(0.0, 10.0),
            Vec2F::new(20.0, -10.0),
        ] {
            rect.extend_with(local(c, p).to_point());
        }
        return rect;
    }
    if c.kind == Kind::Text {
        return RectF::from_min_size(
            text_origin(c),
            Vec2F::new(
                text_width(c),
                f32::from(c.font.size) * 1.35 * c.label.lines().count().max(1) as f32,
            ),
        );
    }
    let (width, height) = match c.kind {
        Kind::Gate(_) => (c.gate_depth() as f32, half_height(c)),
        Kind::Probe => (probe_width(c), 20.0),
        Kind::BitExtender | Kind::Arithmetic(_) => (40.0, 20.0),
        Kind::Tunnel => (
            text_width(c) + 22.0,
            (f32::from(c.font.size) * 0.7 + 5.0).max(16.0),
        ),
        _ => (pin_width(c), 16.0),
    };
    let mut rect = RectF::EMPTY;
    for p in [
        Vec2F::new(-width, -height),
        Vec2F::new(0.0, -height),
        Vec2F::new(-width, height),
        Vec2F::new(0.0, height),
    ] {
        rect.extend_with(local(c, p).to_point());
    }
    if matches!(c.kind, Kind::Gate(_)) {
        for p in c.ports() {
            rect.extend_with(pos(p));
        }
    }
    rect
}
pub fn wire_distance(w: Wire, point: Vec2F) -> f32 {
    let a = pos(w.a).to_vec();
    let b = pos(w.b).to_vec();
    let segment = b - a;
    let t = ((point - a).dot(segment) / segment.length_sq().max(1.0)).clamp(0.0, 1.0);
    (point - (a + segment * t)).length()
}
pub fn sequential_body(c: &Component) -> (Point, Point) {
    match c.kind {
        Kind::Clock => (Point::new(-20, -10), Point::new(0, 10)),
        Kind::Register | Kind::Counter | Kind::Random => (Point::new(-30, -20), Point::new(0, 20)),
        Kind::ShiftRegister => (Point::new(0, -20), Point::new(30, 20)),
        _ if c.sequential.new_layout => (Point::new(-50, -10), Point::new(-10, 50)),
        _ => (Point::new(-40, -10), Point::new(0, 30)),
    }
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
