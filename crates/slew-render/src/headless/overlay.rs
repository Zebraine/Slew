//! Geometry only. Diagnostic sources and selection belong to the caller.
use crate::{SceneSink, text::Fonts};
use slew_editor::{
    Font, PointF, RectF, Rgba8, ThemeMode, Vec2F,
    drawing::Viewport,
    scene::{Align, CanvasSink, DrawOp, Stroke, TextOp},
    theme::rgb,
};

#[derive(Clone, Debug)]
pub enum Overlay {
    Box {
        bounds: RectF,
        style: OverlayStyle,
        label: Option<String>,
    },
    Segment {
        from: PointF,
        to: PointF,
        style: OverlayStyle,
    },
    Point {
        at: PointF,
        radius: f32,
        style: OverlayStyle,
        label: Option<String>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OverlayStyle {
    Error,
    Warning,
    Collision,
    Focus,
    Net,
    Keepout,
}

impl OverlayStyle {
    fn color(self, theme: ThemeMode) -> Rgba8 {
        let (light, dark) = match self {
            Self::Error => (0xc41929, 0xff7373),
            Self::Warning => (0xa15000, 0xffca54),
            Self::Collision => (0xb20875, 0xff86cf),
            Self::Focus => (0x1758cb, 0x75baff),
            Self::Net => (0x007963, 0x49e8c2),
            Self::Keepout => (0x7430bf, 0xcaa2ff),
        };
        rgb(match theme {
            ThemeMode::Light => light,
            ThemeMode::Dark => dark,
        })
    }
}

/// Unit-zoom enclosure of the annotations, including strokes and shaped badges.
pub fn overlay_bounds(overlays: &[Overlay], fonts: Fonts) -> Option<RectF> {
    let sink = SceneSink::with_fonts(1., fonts);
    let mut unit = Viewport::default();
    unit.camera.offset = Vec2F::ZERO;
    draw(&sink, &unit, ThemeMode::Light, overlays, |_, _| {});
    sink.take()
        .iter()
        .map(|op| op.bounds(&sink))
        .reduce(RectF::union)
}

pub(super) fn draw(
    sink: &SceneSink,
    frame: &Viewport,
    theme: ThemeMode,
    overlays: &[Overlay],
    mut observe: impl FnMut(RectF, Option<RectF>),
) {
    let screen = |p: PointF| frame.screen_vec(p.to_vec());
    let zoom = frame.camera.zoom;
    let pixel = sink.scale().recip();
    let width = (2. * zoom).max(1.5 * pixel);
    for overlay in overlays {
        let (shape, badge) = match overlay {
            Overlay::Box {
                bounds,
                style,
                label,
            } => {
                let color = style.color(theme);
                let rect = RectF::from_min_max(screen(bounds.min), screen(bounds.max));
                // Keep a zero-width or zero-height keepout visible.
                let rect =
                    RectF::from_center_size(rect.center(), rect.size().max(Vec2F::splat(width)));
                let shape = DrawOp::Rect {
                    rect,
                    radius: 0.,
                    fill: color.opacity(0.16),
                    stroke: Stroke::new(width, color),
                };
                (shape, label.as_deref().map(|s| (rect.min, color, s)))
            }
            Overlay::Segment { from, to, style } => {
                let shape = DrawOp::Line {
                    points: [screen(*from), screen(*to)],
                    stroke: Stroke::new(
                        (5. * zoom).max(3. * pixel),
                        style.color(theme).opacity(0.8),
                    ),
                };
                (shape, None)
            }
            Overlay::Point {
                at,
                radius,
                style,
                label,
            } => {
                let color = style.color(theme);
                let center = screen(*at);
                let radius = (radius * zoom).max(2.5 * pixel);
                let shape = DrawOp::Circle {
                    center,
                    radius,
                    fill: color.opacity(0.2),
                    stroke: Stroke::new(width, color),
                };
                (
                    shape,
                    label
                        .as_deref()
                        .map(|s| (center + Vec2F::new(radius, -radius), color, s)),
                )
            }
        };
        let bounds = shape.bounds(sink);
        sink.emit(shape);
        let caption = badge
            .filter(|(_, _, s)| !s.is_empty())
            .map(|(anchor, color, label)| {
                let ink = match theme {
                    ThemeMode::Light => Rgba8::WHITE,
                    ThemeMode::Dark => rgb(0x101522),
                };
                let text = TextOp::new(
                    anchor + Vec2F::new(3., -4.) * zoom,
                    Align::LeftBottom,
                    label,
                    Font::proportional(11. * zoom),
                    ink,
                );
                let metrics = sink.measure(&text);
                let rect = RectF::from_min_size(text.origin(metrics.size), metrics.size)
                    .union(metrics.ink)
                    .expand(2. * zoom);
                sink.emit(DrawOp::Rect {
                    rect,
                    radius: 2. * zoom,
                    fill: color,
                    stroke: Stroke::default(),
                });
                sink.emit(DrawOp::Text(text));
                rect
            });
        observe(bounds, caption);
    }
}

/// A fixed-size legend follows the crop, including nonzero viewport origins.
/// Scale down on narrow exports without changing the requested image size.
pub(super) fn legend(sink: &SceneSink, viewport: RectF, theme: ThemeMode, label: &str) {
    let (ink, fill) = match theme {
        ThemeMode::Light => (Rgba8::WHITE, rgb(0x253956)),
        ThemeMode::Dark => (rgb(0x101522), rgb(0xd8e5fa)),
    };
    let mut text = TextOp::new(
        viewport.min,
        Align::LeftTop,
        label,
        Font::proportional(12.),
        ink,
    );
    let size = sink.measure(&text).size + Vec2F::new(30., 22.);
    let scale = (viewport.width() / size.x)
        .min(viewport.height() / size.y)
        .min(1.);
    text.font = Font::proportional(12. * scale);
    text.anchor = viewport.min + Vec2F::new(15., 11.) * scale;
    let metrics = sink.measure(&text);
    let rect = RectF::from_min_size(text.anchor, metrics.size)
        .union(metrics.ink)
        .shrink2(Vec2F::new(-7., -3.) * scale);
    sink.emit(DrawOp::Rect {
        rect,
        radius: 4. * scale,
        fill,
        stroke: Stroke::default(),
    });
    sink.emit(DrawOp::Text(text));
}
