//! Destination pixels are sampled at their centres before any backend filtering.
//! A tile also bounds work when a large, zoomed image barely intersects the view.
use image::{Rgba, RgbaImage};
use slew_editor::{
    PointF, RectF, Rgba8,
    scene::{ImageOp, PluginRaster},
};
use std::{
    cell::OnceCell,
    collections::HashMap,
    hash::Hash,
    rc::Rc,
    sync::{Arc, Weak},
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

#[derive(Debug, Default)]
pub struct Bitmap {
    /// Straight, unpremultiplied RGBA8 in display order.
    pub rgba: RgbaImage,
    // Dropping an uninitialized cell never constructs a GPU copy.
    attachment: OnceCell<Box<dyn std::any::Any>>,
}

impl Bitmap {
    /// Convert premultiplied CPU tiles to the straight RGBA used by the atlas.
    pub fn from_pixmap(map: &tiny_skia::Pixmap) -> Self {
        Self::new(RgbaImage::from_fn(map.width(), map.height(), |x, y| {
            let p = map.pixels()[(y * map.width() + x) as usize].demultiply();
            Rgba([p.red(), p.green(), p.blue(), p.alpha()])
        }))
    }

    pub fn new(rgba: RgbaImage) -> Self {
        Self {
            rgba,
            attachment: OnceCell::new(),
        }
    }

    /// Initialize backend data once. The last owner of the bitmap also drops
    /// the attachment, including on cache replacement or eviction.
    pub fn attachment<T: 'static>(&self, init: impl FnOnce() -> T) -> &T {
        self.attachment
            .get_or_init(|| Box::new(init()))
            .downcast_ref::<T>()
            .expect("Bitmap attachment type must be consistent per backend")
    }

    pub fn cost(&self) -> usize {
        // Include the lazy backend copy, even on the CPU-only path.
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
/// Payload budgets include the CPU and lazy backend copies of each bitmap.
pub struct Cache<K, V, const COUNT: usize = 2048, const LIMIT: usize = { budget::TEXT }> {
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
    pub(crate) fn usage(&self) -> (usize, usize) {
        (self.index.len(), self.bytes)
    }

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
    fn retain(&mut self, mut keep: impl FnMut(&V) -> bool) {
        let mut next = self.first;
        while let Some(i) = next {
            let entry = self.slots[i].as_ref().unwrap();
            next = entry.next;
            if !keep(&entry.value) {
                self.remove(i);
            }
        }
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
    component: slew_core::Id,
    revision: u64,
    // Tile's Weak reserves this address even after the source pixels drop.
    // A lookup always has a live Arc, so a dead source can never match it.
    source: usize,
    size: [u32; 2],
    offset: [u32; 2],
    rotation: u8,
    tint: [u8; 4],
}

struct Tile {
    source: Weak<PluginRaster>,
    pixels: Rc<Bitmap>,
}

#[derive(Default)]
pub struct RasterCache(Cache<TileKey, Tile, 2048, { budget::PLUGINS }>);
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
            source: Arc::downgrade(image),
            pixels: Rc::new(Bitmap::new(pixels)),
        }
    }
}

impl RasterCache {
    pub fn draw(
        &mut self,
        op: &ImageOp,
        clip: RectF,
        scale: f32,
        mut paint: impl FnMut(PointF, &Rc<Bitmap>),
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
        let mut pruned = false;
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
                    // Sweep once on a miss, before a stale tile can displace
                    // another live display or a different zoom of this one.
                    if !pruned {
                        self.0.retain(|tile| tile.source.strong_count() != 0);
                        pruned = true;
                    }
                    let tile = key.sample(&op.image);
                    let cost = tile.pixels.cost();
                    self.0.insert(key, tile, cost)
                });
                paint(
                    rect.min + slew_editor::Vec2F::new(x as f32, y as f32) / scale,
                    &tile.pixels,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests;
