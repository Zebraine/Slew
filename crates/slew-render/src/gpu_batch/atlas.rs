//! Append-only shelves. A slot is never overwritten, even if its bitmap dies.
//! A full atlas is replaced as a unit so prepared canvases can keep sampling it.
use image::RgbaImage;

pub const ATLAS_MAX_SIDE: u32 = 256;
pub const DEFAULT_ATLAS_SIDE: u32 = 2048;
pub const MAX_ATLAS_PAGES: usize = 4;

/// Subrectangles and reversed UVs are safe. Out-of-range coordinates could
/// sample a neighboring slot and must use a dedicated texture instead.
pub fn atlas_eligible(width: u32, height: u32, uv: [f32; 4], max_side: u32) -> bool {
    (1..=max_side).contains(&width)
        && (1..=max_side).contains(&height)
        && uv.iter().all(|v| (0.0..=1.0).contains(v))
}

/// Compare the destination to the original texel size, before atlas padding.
pub fn exact_sampling(dest: [f32; 4], scale: f32, bitmap_size: (u32, u32)) -> bool {
    let [x, y, right, bottom] = dest;
    ((right - x) * scale - bitmap_size.0 as f32).abs() < 0.01
        && ((bottom - y) * scale - bitmap_size.1 as f32).abs() < 0.01
}

#[derive(Clone, Copy, Default)]
pub struct Shelf {
    x: u32,
    y: u32,
    height: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AtlasRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl Shelf {
    /// Next fit, left to right. Failed requests leave the current row intact.
    pub fn reserve(&mut self, side: u32, width: u32, height: u32) -> Option<AtlasRect> {
        if width == 0 || height == 0 {
            return None;
        }
        let (w, h) = (width.checked_add(2)?, height.checked_add(2)?);
        let mut row = *self;
        if w > side.checked_sub(row.x)? {
            row.x = 0;
            row.y += row.height;
            row.height = 0;
        }
        if w > side || h > side.checked_sub(row.y)? {
            return None;
        }
        let rect = AtlasRect {
            x: row.x + 1,
            y: row.y + 1,
            width,
            height,
        };
        row.x += w;
        row.height = row.height.max(h);
        *self = row;
        Some(rect)
    }
}

impl AtlasRect {
    pub fn upload_origin(self) -> [u32; 2] {
        [self.x - 1, self.y - 1]
    }

    pub fn upload_size(self) -> [u32; 2] {
        [self.width + 2, self.height + 2]
    }

    pub fn remap_uv(self, side: u32, uv: [f32; 4]) -> [f32; 4] {
        let [u, v, right, bottom] = uv;
        let x = |t| (self.x as f32 + t * self.width as f32) / side as f32;
        let y = |t| (self.y as f32 + t * self.height as f32) / side as f32;
        [x(u), y(v), x(right), y(bottom)]
    }
}

/// Filter in premultiplied sRGB. Extruding the first and last pixels of each
/// row before copying the edge rows also fills all four corners.
pub fn premultiplied_pixels(image: &RgbaImage, border: bool) -> Vec<u8> {
    if image.is_empty() {
        return Vec::new();
    }
    let pad = usize::from(border) * 4;
    let width = image.width() as usize * 4;
    let pitch = width + 2 * pad;
    let mut bytes = vec![0; pitch * (image.height() as usize + 2 * usize::from(border))];
    let start = if border { pitch } else { 0 };
    for (src, row) in image.rows().zip(bytes[start..].chunks_exact_mut(pitch)) {
        let (dst, _) = row[pad..].as_chunks_mut::<4>();
        for (pixel, out) in src.zip(dst) {
            let a = u16::from(pixel[3]);
            for i in 0..3 {
                out[i] = ((u16::from(pixel[i]) * a + 127) / 255) as u8;
            }
            out[3] = pixel[3];
        }
        if border {
            row.copy_within(4..8, 0);
            row.copy_within(width..width + 4, width + 4);
        }
    }
    if border {
        bytes.copy_within(pitch..2 * pitch, 0);
        let last = bytes.len() - pitch;
        bytes.copy_within(last - pitch..last, last);
    }
    bytes
}

#[cfg(test)]
mod tests;
