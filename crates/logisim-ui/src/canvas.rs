//! A reusable scene sink per canvas. The editor owns culling, document order,
//! colors, previews and hit testing. Only this layer knows about device pixels.
use crate::{
    paint::{self, Target},
    raster::{Bitmap, RasterCache},
    text::{Fonts, TextSystem},
};
use gpui::{Bounds, ContentMask, PathBuilder, Pixels, Window, point, px, rgba, size};
use logisim_editor::{
    Editor, PointF, RectF, Rgba8, Settings, Vec2F,
    appearance::AppearanceEditor,
    drawing::{self, CanvasCursor, CircuitCache, Painter, Viewport},
    editor::{HoverIndex, ProjectObserver},
    input::CanvasInput,
    scene::{CanvasSink, DrawOp, GridDots, Stroke, TextMetrics, TextOp},
};
use std::cell::{Cell, RefCell};
use tiny_skia::{Path, PathSegment};

pub struct GpuiCanvasSink {
    scale: Cell<f32>,
    text: RefCell<TextSystem>,
    rasters: RefCell<RasterCache>,
    ops: RefCell<Vec<DrawOp>>,
    cache: RefCell<CircuitCache>,
    grid: RefCell<Option<GridCache>>,
    pub(crate) hover: RefCell<HoverIndex>,
}

impl GpuiCanvasSink {
    pub fn new(scale: f32) -> Self {
        Self::with_fonts(scale, Fonts::default())
    }

    pub(crate) fn with_fonts(scale: f32, fonts: Fonts) -> Self {
        assert!(scale > 0. && scale.is_finite());
        Self {
            scale: Cell::new(scale),
            text: RefCell::new(TextSystem::new(fonts)),
            rasters: RefCell::default(),
            ops: RefCell::default(),
            cache: RefCell::default(),
            grid: RefCell::default(),
            hover: RefCell::default(),
        }
    }

    pub fn scale(&self) -> f32 {
        self.scale.get()
    }

    pub fn set_scale(&self, scale: f32) {
        assert!(scale > 0. && scale.is_finite());
        self.scale.set(scale);
    }

    pub fn take(&self) -> Vec<DrawOp> {
        self.ops.take()
    }

    pub fn painter(&self, rect: RectF, settings: &Settings) -> Painter<'_> {
        Painter::new(
            self,
            rect,
            self.scale(),
            settings.theme,
            settings.accent,
            settings.signal_palette,
        )
    }

    /// Append the complete circuit. Omitting input suppresses editing overlays.
    pub fn circuit(
        &self,
        editor: &Editor<impl ProjectObserver>,
        settings: &Settings,
        viewport: Viewport,
        input: Option<&CanvasInput>,
    ) -> Option<CanvasCursor> {
        let p = self.painter(viewport.rect, settings);
        drawing::background(
            &p,
            &viewport,
            settings.show_grid,
            settings.show_origin_marker,
        );
        drawing::circuit(
            &p,
            &viewport,
            &editor.session.circuit,
            &editor.session.selection,
            &editor.simulation.view,
            &mut self.cache.borrow_mut(),
            editor.display,
        );
        input.and_then(|i| {
            if i.down || i.dragging {
                // In-progress geometry has not been published to the document.
                drawing::overlays(&p, editor, i)
            } else {
                drawing::overlays_indexed(&p, editor, i, &mut self.hover.borrow_mut())
            }
        })
    }

    pub fn appearance(
        &self,
        editor: &Editor<impl ProjectObserver>,
        appearance: &AppearanceEditor,
        settings: &Settings,
        input: &CanvasInput,
    ) {
        let viewport = Viewport {
            rect: input.rect,
            camera: input.camera,
        };
        let p = self.painter(viewport.rect, settings);
        drawing::background(
            &p,
            &viewport,
            settings.show_grid,
            settings.show_origin_marker,
        );
        let world = input
            .pointer
            .filter(|_| input.hovered && !input.blocked)
            .map(|p| input.world(p));
        drawing::appearance(
            &p,
            &viewport,
            editor,
            appearance,
            &appearance.preview(editor),
            world,
        );
    }

    pub(crate) fn replay(
        &self,
        out: &mut impl Target,
        scene: &[DrawOp],
        rect: RectF,
    ) -> Result<(), &'static str> {
        paint::replay(
            out,
            scene,
            rect,
            self.scale(),
            &mut self.text.borrow_mut(),
            &mut self.rasters.borrow_mut(),
        )
    }

    /// Call in the paint phase with the prepared display list.
    pub fn paint(&self, window: &mut Window, rect: RectF, scene: &[DrawOp]) -> Result<(), String> {
        let mut out = Live {
            window,
            mask: None,
            grid: &mut self.grid.borrow_mut(),
            error: None,
        };
        self.replay(&mut out, scene, rect)?;
        out.error.map_or(Ok(()), Err)
    }
}

