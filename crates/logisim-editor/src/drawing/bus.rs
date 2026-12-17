use super::*;
use logisim_core::{Component, Kind, Point, Pull};
pub(super) fn draw(p: &Painter, canvas: &Viewport, c: &Component, color: Rgba8, fill: Rgba8) {
    let at = |x, y| canvas.screen(c.position + c.facing.transform(Point::new(x, y)));
    let stroke = Stroke::new(1.7, color);
    let line = |a: (i32, i32), b: (i32, i32)| {
        p.line_segment([at(a.0, a.1), at(b.0, b.1)], stroke);
    };
    if c.kind == Kind::PullResistor {
        let mut points = vec![at(0, 0), at(-5, 0)];
        for i in 0..6 {
            points.push(at(-7 - i * 4, if i % 2 == 0 { -4 } else { 4 }));
        }
        points.extend([at(-30, 0), at(-32, 0)]);
        p.add(DrawOp::line(points, stroke));
        line((-32, -6), (-32, 6));
        p.text(
            at(-40, 0),
            Align::Center,
            match c.bus.pull {
                Pull::Zero => "0",
                Pull::One => "1",
                Pull::Error => "E",
            },
            Font::monospace(11.0 * canvas.camera.zoom),
            color,
        );
        return;
    }
    let depth = c.gate_width();
    let tip = if c.kind == Kind::ControlledInverter {
        -7
    } else {
        -2
    };
    p.add(DrawOp::convex_polygon(
        vec![at(-depth, -8), at(tip, 0), at(-depth, 8)],
        fill,
        stroke,
    ));
    if c.kind == Kind::ControlledInverter {
        p.circle(
            at(-4, 0),
            3.0 * canvas.camera.zoom,
            p.palette.surface,
            stroke,
        );
    }
    line((-1, 0), (0, 0));
    let sign = if c.bus.control_left { -1 } else { 1 };
    let x = 10 - depth;
    if c.bus.negate_control {
        p.circle(
            at(x, sign * 6),
            3.0 * canvas.camera.zoom,
            p.palette.surface,
            stroke,
        );
        line((x, sign * 9), (x, sign * 10));
    } else {
        line((x, sign * 4), (x, sign * 10));
    }
}
