//! Document text only. Keep bearings signed and rotate the raster about the
//! unanchored layout origin. Position and alignment never enter the cache key.
use crate::raster::{Bitmap, Cache, budget};
use cosmic_text::{
    Attrs, Buffer, Color, Family, FontSystem, Metrics, Shaping, Style, SwashCache, fontdb,
};
use image::{Rgba, RgbaImage};
use logisim_editor::{
    FontFamily, RectF, Vec2F,
    scene::{Rotation, TextMetrics, TextOp},
};
use std::{cell::RefCell, rc::Rc, sync::Arc};

#[derive(Clone, Eq, Hash, PartialEq)]
struct StyleKey {
    family: u8,
    size: u32,
    scale: u32,
    italic: bool,
    bold: bool,
    offset: u32,
    color: [u8; 4],
    rotation: u8,
}

#[derive(Clone, Hash, Eq, PartialEq)]
struct Key<T> {
    text: T,
    style: StyleKey,
}

// Hash and compare the same (str, style) pair without owning the hit key.
trait Lookup {
    fn parts(&self) -> (&str, &StyleKey);
}
impl<T: AsRef<str>> Lookup for Key<T> {
    fn parts(&self) -> (&str, &StyleKey) {
        (self.text.as_ref(), &self.style)
    }
}
impl std::hash::Hash for dyn Lookup + '_ {
    fn hash<H: std::hash::Hasher>(&self, h: &mut H) {
        self.parts().hash(h)
    }
}
impl PartialEq for dyn Lookup + '_ {
    fn eq(&self, other: &Self) -> bool {
        self.parts() == other.parts()
    }
}
impl Eq for dyn Lookup + '_ {}
impl<'a> std::borrow::Borrow<dyn Lookup + 'a> for Key<Arc<str>> {
    fn borrow(&self) -> &(dyn Lookup + 'a) {
        self
    }
}
#[derive(Default)]
pub(crate) struct Ink {
    size: Vec2F,
    offset: Vec2F,
    extent: Vec2F,
    pub tiles: Vec<(Vec2F, Bitmap)>,
}

impl Ink {
    pub fn metrics(&self, op: &TextOp, scale: f32) -> TextMetrics {
        let size = self.size / scale;
        let origin = op.origin(size);
        let snap = |p: f32| (p * scale).round();
        let top = (Vec2F::new(snap(origin.x), snap(origin.y)) + self.offset) / scale;
        TextMetrics {
            size,
            ink: RectF::from_min_size(top.to_point(), self.extent / scale),
        }
    }
}

// Shared only by sinks on the same UI thread. Standalone export sinks
// construct their own inventory. Raster budgets and warnings stay per sink.
#[derive(Clone)]
pub(crate) struct Fonts {
    system: Rc<RefCell<FontSystem>>,
    serif: bool,
}

pub(crate) struct TextSystem {
    fonts: Fonts,
    swash: SwashCache,
    swash_bytes: usize,
    warned: bool,
    cache: Cache<Key<Arc<str>>, Ink>,
    preview: Cache<Key<Arc<str>>, Ink, 4096, { budget::PREVIEW }>,
    pub moving: bool,
    digits: Cache<u32, Option<Strip>, 64, { budget::DIGITS }>,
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
        Self {
            system: Rc::new(RefCell::new(FontSystem::new_with_locale_and_db(
                "zh-CN".into(),
                db,
            ))),
            serif,
        }
    }
}

// Keep cosmic's actual offsets, subpixel positioning and baseline. Only use
// this strip when a single face supplies every cluster with identical advances.
const ASCII: &[u8] = b"0123456789ABCDEFabcdefXE+-.,: /_";
struct Strip {
    glyphs: Vec<cosmic_text::LayoutGlyph>,
    baseline: f32,
    height: f32,
}
impl Strip {
    fn shape(fonts: &mut FontSystem, attrs: &Attrs, em: f32) -> Option<Self> {
        let mut b = Buffer::new(fonts, Metrics::new(em, 1.2 * em));
        b.set_text(
            std::str::from_utf8(ASCII).ok()?,
            attrs,
            Shaping::Advanced,
            None,
        );
        b.shape_until_scroll(fonts, false);
        let run = b.layout_runs().next()?;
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
        Some(Self {
            glyphs: run.glyphs.to_vec(),
            baseline: run.line_y,
            height: run.line_height,
        })
    }
}
impl TextSystem {
    pub fn new(fonts: Fonts) -> Self {
        Self {
            fonts,
            swash: SwashCache::new(),
            swash_bytes: 0,
            warned: false,
            cache: Cache::default(),
            preview: Cache::default(),
            moving: false,
            digits: Cache::default(),
        }
    }

