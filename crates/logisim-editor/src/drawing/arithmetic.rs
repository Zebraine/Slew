use super::*;
use logisim_core::{Arithmetic, Component, Kind, Point, Shift};
pub(super) fn draw(p: &Painter, canvas: &Viewport, c: &Component, color: Rgba8) {
    let Kind::Arithmetic(kind) = c.kind else {
        return;
    };
    let at = |x, y| canvas.screen(c.position + Point::new(x, y));
    let [min, max] = c.arithmetic_body();
    p.rect(
        RectF::from_min_max(at(min.x, min.y), at(max.x, max.y)),
        3.0,
        p.palette.chrome,
        Stroke::new(1.6, color),
        Placement::Inside,
    );
    let text = |x, y, label: &str, size| {
        p.text(
            at(x, y),
            Align::Center,
            label,
            Font::monospace(size * canvas.camera.zoom),
            color,
        );
    };
    if kind == Arithmetic::BitAdder {
        text(-12, 0, "#", 18.0);
        for (i, port) in c.local_ports().into_iter().skip(1).enumerate() {
            text(-33, port.y, &i.to_string(), 6.0);
        }
        return;
    }
    if kind == Arithmetic::BitFinder {
        text(
            -20,
            -6,
            if c.arithmetic.search.from_high() {
                "MSB"
            } else {
                "LSB"
            },
            10.0,
        );
        text(
            -20,
            6,
            if c.arithmetic.search.find_one() {
                "1"
            } else {
                "0"
            },
            10.0,
        );
        return;
    }
    if kind == Arithmetic::Negator {
        text(-33, 0, "D", 7.0);
        text(-15, 0, "−x", 14.0);
        return;
    }
    text(
        -33,
        -10,
        if kind == Arithmetic::Shifter {
            "D"
        } else {
            "A"
        },
        7.0,
    );
    text(
        -33,
        10,
        if kind == Arithmetic::Shifter {
            "S"
        } else {
            "B"
        },
        7.0,
    );
    match kind {
        Arithmetic::Multiplier | Arithmetic::Divider => {
            let (symbol, input, output) = if kind == Arithmetic::Multiplier {
                ("×", "C", "H")
            } else {
                ("÷", "U", "R")
            };
            text(-12, 0, symbol, 18.0);
            text(-20, -13, input, 7.0);
            text(-20, 13, output, 7.0);
        }
        Arithmetic::Negator | Arithmetic::BitAdder | Arithmetic::BitFinder => {}
        Arithmetic::Adder | Arithmetic::Subtractor => {
            text(
                -12,
                0,
                if kind == Arithmetic::Adder {
                    "+"
                } else {
                    "−"
                },
                18.0,
            );
            let (input, output) = if kind == Arithmetic::Adder {
                ("Ci", "Co")
            } else {
                ("Bi", "Bo")
            };
            text(-20, -13, input, 7.0);
            text(-20, 13, output, 7.0);
        }
        Arithmetic::Comparator => {
            for (y, label) in [(-10, ">"), (0, "="), (10, "<")] {
                text(-8, y, label, 10.0);
            }
        }
        Arithmetic::Shifter => {
            let label = match c.arithmetic.shift {
                Shift::LogicalLeft => "<<",
                Shift::LogicalRight => ">>",
                Shift::ArithmeticRight => ">>s",
                Shift::RotateLeft => "rol",
                Shift::RotateRight => "ror",
            };
            text(-15, 0, label, 10.0);
        }
    }
}
