//! Rasterize in path-local device pixels so panning and repeated symbols
//! change only the quad destination. Keep the whole key to verify hash hits.
use super::{GpuFrame, PathCacheStats, bounds};
use crate::{
    cpu,
    raster::{Bitmap, Cache},
};
use image::RgbaImage;
use slew_editor::{PointF, RectF, Rgba8, Vec2F, scene::Stroke};
use std::rc::Rc;
use tiny_skia::{Path, Pixmap, Transform};

const BYTES: usize = 32 * 1024 * 1024;

#[derive(Default)]
pub(super) struct PathCache {
    cache: Cache<Rc<[u32]>, Bitmap, 2048, BYTES>,
    key: Vec<u32>,
    hits: u64,
    misses: u64,
}

type Tile = ([f32; 4], Rc<Bitmap>);

impl PathCache {
    pub(super) fn stats(&self) -> PathCacheStats {
        let (entries, bytes) = self.cache.usage();
        PathCacheStats {
            entries,
            bytes,
            hits: self.hits,
            misses: self.misses,
        }
    }

    pub(super) fn raster(
        &mut self,
        path: &Path,
        color: Rgba8,
        stroke: Option<Stroke>,
        frame: &GpuFrame,
        clip: RectF,
    ) -> Result<Option<Tile>, &'static str> {
        let scale = frame.scale;
        let b = path.bounds();
        let anchor = PointF::new(b.left(), b.top());
        // Allow for miter joins and one antialias/filter texel at the edge.
        let width = stroke.map_or(0., |s| s.width);
        let pad = (width * 0.5 * tiny_skia::Stroke::default().miter_limit * scale).ceil() + 1.;
        let mut min = Vec2F::splat(-pad);
        let mut max = Vec2F::new(b.width(), b.height()) * scale + Vec2F::splat(pad);
        let visible_min = (clip.min - anchor) * scale;
        let visible_max = (clip.max - anchor) * scale;
        if visible_min.x >= max.x
            || visible_min.y >= max.y
            || visible_max.x <= min.x
            || visible_max.y <= min.y
        {
            return Ok(None);
        }
        // Keep small stamps reusable across clip changes. For large paths
        // limit the allocation to the visible portion, keyed by local crop.
        if max.x - min.x > 1024. || max.y - min.y > 1024. {
            min = min.max(Vec2F::new(visible_min.x.floor(), visible_min.y.floor()));
            max = max.min(visible_max);
        }
        let size = Vec2F::new(max.x.ceil(), max.y.ceil()) - min;
        let (w, h) = (size.x as u32, size.y as u32);
        if !cpu::supported(w, h) {
            return Err("Invalid or oversized path raster");
        }
        let origin = anchor - frame.viewport.min;
        let dest = bounds(origin + min / scale, origin + (min + size) / scale);

        // Borrow the scratch slice for lookups. Only misses allocate a key,
        // shared between the LRU slot and its index. Quantize geometry at
        // 1/64 point and scale at 1/4096 to absorb translation roundoff.
        // Exceptionally large paths should not grow retained scratch.
        let mut temporary = Vec::new();
        let key = if path.points().len() > 4096 {
            &mut temporary
        } else {
            &mut self.key
        };
        key.clear();
        key.extend([
            u32::from_be_bytes([color.r, color.g, color.b, color.a]),
            width.to_bits(),
            stroke
                .and_then(|s| s.dash)
                .map_or(0, |dash| dash as u32 + 1),
            (scale * 4096.).round().to_bits(),
            min.x.to_bits(),
            min.y.to_bits(),
            w,
            h,
            path.verbs().len() as u32,
        ]);
        key.extend(path.verbs().iter().map(|&v| v as u32));
        key.extend(
            path.points().iter().flat_map(|p| {
                [p.x - anchor.x, p.y - anchor.y].map(|v| (v * 64.).round().to_bits())
            }),
        );
        if let Some(bitmap) = self.cache.get(key.as_slice()) {
            self.hits += 1;
            return Ok(Some((dest, bitmap)));
        }

        self.misses += 1;
        let mut pixels = Pixmap::new(w, h).ok_or("Unsupported path dimensions")?;
        let transform = Transform::from_row(
            scale,
            0.,
            0.,
            scale,
            -anchor.x * scale - min.x,
            -anchor.y * scale - min.y,
        );
        cpu::paint_path(&mut pixels, path, color, stroke, transform, None);
        let rgba =
            RgbaImage::from_raw(w, h, pixels.take_demultiplied()).ok_or("Invalid path bitmap")?;
        let bitmap = Bitmap::new(rgba);
        let cost = bitmap.cost() + size_of_val(key.as_slice());
        let bitmap = if cost > BYTES {
            Rc::new(bitmap)
        } else {
            self.cache.insert(Rc::from(key.as_slice()), bitmap, cost)
        };
        Ok(Some((dest, bitmap)))
    }
}
