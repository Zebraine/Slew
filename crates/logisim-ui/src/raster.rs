//! Destination pixels are sampled at their centres before GPUI's linear sampler.
//! A tile also bounds work when a large, zoomed image barely intersects the view.
use gpui::RenderImage;
use image::{Frame, Rgba, RgbaImage};
use logisim_editor::{
    PointF, RectF, Rgba8,
    scene::{ImageOp, PluginRaster},
};
use std::{cell::OnceCell, collections::HashMap, hash::Hash, rc::Rc, sync::Arc};

/// GPUI samples straight BGRA. tiny-skia stores premultiplied RGBA.
pub(crate) fn texture(map: &tiny_skia::Pixmap) -> Arc<RenderImage> {
    let (w, h) = (map.width(), map.height());
    let step = w.max(h).div_ceil(4096);
    let display = RgbaImage::from_fn(w.div_ceil(step), h.div_ceil(step), |x, y| {
        let p = map.pixels()[((y * step) * w + x * step) as usize].demultiply();
        Rgba([p.blue(), p.green(), p.red(), p.alpha()])
    });
    Arc::new(RenderImage::new(vec![Frame::new(display)]))
}

#[derive(Default)]
pub(crate) struct Bitmap {
    pub rgba: RgbaImage,
    texture: OnceCell<Arc<RenderImage>>,
}

impl Bitmap {
    pub fn new(rgba: RgbaImage) -> Self {
        Self {
            rgba,
            texture: OnceCell::new(),
        }
    }

    pub fn texture(&self) -> Arc<RenderImage> {
        self.texture
            .get_or_init(|| {
                let mut bgra = self.rgba.clone();
                for p in bgra.pixels_mut() {
                    p.0.swap(0, 2);
                }
                Arc::new(RenderImage::new(vec![Frame::new(bgra)]))
            })
            .clone()
    }

    pub fn cost(&self) -> usize {
        // Include the lazy GPUI copy, even on the CPU-only path.
        self.rgba.as_raw().len() * 2
    }
}

struct Entry<V> {
    value: Rc<V>,
    cost: usize,
    used: u64,
}

/// Bound both retained bytes and lookup metadata. GPUI tracks weak image
/// references and reaps dropped textures after the last frame using them.
pub(crate) struct Cache<K, V, const COUNT: usize = 2048, const LIMIT: usize = { 32 * 1024 * 1024 }>
{
    entries: HashMap<K, Entry<V>>,
    bytes: usize,
    clock: u64,
}

impl<K, V, const COUNT: usize, const LIMIT: usize> Default for Cache<K, V, COUNT, LIMIT> {
    fn default() -> Self {
        Self {
            entries: HashMap::new(),
            bytes: 0,
            clock: 0,
        }
    }
}

impl<K: Eq + Hash + Clone, V, const COUNT: usize, const LIMIT: usize> Cache<K, V, COUNT, LIMIT> {
    pub fn get(&mut self, key: &K) -> Option<Rc<V>> {
        let entry = self.entries.get_mut(key)?;
        self.clock += 1;
        entry.used = self.clock;
        Some(entry.value.clone())
    }

    pub fn insert(&mut self, key: K, value: V, cost: usize) -> Rc<V> {
        let value = Rc::new(value);
        if cost <= LIMIT && COUNT != 0 {
            while self.bytes + cost > LIMIT || self.entries.len() >= COUNT {
                let key = self
                    .entries
                    .iter()
                    .min_by_key(|(_, e)| e.used)
                    .unwrap()
                    .0
                    .clone();
                self.bytes -= self.entries.remove(&key).unwrap().cost;
            }
            self.clock += 1;
            self.bytes += cost;
            self.entries.insert(
                key,
                Entry {
                    value: value.clone(),
                    cost,
                    used: self.clock,
                },
            );
        }
        value
    }
}

#[derive(Hash, Clone, PartialEq, Eq)]
struct TileKey {
    component: logisim_core::Id,
    revision: u64,
    // Address reuse is impossible while the entry retains its Arc.
    source: usize,
    size: [u32; 2],
    offset: [u32; 2],
    rotation: u8,
    tint: [u8; 4],
}

struct Tile {
    _source: Arc<PluginRaster>,
    pixels: Bitmap,
}

#[derive(Default)]
pub(crate) struct RasterCache(Cache<TileKey, Tile>);
const SIDE: u32 = 1024;

impl TileKey {
    fn sample(&self, image: &Arc<PluginRaster>) -> Tile {
        let [w, h] = self.size;
        let [dx, dy] = self.offset;
        let (iw, ih) = (image.width, image.height);
        let sample = |i: u32, dst: u32, src: u32| {
            ((u64::from(i) * 2 + 1) * u64::from(src) / (2 * u64::from(dst))) as u32
        };
        let pixels = RgbaImage::from_fn((w - dx).min(SIDE), (h - dy).min(SIDE), |x, y| {
            let (x, y) = (x + dx, y + dy);
            let (u, v) = match self.rotation {
                1 => (sample(y, h, iw), sample(w - 1 - x, w, ih)),
                2 => (sample(w - 1 - x, w, iw), sample(h - 1 - y, h, ih)),
                3 => (sample(h - 1 - y, h, iw), sample(x, w, ih)),
                _ => (sample(x, w, iw), sample(y, h, ih)),
            };
            let index = ((v * iw + u) * 4) as usize;
            Rgba(std::array::from_fn(|i| {
                ((u16::from(image.pixels[index + i]) * u16::from(self.tint[i]) + 127) / 255) as u8
            }))
        });
        Tile {
            _source: image.clone(),
            pixels: Bitmap::new(pixels),
        }
    }
}

impl RasterCache {
    pub fn draw(
        &mut self,
        op: &ImageOp,
        clip: RectF,
        scale: f32,
        mut paint: impl FnMut(PointF, &Bitmap),
    ) {
        if op.image.validate().is_err() {
            return;
        }
        let [a, b, c, _] = op.corners;
        let rect = RectF::from_points(a, c);
        let visible = clip.intersect(rect);
        if visible.width() <= 0. || visible.height() <= 0. {
            return;
        }
        let size = [
            (rect.width() * scale).round().max(1.) as u32,
            (rect.height() * scale).round().max(1.) as u32,
        ];
        let rotation = if b.x > a.x {
            0
        } else if b.y > a.y {
            1
        } else if b.x < a.x {
            2
        } else {
            3
        };
        let Rgba8 { r, g, b, a } = op.tint;
        let from = (visible.min - rect.min) * scale;
        let to = (visible.max - rect.min) * scale;
        let range = |start: f32, end: f32, len: u32| {
            ((start as u32 / SIDE * SIDE)..(end.ceil() as u32).min(len)).step_by(SIDE as usize)
        };
        for y in range(from.y, to.y, size[1]) {
            for x in range(from.x, to.x, size[0]) {
                let key = TileKey {
                    component: op.component,
                    revision: op.image.revision,
                    source: Arc::as_ptr(&op.image) as usize,
                    size,
                    offset: [x, y],
                    rotation,
                    tint: [r, g, b, a],
                };
                let tile = self.0.get(&key).unwrap_or_else(|| {
                    let tile = key.sample(&op.image);
                    let cost = tile.pixels.cost() + op.image.pixels.len();
                    self.0.insert(key, tile, cost)
                });
                paint(
                    rect.min + logisim_editor::Vec2F::new(x as f32, y as f32) / scale,
                    &tile.pixels,
                );
            }
        }
    }
}
