//! Frame and Callout underlays with shared measured title badges.
use super::*;
use crate::theme::{resolve::contrast, rgb};

pub(super) fn rect(canvas: &Viewport, c: &Component) -> RectF {
    let (a, b) = c.grid_bounds();
    RectF::from_min_max(canvas.screen(a), canvas.screen(b))
}

pub(super) fn title(canvas: &Viewport, c: &Component, color: Rgba8) -> TextOp {
    let dark = rgb(0x101522);
    let ink = if contrast(color, dark) > contrast(color, Rgba8::WHITE) {
        dark
    } else {
        Rgba8::WHITE
    };
    let zoom = canvas.camera.zoom;
    Label {
        text: &c.label,
        font: &c.font,
        color: ink,
        zoom,
        rotation: Rotation::Zero,
    }
    .op(
        canvas.screen(c.position) + vec2(3., -4.) * zoom,
        Align::LeftBottom,
    )
}

pub(super) fn badge(
    p: &Painter,
    canvas: &Viewport,
    c: &Component,
    color: Rgba8,
) -> Option<(RectF, TextOp)> {
    let zoom = canvas.camera.zoom;
    if c.label.is_empty()
        || p.compact
            .is_some_and(|s| f32::from(c.font.size) * zoom * s < DetailPolicy::MIN_EM)
    {
        return None;
    }
    let text = title(canvas, c, color);
    Some((badge_bounds(&text, p.measure(&text), zoom), text))
}

pub(super) fn badge_bounds(text: &TextOp, metrics: TextMetrics, zoom: f32) -> RectF {
    RectF::from_min_size(text.origin(metrics.size), metrics.size)
        .union(metrics.ink)
        .expand(2. * zoom)
}

pub(super) fn draw(p: &Painter, canvas: &Viewport, c: &Component, color: Rgba8) {
    let zoom = canvas.camera.zoom;
    let stroke = Stroke::new((2. * zoom).max(1.5 / p.pixels_per_point), color);
    if c.kind == Kind::Callout {
        for points in crate::bounds::callout_segments(c) {
            p.line_segment(points.map(|v| canvas.screen_vec(v)), stroke);
        }
    } else {
        p.add(DrawOp::Rect {
            rect: rect(canvas, c),
            radius: 0.,
            fill: color.opacity(f32::from(c.frame.fill_alpha) / 255.),
            stroke,
        });
    }
    if let Some((pill, text)) = badge(p, canvas, c, color) {
        p.rect_filled(pill, 2. * zoom, color);
        p.add(DrawOp::Text(text));
    }
}
