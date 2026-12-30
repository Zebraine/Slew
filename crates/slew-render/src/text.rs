//! Document text only. Shape in em units once. Device pixels enter only
//! when rasterizing a tile, never when positioning or aligning a label.
use crate::raster::{Bitmap, Cache, budget};
use cosmic_text::{
    Attrs, Buffer, CacheKey, CacheKeyFlags, Color, Family, FontSystem, LayoutGlyph, Metrics,
    Shaping, Style, SwashCache, SwashImage, fontdb,
};
use image::{Rgba, RgbaImage};
use slew_editor::{
    FontFamily, RectF, Vec2F,
    scene::{Rotation, TextMetrics, TextOp},
};
use std::{
    cell::OnceCell,
    collections::BTreeSet,
    hash::Hash,
    rc::Rc,
    sync::{Arc, Mutex},
};

const REF_EM: f32 = 48.;
pub(crate) const LABEL_LIMIT: &str = "Document label exceeds the font size or text budget";
pub(crate) const GLYPH_LIMIT: &str = "Document label exceeds the glyph budget";
pub(crate) const MASK_LIMIT: &str = "Document label exceeds the mask budget";
const LODS: &[f32] = &[
    4., 6., 8., 9., 10., 11., 12., 12.5, 14., 15., 16., 17.5, 18., 20., 21., 24., 28., 30., 32.,
    40., 48., 60., 72., 96., 128., 192., 256., 384., 512., 768., 1024.,
];

#[derive(Clone, Copy)]
pub enum RasterMode {
    Live,
    Exact,
}
impl RasterMode {
    fn em(self, exact: f32) -> f32 {
        match self {
            Self::Live => LODS[LODS.partition_point(|&em| em < exact)],
            Self::Exact => exact,
        }
    }
}

#[derive(Clone, Eq, Hash, PartialEq)]
struct Face {
    family: FontFamily,
    italic: bool,
}
impl Face {
    fn name_bytes(&self) -> usize {
        match &self.family {
            FontFamily::Named(name) => name.len(),
            _ => 0,
        }
    }

    fn of(op: &TextOp) -> Self {
        Self {
            family: op.font.family.clone(),
            italic: op.font.italic,
        }
    }
}

#[derive(Clone, Eq, Hash, PartialEq)]
struct StyleKey {
    face: Face,
    em: u32,
    bold: u32,
    color: [u8; 4],
    rotation: u8,
}

#[derive(Clone, Hash, Eq, PartialEq)]
struct Key<T, S> {
    text: T,
    style: S,
}

// Hash and compare the same (str, style) pair without owning the hit key.
trait Lookup<S> {
    fn parts(&self) -> (&str, &S);
}
impl<T: AsRef<str>, S> Lookup<S> for Key<T, S> {
    fn parts(&self) -> (&str, &S) {
        (self.text.as_ref(), &self.style)
    }
}
impl<S: Hash> Hash for dyn Lookup<S> + '_ {
    fn hash<H: std::hash::Hasher>(&self, h: &mut H) {
        self.parts().hash(h)
    }
}
impl<S: Eq> PartialEq for dyn Lookup<S> + '_ {
    fn eq(&self, other: &Self) -> bool {
        self.parts() == other.parts()
    }
}
impl<S: Eq> Eq for dyn Lookup<S> + '_ {}
impl<'a, S: 'a> std::borrow::Borrow<dyn Lookup<S> + 'a> for Key<Arc<str>, S> {
    fn borrow(&self) -> &(dyn Lookup<S> + 'a) {
        self
    }
}

fn bold_offset(op: &TextOp) -> f32 {
    if !op.font.bold {
        0.
    } else if op.bold_offset > 0. {
        op.bold_offset.min(op.font.size)
    } else {
        op.font.size / 24.
    }
}

#[derive(Clone, Copy)]
struct Geometry {
    size: Vec2F,
    ink: RectF,
}
impl Geometry {
    fn metrics(self, op: &TextOp) -> TextMetrics {
        let size = self.size * op.font.size;
        let origin = op.origin(size);
        let ink = if op.color.a > 0 && self.ink.is_finite() {
            let min = self.ink.min.to_vec() * op.font.size;
            let max = self.ink.max.to_vec() * op.font.size + Vec2F::X * bold_offset(op);
            RectF::from_points(
                origin + op.rotation.rotate(min),
                origin + op.rotation.rotate(max),
            )
        } else {
            RectF::from_points(origin, origin)
        };
        TextMetrics { size, ink }
    }
}

