use super::*;
use logisim_core::{Component, Point};
pub(super) fn draw(p: &Painter, canvas: &Viewport, c: &Component, color: Rgba8) {
    let at = |x, y| canvas.screen(c.position + Point::new(x, y));
    let z = canvas.camera.zoom;
    p.rect(
        RectF::from_min_max(at(0, -30), at(60, 30)),
        4.0 * z,
        p.palette.chrome,
        Stroke::new(1.6, color),
        Placement::Inside,
    );
    let label = if c.label.is_empty() {
        "PLA ROM"
    } else {
        &c.label
    };
    let font = if c.label.is_empty() {
        logisim_core::ArtworkFont {
            size: 10,
            ..Default::default()
        }
    } else {
        c.font.clone()
    };
    Label {
        text: label,
        font: &font,
        color,
        zoom: z,
        rotation: Rotation::Zero,
    }
    .paint(p, at(30, -9), Align::Center);
    let (inputs, terms, outputs) = c.pla.dimensions();
    p.text(
        at(30, 9),
        Align::Center,
        format!("{inputs} / {terms} / {outputs}"),
        Font::monospace(7.0 * z),
        color,
    );
    p.text(
        at(30, 24),
        Align::Center,
        if c.pla.select_high { "CS" } else { "/CS" },
        Font::monospace(6.0 * z),
        color,
    );
}
