//! Device-pixel sprites. Origins are snapped only after the subpixel
//! phase has been baked into the mask. CPU replay never enters this module.
use super::*;
use crate::raster::Cache;
use image::{Rgba, RgbaImage};
use std::rc::Rc;

fn rgba_key(c: Rgba8) -> u32 {
    u32::from_be_bytes([c.r, c.g, c.b, c.a])
}

#[derive(Default)]
pub(super) struct Sprites {
    cache: Cache<[u32; 7], Bitmap, 1024, { budget::SPRITES }>,
    pub moving: bool,
}
impl Sprites {
    pub fn circle(
        &mut self,
        center: PointF,
        radius: f32,
        fill: Rgba8,
        s: Stroke,
        scale: f32,
    ) -> Option<(PointF, Rc<Bitmap>)> {
        let pad = ((radius + s.width * 0.5) * scale).ceil() + 1.;
        if !(1.0..=30.).contains(&pad) || s.dash.is_some() {
            return None;
        }
        let x = center.x * scale;
        let y = center.y * scale;
        let origin = PointF::new((x.floor() - pad) / scale, (y.floor() - pad) / scale);
        let phase = |p: f32| {
            let a = p - p.floor();
            if self.moving {
                (a * 4.).round() * 0.25
            } else {
                a
            }
        };
        let x = pad + phase(x);
        let y = pad + phase(y);
        let key = [
            x.to_bits(),
            y.to_bits(),
            radius.to_bits(),
            scale.to_bits(),
            rgba_key(fill),
            s.width.to_bits(),
            rgba_key(s.color),
        ];
        if let Some(b) = self.cache.get(&key) {
            return Some((origin, b));
        }
        let n = pad as u32 * 2 + 1;
        let mut map = tiny_skia::Pixmap::new(n, n)?;
        let path = tiny_skia::PathBuilder::from_circle(x, y, radius * scale)?;
        let mut paint = tiny_skia::Paint::default();
        if fill.a > 0 {
            paint.set_color_rgba8(fill.r, fill.g, fill.b, fill.a);
            map.fill_path(
                &path,
                &paint,
                tiny_skia::FillRule::Winding,
                Default::default(),
                None,
            );
        }
        if s.width > 0. && s.color.a > 0 {
            let c = s.color;
            paint.set_color_rgba8(c.r, c.g, c.b, c.a);
            map.stroke_path(
                &path,
                &paint,
                &tiny_skia::Stroke {
                    width: s.width * scale,
                    ..Default::default()
                },
                Default::default(),
                None,
            );
        }
        let b = Bitmap::new(RgbaImage::from_fn(n, n, |x, y| {
            let p = map.pixels()[(y * n + x) as usize].demultiply();
            Rgba([p.red(), p.green(), p.blue(), p.alpha()])
        }));
        let cost = b.cost();
        Some((origin, self.cache.insert(key, b, cost)))
    }
}

pub(super) struct GridImage {
    pub origin: PointF,
    pub visible: RectF,
    pub bitmap: Rc<Bitmap>,
}
#[derive(Default)]
pub(super) struct GridCache {
    last: Option<(GridDots, f32, Vec<GridImage>)>,
    moving: bool,
}

fn samples(first: f32, end: f32, spacing: f32, scale: f32) -> Vec<(f32, f32)> {
    (0..=((end - first) / spacing).max(0.).ceil() as usize)
        .map(|i| first + i as f32 * spacing)
        .take_while(|&x| x <= end)
        .flat_map(|x| {
            let a = (x - 0.5) * scale;
            let b = (x + 0.5) * scale;
            (a.floor() as i32..b.ceil() as i32)
                .map(move |i| (i as f32, b.min(i as f32 + 1.) - a.max(i as f32)))
        })
        .collect()
}