pub struct Ink {
    geometry: Geometry,
    em: f32,
    // Signed offsets in raster pixels relative to the unanchored layout.
    pub tiles: Vec<(Vec2F, Rc<Bitmap>)>,
}
impl Ink {
    pub fn metrics(&self, op: &TextOp) -> TextMetrics {
        self.geometry.metrics(op)
    }

    pub fn destinations(
        &self,
        op: &TextOp,
        scale: f32,
    ) -> impl Iterator<Item = (RectF, &Rc<Bitmap>)> {
        let origin = op.origin(self.metrics(op).size);
        let ratio = op.font.size * scale / self.em;
        self.tiles.iter().map(move |(offset, bitmap)| {
            let (w, h) = bitmap.rgba.dimensions();
            let dest = RectF::from_min_size(
                origin + *offset * ratio / scale,
                Vec2F::new(w as f32, h as f32) * ratio / scale,
            );
            (dest, bitmap)
        })
    }
}

// Hosts can share font discovery across worker threads. Layouts, raster
// caches and warnings remain local to each sink.
#[derive(Clone)]
pub struct Fonts {
    system: Arc<Mutex<FontSystem>>,
    serif: bool,
    families: Arc<[String]>,
}

impl Fonts {
    /// Family names from the same database used to shape document text.
    pub fn families(&self) -> Arc<[String]> {
        self.families.clone()
    }
}

pub(crate) struct TextSystem {
    fonts: Fonts,
    glyphs: GlyphCache,
    warned: bool,
    pub(crate) scale_large_labels: bool,
    cache: Cache<Key<Arc<str>, StyleKey>, Ink>,
    layouts: Cache<Key<Arc<str>, Face>, Layout, 4096, LAYOUT_BYTES>,
    digits: OnceCell<Option<Strip>>,
}

impl Default for Fonts {
    fn default() -> Self {
        let mut db = fontdb::Database::new();
        db.load_system_fonts();
        fn choose(db: &fontdb::Database, names: &[&'static str]) -> Option<&'static str> {
            names.iter().copied().find(|name| {
                db.query(&fontdb::Query {
                    families: &[Family::Name(name)],
                    ..Default::default()
                })
                .is_some()
            })
        }
        if let Some(name) = choose(
            &db,
            &[
                "Noto Sans",
                "Segoe UI",
                "Helvetica Neue",
                "DejaVu Sans",
                "Liberation Sans",
            ],
        ) {
            db.set_sans_serif_family(name);
        }
        if let Some(name) = choose(
            &db,
            &[
                "Noto Sans Mono",
                "Consolas",
                "Menlo",
                "DejaVu Sans Mono",
                "Liberation Mono",
            ],
        ) {
            db.set_monospace_family(name);
        }
        if let Some(name) = choose(
            &db,
            &[
                "Noto Serif",
                "Times New Roman",
                "Times",
                "DejaVu Serif",
                "Liberation Serif",
            ],
        ) {
            db.set_serif_family(name);
        }
        let serif = db
            .query(&fontdb::Query {
                families: &[Family::Serif],
                ..Default::default()
            })
            .is_some();
        let mut families: Vec<_> = db
            .faces()
            .flat_map(|face| &face.families)
            .map(|(name, _)| name)
            .filter(|name| !name.trim().is_empty())
            .cloned()
            .collect();
        families.sort_by_cached_key(|name| name.to_lowercase());
        families.dedup_by(|a, b| a.to_lowercase() == b.to_lowercase());
        Self {
            families: families.into(),
            system: Arc::new(Mutex::new(FontSystem::new_with_locale_and_db(
                "zh-CN".into(),
                db,
            ))),
            serif,
        }
    }
}

struct GlyphCache {
    swash: SwashCache,
    bytes: usize,
}

impl GlyphCache {
    fn image(
        &mut self,
        fonts: &mut FontSystem,
        key: CacheKey,
    ) -> Result<Option<&SwashImage>, &'static str> {
        // Bound the glyph cache even inside a single very long label.
        if !self.swash.image_cache.contains_key(&key) {
            let image = self.swash.get_image_uncached(fonts, key);
            let cost = image.as_ref().map_or(0, |image| image.data.len());
            if cost > budget::GLYPHS {
                return Err(GLYPH_LIMIT);
            }
            if self.bytes + cost > budget::GLYPHS || self.swash.image_cache.len() >= 4096 {
                self.swash.image_cache.clear();
                self.bytes = 0;
            }
            self.bytes += cost;
            self.swash.image_cache.insert(key, image);
        }
        Ok(self.swash.image_cache[&key].as_ref())
    }
}

// Keep only the face, glyph and fractional origin. LayoutGlyph::physical
// would truncate the baseline before the final raster size is known.
#[derive(Clone, Copy)]
struct Glyph {
    font: fontdb::ID,
    weight: fontdb::Weight,
    id: u16,
    flags: CacheKeyFlags,
    pos: Vec2F,
}
impl Glyph {
    fn new(g: &LayoutGlyph, baseline: f32) -> Self {
        Self {
            font: g.font_id,
            weight: g.font_weight,
            id: g.glyph_id,
            flags: g.cache_key_flags | CacheKeyFlags::DISABLE_HINTING,
            pos: Vec2F::new(
                g.x + g.x_offset * g.font_size,
                baseline + g.y - g.y_offset * g.font_size,
            ) / REF_EM,
        }
    }

