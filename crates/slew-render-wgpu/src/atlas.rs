//! Append-only shelves. A slot is never overwritten, even if its bitmap dies.
//! A full atlas is replaced as a unit so prepared canvases can keep sampling it.
use image::RgbaImage;

#[derive(Clone, Copy, Default)]
pub(super) struct Shelf {
    x: u32,
    y: u32,
    height: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Rect {
    x: u32,
    y: u32,
    width: u32,
    height: u32,
}

impl Shelf {
    /// Next fit, left to right. Failed requests leave the current row intact.
    pub fn reserve(&mut self, side: u32, width: u32, height: u32) -> Option<Rect> {
        let (w, h) = (width + 2, height + 2);
        let mut row = *self;
        if row.x + w > side {
            row.x = 0;
            row.y += row.height;
            row.height = 0;
        }
        if w > side || row.y + h > side {
            return None;
        }
        let rect = Rect {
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

impl Rect {
    fn origin(self) -> wgpu::Origin3d {
        wgpu::Origin3d {
            x: self.x - 1,
            y: self.y - 1,
            z: 0,
        }
    }

    pub fn remap(self, side: u32, [u, v, right, bottom]: [f32; 4]) -> [f32; 4] {
        let x = |t| (self.x as f32 + t * self.width as f32) / side as f32;
        let y = |t| (self.y as f32 + t * self.height as f32) / side as f32;
        [x(u), y(v), x(right), y(bottom)]
    }
}

/// Filter in premultiplied sRGB. Extruding the first and last pixels of each
/// row before copying the edge rows also fills all four corners.
fn pixels(image: &RgbaImage, border: bool) -> Vec<u8> {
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

pub(super) fn upload(
    queue: &wgpu::Queue,
    texture: &wgpu::Texture,
    rect: Option<Rect>,
    image: &RgbaImage,
) {
    let padded = rect.is_some();
    let border = if padded { 2 } else { 0 };
    let width = image.width() + border;
    let mut copy = texture.as_image_copy();
    if let Some(rect) = rect {
        copy.origin = rect.origin();
    }
    queue.write_texture(
        copy,
        &pixels(image, padded),
        wgpu::TexelCopyBufferLayout {
            bytes_per_row: Some(width * 4),
            ..Default::default()
        },
        wgpu::Extent3d {
            width,
            height: image.height() + border,
            depth_or_array_layers: 1,
        },
    );
}

#[cfg(test)]
mod tests;
