use super::*;
use logisim_core::{Component, Kind, Point, TransistorType};
pub(super) fn draw(p: &Painter, canvas: &Viewport, c: &Component, color: Rgba8, fill: Rgba8) {
    let at = |x, y| canvas.screen(c.position + c.facing.transform(Point::new(x, y)));
    let stroke = Stroke::new(1.7, color);
    let line = |a: (i32, i32), b: (i32, i32)| {
        p.line_segment([at(a.0, a.1), at(b.0, b.1)], stroke);
    };
    let sign = c.transistor_gate_y() / 20;
    if c.kind == Kind::TransmissionGate {
        line((-40, 0), (-30, 0));
        line((-10, 0), (0, 0));
        p.add(DrawOp::convex_polygon(
            vec![at(-30, -8), at(-10, -8), at(-10, 8), at(-30, 8)],
            fill,
            stroke,
        ));
        line((-31, sign * 10), (-9, sign * 10));
        line((-31, -sign * 10), (-9, -sign * 10));
        line((-20, -sign * 10), (-20, -sign * 20));
    } else {
        p.add(DrawOp::line(
            vec![
                at(-40, 0),
                at(-30, 0),
                at(-30, sign * 7),
                at(-10, sign * 7),
                at(-10, 0),
                at(0, 0),
            ],
            stroke,
        ));
        line((-30, sign * 10), (-10, sign * 10));
    }
    if c.kind == Kind::TransmissionGate || c.transistor.transistor_type == TransistorType::P {
        p.circle(
            at(-20, sign * 13),
            3.0 * canvas.camera.zoom,
            p.palette.surface,
            stroke,
        );
        line((-20, sign * 16), (-20, sign * 20));
    } else {
        line((-20, sign * 10), (-20, sign * 20));
    }
    line((-22, -3), (-18, 0));
    line((-18, 0), (-22, 3));
}
