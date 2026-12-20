//! Device-pixel wire layers in display-list order, with a reusable straight
//! RGBA staging buffer shared between successive uploads.
use crate::{paint, raster::budget};
use slew_editor::{PointF, RectF, Rgba8, Vec2F, scene::DrawOp};

type Segment = (RectF, Rgba8);

#[cfg(test)]
mod tests;

pub fn segment(op: &DrawOp) -> Option<Segment> {
    let DrawOp::Line { points, stroke } = op else {
        return None;
    };
    Some((paint::segment(*points, *stroke)?, stroke.color))
}

struct Layer<T> {
    clip: RectF,
    scale: f32,
    segments: Box<[Segment]>,
    dest: RectF,
    texture: T,
}

pub struct Wires<T> {
    layers: Vec<Layer<T>>,
    pixels: Vec<[u8; 4]>,
    used: usize,
    bytes: usize,
}

impl<T> Default for Wires<T> {
    fn default() -> Self {
        Self {
            layers: Vec::new(),
            pixels: Vec::new(),
            used: 0,
            bytes: 0,
        }
    }
}

impl<T> Wires<T> {
    pub fn invalidate(&mut self) {
        self.layers.clear();
    }

    pub fn finish(&mut self) {
        self.layers.truncate(self.used);
        self.used = 0;
        self.bytes = 0;
    }

    /// Batch contiguous solid orthogonal segments. A cache miss passes
    /// straight RGBA pixels, width and height to the backend exactly once.
    pub fn layer(
        &mut self,
        run: &[DrawOp],
        clip: RectF,
        scale: f32,
        moving: bool,
        upload: impl FnOnce(&[[u8; 4]], u32, u32) -> T,
    ) -> Option<(RectF, &T)> {
        if run.len() < 128 || self.used >= 8 || !clip.is_finite() {
            return None;
        }
        let area = run
            .iter()
            .try_fold(RectF::EMPTY, |area, op| Some(area.union(segment(op)?.0)))?
            .intersect(clip);
        let segments = || run.iter().map(|op| segment(op).unwrap());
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
            return Some((old.dest, &self.layers[index].texture));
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
        let texture = upload(&self.pixels[..len], width as u32, height as u32);
        let dest = RectF::from_min_size(
            (origin.to_vec() / scale).to_point(),
            Vec2F::new(width as f32, height as f32) / scale,
        );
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
        Some((dest, &self.layers[index].texture))
    }
}

// Keep straight alpha for upload. Transparent and fully covered spans account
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
        let src = |dx| [color.r, color.g, color.b, color.opacity(dx * dy).a];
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
