use super::*;
use logisim_core::{Component, Kind, Parity, Point};
pub(super) fn draw(p: &Painter, canvas: &Viewport, c: &Component, color: Rgba8, fill: Rgba8) {
    let at = |x, y| canvas.screen(c.position + c.facing.transform(Point::new(x, y)));
    let stroke = Stroke::new(1.7, color);
    let width = c.gate_width();
    let height = c.parity_half_height();
    p.add(DrawOp::convex_polygon(
        vec![
            at(-width, -height),
            at(0, -height),
            at(0, height),
            at(-width, height),
        ],
        fill,
        stroke,
    ));
    for (i, port) in c.parity_ports().into_iter().skip(1).enumerate() {
        if c.parity_negated(i as u8) {
            p.circle(
                at(-width - 5, port.y),
                4.0 * canvas.camera.zoom,
                p.palette.surface,
                stroke,
            );
            p.line_segment([at(port.x, port.y), at(-width - 9, port.y)], stroke);
        }
    }
    p.text(
        at(-width / 2, 0),
        Align::Center,
        if c.kind == Kind::Parity(Parity::Odd) {
            "2k+1"
        } else {
            "2k"
        },
        Font::proportional(10.0 * canvas.camera.zoom),
        color,
    );
}