    fn physical(self, em: f32) -> (CacheKey, i32, i32) {
        let p = self.pos * em;
        // Swash offsets are y-up while scene coordinates are y-down.
        let (key, x, y) =
            CacheKey::new(self.font, self.id, em, (p.x, -p.y), self.weight, self.flags);
        (key, x, -y)
    }

    fn bounds(self, fonts: &mut FontSystem, cache: &mut GlyphCache) -> RectF {
        let (key, _, _) = CacheKey::new(
            self.font,
            self.id,
            REF_EM,
            (0., 0.),
            self.weight,
            self.flags,
        );
        let Ok(Some(image)) = cache.image(fonts, key) else {
            return RectF::EMPTY;
        };
        let p = image.placement;
        if p.width == 0 || p.height == 0 {
            return RectF::EMPTY;
        }
        let offset = Vec2F::new(p.left as f32, -p.top as f32) / REF_EM;
        RectF::from_min_size(
            (self.pos + offset).to_point(),
            Vec2F::new(p.width as f32, p.height as f32) / REF_EM,
        )
    }
}

struct Layout {
    geometry: Geometry,
    glyphs: Box<[Glyph]>,
}

fn shape(fonts: &mut FontSystem, attrs: &Attrs, text: &str) -> Buffer {
    let mut buffer = Buffer::new(fonts, Metrics::new(REF_EM, 1.2 * REF_EM));
    buffer.set_text(text, attrs, Shaping::Advanced, None);
    buffer.shape_until_scroll(fonts, false);
    buffer
}

// Only use this strip when a single face supplies every cluster with
// identical advances. New values require neither shaping nor a new strip.
const ASCII: &[u8] = b"0123456789ABCDEFabcdefXE+-.,: /_";
const LAYOUT_BYTES: usize = budget::LAYOUTS - ASCII.len() * size_of::<(Glyph, RectF)>();
struct Strip {
    cells: Vec<(Glyph, RectF)>,
    advance: f32,
    height: f32,
}
impl Strip {
    fn shape(fonts: &mut FontSystem, attrs: &Attrs, cache: &mut GlyphCache) -> Option<Self> {
        let buffer = shape(fonts, attrs, std::str::from_utf8(ASCII).ok()?);
        let run = buffer.layout_runs().next()?;
        let first = run.glyphs.first()?;
        if run.glyphs.len() != ASCII.len()
            || !run.glyphs.iter().enumerate().all(|(i, g)| {
                g.start == i
                    && g.end == i + 1
                    && g.font_id == first.font_id
                    && g.glyph_id != 0
                    && g.w == first.w
                    && g.x_offset == 0.
            })
        {
            return None;
        }
        let cells = run
            .glyphs
            .iter()
            .map(|g| {
                let mut glyph = Glyph::new(g, run.line_y);
                glyph.pos.x = 0.;
                (glyph, glyph.bounds(fonts, cache))
            })
            .collect();
        Some(Self {
            cells,
            advance: first.w,
            height: run.line_height / REF_EM,
        })
    }

