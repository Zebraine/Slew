//! Bounded CPU rendering of the framed scene, independent of the live window.
use crate::{
    SceneSink,
    paint::{self, Target},
    raster::Bitmap,
    text::RasterMode,
};
use slew_editor::{
    PointF, RectF, Rgba8,
    scene::{DrawOp, Stroke},
};
use std::rc::Rc;
use tiny_skia::{
    ColorU8, FillRule, Mask, Paint, Path, PathBuilder, Pixmap, PixmapPaint, StrokeDash, Transform,
};

/// 128 MiB of premultiplied RGBA, plus at most one byte per pixel for
/// clipping. Nested clips use rectangle intersections, not a stack of masks.
pub const MAX_PIXELS: u64 = 32 * 1024 * 1024;

pub const MAX_SIDE: u32 = 32_768;

pub fn dimensions(viewport: RectF, scale: f32) -> (u32, u32) {
    let size = viewport.size() * scale;
    (size.x.ceil() as u32, size.y.ceil() as u32)
}

pub fn supported(w: u32, h: u32) -> bool {
    w > 0 && h > 0 && w.max(h) <= MAX_SIDE && u64::from(w) * u64::from(h) <= MAX_PIXELS
}

struct Cpu {
    buffer: Pixmap,
    mask: Option<Mask>,
    clipped: bool,
    viewport: RectF,
    transform: Transform,
    scale: f32,
}

/// The same winding, joins, caps and dashes apply to exports and cached paths.
pub(crate) fn paint_path(
    buffer: &mut Pixmap,
    path: &Path,
    color: Rgba8,
    stroke: Option<Stroke>,
    transform: Transform,
    mask: Option<&Mask>,
) {
    let mut paint = Paint::default();
    paint.set_color_rgba8(color.r, color.g, color.b, color.a);
    if let Some(s) = stroke {
        let stroke = tiny_skia::Stroke {
            width: s.width,
            dash: s.dash.and_then(|d| StrokeDash::new(paint::dash(d), 0.)),
            ..Default::default()
        };
        buffer.stroke_path(path, &paint, &stroke, transform, mask);
    } else {
        buffer.fill_path(path, &paint, FillRule::Winding, transform, mask);
    }
}

impl Target for Cpu {
    const TEXT_MODE: RasterMode = RasterMode::Exact;

    fn clip(&mut self, r: RectF) {
        self.clipped = self.viewport != r;
        if !self.clipped || r.width() <= 0. || r.height() <= 0. {
            return;
        }
        let mask = self
            .mask
            .get_or_insert_with(|| Mask::new(self.buffer.width(), self.buffer.height()).unwrap());
        mask.clear();
        if let Some(rect) = paint::rect(r) {
            mask.fill_path(
                &PathBuilder::from_rect(rect),
                FillRule::Winding,
                false,
                self.transform,
            );
        }
    }

    fn path(&mut self, path: &Path, color: Rgba8, stroke: Option<Stroke>) {
        let mask = self.mask.as_ref().filter(|_| self.clipped);
        paint_path(&mut self.buffer, path, color, stroke, self.transform, mask);
    }

    fn bitmap_scaled(&mut self, dest: RectF, bitmap: &Rc<Bitmap>) {
        // Exact mode has already rasterized one texel per output pixel.
        self.bitmap(dest.min, bitmap);
    }

    fn bitmap(&mut self, origin: PointF, bitmap: &Rc<Bitmap>) {
        let dest = (origin - self.viewport.min) * self.scale;
        let (w, h) = bitmap.rgba.dimensions();
        let Some(mut src) = Pixmap::new(w, h) else {
            return;
        };
        for (dst, src) in src.pixels_mut().iter_mut().zip(bitmap.rgba.pixels()) {
            let [r, g, b, a] = src.0;
            *dst = ColorU8::from_rgba(r, g, b, a).premultiply();
        }
        self.buffer.draw_pixmap(
            dest.x.round() as i32,
            dest.y.round() as i32,
            src.as_ref(),
            &PixmapPaint::default(),
            Transform::identity(),
            self.mask.as_ref().filter(|_| self.clipped),
        );
    }
}

/// Render a display list recorded for the sink's device scale. The scene may
/// start at any logical origin, including negative viewport coordinates.
pub fn render(sink: &SceneSink, viewport: RectF, scene: &[DrawOp]) -> Result<Pixmap, String> {
    let (w, h) = dimensions(viewport, sink.scale());
    render_sized(sink, viewport, scene, w, h, sink.scale())
}

/// A retained body already has integer physical bounds. Recomputing its size
/// from the logical rectangle can add a pixel at fractional display scales.
pub(crate) fn render_sized(
    sink: &SceneSink,
    viewport: RectF,
    scene: &[DrawOp],
    w: u32,
    h: u32,
    scale: f32,
) -> Result<Pixmap, String> {
    if !viewport.is_finite() || !supported(w, h) {
        return Err("Invalid or oversized export viewport".into());
    }
    let mut target = Cpu {
        buffer: Pixmap::new(w, h).ok_or("Unsupported export dimensions")?,
        mask: None,
        clipped: false,
        viewport,
        scale,
        transform: Transform::from_row(
            scale,
            0.,
            0.,
            scale,
            -viewport.left() * scale,
            -viewport.top() * scale,
        ),
    };
    // A full opaque canvas covers the complete output, including the
    // last pixel when a fractional export scale rounds its extent up.
    // Keep antialiasing for artwork, transparent scenes and clipped fills.
    let scene = match scene {
        [
            DrawOp::Rect {
                rect,
                radius,
                fill,
                stroke,
            },
            rest @ ..,
        ] if *rect == viewport && *radius == 0. && fill.a == 255 && stroke.width == 0. => {
            target
                .buffer
                .fill(tiny_skia::Color::from_rgba8(fill.r, fill.g, fill.b, 255));
            rest
        }
        _ => scene,
    };
    sink.replay(&mut target, scene, viewport, scale)?;
    Ok(target.buffer)
}

/// Encode straight sRGBA8. tiny-skia demultiplies the working pixels here.
pub fn png(sink: &SceneSink, viewport: RectF, scene: &[DrawOp]) -> Result<Vec<u8>, String> {
    render(sink, viewport, scene)?
        .encode_png()
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests;