impl CanvasSink for GpuiCanvasSink {
    fn emit(&self, op: DrawOp) {
        self.ops.borrow_mut().push(op)
    }
    fn measure(&self, op: &TextOp) -> TextMetrics {
        self.text.borrow_mut().label(op, self.scale()).map_or(
            TextMetrics {
                size: Vec2F::ZERO,
                ink: RectF::EMPTY,
            },
            |ink| ink.metrics(op, self.scale()),
        )
    }
}

fn bounds(r: RectF) -> Bounds<Pixels> {
    Bounds::new(
        point(px(r.left()), px(r.top())),
        size(px(r.width()), px(r.height())),
    )
}

struct GridCache {
    dots: GridDots,
    scale: f32,
    quads: Vec<gpui::PaintQuad>,
}

struct Live<'a> {
    window: &'a mut Window,
    mask: Option<ContentMask<Pixels>>,
    grid: &'a mut Option<GridCache>,
    error: Option<String>,
}

impl Target for Live<'_> {
    fn clip(&mut self, r: RectF) {
        self.mask = Some(ContentMask { bounds: bounds(r) })
    }

    fn grid(&mut self, dots: GridDots) -> bool {
        let scale = self.window.scale_factor();
        let cache = &mut self.grid;
        self.window.with_content_mask(self.mask, |w| {
            if let Some(old) = cache
                && old.dots == dots
                && old.scale == scale
            {
                for q in &old.quads {
                    w.paint_quad(q.clone());
                }
                return;
            }
            // Retain at most one viewport, even while zooming and panning.
            const MAX_QUADS: usize = 8 * 1024 * 1024 / size_of::<gpui::PaintQuad>();
            let mut quads = Vec::new();
            for p in dots.centers() {
                let r = RectF::from_center_size(p, Vec2F::splat(1.));
                coverage(r, scale, 0., |r, alpha| {
                    let q = gpui::fill(bounds(r), crate::widgets::color(dots.color.opacity(alpha)));
                    if quads.len() < MAX_QUADS {
                        quads.push(q.clone());
                    }
                    w.paint_quad(q);
                });
            }
            **cache = (quads.len() < MAX_QUADS).then_some(GridCache { dots, scale, quads });
        });
        true
    }

    fn solid(&mut self, r: RectF, fill: Rgba8, stroke: Stroke, offset: f32) -> bool {
        if !r.is_finite() || r.width() <= 0. || r.height() <= 0. {
            return false;
        }
        self.window.with_content_mask(self.mask, |w| {
            let mut paint = |r, color: Rgba8, border| {
                coverage(r, w.scale_factor(), border, |rect, alpha| {
                    w.paint_quad(gpui::fill(
                        bounds(rect),
                        crate::widgets::color(color.opacity(alpha)),
                    ));
                });
            };
            if fill.a > 0 {
                paint(r, fill, 0.);
            }
            if stroke.width > 0. && stroke.color.a > 0 {
                paint(
                    r.expand(offset + stroke.width * 0.5),
                    stroke.color,
                    stroke.width,
                );
            }
        });
        true
    }

    fn path(&mut self, path: &Path, color: Rgba8, stroke: Option<Stroke>) {
        let mut b = stroke.map_or_else(PathBuilder::fill, |s| PathBuilder::stroke(px(s.width)));
        if let Some(pattern) = stroke.and_then(|s| s.dash) {
            b = b.dash_array(&paint::dash(pattern).into_iter().map(px).collect::<Vec<_>>());
        }
        let pt = |p: tiny_skia::Point| point(px(p.x), px(p.y));
        for segment in path.segments() {
            match segment {
                PathSegment::MoveTo(p) => b.move_to(pt(p)),
                PathSegment::LineTo(p) => b.line_to(pt(p)),
                PathSegment::QuadTo(a, p) => b.curve_to(pt(p), pt(a)),
                PathSegment::CubicTo(a, c, p) => b.cubic_bezier_to(pt(p), pt(a), pt(c)),
                PathSegment::Close => b.close(),
            }
        }
        let ink = rgba(u32::from_be_bytes([color.r, color.g, color.b, color.a]));
        match b.build() {
            Ok(path) => self
                .window
                .with_content_mask(self.mask, |w| w.paint_path(path, ink)),
            Err(e) => self.error = Some(e.to_string()),
        }
    }

    fn bitmap(&mut self, origin: PointF, bitmap: &Bitmap) {
        let scale = self.window.scale_factor();
        let snap = |v: f32| (v * scale).round() / scale;
        let (w, h) = bitmap.rgba.dimensions();
        let r = bounds(RectF::from_min_size(
            PointF::new(snap(origin.x), snap(origin.y)),
            Vec2F::new(w as f32, h as f32) / scale,
        ));
        if let Err(e) = self.window.with_content_mask(self.mask, |win| {
            win.paint_image(r, r, Default::default(), bitmap.texture(), 0, false)
        }) {
            self.error = Some(e.to_string());
        }
    }
}