    pub fn label(&mut self, op: &TextOp, scale: f32) -> Result<Rc<Ink>, &'static str> {
        let font = op.font;
        let color = op.color;
        let exact = font.size * scale;
        let size = if self.moving {
            (exact * 0.5).round().max(1.) * 2.
        } else {
            exact
        };
        if !size.is_finite() || !(0.0..=1024.).contains(&size) || op.text.len() > 262144 {
            return Err("Document label exceeds the font size or text budget");
        }
        let key = Key {
            text: op.text.as_str(),
            style: StyleKey {
                family: font.family as u8,
                size: size.to_bits(),
                scale: scale.to_bits(),
                italic: font.italic,
                bold: font.bold,
                offset: (op.bold_offset * scale).round().to_bits(),
                color: [color.r, color.g, color.b, color.a],
                rotation: op.rotation as u8,
            },
        };
        let lookup = &key as &dyn Lookup;
        if let Some(hit) = self.cache.get(lookup).or_else(|| {
            if self.moving {
                self.preview.get(lookup)
            } else {
                None
            }
        }) {
            return Ok(hit);
        }
        let key = Key {
            text: Arc::<str>::from(key.text),
            style: key.style,
        };
        let family = match font.family {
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
        let em = size.max(1.);
        let mut fonts = self.fonts.system.borrow_mut();
        let mut ink = Ink::default();
        let mut glyphs = Vec::new();
        let mut fast = false;
        if font.family == FontFamily::Monospace
            && !font.bold
            && !font.italic
            && op.rotation == Rotation::Zero
            && !op.text.is_empty()
            && op.text.len() <= 128
            && op.text.bytes().all(|c| ASCII.contains(&c))
        {
            let strip = self.digits.get(&em.to_bits()).unwrap_or_else(|| {
                self.digits.insert(
                    em.to_bits(),
                    Strip::shape(&mut fonts, &attrs, em),
                    ASCII.len() * size_of::<cosmic_text::LayoutGlyph>(),
                )
            });
            if let Some(strip) = strip.as_ref() {
                ink.size.y = strip.height;
                for c in op.text.bytes() {
                    let mut g = strip.glyphs[ASCII.iter().position(|&b| b == c).unwrap()].clone();
                    g.x = ink.size.x;
                    ink.size.x += g.w;
                    glyphs.push(g.physical((0., strip.baseline), 1.));
                }
                fast = true;
            }
        }
        if !fast {
            let mut buffer = Buffer::new(&mut fonts, Metrics::new(em, 1.2 * em));
            buffer.set_text(&op.text, &attrs, Shaping::Advanced, None);
            buffer.shape_until_scroll(&mut fonts, false);
            for run in buffer.layout_runs() {
                ink.size.x = ink.size.x.max(run.line_w);
                ink.size.y = run.line_top + run.line_height;
                glyphs.extend(run.glyphs.iter().map(|g| g.physical((0., run.line_y), 1.)));
            }
        }
        // Traverse coverage twice to avoid a temporary point list or a guessed
        // advance box that clips overhangs. Pixel cells rotate about their edges.
        let bold = if font.bold {
            (op.bold_offset * scale).round().clamp(1., em) as i32
        } else {
            0
        };
        let mut visit = |emit: &mut dyn FnMut(i32, i32, Rgba<u8>)| -> Result<(), &'static str> {
            let mut work = 0u64;
            for g in &glyphs {
                // Bound the glyph cache *during* a run. A single label can
                // contain thousands of different glyphs at high zoom.
                if self.swash_bytes >= budget::GLYPHS || self.swash.image_cache.len() >= 4096 {
                    self.swash.image_cache.clear();
                    self.swash_bytes = 0;
                }
                let new = !self.swash.image_cache.contains_key(&g.cache_key);
                let Some(image) = self.swash.get_image(&mut fonts, g.cache_key) else {
                    continue;
                };
                if new {
                    self.swash_bytes += image.data.len()
                }
                work += image.data.len() as u64 * (1 + bold as u64);
                if work > 64 * 1024 * 1024 {
                    return Err("Document label exceeds the glyph budget");
                }
                self.swash.with_pixels(
                    &mut fonts,
                    g.cache_key,
                    Color::rgb(color.r, color.g, color.b),
                    |x, y, c| {
                        let alpha = ((u16::from(c.a()) * u16::from(color.a) + 127) / 255) as u8;
                        if alpha == 0 {
                            return;
                        }
                        let pixel = Rgba([c.r(), c.g(), c.b(), alpha]);
                        let j = g.y + y;
                        let x = g.x + x;
                        for i in x..=x + bold {
                            let (u, v) = match op.rotation {
                                Rotation::Zero => (i, j),
                                Rotation::Clockwise => (-j - 1, i),
                                Rotation::Half => (-i - 1, -j - 1),
                                Rotation::CounterClockwise => (j, -i - 1),
                            };
                            emit(u, v, pixel);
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
                return Err("Document label exceeds the mask budget");
            }
            ink.offset = Vec2F::new(left as f32, top as f32);
            ink.extent = Vec2F::new(w as f32, h as f32);
            // The ink can be very wide or tall even for small masks. No
            // individual upload should depend on the GPU's maximum side.
            const SIDE: u32 = 1024;
            let columns = w.div_ceil(SIDE);
            for y in (0..h).step_by(SIDE as usize) {
                for x in (0..w).step_by(SIDE as usize) {
                    let pixels = RgbaImage::new((w - x).min(SIDE), (h - y).min(SIDE));
                    ink.tiles
                        .push((Vec2F::new(x as f32, y as f32), Bitmap::new(pixels)));
                }
            }
            visit(&mut |x, y, pixel| {
                let x = x.abs_diff(left);
                let y = y.abs_diff(top);
                let tile = &mut ink.tiles[(y / SIDE * columns + x / SIDE) as usize].1;
                let dest = tile.rgba.get_pixel_mut(x % SIDE, y % SIDE);
                if pixel[3] > dest[3] {
                    *dest = pixel
                }
            })?;
        }
        let cost = ink.tiles.iter().map(|(_, b)| b.cost()).sum::<usize>() + key.text.len();
        Ok(if self.moving {
            self.preview.insert(key, ink, cost)
        } else {
            self.cache.insert(key, ink, cost)
        })
    }
}

#[cfg(test)]
mod tests;
