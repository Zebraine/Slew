//! Live GPUI adapter. Interleave retained component stamps with the
//! shared scene replay in display-list order.
use crate::gpu::{self, ImageDrops, Texture, bitmap_texture};
use gpui::{Bounds, ContentMask, PathBuilder, Pixels, Window, point, px, rgba, size};
use slew_editor::{
    Editor, PointF, RectF, ResolvedTheme, Rgba8, Settings, Vec2F,
    appearance::AppearanceEditor,
    drawing::{CanvasCursor, Painter, Viewport},
    editor::ProjectObserver,
    input::CanvasInput,
    scene::{CanvasSink, DrawOp, GridDots, Stroke, TextMetrics, TextOp},
};
use slew_render::{
    SceneSink,
    paint::{self, Target},
    raster::Bitmap,
    text::{Fonts, RasterMode},
    tile::{self, Bodies, GridCache, Sprites, Wires},
};
use std::{cell::RefCell, rc::Rc};
use tiny_skia::{Path, PathSegment};

pub struct GpuiCanvasSink {
    pub(crate) scene: SceneSink,
    grid: RefCell<GridCache>,
    sprites: RefCell<Sprites>,
    retained: RefCell<Bodies<Texture>>,
    wires: RefCell<Wires<Texture>>,
    drops: ImageDrops,
}

impl GpuiCanvasSink {
    pub fn new(scale: f32) -> Self {
        Self::with_fonts(scale, Fonts::default())
    }

    pub(crate) fn with_fonts(scale: f32, fonts: Fonts) -> Self {
        Self {
            scene: SceneSink::with_fonts(scale, fonts),
            grid: RefCell::default(),
            sprites: RefCell::default(),
            retained: RefCell::default(),
            wires: RefCell::default(),
            drops: ImageDrops::default(),
        }
    }

    pub(crate) fn enable_retention(&self, yes: bool) {
        self.retained.borrow_mut().enable_retention(yes);
    }

    fn prepare_bodies(
        &self,
        editor: &Editor<impl ProjectObserver>,
        settings: &Settings,
        viewport: Viewport,
    ) {
        self.retained.borrow_mut().prepare_bodies(
            &self.scene,
            &mut self.wires.borrow_mut(),
            editor,
            settings,
            viewport,
        );
    }

    fn reset_layers(&self) {
        self.retained.take();
        self.wires.take();
    }

    pub(crate) fn flush_images(&self, window: &mut Window) {
        self.drops.flush(window);
    }

    pub(crate) fn clear_circuit_caches(&self, window: &mut Window) -> usize {
        self.reset_layers();
        self.scene.clear_circuit_caches();
        self.drops.flush(window)
    }

    pub(crate) fn clear_project_caches(&self, window: &mut Window) -> usize {
        self.reset_layers();
        self.scene.clear_project_caches();
        self.grid.take();
        self.sprites.take();
        self.drops.flush(window)
    }

    pub fn scale(&self) -> f32 {
        self.scene.scale()
    }

    pub fn set_scale(&self, scale: f32) {
        self.scene.set_scale(scale)
    }

    pub(crate) fn recycle(&self, ops: Vec<DrawOp>) {
        self.scene.recycle(ops)
    }

    pub(crate) fn moving(&self, yes: bool) {
        self.sprites.borrow_mut().moving = yes;
        self.grid.borrow_mut().motion(yes);
    }

    pub fn take(&self) -> Vec<DrawOp> {
        self.scene.take()
    }

    pub(crate) fn theme(&self, settings: &Settings) -> ResolvedTheme {
        self.scene.theme(settings)
    }