    fn layout(&self, text: &str) -> Layout {
        let mut width = 0.;
        let mut ink = RectF::EMPTY;
        let glyphs = text
            .bytes()
            .map(|c| {
                let (mut glyph, bounds) = self.cells[ASCII.iter().position(|&b| b == c).unwrap()];
                glyph.pos.x = width / REF_EM;
                ink = ink.union(bounds.translate(Vec2F::X * glyph.pos.x));
                width += self.advance;
                glyph
            })
            .collect();
        Layout {
            geometry: Geometry {
                size: Vec2F::new(width / REF_EM, self.height),
                ink,
            },
            glyphs,
        }
    }
}

impl TextSystem {
    pub fn clear_circuit_caches(&mut self) {
        self.cache.clear();
        self.layouts.clear();
        self.glyphs = GlyphCache {
            swash: SwashCache::new(),
            bytes: 0,
        };
    }

    pub fn clear_project_caches(&mut self) {
        self.clear_circuit_caches();
        self.digits.take();
    }

    pub fn new(fonts: Fonts) -> Self {
        Self {
            fonts,
            glyphs: GlyphCache {
                swash: SwashCache::new(),
                bytes: 0,
            },
            warned: false,
            scale_large_labels: false,
            cache: Cache::default(),
            layouts: Cache::default(),
            digits: OnceCell::new(),
        }
    }

    fn layout(&mut self, op: &TextOp) -> Rc<Layout> {
        let key = Key {
            text: op.text.as_str(),
            style: Face::of(op),
        };
        if let Some(hit) = self.layouts.get(&key as &dyn Lookup<Face>) {
            return hit;
        }
        let font = &op.font;
        let family = match &font.family {
            FontFamily::Named(name) => {
                let requested = Family::Name(name);
                let db = self.fonts.system.lock().unwrap();
                if db
                    .db()
                    .query(&fontdb::Query {
                        families: &[requested],
                        ..Default::default()
                    })
                    .is_some()
                {
                    requested
                } else {
                    let hint = name.to_lowercase();
                    if hint.contains("mono") {
                        Family::Monospace
                    } else if self.fonts.serif && hint.contains("serif") && !hint.contains("sans") {
                        Family::Serif
                    } else {
                        Family::SansSerif
                    }
                }
            }
            FontFamily::Proportional => Family::SansSerif,
            FontFamily::Monospace => Family::Monospace,
            FontFamily::Serif if self.fonts.serif => Family::Serif,
            FontFamily::Serif => {
                if !self.warned {
                    self.warned = true;
                    eprintln!(
                        "No serif face available for document labels. Using proportional text."
                    );
                }
                Family::SansSerif
            }
        };
        let attrs = Attrs::new().family(family).style(if font.italic {
            Style::Italic
        } else {
            Style::Normal
        });
        let mut fonts = self.fonts.system.lock().unwrap();
        let layout = if font.family == FontFamily::Monospace
            && !font.italic
            && !op.text.is_empty()
            && op.text.len() <= 128
            && op.text.bytes().all(|c| ASCII.contains(&c))
            && let Some(strip) = self
                .digits
                .get_or_init(|| Strip::shape(&mut fonts, &attrs, &mut self.glyphs))
        {
            strip.layout(&op.text)
        } else {
            let buffer = shape(&mut fonts, &attrs, &op.text);
            let mut size = Vec2F::ZERO;
            let mut ink = RectF::EMPTY;
            let mut glyphs = Vec::new();
            for run in buffer.layout_runs() {
                size.x = size.x.max(run.line_w);
                size.y = run.line_top + run.line_height;
                for g in run.glyphs {
                    let glyph = Glyph::new(g, run.line_y);
                    ink = ink.union(glyph.bounds(&mut fonts, &mut self.glyphs));
                    glyphs.push(glyph);
                }
            }
            Layout {
                geometry: Geometry {
                    size: size / REF_EM,
                    ink,
                },
                glyphs: glyphs.into_boxed_slice(),
            }
        };
        let cost = key.text.len() + key.style.name_bytes() + size_of_val(layout.glyphs.as_ref());
        self.layouts.insert(
            Key {
                text: Arc::from(key.text),
                style: key.style,
            },
            layout,
            cost,
        )
    }

