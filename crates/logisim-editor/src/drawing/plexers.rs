use super::*;
use logisim_core::{Component, Facing, Kind, Plexer, PlexerRole};
pub(super) fn draw(p: &Painter, canvas: &Viewport, c: &Component, color: Rgba8) {
    let Kind::Plexer(kind) = c.kind else {
        return;
    };
    let at = |point| canvas.screen(c.position + c.facing.transform(point));
    let body: Vec<_> = c.plexer_body().into_iter().map(at).collect();
    let center = body.iter().fold(Vec2F::ZERO, |sum, p| sum + p.to_vec()) / body.len() as f32;
    p.add(DrawOp::convex_polygon(
        body,
        p.palette.chrome,
        Stroke::new(1.6, color),
    ));
    let label = match kind {
        Plexer::Multiplexer => "MUX",
        Plexer::Demultiplexer => "DMX",
        Plexer::Decoder => "DEC",
        Plexer::PriorityEncoder => "PRI",
        Plexer::BitSelector => "SEL",
        Plexer::DisplayDecoder => "7SEG",
    };
    p.text(
        center.to_point(),
        Align::Center,
        label,
        Font::monospace(
            if kind == Plexer::DisplayDecoder {
                8.0
            } else {
                10.0
            } * canvas.camera.zoom,
        ),
        color,
    );
    for terminal in c.plexer_terminals() {
        if kind == Plexer::BitSelector {
            continue;
        }
        let numbered;
        let label = match terminal.role {
            PlexerRole::Input(0) if kind == Plexer::DisplayDecoder && c.plexing.multibit => "D",
            PlexerRole::Input(i) | PlexerRole::Output(i) if kind == Plexer::DisplayDecoder => {
                numbered = i.to_string();
                &numbered
            }
            PlexerRole::Input(0) if kind != Plexer::Demultiplexer => "0",
            PlexerRole::Output(0) if matches!(kind, Plexer::Decoder | Plexer::Demultiplexer) => "0",
            PlexerRole::Select => "S",
            PlexerRole::Enable => "EN",
            PlexerRole::EnableOut => "EO",
            PlexerRole::Group => "GS",
            PlexerRole::LampTest => "LT",
            PlexerRole::Blanking => "BI",
            PlexerRole::ZeroBlanking => "RBI",
            _ => continue,
        };
        let pos = at(terminal.offset);
        let (inward, size) = if kind == Plexer::DisplayDecoder {
            let along = match c.facing {
                Facing::East => vec2(1.0, 0.0),
                Facing::West => vec2(-1.0, 0.0),
                Facing::South => vec2(0.0, 1.0),
                Facing::North => vec2(0.0, -1.0),
            };
            let across = if matches!(c.facing, Facing::East | Facing::West) {
                vec2(0.0, 1.0)
            } else {
                vec2(1.0, 0.0)
            };
            let direction = match terminal.role {
                PlexerRole::Input(_) => along,
                PlexerRole::Output(_) => -along,
                PlexerRole::Enable => across,
                _ => -across,
            };
            (direction * 5.0, 5.0)
        } else {
            ((center - pos.to_vec()).normalized() * 9.0, 7.0)
        };
        p.text(
            pos + inward * canvas.camera.zoom,
            Align::Center,
            label,
            Font::monospace(size * canvas.camera.zoom),
            color,
        );
    }
}
