//! GPUI images use straight BGRA. Swizzle only on upload, and queue
//! evicted images until a window is available to release them.
use gpui::{RenderImage, Window};
use image::{Frame, Rgba, RgbaImage};
use slew_render::{raster::Bitmap, tile::RetainedTexture};
use std::{cell::RefCell, rc::Rc, sync::Arc};

/// The owner may be evicted during layout or CPU composition, without a
/// window. Queue the last cache owner's image until paint or explicit reset.
#[derive(Clone, Default)]
pub(crate) struct ImageDrops(Rc<RefCell<Vec<Arc<RenderImage>>>>);

impl ImageDrops {
    pub fn flush(&self, window: &mut Window) -> usize {
        let images = self.0.take();
        let count = images.len();
        for image in images {
            if let Err(e) = window.drop_image(image) {
                eprintln!("Failed to release canvas image: {e}");
            }
        }
        count
    }
}

/// One eviction callback per image, even for shared grid rows and for
/// oversized entries that are painted once without entering the LRU.
pub(crate) struct Texture {
    pub image: Arc<RenderImage>,
    drops: ImageDrops,
}

impl Drop for Texture {
    fn drop(&mut self) {
        self.drops.0.borrow_mut().push(self.image.clone());
    }
}

impl Texture {
    fn new(bgra: RgbaImage, drops: &ImageDrops) -> Self {
        Self {
            image: Arc::new(RenderImage::new(vec![Frame::new(bgra)])),
            drops: drops.clone(),
        }
    }
}

/// GPUI samples straight BGRA. tiny-skia stores premultiplied RGBA.
pub(crate) fn from_pixmap(map: &tiny_skia::Pixmap, drops: &ImageDrops) -> Texture {
    let (w, h) = (map.width(), map.height());
    let step = w.max(h).div_ceil(4096);
    let display = RgbaImage::from_fn(w.div_ceil(step), h.div_ceil(step), |x, y| {
        let p = map.pixels()[((y * step) * w + x * step) as usize].demultiply();
        Rgba([p.blue(), p.green(), p.red(), p.alpha()])
    });
    Texture::new(display, drops)
}

impl RetainedTexture for Texture {
    type Handle = Arc<RenderImage>;

    fn handle(&self) -> Self::Handle {
        self.image.clone()
    }
}

pub(crate) fn from_rgba_pixels(
    pixels: &[[u8; 4]],
    width: u32,
    height: u32,
    drops: &ImageDrops,
) -> Texture {
    let bgra = pixels
        .iter()
        .map(|&[r, g, b, a]| [b, g, r, a])
        .collect::<Vec<_>>();
    let image = RgbaImage::from_raw(width, height, bgra.into_flattened())
        .expect("RGBA buffer must match its dimensions");
    Texture::new(image, drops)
}

fn from_rgba_image(rgba: &RgbaImage, drops: &ImageDrops) -> Texture {
    from_rgba_pixels(
        rgba.as_raw().as_chunks::<4>().0,
        rgba.width(),
        rgba.height(),
        drops,
    )
}

pub(crate) fn bitmap_texture(bitmap: &Bitmap, drops: &ImageDrops) -> Arc<RenderImage> {
    bitmap
        .attachment(|| from_rgba_image(&bitmap.rgba, drops))
        .handle()
}

#[cfg(test)]
mod tests;
