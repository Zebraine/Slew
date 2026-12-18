//! Destination pixels are sampled at their centres before GPUI's linear sampler.
//! A tile also bounds work when a large, zoomed image barely intersects the view.
use gpui::{RenderImage, Window};
use image::{Frame, Rgba, RgbaImage};
use logisim_editor::{
    PointF, RectF, Rgba8,
    scene::{ImageOp, PluginRaster},
};
use std::{
    cell::{OnceCell, RefCell},
    collections::HashMap,
    hash::Hash,
    rc::Rc,
    sync::Arc,
};

// Per-sink retained payloads. The three persistent workbench sinks share
// one font inventory. The same ceilings apply to a temporary export sink.
pub(crate) mod budget {
    const MIB: usize = 1024 * 1024;
    pub const TEXT: usize = 20 * MIB;
    pub const LAYOUTS: usize = 9 * MIB;
    pub const GLYPHS: usize = 8 * MIB;
    pub const PLUGINS: usize = 16 * MIB;
    pub const BODIES: usize = 32 * MIB;
    // Dense wires share the body allowance only at low zoom.
    pub const SMALL_BODIES: usize = 16 * MIB;
    pub const WIRES: usize = 23 * MIB;
    pub const GRID: usize = 8 * MIB;
    pub const SPRITES: usize = 4 * MIB;
    pub const SCENE: usize = 8 * MIB;
    const _: () = {
        assert!(BODIES <= SMALL_BODIES + WIRES);
        assert!(
            TEXT + LAYOUTS + GLYPHS + PLUGINS + SMALL_BODIES + WIRES + GRID + SPRITES + SCENE
                <= 112 * MIB
        );
    };
}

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
    pub(crate) fn new(bgra: RgbaImage, drops: &ImageDrops) -> Self {
        Self {
            image: Arc::new(RenderImage::new(vec![Frame::new(bgra)])),
            drops: drops.clone(),
        }
    }
}

/// GPUI samples straight BGRA. tiny-skia stores premultiplied RGBA.
pub(crate) fn texture(map: &tiny_skia::Pixmap, drops: &ImageDrops) -> Texture {
    let (w, h) = (map.width(), map.height());
    let step = w.max(h).div_ceil(4096);
    let display = RgbaImage::from_fn(w.div_ceil(step), h.div_ceil(step), |x, y| {
        let p = map.pixels()[((y * step) * w + x * step) as usize].demultiply();
        Rgba([p.blue(), p.green(), p.red(), p.alpha()])
    });
    Texture::new(display, drops)
}

#[derive(Default)]
pub(crate) struct Bitmap {
    pub rgba: RgbaImage,
    // Dropping an uninitialized cell never constructs a GPU copy.
    texture: OnceCell<Texture>,
}

impl Bitmap {
    pub fn new(rgba: RgbaImage) -> Self {
        Self {
            rgba,
            texture: OnceCell::new(),
        }
    }

    pub fn texture(&self, drops: &ImageDrops) -> Arc<RenderImage> {
        self.texture
            .get_or_init(|| {
                let mut bgra = self.rgba.clone();
                for p in bgra.pixels_mut() {
                    p.0.swap(0, 2);
                }
                Texture::new(bgra, drops)
            })
            .image
            .clone()
    }

    pub fn cost(&self) -> usize {
        // Include the lazy GPUI copy, even on the CPU-only path.
        self.rgba.as_raw().len() * 2
    }
}

struct Entry<K, V> {
    key: K,
    value: Rc<V>,
    cost: usize,
    prev: Option<usize>,
    next: Option<usize>,
}

/// Indexed LRU. Slots are recycled on eviction and never grow beyond COUNT.
/// Payload budgets include the CPU and lazy GPUI copies of each bitmap.
pub(crate) struct Cache<K, V, const COUNT: usize = 2048, const LIMIT: usize = { budget::TEXT }> {
    index: HashMap<K, usize>,
    slots: Vec<Option<Entry<K, V>>>,
    free: Vec<usize>,
    first: Option<usize>,
    last: Option<usize>,
    bytes: usize,
}
impl<K, V, const COUNT: usize, const LIMIT: usize> Default for Cache<K, V, COUNT, LIMIT> {
    fn default() -> Self {
        Self {
            index: HashMap::new(),
            slots: Vec::new(),
            free: Vec::new(),
            first: None,
            last: None,
            bytes: 0,
        }
    }
}
impl<K: Eq + Hash + Clone, V, const COUNT: usize, const LIMIT: usize> Cache<K, V, COUNT, LIMIT> {
    /// As with removal and replacement, owned textures enqueue themselves.
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn trim_to(&mut self, bytes: usize) {
        while self.bytes > bytes {
            self.remove(self.first.unwrap());
        }
    }

    fn detach(&mut self, i: usize) {
        let e = self.slots[i].as_ref().unwrap();
        let (prev, next) = (e.prev, e.next);
        if let Some(p) = prev {
            self.slots[p].as_mut().unwrap().next = next;
        } else {
            self.first = next;
        }
        if let Some(n) = next {
            self.slots[n].as_mut().unwrap().prev = prev;
        } else {
            self.last = prev;
        }
    }
    fn append(&mut self, i: usize) {
        if let Some(p) = self.last {
            self.slots[p].as_mut().unwrap().next = Some(i);
        } else {
            self.first = Some(i);
        }
        let e = self.slots[i].as_mut().unwrap();
        e.prev = self.last;
        e.next = None;
        self.last = Some(i);
    }
    fn remove(&mut self, i: usize) {
        self.detach(i);
        let e = self.slots[i].take().unwrap();
        self.index.remove(&e.key);
        self.free.push(i);
        self.bytes -= e.cost;
    }
    pub fn get<Q: Hash + Eq + ?Sized>(&mut self, key: &Q) -> Option<Rc<V>>
    where
        K: std::borrow::Borrow<Q>,
    {
        let i = *self.index.get(key)?;
        if Some(i) != self.last {
            self.detach(i);
            self.append(i);
        }
        Some(self.slots[i].as_ref()?.value.clone())
    }
    pub fn insert(&mut self, key: K, value: V, cost: usize) -> Rc<V> {
        let value = Rc::new(value);
        if let Some(&i) = self.index.get(&key) {
            self.remove(i);
        }
        if cost <= LIMIT && COUNT != 0 {
            while self.bytes > LIMIT - cost || self.index.len() >= COUNT {
                self.remove(self.first.unwrap());
            }
            let i = self.free.pop().unwrap_or_else(|| {
                self.slots.push(None);
                self.slots.len() - 1
            });
            self.index.insert(key.clone(), i);
            self.slots[i] = Some(Entry {
                key,
                value: value.clone(),
                cost,
                prev: None,
                next: None,
            });
            self.append(i);
            self.bytes += cost;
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
pub(crate) struct RasterCache(Cache<TileKey, Tile, 2048, { budget::PLUGINS }>);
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

#[cfg(test)]
mod tests;
