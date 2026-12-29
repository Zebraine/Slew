use super::*;
use slew_core::{Component, LatchEnable, LatchRole, Point};
pub(super) fn draw(
    p: &Painter,
    canvas: &Viewport,
    c: &Component,
    color: Rgba8,
    simulation: Option<&SimulationView>,
) {
    let at = |point: Point| canvas.screen(c.position + c.facing.transform(point));
    let (min, max) = crate::bounds::sequential_body(c);
    let z = canvas.camera.zoom;
    let stroke = Stroke::new(1.6, color);
    let fill = p.palette.chrome;
    p.rect(
        RectF::from_points(at(min), at(max)),
        3.0 * z,
        fill,
        stroke,
        Placement::Inside,
    );
    for (role, port) in c.latch_terminals() {
        let edge = Point::new(port.x.clamp(min.x, max.x), port.y.clamp(min.y, max.y));
        p.line_segment([at(port), at(edge)], stroke);
        let (label, inside, inverted) = match role {
            LatchRole::Q => ("Q", Point::new(max.x - 6, port.y), false),
            LatchRole::NotQ => ("Q", Point::new(max.x - 6, port.y), true),
            LatchRole::Enable => (
                "E",
                Point::new(min.x + 6, port.y),
                c.latch_enable == LatchEnable::Low,
            ),
            LatchRole::D => ("D", Point::new(min.x + 6, port.y), false),
            LatchRole::S => ("S", Point::new(min.x + 6, port.y), false),
            LatchRole::R => ("R", Point::new(min.x + 6, port.y), false),
            LatchRole::Preset | LatchRole::Clear => (
                if role == LatchRole::Preset { "S" } else { "R" },
                Point::new(
                    port.x,
                    if port.y <= min.y {
                        min.y + 5
                    } else {
                        max.y - 5
                    },
                ),
                c.sequential.negate_controls,
            ),
        };
        p.text(
            at(inside),
            Align::Center,
            label,
            Font::monospace(8.0 * z),
            color,
        );
        if inverted {
            p.circle(at(edge), 2.5 * z, fill, stroke);
        }
    }
    if p.policy.state == StateProjection::Neutral {
        return;
    }
    let value = simulation.and_then(|s| s.storage.get(&c.id));
    p.text(
        at(Point::new((min.x + max.x) / 2, (min.y + max.y) / 2)),
        Align::Center,
        value.map_or("0", |s| s.text.as_str()),
        Font::monospace(10.0 * z),
        value.map_or(color, |s| p.signal_text(s.tone)),
    );
}