    fn size(op: &TextOp, scale: f32) -> Result<f32, &'static str> {
        let exact = op.font.size * scale;
        if !exact.is_finite() || exact <= 0. || op.text.len() > 262144 {
            return Err(LABEL_LIMIT);
        }
        Ok(exact)
    }

    fn exact(op: &TextOp, scale: f32) -> Result<f32, &'static str> {
        let size = Self::size(op, scale)?;
        (size <= 1024.).then_some(size).ok_or(LABEL_LIMIT)
    }

    pub(crate) fn validate(&self, op: &TextOp, scale: f32) -> Result<f32, &'static str> {
        if self.scale_large_labels {
            Self::size(op, scale)
        } else {
            Self::exact(op, scale)
        }
    }

    pub fn measure(&mut self, op: &TextOp, scale: f32) -> TextMetrics {
        // Screenshot layout can measure oversized glyphs in normalized units.
        if self.validate(op, scale).is_err() {
            return TextMetrics {
                size: Vec2F::ZERO,
                ink: RectF::EMPTY,
            };
        }
        self.layout(op).geometry.metrics(op)
    }

    pub fn measure_with_fonts(
        &mut self,
        op: &TextOp,
        scale: f32,
        families: &mut BTreeSet<String>,
    ) -> Result<TextMetrics, &'static str> {
        Self::exact(op, scale)?;
        let layout = self.layout(op);
        let fonts = self.fonts.system.lock().unwrap();
        let mut previous = None;
        for glyph in &layout.glyphs {
            if previous != Some(glyph.font) {
                previous = Some(glyph.font);
                if let Some((name, _)) = fonts
                    .db()
                    .face(glyph.font)
                    .and_then(|face| face.families.first())
                    && !families.contains(name)
                {
                    families.insert(name.clone());
                }
            }
        }
        Ok(layout.geometry.metrics(op))
    }

    pub fn label(
        &mut self,
        op: &TextOp,
        scale: f32,
        mode: RasterMode,
    ) -> Result<Rc<Ink>, &'static str> {
        let size = self.validate(op, scale)?;
        // A screenshot of a small canvas at high output density can magnify
        // a normal label beyond a full glyph or mask budget. Preserve its
        // geometry and use a bounded tile only if exact coverage is infeasible.
        const FALLBACK_EM: f32 = 256.;
        let em = match mode {
            RasterMode::Live if self.scale_large_labels => {
                // Limit the whole label as well as each glyph. A long line can
                // exhaust the mask budget even with modest individual glyphs.
                // Pick a stable live level before rasterization so a pan can
                // always reuse the tile instead of retrying a failed upload.
                let extent = self.layout(op).geometry.size;
                let cap = (1024. * 1024. / (extent.x * extent.y)).sqrt();
                mode.em(size.min(FALLBACK_EM).min(cap))
            }
            RasterMode::Exact if self.scale_large_labels && size > 1024. => FALLBACK_EM,
            _ => mode.em(size),
        };
        match self.rasterize(op, em) {
            Err(GLYPH_LIMIT | MASK_LIMIT) if self.scale_large_labels && em > FALLBACK_EM => {
                self.rasterize(op, FALLBACK_EM)
            }
            result => result,
        }
    }

    fn rasterize(&mut self, op: &TextOp, em: f32) -> Result<Rc<Ink>, &'static str> {
        let color = op.color;
        // Fixed point keeps the fractional edge coverage while avoiding
        // distinct keys for round-off in equivalent zoomed bold offsets.
        let bold = (bold_offset(op) / op.font.size * em * 256.).round() as u32;
        let key = Key {
            text: op.text.as_str(),
            style: StyleKey {
                face: Face::of(op),
                em: em.to_bits(),
                bold,
                color: [color.r, color.g, color.b, color.a],
                rotation: op.rotation as u8,
            },
        };
        if let Some(hit) = self.cache.get(&key as &dyn Lookup<StyleKey>) {
            return Ok(hit);
        }
        let layout = self.layout(op);
        let mut ink = Ink {
            geometry: layout.geometry,
            em,
            tiles: Vec::new(),
        };
        let mut fonts = self.fonts.system.lock().unwrap();
        let edge = bold % 256;
        let bold = (bold / 256) as i32;
        // Keep bitmap coverage separate from the scale-invariant ink box.
        // Pixel cells rotate about their edges, including signed overhangs.
        let mut visit = |emit: &mut dyn FnMut(i32, i32, Rgba<u8>)| -> Result<(), &'static str> {
            let mut work = 0u64;
            for g in &layout.glyphs {
                let (key, gx, gy) = g.physical(em);
                let Some(image) = self.glyphs.image(&mut fonts, key)? else {
                    continue;
                };
                work += image.data.len() as u64 * (1 + bold as u64 + u64::from(edge != 0));
                if work > 64 * 1024 * 1024 {
                    return Err(GLYPH_LIMIT);
                }
                self.glyphs.swash.with_pixels(
                    &mut fonts,
                    key,
                    Color::rgb(color.r, color.g, color.b),
                    |x, y, c| {
                        let alpha = ((u16::from(c.a()) * u16::from(color.a) + 127) / 255) as u8;
                        if alpha == 0 {
                            return;
                        }
                        let j = gy + y;
                        let x = gx + x;
                        let mut paint = |i, alpha| {
                            let (u, v) = match op.rotation {
                                Rotation::Zero => (i, j),
                                Rotation::Clockwise => (-j - 1, i),
                                Rotation::Half => (-i - 1, -j - 1),
                                Rotation::CounterClockwise => (j, -i - 1),
                            };
                            emit(u, v, Rgba([c.r(), c.g(), c.b(), alpha]));
                        };
                        for i in x..=x + bold {
                            paint(i, alpha);
                        }
                        let fringe = (u32::from(alpha) * edge + 128) / 256;
                        if fringe > 0 {
                            paint(x + bold + 1, fringe as u8);
                        }
                    },
                );
            }
            Ok(())
        };
        let (mut left, mut top, mut right, mut bottom) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
        visit(&mut |x, y, _| {
            left = left.min(x);
            right = right.max(x);
            top = top.min(y);
            bottom = bottom.max(y);
        })?;
        if right >= left {
            let (w, h) = (right.abs_diff(left) + 1, bottom.abs_diff(top) + 1);
            if u64::from(w) * u64::from(h) > 4 * 1024 * 1024 {
                return Err(MASK_LIMIT);
            }
            // The ink can be very wide or tall even for small masks. No
            // individual upload should depend on the GPU's maximum side.
            const SIDE: u32 = 1024;
            let columns = w.div_ceil(SIDE);
            let mut tiles = Vec::new();
            for y in (0..h).step_by(SIDE as usize) {
                for x in (0..w).step_by(SIDE as usize) {
                    let pixels = RgbaImage::new((w - x).min(SIDE), (h - y).min(SIDE));
                    tiles.push((
                        Vec2F::new(left as f32 + x as f32, top as f32 + y as f32),
                        pixels,
                    ));
                }
            }
            visit(&mut |x, y, pixel| {
                let x = x.abs_diff(left);
                let y = y.abs_diff(top);
                let tile = &mut tiles[(y / SIDE * columns + x / SIDE) as usize].1;
                let dest = tile.get_pixel_mut(x % SIDE, y % SIDE);
                if pixel[3] > dest[3] {
                    *dest = pixel
                }
            })?;
            ink.tiles = tiles
                .into_iter()
                .map(|(offset, pixels)| (offset, Rc::new(Bitmap::new(pixels))))
                .collect();
        }
        let cost = ink.tiles.iter().map(|(_, b)| b.cost()).sum::<usize>()
            + key.text.len()
            + key.style.face.name_bytes();
        Ok(self.cache.insert(
            Key {
                text: Arc::from(key.text),
                style: key.style,
            },
            ink,
            cost,
        ))
    }
}

#[cfg(test)]
mod tests;
