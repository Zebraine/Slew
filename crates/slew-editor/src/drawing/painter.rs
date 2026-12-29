use super::*;
use crate::{
    ResolvedTheme, SignalTone, ThemeMode,
    theme::{AccentColors, Palette, ResolvedSignals},
};
use std::cell::Cell;

/// Logical viewport and transform shared by the editor and export.
#[derive(Clone, Copy, Debug, Default)]
pub struct Viewport {
    pub camera: crate::Camera,
    pub rect: RectF,
}
impl Viewport {
    pub fn screen(&self, point: Point) -> PointF {
        self.screen_vec(crate::bounds::pos(point).to_vec())
    }
    pub fn screen_vec(&self, v: Vec2F) -> PointF {
        self.camera.screen(self.rect.min, v)
    }
    pub fn world(&self, point: PointF) -> Vec2F {
        self.camera.world(self.rect.min, point)
    }
}

/// Scene emission context. A backend can stream into a live sink or record
/// operations for later replay. Only a cold component cache requests ink bounds.
pub struct Painter<'a> {
    pub(super) sink: &'a dyn CanvasSink,
    pub(super) palette: Palette,
    pub(super) accent: AccentColors,
    pub(super) signals: ResolvedSignals,
    pub(super) pixels_per_point: f32,
    pub(super) policy: RenderPolicy,
    pub(super) compact: Option<f32>,
    clip: Cell<RectF>,
    pub(super) measuring: Cell<Option<RectF>>,
}
impl<'a> Painter<'a> {
    pub fn new(
        sink: &'a dyn CanvasSink,
        clip: RectF,
        pixels_per_point: f32,
        theme: ResolvedTheme,
    ) -> Self {
        Self {
            sink,
            policy: RenderPolicy::default(),
            compact: None,
            clip: Cell::new(clip),
            pixels_per_point,
            palette: theme.palette,
            accent: theme.accent,
            signals: theme.signals,
            measuring: Cell::new(None),
        }
    }
    pub fn with_policy(mut self, policy: RenderPolicy, reference_zoom: f32) -> Self {
        self.policy = policy;
        self.compact = policy.detail.compact_scale(reference_zoom);
        self
    }
    pub fn clipped(&self, rect: RectF, paint: impl FnOnce(&Self)) {
        let parent = self.clip.get();
        self.clip.set(parent.intersect(rect));
        self.add(DrawOp::PushClip(rect));
        paint(self);
        self.add(DrawOp::PopClip);
        self.clip.set(parent);
    }
    pub(super) fn clip_rect(&self) -> RectF {
        self.clip.get()
    }
    pub(super) fn capture_bounds(&self, paint: impl FnOnce()) -> RectF {
        self.measuring.set(Some(RectF::EMPTY));
        paint();
        self.measuring.take().expect("measuring a single component")
    }
    pub(super) fn add(&self, op: DrawOp) {
        if let (Some(scale), DrawOp::Text(label)) = (self.compact, &op)
            && label.font.size * scale < DetailPolicy::MIN_EM
        {
            self.sink.hidden_text(label.font.size * scale);
            return;
        }
        if let Some(bounds) = self.measuring.get() {
            self.measuring.set(Some(bounds.union(op.bounds(self.sink))));
        }
        self.sink.emit(op);
    }
    pub(super) fn signal(&self, tone: SignalTone) -> Rgba8 {
        self.signals.ink(tone)
    }
    pub(super) fn signal_text(&self, tone: SignalTone) -> Rgba8 {
        self.signals.text_ink(tone)
    }
    pub(super) fn line_segment(&self, points: [PointF; 2], stroke: Stroke) {
        self.add(DrawOp::Line { points, stroke });
    }
    pub(super) fn rect(
        &self,
        rect: RectF,
        radius: f32,
        fill: Rgba8,
        stroke: Stroke,
        placement: Placement,
    ) {
        self.add(DrawOp::Rect {
            rect,
            radius,
            fill,
            stroke: Stroke {
                placement,
                ..stroke
            },
        });
    }
    pub(super) fn rect_stroke(
        &self,
        rect: RectF,
        radius: f32,
        stroke: Stroke,
        placement: Placement,
    ) {
        self.rect(rect, radius, Rgba8::TRANSPARENT, stroke, placement);
    }
    pub(super) fn rect_filled(&self, rect: RectF, radius: f32, fill: Rgba8) {
        self.rect(rect, radius, fill, Stroke::default(), Placement::Inside);
    }
    pub(super) fn circle(&self, center: PointF, radius: f32, fill: Rgba8, stroke: Stroke) {
        self.add(DrawOp::Circle {
            center,
            radius,
            fill,
            stroke,
        });
    }
    pub(super) fn circle_stroke(&self, center: PointF, radius: f32, stroke: Stroke) {
        self.circle(center, radius, Rgba8::TRANSPARENT, stroke);
    }
    pub(super) fn circle_filled(&self, center: PointF, radius: f32, fill: Rgba8) {
        self.circle(center, radius, fill, Stroke::default());
    }
    pub(super) fn connection(&self, center: PointF, radius: f32, fill: Rgba8) {
        if let Some(scale) = self.compact {
            // One aligned square per contact. Keep junctions a little larger
            // than ports, and leave other circular artwork untouched.
            let side = (radius * 1.25 * scale).round().max(1.);
            let edge = |x: f32| (x * scale - side * 0.5).round() / scale;
            let min = PointF::new(edge(center.x), edge(center.y));
            self.rect_filled(
                RectF::from_min_size(min, Vec2F::splat(side / scale)),
                0.,
                fill,
            );
        } else {
            self.circle_filled(center, radius, fill);
        }
    }
    pub(super) fn measure(&self, text: &TextOp) -> TextMetrics {
        self.sink.measure(text)
    }
    pub(super) fn text(
        &self,
        anchor: PointF,
        align: Align,
        text: impl Into<String>,
        font: Font,
        color: Rgba8,
    ) {
        self.add(DrawOp::Text(TextOp::new(anchor, align, text, font, color)));
    }
}

