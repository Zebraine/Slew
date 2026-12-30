//! Native bus operators, reset sources and passive observers.
use super::*;
use slew_core::{BreakpointMode, ReductionOp};

pub(super) fn draw(
    p: &Painter,
    canvas: &Viewport,
    c: &Component,
    ink: Rgba8,
    fill: Rgba8,
    simulation: Option<&SimulationView>,
) {
    let z = canvas.camera.zoom;
    let at = |x, y| canvas.screen_vec(local(c, vec2(x, y)));
    let stroke = Stroke::new(1.6, ink);
    match c.kind {
        Kind::BitSlice | Kind::ReductionGate => {
            let h = if c.kind == Kind::BitSlice { 10. } else { 15. };
            p.line_segment([at(-40., 0.), at(-37., 0.)], stroke);
            p.line_segment([at(-3., 0.), at(0., 0.)], stroke);
            p.rect(
                RectF::from_points(at(-37., -h), at(-3., h)),
                2. * z,
                fill,
                stroke,
                Placement::Inside,
            );
        }
        Kind::ResetPulse => {
            let active = simulation
                .and_then(|v| v.reset_pulse_remaining.get(&c.id))
                .is_some_and(|&t| t > 0);
            let signal = if active { p.palette.success } else { ink };
            let r = RectF::from_points(at(-20., -10.), at(0., 10.));
            p.rect(r, 3. * z, fill, Stroke::new(1.6, signal), Placement::Inside);
            if active {
                p.rect_filled(r.shrink(z), 2. * z, signal.opacity(0.2));
            }
            let y = if c.reset_pulse.active_high { 4. } else { -4. };
            p.add(DrawOp::line(
                vec![
                    at(-17., y),
                    at(-14., y),
                    at(-14., -y),
                    at(-8., -y),
                    at(-8., y),
                    at(-4., y),
                ],
                Stroke::new(1.8, signal),
            ));
        }
        Kind::Breakpoint => {
            let assert = c.breakpoint.mode == BreakpointMode::AssertEqual;
            let (w, h) = if assert { (30., 20.) } else { (20., 10.) };
            let path = |d| {
                vec![
                    at(-w + 6., -h - d),
                    at(-6., -h - d),
                    at(d, -h + 6.),
                    at(d, h - 6.),
                    at(-6., h + d),
                    at(-w + 6., h + d),
                    at(-w - d, h - 6.),
                    at(-w - d, -h + 6.),
                ]
            };
            let active = c.breakpoint.enabled
                && simulation.is_some_and(|v| v.active_breakpoints.contains(&c.id));
            let red = p.palette.danger;
            if active {
                p.add(DrawOp::closed_line(
                    path(3.),
                    Stroke::new(6. * z, red.opacity(0.25)),
                ));
                p.add(DrawOp::closed_line(path(3.), Stroke::new(2. * z, red)));
            }
            let outline = if c.breakpoint.enabled {
                red
            } else {
                ink.opacity(0.4)
            };
            let octagon = path(0.);
            artwork::fill_polygon(p, &octagon, fill);
            if active {
                artwork::fill_polygon(p, &octagon, red.opacity(0.18));
            }
            p.add(DrawOp::closed_line(octagon, Stroke::new(1.7, outline)));
            let center = at(if assert { -21. } else { -10. }, 0.);
            for x in [-2.3, 2.3] {
                p.rect_filled(
                    RectF::from_center_size(center + vec2(x, 0.) * z, vec2(2.6, 9.) * z),
                    0.6 * z,
                    outline,
                );
            }
        }
        _ => unreachable!(),
    }
    captions(canvas, c, ink, |_, op| p.add(DrawOp::Text(op)));
}

/// Emit the exact same glyphs, placement and rotation for headless measurement.
pub(super) fn captions(
    canvas: &Viewport,
    c: &Component,
    ink: Rgba8,
    mut emit: impl FnMut(&'static str, TextOp),
) {
    let mut caption = |kind, x, y, size, text| {
        emit(
            kind,
            TextOp {
                rotation: Rotation::vertical(c.facing),
                ..TextOp::new(
                    canvas.screen_vec(local(c, vec2(x, y))),
                    Align::Center,
                    text,
                    Font::monospace(size * canvas.camera.zoom),
                    ink,
                )
            },
        );
    };
    match c.kind {
        Kind::BitSlice => {
            let lo = c.bit_slice.lsb;
            let text = if c.bits == 1 {
                format!("[{lo}]")
            } else {
                format!("[{}:{lo}]", lo + c.bits - 1)
            };
            let size = (48. / text.len() as f32).min(10.);
            caption("slice_range", -20., 0., size, text);
        }
        Kind::ReductionGate => {
            let op = match c.reduction.op {
                ReductionOp::And => "&",
                ReductionOp::Or => "|",
                ReductionOp::Nand => "~&",
                ReductionOp::Nor => "~|",
                ReductionOp::Xor => "^",
                ReductionOp::Xnor => "~^",
            };
            caption("reduction_op", -20., 0., 16., op.to_owned());
        }
        Kind::Breakpoint if c.breakpoint.mode == BreakpointMode::AssertEqual => {
            caption("actual_caption", -7., -10., 9., "A".to_owned());
            caption("expected_caption", -7., 10., 9., "E".to_owned());
            caption("enable_caption", -15., 14., 7., "En".to_owned());
        }
        _ => {}
    }
}
