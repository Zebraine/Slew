//! Ordered, device-independent batches for an instanced canvas renderer.
//! Only the two instance types are buffer records. Draw commands, clips and
//! texture owners stay on the host. All colors are straight sRGB.

use crate::{SceneSink, cpu, paint::Target, raster::Bitmap, text::RasterMode, tile::Stamp};
use slew_editor::{
    PointF, RectF, Rgba8, Vec2F,
    scene::{DrawOp, GridDots, Placement, Stroke},
};
use std::{collections::HashMap, ops::Range, rc::Rc};
use tiny_skia::Path;

mod atlas;
mod paths;
mod replay;

pub use atlas::{
    ATLAS_MAX_SIDE, AtlasRect, DEFAULT_ATLAS_SIDE, MAX_ATLAS_PAGES, Shelf, atlas_eligible,
    exact_sampling, premultiplied_pixels,
};
pub use replay::{
    CANVAS_WGSL, FrameStats, PreparedDraw, RenderTarget, TextureCacheStats, plan_frame,
    scissor_in_target,
};

use paths::PathCache;

#[cfg(test)]
mod tests;

/// A self-contained replay. Texture handles remain valid after cache eviction.
#[derive(Debug, Default)]
pub struct GpuFrame {
    /// Original logical scene coordinates, including a possibly negative origin.
    pub viewport: RectF,
    pub width: u32,
    pub height: u32,
    /// Device pixels per logical point.
    pub scale: f32,
    /// Intersected logical clips in scene coordinates. Subtract viewport.min
    /// before scaling a clip to a device scissor.
    pub clips: Vec<RectF>,
    pub shapes: Vec<ShapeInstance>,
    pub grids: Vec<GridInstance>,
    pub textures: Vec<TexturedQuad>,
    pub draws: Vec<DrawBatch>,
}

/// Replay in order. A clip remains active until the next clip command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DrawBatch {
    Clip(u32),
    Grid(u32),
    Shapes(Range<u32>),
    Texture(u32),
}

#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShapeKind {
    Rect = 0,
    Circle = 1,
    Segment = 2,
}

/// Four 16-byte rows, with lengths in logical points. Paint fill first,
/// then composite the stroke over it. Colors have normalized RGBA channels.
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShapeInstance {
    /// Byte 0. Viewport-relative [left, top, right, bottom] including the
    /// stroke, or [ax, ay, bx, by] for a butt-capped segment.
    pub bounds: [f32; 4],
    /// Byte 16.
    pub fill: [f32; 4],
    /// Byte 32.
    pub stroke_color: [f32; 4],
    /// Byte 48. Fill corner radius or circle radius. Zero for segments.
    pub radius: f32,
    /// Byte 52.
    pub stroke_width: f32,
    /// Byte 56. Rect stroke center relative to the fill edge, positive
    /// outwards. Inset bounds by width / 2 + offset to get fill bounds.
    pub stroke_offset: f32,
    /// Byte 60. A [`ShapeKind`] discriminant.
    pub kind: u32,
}

/// Three 16-byte rows. Positions are viewport-relative logical points.
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GridInstance {
    /// Byte 0. Active clip [left, top, right, bottom].
    pub bounds: [f32; 4],
    /// Byte 16. First dot center, before clipping.
    pub origin: [f32; 2],
    /// Byte 24. Center-to-center distance along both axes.
    pub spacing: f32,
    /// Byte 28. Side length of a square dot.
    pub dot_size: f32,
    /// Byte 32. Straight normalized RGBA.
    pub color: [f32; 4],
}

#[derive(Debug)]
pub struct TexturedQuad {
    /// Viewport-relative logical [left, top, right, bottom].
    pub dest: [f32; 4],
    /// Normalized [u0, v0, u1, v1].
    pub uv: [f32; 4],
    pub bitmap: Rc<Bitmap>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PathCacheStats {
    pub entries: usize,
    /// Retained keys, straight RGBA pixels and allowance for lazy uploads.
    pub bytes: usize,
    pub hits: u64,
    pub misses: u64,
}

/// Record a scene on its owner's thread. Retain one batcher per canvas to
/// reuse path rasters and scratch space across frames.
#[derive(Default)]
pub struct GpuBatcher {
    paths: PathCache,
    contacts: crate::raster::Cache<Rgba8, Bitmap, 64>,
    clip_ids: HashMap<[u32; 4], u32>,
}

impl GpuBatcher {
    pub fn new() -> Self {
        Self::default()
    }

