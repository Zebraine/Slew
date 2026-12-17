//! Document text only. Keep bearings signed and rotate the raster about the
//! unanchored layout origin. Position and alignment never enter the cache key.
use crate::raster::{Bitmap, Cache};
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
struct Key {
    text: Arc<str>,
    family: u8,
    size: u32,
    scale: u32,
    italic: bool,
    bold: bool,
    offset: u32,
    color: [u8; 4],
    rotation: u8,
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
    cache: Cache<Key, Ink>,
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

impl TextSystem {
    pub fn new(fonts: Fonts) -> Self {
        Self {
            fonts,
            swash: SwashCache::new(),
            swash_bytes: 0,
            warned: false,
            cache: Cache::default(),
        }
    }

    pub fn label(&mut self, op: &TextOp, scale: f32) -> Result<Rc<Ink>, &'static str> {
        let font = op.font;
        let color = op.color;
        let size = font.size * scale;
        if !size.is_finite() || !(0.0..=1024.).contains(&size) || op.text.len() > 262144 {
            return Err("Document label exceeds the font size or text budget");
        }
        let key = Key {
            text: op.text.as_str().into(),
            family: font.family as u8,
            size: size.to_bits(),
            scale: scale.to_bits(),
            italic: font.italic,
            bold: font.bold,
            offset: op.bold_offset.to_bits(),
            color: [color.r, color.g, color.b, color.a],
            rotation: op.rotation as u8,
        };
        if let Some(hit) = self.cache.get(&key) {
            return Ok(hit);
        }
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
        let mut buffer = Buffer::new(&mut fonts, Metrics::new(em, 1.2 * em));
        buffer.set_text(&op.text, &attrs, Shaping::Advanced, None);
        buffer.shape_until_scroll(&mut fonts, false);
        let mut ink = Ink::default();
        for run in buffer.layout_runs() {
            ink.size.x = ink.size.x.max(run.line_w);
            ink.size.y = run.line_top + run.line_height;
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
            for run in buffer.layout_runs() {
                for glyph in run.glyphs {
                    let g = glyph.physical((0., run.line_y), 1.);
                    // Bound the glyph cache *during* a run. A single label can
                    // contain thousands of different glyphs at high zoom.
                    if self.swash_bytes >= 8 * 1024 * 1024 || self.swash.image_cache.len() >= 4096 {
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
        Ok(self.cache.insert(key, ink, cost))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use logisim_editor::{Font, PointF, Rgba8, scene::Align};

    #[test]
    fn sinks_share_one_inventory_with_independent_fallback_warnings() {
        let fonts = Fonts::default();
        let mut sinks = std::array::from_fn::<_, 3, _>(|_| TextSystem::new(fonts.clone()));
        assert_eq!(Rc::strong_count(&fonts.system), 4);
        let label = TextOp::new(
            PointF::new(0., 0.),
            Align::Center,
            "中 Serif",
            Font {
                family: FontFamily::Serif,
                size: 20.,
                italic: false,
                bold: false,
            },
            Rgba8::new(0, 0, 0, 255),
        );
        let ink = sinks[0].label(&label, 1.).unwrap();
        assert!(!ink.tiles.is_empty());
        for sink in &mut sinks[1..] {
            assert_eq!(sink.label(&label, 1.).unwrap().extent, ink.extent);
        }
        let mut missing = TextSystem::new(Fonts {
            serif: false,
            ..fonts.clone()
        });
        let mut other = TextSystem::new(Fonts {
            serif: false,
            ..fonts
        });
        assert!(!missing.warned && !other.warned);
        let fallback = missing.label(&label, 1.).unwrap();
        assert!(missing.warned && !other.warned);
        let mut sans = label;
        sans.font.family = FontFamily::Proportional;
        assert_eq!(other.label(&sans, 1.).unwrap().extent, fallback.extent);
    }
}