// GPUI snaps both edges independently. Split off partial physical pixels
// before submission so narrow wires keep their width at fractional scales.
fn coverage(r: RectF, scale: f32, border: f32, mut emit: impl FnMut(RectF, f32)) {
    // Split each axis at the pixels containing the outer and inner
    // edges. Subtract the hole before blending, including at corners.
    fn spans(a: f32, b: f32, border: f32) -> impl Iterator<Item = (f32, f32, f32, f32)> {
        let c = a + border;
        let d = b - border;
        let mut edges = [a.floor(), a.ceil(), b.floor(), b.ceil(), 0., 0., 0., 0.];
        // A one-pixel dot centered on an integer coordinate covers two
        // equal halves. Submit one uniform span instead of two neighbors.
        let count = if border == 0. && b - a == 1. && a.fract().abs() == 0.5 {
            edges[1] = b.ceil();
            2
        } else if border > 0. && c < d {
            edges[4..].copy_from_slice(&[c.floor(), c.ceil(), d.floor(), d.ceil()]);
            8
        } else {
            4
        };
        edges[..count].sort_unstable_by(f32::total_cmp);
        (1..count).filter_map(move |i| {
            let (lo, hi) = (edges[i - 1], edges[i]);
            if lo >= hi {
                return None;
            }
            let amount = |a: f32, b: f32| (b.min(hi) - a.max(lo)).max(0.) / (hi - lo);
            Some((
                lo,
                hi,
                amount(a, b),
                if border > 0. { amount(c, d) } else { 0. },
            ))
        })
    }
    let border = border * scale;
    for (x0, x1, ax, hx) in spans(r.left() * scale, r.right() * scale, border) {
        for (y0, y1, ay, hy) in spans(r.top() * scale, r.bottom() * scale, border) {
            let alpha = ax * ay - hx * hy;
            if alpha > 0. {
                emit(
                    RectF::from_min_max(
                        PointF::new(x0 / scale, y0 / scale),
                        PointF::new(x1 / scale, y1 / scale),
                    ),
                    alpha,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests;