    /// Reset path statistics and release cached paths and recording scratch.
    /// The calling canvas owns its separate SceneSink text and image caches.
    pub fn clear_caches(&mut self) {
        *self = Self::new();
    }

    pub fn clear_circuit_caches(&mut self) {
        self.clear_caches();
    }

    pub fn stats(&self) -> PathCacheStats {
        self.paths.stats()
    }

    pub fn record(
        &mut self,
        sink: &SceneSink,
        viewport: RectF,
        scene: &[DrawOp],
        text_mode: RasterMode,
    ) -> Result<GpuFrame, String> {
        self.record_sized(
            sink,
            viewport,
            scene,
            cpu::dimensions(viewport, sink.scale()),
            sink.scale(),
            text_mode,
        )
    }

    /// Keep the caller's exact pixel size at fractional scales. Use Exact for
    /// one texel per output pixel and Live for scalable document text tiles.
    pub fn record_sized(
        &mut self,
        sink: &SceneSink,
        viewport: RectF,
        scene: &[DrawOp],
        (width, height): (u32, u32),
        scale: f32,
        text_mode: RasterMode,
    ) -> Result<GpuFrame, String> {
        let mut frame = GpuFrame {
            viewport,
            width,
            height,
            scale,
            ..Default::default()
        };
        self.replay(sink, scene, text_mode, &[], false, &mut frame)?;
        Ok(frame)
    }

    /// Replay a live canvas into reusable storage. Body stamps sit between
    /// balanced runs of operations, in the order emitted by the editor.
    /// Pass no stamps and disable compaction for full-detail previews.
    pub fn record_live_into(
        &mut self,
        sink: &SceneSink,
        viewport: RectF,
        scene: &[DrawOp],
        stamps: &[Stamp<Rc<Bitmap>>],
        compact: bool,
        frame: &mut GpuFrame,
    ) -> Result<(), String> {
        frame.viewport = viewport;
        frame.scale = sink.scale();
        (frame.width, frame.height) = cpu::dimensions(viewport, frame.scale);
        frame.clips.clear();
        frame.shapes.clear();
        frame.grids.clear();
        frame.textures.clear();
        frame.draws.clear();
        self.replay(sink, scene, RasterMode::Live, stamps, compact, frame)
    }

    fn replay(
        &mut self,
        sink: &SceneSink,
        scene: &[DrawOp],
        text_mode: RasterMode,
        stamps: &[Stamp<Rc<Bitmap>>],
        compact: bool,
        frame: &mut GpuFrame,
    ) -> Result<(), String> {
        let GpuFrame {
            viewport,
            width,
            height,
            scale,
            ..
        } = *frame;
        if !viewport.is_finite()
            || !viewport.size().is_finite()
            || viewport.width() <= 0.
            || viewport.height() <= 0.
            || !scale.is_finite()
            || scale <= 0.
            || !cpu::supported(width, height)
        {
            return Err("Invalid or oversized export viewport".into());
        }
        self.clip_ids.clear();
        let mut recorder = Recorder {
            batcher: self,
            frame,
            text_mode,
            compact,
            active: None,
            error: None,
        };
        let mut first = 0;
        for stamp in stamps {
            let ops = scene
                .get(first..stamp.index)
                .ok_or("Invalid body stamp index")?;
            if !ops.is_empty() || recorder.active.is_none() {
                sink.replay(&mut recorder, ops, viewport, scale)?;
            }
            recorder.bitmap_scaled(stamp.rect, &stamp.texture);
            first = stamp.index;
        }
        sink.replay(&mut recorder, &scene[first..], viewport, scale)?;
        if let Some(error) = recorder.error {
            return Err(error.into());
        }
        Ok(())
    }
}

struct Recorder<'a> {
    batcher: &'a mut GpuBatcher,
    frame: &'a mut GpuFrame,
    text_mode: RasterMode,
    compact: bool,
    active: Option<u32>,
    error: Option<&'static str>,
}

