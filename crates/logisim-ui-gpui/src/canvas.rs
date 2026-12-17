//! A reusable scene sink per canvas. The editor owns culling, document order,
//! colors, previews and hit testing. Only this layer knows about device pixels.
use crate::{
    paint::{self, Target},
    raster::{Bitmap, RasterCache},
    text::TextSystem,
};
use gpui::{Bounds, ContentMask, PathBuilder, Pixels, Window, point, px, rgba, size};
use logisim_editor::{
    Editor, PointF, RectF, Rgba8, Settings, Vec2F,
    appearance::AppearanceEditor,
    drawing::{self, CanvasCursor, CircuitCache, Painter, Viewport},
    editor::ProjectObserver,
    input::CanvasInput,
    scene::{CanvasSink, DrawOp, Stroke, TextMetrics, TextOp},
};
use std::cell::{Cell, RefCell};
use tiny_skia::{Path, PathSegment};

pub struct GpuiCanvasSink {
    scale: Cell<f32>,
    text: RefCell<TextSystem>,
    rasters: RefCell<RasterCache>,
    ops: RefCell<Vec<DrawOp>>,
    cache: RefCell<CircuitCache>,
}

impl GpuiCanvasSink {
    pub fn new(scale: f32) -> Self {
        assert!(scale > 0. && scale.is_finite());
        Self {
            scale: Cell::new(scale),
            text: RefCell::default(),
            rasters: RefCell::default(),
            ops: RefCell::default(),
            cache: RefCell::default(),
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
        input.and_then(|i| drawing::overlays(&p, editor, i))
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

    /// Call in the paint phase with the display list from prepaint.
    pub fn paint(&self, window: &mut Window, rect: RectF, scene: &[DrawOp]) -> Result<(), String> {
        let mut out = Live {
            window,
            mask: None,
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

struct Live<'a> {
    window: &'a mut Window,
    mask: Option<ContentMask<Pixels>>,
    error: Option<String>,
}

impl Target for Live<'_> {
    fn clip(&mut self, r: RectF) {
        self.mask = Some(ContentMask { bounds: bounds(r) })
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
