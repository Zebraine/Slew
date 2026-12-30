use super::*;
use slew_core::{Component, Facing, Kind, Point, Radix};
const BEZEL: Rgba8 = Rgba8::new(20, 26, 35, 255);
fn slider_text(c: &Component) -> String {
    let v = c.io.slider_value.min(c.slider_max());
    match c.radix {
        Radix::Binary => format!("{v:0width$b}", width = usize::from(c.bits)),
        Radix::Octal => format!("{v:o}"),
        Radix::Hex => format!("{v:0width$x}", width = usize::from(c.bits.div_ceil(4))),
        Radix::Unsigned => v.to_string(),
        Radix::Signed => {
            (((v << (32 - c.bits.clamp(1, 32))) as i32) >> (32 - c.bits.clamp(1, 32))).to_string()
        }
    }
}
fn color([r, g, b, a]: [u8; 4]) -> Rgba8 {
    Rgba8::new(r, g, b, a)
}
pub(super) fn draw(
    p: &Painter,
    canvas: &Viewport,
    c: &Component,
    ink: Rgba8,
    simulation: Option<&SimulationView>,
) {
    let at = |point: Point| canvas.screen(c.position + c.facing.transform(point));
    let [min, max] = c.io_body();
    let body = RectF::from_points(at(min), at(max));
    let z = canvas.camera.zoom;
    let stroke = Stroke::new(1.5, ink);
    let paint = p.palette;
    let palette = p.signals;
    let input_tone = |index| {
        simulation
            .and_then(|s| s.ports.get(&(c.id, index)))
            .map(|s| s.tone)
    };
    let input_stroke = |index| {
        input_tone(index).map_or(stroke, |tone| Stroke::new(stroke.width, palette.ink(tone)))
    };
    let lights = simulation
        .and_then(|s| s.indicators.get(&c.id))
        .copied()
        .unwrap_or_default();
    let state = simulation
        .and_then(|s| s.inputs.get(&c.id))
        .map_or(0, |v| v.value);
    match c.kind {
        Kind::Keyboard | Kind::Tty => super::terminal::draw(p, canvas, c, ink, simulation),
        Kind::Joystick => {
            let center = canvas.screen(c.joystick_center());
            let offset = simulation
                .and_then(|s| s.joysticks.get(&c.id))
                .copied()
                .unwrap_or_default();
            let knob = canvas.screen(c.joystick_center() + offset);
            p.rect(body, 4.0 * z, paint.surface, stroke, Placement::Inside);
            p.rect_stroke(
                body.shrink(3.0 * z),
                2.0 * z,
                Stroke::new(z, ink.opacity(0.4)),
                Placement::Inside,
            );
            p.circle_filled(center, 2.0 * z, ink);
            p.line_segment([center, knob], Stroke::new(2.0 * z, ink));
            p.circle(knob, 4.0 * z, color(c.io.on_color), stroke);
        }
        Kind::RgbLed => {
            for (i, point) in c.io_ports().into_iter().enumerate() {
                p.line_segment([at(point), at(Point::new(-15, point.y))], input_stroke(i));
            }
            let rgb = simulation
                .and_then(|s| s.rgb.get(&c.id))
                .copied()
                .unwrap_or([0; 3]);
            p.circle(
                at(Point::new(-20, 0)),
                10.0 * z,
                Rgba8::from_rgb(rgb[0], rgb[1], rgb[2]),
                stroke,
            );
        }
        Kind::DotMatrix => {
            p.rect_filled(body, 0.0, paint.surface);
            let cols = c.io.matrix_columns.clamp(1, 32);
            let rows = c.io.matrix_rows.clamp(1, 32);
            let cells = simulation.and_then(|s| s.matrices.get(&c.id));
            for row in 0..rows {
                for col in 0..cols {
                    let index = usize::from(row) * usize::from(cols) + usize::from(col);
                    let state = cells
                        .and_then(|cells| cells.get(index))
                        .copied()
                        .unwrap_or(Some(false));
                    let fill = match state {
                        Some(true) => color(c.io.on_color),
                        Some(false) => color(c.io.off_color),
                        None => palette.ink(crate::SignalTone::Unknown),
                    };
                    let center =
                        at(min + Point::new(i32::from(col) * 10 + 5, i32::from(row) * 10 + 5));
                    if c.io.matrix_circular {
                        p.circle_filled(center, 4.0 * z, fill);
                    } else {
                        p.rect_filled(
                            RectF::from_center_size(center, vec2(10.0, 10.0) * z),
                            0.0,
                            fill,
                        );
                    }
                    if cells.is_some()
                        && let Some(high) = state
                    {
                        p.circle_filled(center, 1.4 * z, palette.ink(crate::SignalTone::bit(high)));
                    }
                }
            }
            p.rect_stroke(body, 0.0, stroke, Placement::Inside);
        }
        Kind::Switch => {
            p.rect(
                body,
                2.0 * z,
                color(c.io.on_color),
                stroke,
                Placement::Inside,
            );
            let closed = state != 0;
            p.line_segment(
                [
                    at(Point::new(-17, 0)),
                    at(Point::new(-3, if closed { 0 } else { -9 })),
                ],
                Stroke::new(2.5, ink),
            );
            for x in [-17, -3] {
                p.circle_filled(at(Point::new(x, 0)), 2.0 * z, ink);
            }
            p.circle_filled(
                at(Point::new(-10, 9)),
                2.0 * z,
                input_tone(0).map_or(ink, |tone| palette.ink(tone)),
            );
        }
        Kind::DipSwitch => {
            p.rect(
                body,
                3.0 * z,
                color(c.io.on_color),
                stroke,
                Placement::Inside,
            );
            let vertical = matches!(c.facing, Facing::East | Facing::West);
            for i in 0..c.io.switch_count.clamp(1, 32) {
                let on = state & (1 << i) != 0;
                let center = body.min
                    + if vertical {
                        vec2(15.0, 10.0 + 20.0 * f32::from(i)) * z
                    } else {
                        vec2(10.0 + 20.0 * f32::from(i), 15.0) * z
                    };
                let size = if vertical {
                    vec2(22.0, 12.0)
                } else {
                    vec2(12.0, 22.0)
                } * z;
                p.rect_filled(
                    RectF::from_center_size(center, size),
                    2.0 * z,
                    if simulation.is_some() {
                        palette.ink(crate::SignalTone::bit(on))
                    } else {
                        ink
                    },
                );
                let offset = if on { 4.0 } else { -4.0 };
                let offset = if vertical {
                    vec2(offset, 0.0)
                } else {
                    vec2(0.0, offset)
                } * z;
                p.rect_filled(
                    RectF::from_center_size(center + offset, vec2(8.0, 8.0) * z),
                    1.0 * z,
                    paint.surface,
                );
            }
        }
        Kind::Slider => {
            p.rect(
                body,
                4.0 * z,
                color(c.io.on_color),
                stroke,
                Placement::Inside,
            );
            p.line_segment(
                [
                    body.min + vec2(10.0, 20.0) * z,
                    body.min + vec2(110.0, 20.0) * z,
                ],
                Stroke::new(2.0, ink),
            );
            p.circle(
                canvas.screen_vec(crate::bounds::slider_knob(c)),
                5.0 * z,
                ink,
                Stroke::new(1.0, ink),
            );
            let text = slider_text(c);
            let size = (108.0 / (text.len().max(1) as f32 * 0.6)).min(11.0) * z;
            p.text(
                body.min + vec2(60.0, 7.5) * z,
                Align::Center,
                text,
                Font::monospace(size),
                ink,
            );
        }
        Kind::Button => {
            let pressed = simulation
                .and_then(|s| s.buttons.get(&c.id))
                .copied()
                .unwrap_or(false);
            let fill = color(c.io.on_color);
            if !pressed {
                p.rect_filled(
                    body.translate(vec2(2.0, 2.0) * z),
                    2.0 * z,
                    paint.button_shadow(),
                );
            }
            p.rect(body, 2.0 * z, fill, stroke, Placement::Inside);
            if pressed {
                p.rect_stroke(
                    body.shrink(2.0 * z),
                    1.0 * z,
                    Stroke::new(1.0, ink),
                    Placement::Inside,
                );
            }
        }
        Kind::Led => {
            p.circle(
                body.center(),
                10.0 * z,
                color(if lights[0] {
                    c.io.on_color
                } else {
                    c.io.off_color
                }),
                input_stroke(0),
            );
        }
        Kind::LedBar => {
            let lights = simulation.and_then(|v| v.led_bar_lights.get(&c.id));
            let input = simulation.and_then(|v| v.ports.get(&(c.id, 0)));
            let horizontal = matches!(c.facing, Facing::East | Facing::West);
            let axis = |x, y| if horizontal { vec2(x, y) } else { vec2(y, x) };
            p.rect(body, 2. * z, BEZEL, input_stroke(0), Placement::Inside);
            for i in 0..usize::from(c.bits) {
                let lit = lights.and_then(|v| v.get(i)).copied().unwrap_or(false);
                let slot = RectF::from_min_size(
                    body.min + axis(10. * i as f32 + 2., 3.) * z,
                    axis(6., 14.) * z,
                );
                let led = color(if lit { c.io.on_color } else { c.io.off_color });
                if lit {
                    p.rect_filled(slot.expand(1.5 * z), 2. * z, led.opacity(0.32));
                }
                p.rect_filled(slot, 1.2 * z, led);
                // SignalView binary is MSB first, even when the bar is reversed.
                let index = match c.led_bar.bit_order {
                    slew_core::LedBarOrder::MsbFirst => i,
                    slew_core::LedBarOrder::LsbFirst => usize::from(c.bits) - 1 - i,
                };
                if let Some(bit @ (b'X' | b'E')) =
                    input.and_then(|s| s.binary.as_bytes().get(index))
                {
                    let cue = if *bit == b'E' {
                        palette.ink(crate::SignalTone::Error)
                    } else {
                        paint.muted
                    };
                    p.line_segment(
                        [slot.left_bottom(), slot.right_top()],
                        Stroke::new(1.5 * z, cue),
                    );
                }
            }
        }
        Kind::SevenSegment | Kind::HexDisplay => {
            let hex = c.kind == Kind::HexDisplay;
            let digits = if hex { c.io.hex_digits.clamp(1, 8) } else { 1 };
            let extended = hex && (digits > 1 || !c.io.hex_show_dp);
            let default = slew_core::Io::default();
            let dark = extended && c.io.background == default.background;
            let off = if dark && c.io.off_color == default.off_color {
                [62, 70, 81, 255]
            } else {
                c.io.off_color
            };
            p.rect(
                body,
                3.0 * z,
                if dark { BEZEL } else { color(c.io.background) },
                input_stroke(0),
                Placement::Inside,
            );
            let cells = simulation.and_then(|v| v.hex_indicators.get(&c.id));
            for digit in 0..digits {
                let min = min + Point::new(40 * i32::from(digit), 0);
                let lights = cells
                    .and_then(|v| v.get(usize::from(digit)))
                    .copied()
                    .unwrap_or(if digit == 0 { lights } else { [false; 8] });
                // The seven visual segments share the measured standalone display geometry.
                let segments = [
                    ((10, 30), (28, 30)),
                    ((6, 10), (6, 27)),
                    ((10, 8), (28, 8)),
                    ((31, 10), (31, 27)),
                    ((6, 33), (6, 50)),
                    ((10, 52), (28, 52)),
                    ((31, 33), (31, 50)),
                ];
                // Keep the document's on/off fills. Each segment has its own signal
                // outline when lit and a small terminal dot when unlit.
                let segment_color = |index: usize| {
                    // Extended displays have a shared bus outline. Per-segment
                    // signal rings belong to the original standalone geometry.
                    if extended {
                        return None;
                    }
                    let port = if c.kind == Kind::HexDisplay {
                        usize::from(index == 7)
                    } else {
                        index
                    };
                    input_tone(port).map(|tone| {
                        palette.ink(match tone {
                            crate::SignalTone::Bus if c.kind == Kind::HexDisplay && index != 7 => {
                                crate::SignalTone::bit(lights[index])
                            }
                            _ => tone,
                        })
                    })
                };
                for (i, ((x1, y1), (x2, y2))) in segments.into_iter().enumerate() {
                    let line = [at(min + Point::new(x1, y1)), at(min + Point::new(x2, y2))];
                    if let Some(signal) = segment_color(i) {
                        if lights[i] {
                            p.line_segment(line, Stroke::new(5.5 * z, signal));
                        } else {
                            p.circle_filled(line[0], 2.1 * z, signal);
                        }
                    }
                    p.line_segment(
                        line,
                        Stroke::new(3.3 * z, color(if lights[i] { c.io.on_color } else { off })),
                    );
                }
                if hex && !c.io.hex_show_dp {
                    continue;
                }
                let decimal = at(min + Point::new(35, 53));
                if let Some(signal) = segment_color(7) {
                    p.circle_filled(decimal, 3.3 * z, signal);
                }
                p.circle_filled(
                    decimal,
                    2.1 * z,
                    color(if lights[7] { c.io.on_color } else { off }),
                );
            }
        }
        _ => {}
    }
}
