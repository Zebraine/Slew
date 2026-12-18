//! Device-pixel wire layers in display-list order. GPUI owns immutable BGRA
//! frames, so only the staging pixels are shared between successive uploads.
use super::*;
use crate::raster::Texture;
use image::RgbaImage;
use std::sync::Arc;

type Segment = (RectF, Rgba8);

#[cfg(test)]
mod tests;

pub(super) fn segment(op: &DrawOp) -> Option<Segment> {
    let DrawOp::Line { points, stroke } = op else {
        return None;
    };
    Some((paint::segment(*points, *stroke)?, stroke.color))
}

struct Layer {
    clip: RectF,
    scale: f32,
    segments: Box<[Segment]>,
    dest: RectF,
    texture: Texture,
}

#[derive(Default)]
pub(super) struct Wires {
    layers: Vec<Layer>,
    pixels: Vec<[u8; 4]>,
    used: usize,
    bytes: usize,
}

impl Wires {
    pub fn invalidate(&mut self) {
        self.layers.clear();
    }

    pub fn finish(&mut self) {
        self.layers.truncate(self.used);
        self.used = 0;
        self.bytes = 0;
    }

    /// The caller supplies only contiguous solid orthogonal segments.
    pub fn layer(
        &mut self,
        run: &[DrawOp],
        clip: RectF,
        scale: f32,
        moving: bool,
        drops: &ImageDrops,
    ) -> Option<(RectF, Arc<gpui::RenderImage>)> {
        if run.len() < 128 || self.used >= 8 || !clip.is_finite() {
            return None;
        }
        let segments = || run.iter().map(|op| segment(op).unwrap());
        let area = segments()
            .fold(RectF::EMPTY, |area, (r, _)| area.union(r))
            .intersect(clip);
        let origin = area.min.to_vec() * scale;
        let origin = PointF::new(origin.x.floor(), origin.y.floor());
        let end = area.max.to_vec() * scale;
        let width = (end.x.ceil() - origin.x) as usize;
        let height = (end.y.ceil() - origin.y) as usize;
        if width == 0 || height == 0 || width.max(height) > 4096 {
            return None;
        }
        let len = width * height;
        // Upload cost follows pixel area, quad cost follows segment count.
        // Snapped end caps make the quad path cheaper during motion.
        let pixels_per_segment = if moving { 320 } else { 512 };
        if len > run.len() * pixels_per_segment {
            return None;
        }
        let bytes = 4 * len + run.len() * size_of::<Segment>();
        if self.bytes + bytes + 4 * self.pixels.capacity().max(len) > budget::WIRES {
            return None;
        }
        let index = self.used;
        self.bytes += bytes;
        self.used += 1;
        // Include selection strokes, halos and resolved colors in the exact key.
        if let Some(old) = self.layers.get(index)
            && old.clip == clip
            && old.scale == scale
            && old.segments.iter().copied().eq(segments())
        {
            return Some((old.dest, old.texture.image.clone()));
        }

        if self.pixels.len() < len {
            self.pixels = vec![[0; 4]; len];
        } else {
            self.pixels[..len].fill([0; 4]);
        }
        let segments = segments().collect::<Box<[_]>>();
        for &(rect, color) in &segments {
            let r = rect.intersect(clip);
            if r.width() <= 0. || r.height() <= 0. {
                continue;
            }
            let local = |p: PointF| (p.to_vec() * scale - origin.to_vec()).to_point();
            let rect = RectF::from_min_max(local(r.min), local(r.max));
            raster(&mut self.pixels, width, rect, color);
        }
        let bgra = RgbaImage::from_raw(
            width as u32,
            height as u32,
            self.pixels[..len].as_flattened().to_vec(),
        )?;
        let dest = RectF::from_min_size(
            (origin.to_vec() / scale).to_point(),
            Vec2F::new(width as f32, height as f32) / scale,
        );
        let texture = Texture::new(bgra, drops);
        let image = texture.image.clone();
        let layer = Layer {
            clip,
            scale,
            segments,
            dest,
            texture,
        };
        if index == self.layers.len() {
            self.layers.push(layer);
        } else {
            self.layers[index] = layer;
        }
        Some((dest, image))
    }
}

// Keep straight alpha for GPUI. Transparent and fully covered spans account
// for most pixels. Only overlapping partial coverages need a division.
fn raster(pixels: &mut [[u8; 4]], width: usize, rect: RectF, color: Rgba8) {
    // Walk vertical wires once in row order, including both partial edges.
    let left = rect.left() as usize;
    let right = rect.right().ceil() as usize;
    let first = rect.left().ceil() as usize;
    let last = rect.right() as usize;
    for y in rect.top() as usize..rect.bottom().ceil() as usize {
        let dy = rect.bottom().min(y as f32 + 1.) - rect.top().max(y as f32);
        let row = &mut pixels[y * width..][..width];
        let src = |dx| [color.b, color.g, color.r, color.opacity(dx * dy).a];
        if right == left + 1 {
            over(&mut row[left], src(rect.width()));
            continue;
        }
        if left < first {
            over(&mut row[left], src(first as f32 - rect.left()));
        }
        if last < right {
            over(&mut row[last], src(rect.right() - last as f32));
        }
        let middle = &mut row[first..last];
        let solid = src(1.);
        if solid[3] == 255 {
            middle.fill(solid);
        } else {
            for dst in middle {
                over(dst, solid);
            }
        }
    }
}

#[inline]
fn over(dst: &mut [u8; 4], src: [u8; 4]) {
    let a = src[3];
    if a == 0 {
        return;
    }
    if dst[3] == 0 || a == 255 {
        *dst = src;
        return;
    }
    let fg = u32::from(a) * 255;
    let bg = u32::from(dst[3]) * u32::from(255 - a);
    let sum = fg + bg;
    if src[..3] != dst[..3] {
        for i in 0..3 {
            dst[i] = ((u32::from(src[i]) * fg + u32::from(dst[i]) * bg + sum / 2) / sum) as u8;
        }
    }
    dst[3] = ((sum + 127) / 255) as u8;
}