fn rgba(c: Rgba8) -> [f32; 4] {
    [c.r, c.g, c.b, c.a].map(|x| f32::from(x) / 255.)
}

fn bounds(a: Vec2F, b: Vec2F) -> [f32; 4] {
    [a.x, a.y, b.x, b.y]
}

impl Recorder<'_> {
    fn clip_rect(&self) -> RectF {
        self.frame.clips[self.active.unwrap() as usize]
    }

    fn relative(&self, rect: RectF) -> [f32; 4] {
        let origin = self.frame.viewport.min;
        bounds(rect.min - origin, rect.max - origin)
    }

    fn shape(&mut self, shape: ShapeInstance) {
        let frame = &mut self.frame;
        let start = frame.shapes.len() as u32;
        frame.shapes.push(shape);
        if let Some(DrawBatch::Shapes(range)) = frame.draws.last_mut() {
            range.end = start + 1;
        } else {
            frame.draws.push(DrawBatch::Shapes(start..start + 1));
        }
    }

    fn texture(&mut self, dest: [f32; 4], bitmap: Rc<Bitmap>) {
        let frame = &mut self.frame;
        frame
            .draws
            .push(DrawBatch::Texture(frame.textures.len() as u32));
        frame.textures.push(TexturedQuad {
            dest,
            uv: [0., 0., 1., 1.],
            bitmap,
        });
    }
}

