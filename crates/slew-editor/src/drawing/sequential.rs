use super::*;
use slew_core::{Component, FlipFlop, Kind, Point, Trigger};
pub(super) fn draw(
    p: &Painter,
    canvas: &Viewport,
    c: &Component,
    color: Rgba8,
    simulation: Option<&SimulationView>,
) {
    let at = |point: Point| canvas.screen(c.position + c.facing.transform(point));
    let xy = |x, y| at(Point::new(x, y));
    let (min, max) = crate::bounds::sequential_body(c);
    let screen = RectF::from_points(at(min), at(max));
    let z = canvas.camera.zoom;
    let stroke = Stroke::new(1.6, color);
    p.rect(screen, 3.0 * z, p.palette.chrome, stroke, Placement::Inside);
    if c.kind == Kind::Clock {
        let high = simulation
            .and_then(|s| s.ports.get(&(c.id, 0)))
            .is_some_and(|s| s.binary == "1");
        let signal_color = simulation
            .and_then(|s| s.ports.get(&(c.id, 0)))
            .map_or(color, |s| p.signal(s.tone));
        let sign = if high { -1 } else { 1 };
        let points = [
            (-17, 4 * sign),
            (-11, 4 * sign),
            (-11, -4 * sign),
            (-5, -4 * sign),
            (-5, 4 * sign),
        ];
        p.add(DrawOp::line(
            points.into_iter().map(|(x, y)| xy(x, y)).collect(),
            Stroke::new(2.0, signal_color),
        ));
        return;
    }
    if matches!(c.kind, Kind::Counter | Kind::ShiftRegister | Kind::Random) {
        let labels: &[(i32, i32, &str)] = if c.kind == Kind::Counter {
            &[
                (-26, 0, "D"),
                (-4, 0, "Q"),
                (-26, -10, "LD"),
                (-26, 10, if c.sequential.counter_old { "CT" } else { "DN" }),
                (-4, 10, "CO"),
                (-10, -16, "S"),
                (-10, 16, "R"),
            ]
        } else if c.kind == Kind::Random {
            &[(-4, 0, "Q"), (-26, 10, "EN"), (-20, 16, "R")]
        } else {
            &[(4, 0, "D"), (26, 0, "Q"), (10, -16, "M"), (10, 16, "R")]
        };
        for &(x, y, label) in labels {
            p.text(
                xy(x, y),
                Align::Center,
                label,
                Font::monospace(5.0 * z),
                color,
            );
        }
        if c.kind == Kind::Counter && !c.sequential.counter_old {
            p.text(
                xy(-20, -16),
                Align::Center,
                "EN",
                Font::monospace(5.0 * z),
                color,
            );
        }
        let clock = c.local_ports()[2];
        let points = if c.kind == Kind::Counter {
            [
                Point::new(clock.x - 4, 20),
                Point::new(clock.x, 15),
                Point::new(clock.x + 4, 20),
            ]
        } else if c.kind == Kind::Random {
            [
                Point::new(-30, -14),
                Point::new(-25, -10),
                Point::new(-30, -6),
            ]
        } else {
            [Point::new(0, 6), Point::new(5, 10), Point::new(0, 14)]
        };
        p.add(DrawOp::line(points.into_iter().map(at).collect(), stroke));
        if c.sequential.trigger == Trigger::Falling {
            p.circle_stroke(at(clock), 2.5 * z, stroke);
        }
        if p.policy.state == StateProjection::Neutral {
            return;
        }
        let value = simulation.and_then(|s| s.storage.get(&c.id));
        let label = value.map_or("0", |s| s.text.as_str());
        let tone = value.map_or(color, |s| p.signal_text(s.tone));
        let x = if c.kind == Kind::ShiftRegister {
            15
        } else {
            -15
        };
        if label.len() > 4 && label.is_ascii() {
            let mid = label.len().div_ceil(2);
            for (y, line) in [(-5, &label[..mid]), (5, &label[mid..])] {
                p.text(
                    xy(x, y),
                    Align::Center,
                    line,
                    Font::monospace(7.0 * z),
                    tone,
                );
            }
        } else {
            p.text(
                xy(x, 0),
                Align::Center,
                label,
                Font::monospace(8.0 * z),
                tone,
            );
        }
        return;
    }
    let text = |point: Point, label: &str, color| {
        p.text(
            at(point),
            Align::Center,
            label,
            Font::monospace(8.0 * z),
            color,
        );
    };
    let ports = c.local_ports();
    for port in &ports {
        let inside = Point::new(port.x.clamp(min.x, max.x), port.y.clamp(min.y, max.y));
        p.line_segment([at(*port), at(inside)], stroke);
    }
    let clock = ports[2];
    if c.kind == Kind::Register {
        text(Point::new(-24, 0), "D", color);
        text(Point::new(-5, 0), "Q", color);
        text(
            Point::new(-26, -10),
            if c.sequential.select_high { "C" } else { "/C" },
            color,
        );
        text(Point::new(-26, 10), "E", color);
        text(Point::new(-10, -15), "S", color);
        text(Point::new(-10, 15), "R", color);
    } else if let Kind::FlipFlop(ff) = c.kind {
        let labels: &[&str] = match ff {
            FlipFlop::D => &["D"],
            FlipFlop::T => &["T"],
            FlipFlop::Jk => &["J", "K"],
            FlipFlop::Sr => &["S", "R"],
        };
        for (i, label) in labels.iter().enumerate() {
            text(Point::new(min.x + 5, ports[3 + i].y), label, color);
        }
        text(Point::new(max.x - 6, 0), "Q", color);
        text(Point::new(max.x - 7, ports[1].y), "/Q", color);
        for (port, label) in ports[ports.len() - 2..].iter().zip(["S", "R"]) {
            let point = Point::new(port.x, if port.y < min.y { min.y + 5 } else { max.y - 5 });
            text(point, label, color);
            if c.sequential.negate_controls {
                p.circle_stroke(
                    at(Point::new(port.x, port.y.clamp(min.y, max.y))),
                    2.5 * z,
                    stroke,
                );
            }
        }
    }
    if matches!(c.sequential.trigger, Trigger::Rising | Trigger::Falling) {
        let points = if c.kind == Kind::Register {
            [
                Point::new(clock.x - 4, max.y),
                Point::new(clock.x, max.y - 5),
                Point::new(clock.x + 4, max.y),
            ]
        } else {
            [
                Point::new(min.x, clock.y - 4),
                Point::new(min.x + 5, clock.y),
                Point::new(min.x, clock.y + 4),
            ]
        };
        p.add(DrawOp::line(points.into_iter().map(at).collect(), stroke));
        if c.sequential.trigger == Trigger::Falling {
            p.circle_stroke(at(clock), 2.5 * z, stroke);
        }
    } else {
        text(
            Point::new(clock.x, max.y - 4),
            if c.sequential.trigger == Trigger::High {
                "H"
            } else {
                "L"
            },
            color,
        );
    }
    if p.policy.state == StateProjection::Neutral {
        return;
    }
    let state = simulation.and_then(|s| s.storage.get(&c.id));
    let center = if c.kind == Kind::Register {
        Point::new(-14, 0)
    } else {
        Point::new((min.x + max.x) / 2, (min.y + max.y) / 2)
    };
    // Long bus values remain available in the inspector without enlarging terminal geometry.
    let label = state.map_or("0", |s| s.text.as_str());
    p.text(
        at(center),
        Align::Center,
        label,
        Font::monospace(if c.kind == Kind::Register {
            (24.0 / label.len().max(3) as f32).min(8.0) * z
        } else {
            12.0 * z
        }),
        state.map_or(color, |s| p.signal_text(s.tone)),
    );
}