pub(super) struct Label<'a> {
    pub text: &'a str,
    pub font: &'a slew_core::ArtworkFont,
    pub color: Rgba8,
    pub zoom: f32,
    pub rotation: Rotation,
}
impl Label<'_> {
    pub(super) fn op(&self, anchor: PointF, align: Align) -> TextOp {
        TextOp {
            rotation: self.rotation,
            bold_offset: if self.font.bold { self.zoom * 0.5 } else { 0. },
            ..TextOp::new(
                anchor,
                align,
                self.text,
                Font::artwork(self.font, self.zoom),
                self.color,
            )
        }
    }
    pub(super) fn paint(&self, p: &Painter, anchor: PointF, align: Align) {
        p.add(DrawOp::Text(self.op(anchor, align)));
    }
}

#[derive(Clone, Copy)]
pub struct ArtworkContrast {
    canvas: Rgba8,
    pub edge: Stroke,
}
impl ArtworkContrast {
    pub fn new(paint: &Palette, pixels_per_point: f32, enabled: bool) -> Option<Self> {
        (enabled && paint.mode == ThemeMode::Dark).then(|| {
            let mix = |a: u8, b: u8| (a as f32 * 0.84 + b as f32 * 0.16).round() as u8;
            let (a, b) = (paint.border_strong, paint.ink);
            let ink = Rgba8::from_rgb(mix(a.r, b.r), mix(a.g, b.g), mix(a.b, b.b));
            Self {
                canvas: paint.canvas,
                edge: Stroke {
                    contrast_rim: true,
                    ..Stroke::new(pixels_per_point.recip(), ink)
                },
            }
        })
    }
    pub fn low_contrast(self, color: Rgba8) -> bool {
        crate::theme::resolve::contrast(color, self.canvas) < 3.
    }
}