    pub fn painter(&self, rect: RectF, settings: &Settings) -> Painter<'_> {
        Painter::new(self, rect, self.scale(), self.theme(settings))
    }

    /// Append the complete circuit. Omitting input suppresses editing overlays.
    pub fn circuit(
        &self,
        editor: &Editor<impl ProjectObserver>,
        settings: &Settings,
        viewport: Viewport,
        input: Option<&CanvasInput>,
    ) -> Option<CanvasCursor> {
        self.prepare_bodies(editor, settings, viewport);
        self.scene
            .circuit_into(self, editor, settings, viewport, input)
    }

    pub fn appearance(
        &self,
        editor: &Editor<impl ProjectObserver>,
        appearance: &AppearanceEditor,
        settings: &Settings,
        input: &CanvasInput,
    ) {
        self.scene.appearance(editor, appearance, settings, input)
    }

    /// Call in the paint phase with the prepared display list.
    pub fn paint(&self, window: &mut Window, rect: RectF, scene: &[DrawOp]) -> Result<(), String> {
        let result = self.paint_scene(window, rect, scene);
        self.wires.borrow_mut().finish();
        // This includes evictions during prepaint and failed or transient draws.
        self.drops.flush(window);
        result
    }

    fn paint_scene(
        &self,
        window: &mut Window,
        rect: RectF,
        scene: &[DrawOp],
    ) -> Result<(), String> {
        let mut first = 0;
        let mut bodies = self.retained.borrow_mut();
        let mut wires = self.wires.borrow_mut();
        let mut out = Live {
            wires: bodies.low_zoom().then_some(&mut wires),
            window,
            drops: &self.drops,
            mask: None,
            grid: &mut self.grid.borrow_mut(),
            sprites: &mut self.sprites.borrow_mut(),
            error: None,
        };
        for stamp in bodies.order.drain(..) {
            let ops = &scene[first..stamp.index];
            if !ops.is_empty() {
                self.scene.replay(&mut out, ops, rect, self.scale())?;
            }
            first = stamp.index;
            let r = bounds(stamp.rect);
            if let Err(e) =
                out.window
                    .paint_image(r, r, Default::default(), stamp.texture, 0, false)
            {
                out.error = Some(e.to_string());
            }
        }
        self.scene
            .replay(&mut out, &scene[first..], rect, self.scale())?;
        out.error.map_or(Ok(()), Err)
    }
}

impl CanvasSink for GpuiCanvasSink {
    fn compact(&self) -> bool {
        self.retained.borrow().low_zoom()
    }
    fn begin_geometry(&self, generation: u64) {
        self.retained
            .borrow_mut()
            .geometry(&mut self.wires.borrow_mut(), generation)
    }
    fn reuse_body(&self, id: slew_core::Id, position: PointF) -> Option<RectF> {
        self.retained
            .borrow_mut()
            .try_body(&self.scene, id, position)
    }
    fn finish_body(&self, id: slew_core::Id, position: PointF) {
        self.retained
            .borrow_mut()
            .record_body(&self.scene, id, position, |map| {
                gpu::from_pixmap(map, &self.drops)
            })
    }
    fn emit(&self, op: DrawOp) {
        self.scene.emit(op)
    }
    fn measure(&self, op: &TextOp) -> TextMetrics {
        self.scene.measure(op)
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
    drops: &'a ImageDrops,
    wires: Option<&'a mut Wires<Texture>>,
    mask: Option<ContentMask<Pixels>>,
    grid: &'a mut GridCache,
    sprites: &'a mut Sprites,
    error: Option<String>,
}

impl Target for Live<'_> {
    const TEXT_MODE: RasterMode = RasterMode::Live;

    fn compact(&self) -> bool {
        self.wires.is_some()
    }

    fn clip(&mut self, r: RectF) {
        self.mask = Some(ContentMask { bounds: bounds(r) })
    }

    fn lines(&mut self, ops: &[DrawOp], clip: RectF) -> usize {
        if ops.len() <= 32 {
            return 0;
        }
        let count = ops
            .iter()
            .take_while(|op| tile::segment(op).is_some())
            .count();
        if count <= 32 {
            if count > 0 {
                wire_run(self.window, clip, &ops[..count], false);
            }
            return count;
        }
        let run = &ops[..count];
        if let Some(wires) = &mut self.wires
            && let Some((dest, texture)) = wires.layer(
                run,
                clip,
                self.window.scale_factor(),
                self.sprites.moving,
                |pixels, width, height| gpu::from_rgba_pixels(pixels, width, height, self.drops),
            )
        {
            let r = bounds(dest);
            if let Err(e) = self.window.with_content_mask(self.mask, |w| {
                w.paint_image(r, r, Default::default(), texture.image.clone(), 0, false)
            }) {
                self.error = Some(e.to_string());
            }
        } else {
            self.window
                .paint_layer(|w| wire_run(w, clip, run, self.sprites.moving));
        }
        count
    }

    fn grid(&mut self, dots: GridDots) -> bool {
        if let Err(e) = self.window.with_content_mask(self.mask, |w| {
            w.paint_layer(|w| {
                let scale = w.scale_factor();
                self.grid.paint(dots, scale, |row| {
                    let (width, height) = row.bitmap.rgba.dimensions();
                    let rect = RectF::from_min_size(
                        row.origin,
                        Vec2F::new(width as f32, height as f32) / scale,
                    );
                    w.paint_image(
                        bounds(row.visible),
                        bounds(rect),
                        Default::default(),
                        bitmap_texture(&row.bitmap, self.drops),
                        0,
                        false,
                    )
                    .map_err(|e| e.to_string())
                })
            })
        }) {
            self.error = Some(e);
        }
        true
    }

