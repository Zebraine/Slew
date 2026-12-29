use super::*;
use slew_core::plugin::api::Shape as PluginShape;
use std::sync::Arc;

pub fn image_op(
    canvas: &Viewport,
    c: &Component,
    image: &Arc<PluginRaster>,
    ghost: bool,
) -> ImageOp {
    let [[x0, y0], [x1, y1]] = image.bounds;
    ImageOp {
        component: c.id,
        image: Arc::clone(image),
        corners: [[x0, y0], [x1, y0], [x1, y1], [x0, y1]]
            .map(|[x, y]| canvas.screen(c.position + c.facing.transform(Point::new(x, y)))),
        tint: if ghost {
            Rgba8::WHITE.opacity(0.45)
        } else {
            Rgba8::WHITE
        },
    }
}
pub(super) fn draw(
    p: &Painter,
    canvas: &Viewport,
    c: &Component,
    view: Option<&SimulationView>,
    ghost: bool,
    contrast: Option<ArtworkContrast>,
) {
    let Some(plugin) = &c.plugin else {
        return;
    };
    let at = |p: [i32; 2]| canvas.screen(c.position + c.facing.transform(Point::new(p[0], p[1])));
    let bounds = RectF::from_points(at(plugin.tool.bounds[0]), at(plugin.tool.bounds[1]));
    let focused =
        p.policy.include_keyboard_focus && view.is_some_and(|v| v.keyboard_focus == Some(c.id));
    let failed = view.is_some_and(|v| v.plugin_errors.contains_key(&c.id));
    if let Some(contrast) = contrast
        && !focused
        && !failed
    {
        // Plugin RGBA, runtime graphics and rasters remain entirely inside their original draw path.
        p.rect_stroke(bounds, 0., contrast.edge, Placement::Outside);
    }
    p.clipped(bounds.expand(2.0), |p| {
        let color = |rgba: [u8; 4]| {
            let c = Rgba8::new(rgba[0], rgba[1], rgba[2], rgba[3]);
            if ghost { c.opacity(0.45) } else { c }
        };
        let live = view.filter(|_| !failed);
        let dynamic = live
            .and_then(|v| v.plugin_graphics.get(&c.id))
            .map_or(&[][..], AsRef::as_ref);
        for shape in plugin.tool.graphics.iter().chain(dynamic) {
            match shape {
                PluginShape::Rect {
                    min,
                    max,
                    fill,
                    stroke,
                } => {
                    p.rect(
                        RectF::from_points(at(*min), at(*max)),
                        0.,
                        color(*fill),
                        Stroke::new(canvas.camera.zoom, color(*stroke)),
                        Placement::Inside,
                    );
                }
                PluginShape::Ellipse {
                    min,
                    max,
                    fill,
                    stroke,
                } => {
                    let r = RectF::from_points(at(*min), at(*max));
                    p.add(DrawOp::Ellipse {
                        center: r.center(),
                        radii: r.size() / 2.,
                        fill: color(*fill),
                        stroke: Stroke::new(canvas.camera.zoom, color(*stroke)),
                    });
                }
                PluginShape::Line { a, b, color: rgba } => {
                    p.line_segment(
                        [at(*a), at(*b)],
                        Stroke::new(canvas.camera.zoom, color(*rgba)),
                    );
                }
                PluginShape::Text {
                    at: position,
                    text,
                    size,
                    color: rgba,
                } => {
                    p.add(DrawOp::Text(TextOp {
                        rotation: Rotation::facing(c.facing),
                        ..TextOp::new(
                            at(*position),
                            Align::LeftTop,
                            text,
                            Font::monospace(f32::from(*size) * canvas.camera.zoom),
                            color(*rgba),
                        )
                    }));
                }
            }
        }
        if let Some(image) = live.and_then(|v| v.plugin_rasters.get(&c.id)) {
            p.add(DrawOp::Image(image_op(canvas, c, image, ghost)));
        }
        if focused {
            p.rect_stroke(
                bounds.expand(2.0),
                3.0,
                Stroke::new(2.0, p.accent.base),
                Placement::Outside,
            );
        }
        if failed {
            p.rect_stroke(
                bounds,
                0.,
                Stroke::new(2.0, p.signal(crate::SignalTone::Error)),
                Placement::Inside,
            );
        }
    });
}

/// Monochrome miniature matching built-in catalogue line icons.
pub(super) fn draw_icon(p: &Painter, canvas: &Viewport, c: &Component, ink: Rgba8) {
    let Some(plugin) = &c.plugin else {
        return;
    };
    let at =
        |pt: [i32; 2]| canvas.screen(c.position + c.facing.transform(Point::new(pt[0], pt[1])));
    let bounds = RectF::from_points(at(plugin.tool.bounds[0]), at(plugin.tool.bounds[1]));
    let stroke = Stroke::new(1.2, ink);
    let mut drew_geometry = false;
    p.clipped(bounds.expand(2.0), |p| {
        for shape in &plugin.tool.graphics {
            match shape {
                PluginShape::Rect { min, max, .. } => {
                    p.rect_stroke(
                        RectF::from_points(at(*min), at(*max)),
                        0.,
                        stroke,
                        Placement::Inside,
                    );
                    drew_geometry = true;
                }
                PluginShape::Ellipse { min, max, .. } => {
                    let r = RectF::from_points(at(*min), at(*max));
                    p.add(DrawOp::Ellipse {
                        center: r.center(),
                        radii: r.size() / 2.,
                        fill: Rgba8::TRANSPARENT,
                        stroke,
                    });
                    drew_geometry = true;
                }
                PluginShape::Line { a, b, .. } => {
                    p.line_segment([at(*a), at(*b)], stroke);
                    drew_geometry = true;
                }
                PluginShape::Text { .. } => {}
            }
        }
        if !drew_geometry {
            p.rect_stroke(bounds, 0., stroke, Placement::Inside);
        }
    });
}