impl Target for Recorder<'_> {
    fn compact(&self) -> bool {
        self.compact
    }

    fn text_mode(&self) -> RasterMode {
        self.text_mode
    }

    fn clip(&mut self, rect: RectF) {
        // Replay skips all paint inside empty clips. Leave the previous
        // scissor in place so the resumed shape run can still coalesce.
        if rect.width() <= 0. || rect.height() <= 0. {
            return;
        }
        let key = [rect.left(), rect.top(), rect.right(), rect.bottom()]
            .map(|v| if v == 0. { 0 } else { v.to_bits() });
        let id = *self.batcher.clip_ids.entry(key).or_insert_with(|| {
            self.frame.clips.push(rect);
            self.frame.clips.len() as u32 - 1
        });
        if self.active != Some(id) {
            self.active = Some(id);
            self.frame.draws.push(DrawBatch::Clip(id));
        }
    }

    fn rectangle(
        &mut self,
        rect: RectF,
        radius: f32,
        fill: Rgba8,
        stroke: Stroke,
        offset: f32,
    ) -> bool {
        let side = rect.width().min(rect.height());
        if !rect.is_finite()
            || side <= 0.
            || !radius.is_finite()
            || !stroke.width.is_finite()
            || stroke.width < 0.
            || side <= -2. * offset
            || (radius > 0. && radius + offset <= 0.)
        {
            return false;
        }
        // Compact ports are opaque, pixel-aligned squares between body
        // stamps. A padded solid texel lets consecutive ports and bodies
        // share an atlas draw without moving any ink past a live operation.
        if self.compact
            && radius == 0.
            && stroke.width == 0.
            && fill.a == 255
            && rect.width().max(rect.height()) <= 8.
        {
            let dest = self.relative(rect);
            let scale = self.frame.scale;
            if dest.iter().all(|v| (v * scale).fract() == 0.) {
                let contacts = &mut self.batcher.contacts;
                let bitmap = contacts.get(&fill).unwrap_or_else(|| {
                    let pixel = image::Rgba([fill.r, fill.g, fill.b, fill.a]);
                    let bitmap = Bitmap::new(image::RgbaImage::from_pixel(1, 1, pixel));
                    let cost = bitmap.cost();
                    contacts.insert(fill, bitmap, cost)
                });
                self.texture(dest, bitmap);
                return true;
            }
        }
        let origin = self.frame.viewport.min;
        let outset = Vec2F::splat(offset + stroke.width * 0.5);
        self.shape(ShapeInstance {
            bounds: bounds(rect.min - origin - outset, rect.max - origin + outset),
            fill: rgba(fill),
            stroke_color: rgba(stroke.color),
            radius: radius.clamp(0., side * 0.5),
            stroke_width: stroke.width,
            stroke_offset: offset,
            kind: ShapeKind::Rect as u32,
        });
        true
    }

    fn circle(&mut self, center: PointF, radius: f32, fill: Rgba8, stroke: Stroke) -> bool {
        if stroke.dash.is_some()
            || stroke.placement != Placement::Middle
            || !stroke.width.is_finite()
            || stroke.width < 0.
            || !center.to_vec().is_finite()
            || !radius.is_finite()
            || radius <= stroke.width * 0.5
        {
            return false;
        }
        let center = center - self.frame.viewport.min;
        let outer = Vec2F::splat(radius + stroke.width * 0.5);
        self.shape(ShapeInstance {
            bounds: bounds(center - outer, center + outer),
            fill: rgba(fill),
            stroke_color: rgba(stroke.color),
            radius,
            stroke_width: stroke.width,
            stroke_offset: 0.,
            kind: ShapeKind::Circle as u32,
        });
        true
    }

    fn lines(&mut self, ops: &[DrawOp], _clip: RectF) -> usize {
        let origin = self.frame.viewport.min;
        let mut count = 0;
        for op in ops {
            let DrawOp::Line {
                points: [a, b],
                stroke,
            } = op
            else {
                break;
            };
            if stroke.dash.is_some()
                || a == b
                || !stroke.width.is_finite()
                || stroke.width <= 0.
                || !a.to_vec().is_finite()
                || !b.to_vec().is_finite()
            {
                break;
            }
            self.shape(ShapeInstance {
                bounds: bounds(*a - origin, *b - origin),
                fill: [0.; 4],
                stroke_color: rgba(stroke.color),
                radius: 0.,
                stroke_width: stroke.width,
                stroke_offset: 0.,
                kind: ShapeKind::Segment as u32,
            });
            count += 1;
        }
        count
    }

    fn grid(&mut self, dots: GridDots) -> bool {
        let Some(first) = dots.centers().next() else {
            return true;
        };
        let origin = first - self.frame.viewport.min;
        let grid = GridInstance {
            bounds: self.relative(self.clip_rect()),
            origin: [origin.x, origin.y],
            spacing: dots.spacing,
            dot_size: 1.,
            color: rgba(dots.color),
        };
        self.frame
            .draws
            .push(DrawBatch::Grid(self.frame.grids.len() as u32));
        self.frame.grids.push(grid);
        true
    }

    fn path(&mut self, path: &Path, color: Rgba8, stroke: Option<Stroke>) {
        if self.error.is_some() {
            return;
        }
        let clip = self.clip_rect();
        match self
            .batcher
            .paths
            .raster(path, color, stroke, self.frame, clip)
        {
            Ok(Some((dest, bitmap))) => self.texture(dest, bitmap),
            Ok(None) => (),
            Err(error) => self.error = Some(error),
        }
    }

    fn bitmap(&mut self, origin: PointF, bitmap: &Rc<Bitmap>) {
        // Match Cpu::bitmap, including plugin tile boundaries at fractional DPI.
        let scale = self.frame.scale;
        let p = (origin - self.frame.viewport.min) * scale;
        let min = Vec2F::new(p.x.round(), p.y.round());
        let (w, h) = bitmap.rgba.dimensions();
        let max = min + Vec2F::new(w as f32, h as f32);
        self.texture(bounds(min / scale, max / scale), bitmap.clone());
    }

    fn bitmap_scaled(&mut self, dest: RectF, bitmap: &Rc<Bitmap>) {
        match self.text_mode {
            RasterMode::Exact => self.bitmap(dest.min, bitmap),
            RasterMode::Live => self.texture(self.relative(dest), bitmap.clone()),
        }
    }
}