    fn circle(&mut self, center: PointF, radius: f32, fill: Rgba8, stroke: Stroke) -> bool {
        if let Some((origin, b)) =
            self.sprites
                .circle(center, radius, fill, stroke, self.window.scale_factor())
        {
            self.bitmap(origin, &b);
            return true;
        }
        false
    }

    fn solid(&mut self, r: RectF, fill: Rgba8, stroke: Stroke, offset: f32) -> bool {
        if !r.is_finite() || r.width() <= 0. || r.height() <= 0. {
            return false;
        }
        self.window.with_content_mask(self.mask, |w| {
            // Compact contacts are already aligned. Avoid re-splitting
            // them at floating-point noise from a fractional scale.
            if self.wires.is_some()
                && stroke.width == 0.
                && [r.left(), r.right(), r.top(), r.bottom()]
                    .into_iter()
                    .all(|x| {
                        let p = x * w.scale_factor();
                        (p - p.round()).abs() < 0.001
                    })
            {
                w.paint_quad(gpui::fill(bounds(r), crate::widgets::color(fill)));
                return;
            }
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

    fn bitmap(&mut self, origin: PointF, bitmap: &Rc<Bitmap>) {
        let scale = self.window.scale_factor();
        let snap = |v: f32| (v * scale).round() / scale;
        let (w, h) = bitmap.rgba.dimensions();
        self.bitmap_scaled(
            RectF::from_min_size(
                PointF::new(snap(origin.x), snap(origin.y)),
                Vec2F::new(w as f32, h as f32) / scale,
            ),
            bitmap,
        );
    }

    fn bitmap_scaled(&mut self, dest: RectF, bitmap: &Rc<Bitmap>) {
        let r = bounds(dest);
        if let Err(e) = self.window.with_content_mask(self.mask, |win| {
            win.paint_image(
                r,
                r,
                Default::default(),
                bitmap_texture(bitmap, self.drops),
                0,
                false,
            )
        }) {
            self.error = Some(e.to_string());
        }
    }
}

// Contiguous undashed segments only. During motion round the shared
// butt end to the nearest pixel while keeping full transverse coverage.
// A settled frame restores both fractional endpoints.
fn wire_run(w: &mut Window, clip: RectF, ops: &[DrawOp], moving: bool) {
    let scale = w.scale_factor();
    let snap = |v: f32| (v * scale).round() / scale;
    // Clip to the enclosing pixels, leaving final mask rounding to GPUI.
    let outer = RectF::from_min_max(
        PointF::new(
            (clip.left() * scale).floor() / scale,
            (clip.top() * scale).floor() / scale,
        ),
        PointF::new(
            (clip.right() * scale).ceil() / scale,
            (clip.bottom() * scale).ceil() / scale,
        ),
    );
    w.with_content_mask(
        Some(ContentMask {
            bounds: bounds(clip),
        }),
        |w| {
            for op in ops {
                let DrawOp::Line { points, stroke } = op else {
                    unreachable!()
                };
                let mut r = paint::segment(*points, *stroke).unwrap();
                if moving {
                    if points[0].x == points[1].x && r.height() * scale >= 1. {
                        r.min.y = snap(r.min.y);
                        r.max.y = snap(r.max.y);
                    } else if points[0].y == points[1].y && r.width() * scale >= 1. {
                        r.min.x = snap(r.min.x);
                        r.max.x = snap(r.max.x);
                    }
                }
                let r = r.intersect(outer);
                if r.width() <= 0. || r.height() <= 0. {
                    continue;
                }
                coverage(r, scale, 0., |rect, alpha| {
                    let color = stroke.color.opacity(alpha);
                    if color.a == 0 {
                        return;
                    }
                    w.paint_quad(gpui::fill(bounds(rect), crate::widgets::color(color)))
                });
            }
        },
    );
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
        // Symmetric sub-two-pixel strokes over an integer centre have
        // equal coverage on both sides. One uniform span is sufficient.
        let count = if border == 0. && b.ceil() - a.floor() == 2. && b - b.floor() == a.ceil() - a {
            edges[1] = b.ceil();
            2
        } else if border > 0. && c < d {
            edges[4..].copy_from_slice(&[c.floor(), c.ceil(), d.floor(), d.ceil()]);
            edges.sort_unstable_by(f32::total_cmp);
            8
        } else {
            if edges[1] > edges[2] {
                edges.swap(1, 2);
            }
            4
        };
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
