use super::*;
use slew_core::{Component, Kind, Point, Trigger};
pub(super) fn draw(
    p: &Painter,
    canvas: &Viewport,
    c: &Component,
    ink: Rgba8,
    view: Option<&SimulationView>,
) {
    let [min, max] = c.io_body();
    let body = RectF::from_points(
        canvas.screen(c.position + min),
        canvas.screen(c.position + max),
    );
    let z = canvas.camera.zoom;
    let rgba = |a: [u8; 4]| Rgba8::new(a[0], a[1], a[2], a[3]);
    let keyboard = c.kind == Kind::Keyboard;
    let focused =
        p.policy.include_keyboard_focus && view.is_some_and(|v| v.keyboard_focus == Some(c.id));
    p.rect(
        body,
        4.0 * z,
        if keyboard {
            p.palette.surface
        } else {
            rgba(c.io.background)
        },
        Stroke::new(
            if focused { 2.0 } else { 1.5 },
            if focused { p.accent.base } else { ink },
        ),
        Placement::Inside,
    );
    p.clipped(body.shrink(2.0 * z), |cp| {
        let font = Font::monospace(12.0 * z);
        if keyboard {
            let buffer = view.and_then(|v| v.keyboards.get(&c.id));
            let text: String = buffer
                .into_iter()
                .flatten()
                .map(|v| match *v {
                    8 => '⌫',
                    10 | 13 => '↵',
                    v => char::from_u32(u32::from(v)).unwrap_or('�'),
                })
                .collect();
            cp.text(
                body.left_center() + vec2(5.0 * z, 0.0),
                Align::LeftCenter,
                text,
                font,
                ink,
            );
        } else {
            let screen = view.and_then(|v| v.ttys.get(&c.id));
            let at = |row: usize, col: usize| {
                body.left_top() + vec2((4.0 + 7.0 * col as f32) * z, (3.0 + 15.0 * row as f32) * z)
            };
            if let Some(screen) = screen {
                for (row, line) in screen.lines.iter().enumerate() {
                    cp.text(
                        at(row, 0),
                        Align::LeftTop,
                        String::from_utf16_lossy(line),
                        font.clone(),
                        rgba(c.io.on_color),
                    );
                }
            }
            if cp.policy.state == StateProjection::Neutral {
                return;
            }
            let (row, column) = screen.map_or((0, 0), |s| (s.row, s.column));
            let cursor = at(row, column);
            cp.line_segment(
                [cursor, cursor + vec2(0.0, 12.0 * z)],
                Stroke::new(z, rgba(c.io.on_color)),
            );
        }
    });
    let clock = canvas.screen(c.position);
    p.line_segment(
        [clock + vec2(0.0, -4.0 * z), clock + vec2(5.0 * z, 0.0)],
        Stroke::new(z, ink),
    );
    p.line_segment(
        [clock + vec2(5.0 * z, 0.0), clock + vec2(0.0, 4.0 * z)],
        Stroke::new(z, ink),
    );
    if c.terminal.trigger == Trigger::Falling {
        p.circle_stroke(
            canvas.screen(c.position + Point::new(-3, 0)),
            2.5 * z,
            Stroke::new(z, ink),
        );
    }
}