// Integer periods are tiled in both directions. For arbitrary zoom or
// fractional DPI pack horizontal scanlines into a single atlas per column,
// retaining exact centre positions instead of accumulating rounding error.
pub(super) fn grid(d: GridDots, scale: f32, moving: bool) -> (Vec<GridImage>, usize) {
    let mut rows = Vec::new();
    let xs = samples(d.first.x, d.viewport.right(), d.spacing, scale);
    let ys = samples(d.first.y, d.viewport.bottom(), d.spacing, scale);
    if xs.is_empty() || ys.is_empty() {
        return (rows, 0);
    }
    let (left, top) = (xs[0].0, ys[0].0);
    let width = (xs.last().unwrap().0 - left + 1.) as usize;
    let height = (ys.last().unwrap().0 - top + 1.) as usize;
    let c = d.color;
    let pixel = |alpha: f32| Rgba([c.r, c.g, c.b, (c.a as f32 * alpha).round() as u8]);
    let mut cost = 0;
    let step = d.spacing * scale;
    let repeat = (1..=16)
        .map(|n| step * n as f32)
        .find(|p| p.fract() == 0. && (1.0..=256.).contains(p));
    if let Some(period) = repeat {
        let side = 256 / period as usize * period as usize;
        let mut pixels = RgbaImage::new(side as u32, side as u32);
        for &(x, ax) in xs.iter().take_while(|(x, _)| *x < left + side as f32) {
            for &(y, ay) in ys.iter().take_while(|(y, _)| *y < top + side as f32) {
                pixels.put_pixel((x - left) as u32, (y - top) as u32, pixel(ax * ay));
            }
        }
        let bitmap = Rc::new(Bitmap::new(pixels));
        cost += bitmap.cost();
        for y in (0..height).step_by(side) {
            for x in (0..width).step_by(side) {
                let origin = PointF::new((left + x as f32) / scale, (top + y as f32) / scale);
                let visible = RectF::from_min_size(
                    origin,
                    Vec2F::new(side.min(width - x) as f32, side.min(height - y) as f32) / scale,
                );
                rows.push(GridImage {
                    origin,
                    visible,
                    bitmap: bitmap.clone(),
                });
            }
        }
    } else {
        let column = if moving { 4096 } else { 512 };
        let levels = if moving { 24 } else { 256 };
        for start in (0..width).step_by(column) {
            let x0 = left + start as f32;
            let w = (width - start).min(column) as u32;
            // Opacity is eight bit. No more than 256 distinct scanlines.
            let mut pixels = RgbaImage::new(w, levels);
            let mut offsets = [None; 256];
            let mut count = 0;
            let mut spans = Vec::with_capacity(ys.len());
            for &(y, ay) in &ys {
                let row = *offsets[(ay * (levels - 1) as f32).round() as usize].get_or_insert_with(
                    || {
                        for &(x, ax) in &xs {
                            if x >= x0 && x < x0 + w as f32 {
                                pixels.put_pixel((x - x0) as u32, count, pixel(ax * ay));
                            }
                        }
                        count += 1;
                        count - 1
                    },
                );
                spans.push((y, row));
            }
            let bitmap = Rc::new(Bitmap::new(pixels));
            cost += bitmap.cost();
            for (y, row) in spans {
                let origin = PointF::new(x0 / scale, (y - row as f32) / scale);
                let visible = RectF::from_min_size(
                    PointF::new(x0 / scale, y / scale),
                    Vec2F::new(w as f32, 1.) / scale,
                );
                rows.push(GridImage {
                    origin,
                    visible,
                    bitmap: bitmap.clone(),
                });
            }
        }
    }
    cost += rows.capacity() * size_of::<GridImage>();
    (rows, cost)
}
impl GridCache {
    pub fn motion(&mut self, yes: bool) {
        if self.moving != yes {
            self.last = None;
            self.moving = yes;
        }
    }
    pub fn paint(
        &mut self,
        window: &mut Window,
        d: GridDots,
        drops: &ImageDrops,
    ) -> Result<(), String> {
        let scale = window.scale_factor();
        let transient;
        let rows = if let Some((old, s, rows)) = &self.last
            && *old == d
            && *s == scale
        {
            rows
        } else {
            let (rows, cost) = grid(d, scale, self.moving);
            if cost <= budget::GRID {
                &self.last.insert((d, scale, rows)).2
            } else {
                transient = rows;
                &transient
            }
        };
        for row in rows {
            let (w, h) = row.bitmap.rgba.dimensions();
            let rect = RectF::from_min_size(row.origin, Vec2F::new(w as f32, h as f32) / scale);
            window
                .paint_image(
                    bounds(row.visible),
                    bounds(rect),
                    Default::default(),
                    row.bitmap.texture(drops),
                    0,
                    false,
                )
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    }
}
