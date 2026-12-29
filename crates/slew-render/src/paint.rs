//! All backends replay the same logical paths. Stroke placement is resolved
//! here, while contrast rims are already device-adjusted by the editor.
use crate::{
    raster::{Bitmap, RasterCache},
    text::{RasterMode, TextSystem},
};
use slew_editor::{
    PointF, RectF, Rgba8, Vec2F,
    scene::{DashPattern, DrawOp, GridDots, Placement, Stroke},
};
use std::rc::Rc;
use tiny_skia::{Path, PathBuilder, Rect};

/// Snap once in frame-local device pixels, after text rotation and alignment.
pub(crate) fn physical_origin(origin: PointF, viewport: RectF, scale: f32) -> Vec2F {
    let p = (origin - viewport.min) * scale;
    Vec2F::new(p.x.round(), p.y.round())
}

pub trait Target {
    const TEXT_MODE: RasterMode = RasterMode::Exact;
    fn text_mode(&self) -> RasterMode {
        Self::TEXT_MODE
    }
    fn clip(&mut self, rect: RectF);
    /// Consume a prefix without crossing a clip, stamp or other primitive.
    fn lines(&mut self, _ops: &[DrawOp], _clip: RectF) -> usize {
        0
    }
    // CPU export keeps the original path replay, including antialiasing.
    fn solid(&mut self, _bounds: RectF, _fill: Rgba8, _stroke: Stroke, _offset: f32) -> bool {
        false
    }
    /// Non-dashed rectangles. By default only square corners use the solid fast path.
    fn rectangle(
        &mut self,
        bounds: RectF,
        radius: f32,
        fill: Rgba8,
        stroke: Stroke,
        offset: f32,
    ) -> bool {
        radius == 0. && self.solid(bounds, fill, stroke, offset)
    }
    fn circle(&mut self, _center: PointF, _radius: f32, _fill: Rgba8, _stroke: Stroke) -> bool {
        false
    }
    fn grid(&mut self, _dots: GridDots) -> bool {
        false
    }
    fn path(&mut self, path: &Path, color: Rgba8, stroke: Option<Stroke>);
    fn bitmap(&mut self, origin: PointF, bitmap: &Rc<Bitmap>);
    fn bitmap_scaled(&mut self, dest: RectF, bitmap: &Rc<Bitmap>);
}

pub fn dash(pattern: DashPattern) -> Vec<f32> {
    let (dashes, gaps) = pattern.segments();
    dashes
        .iter()
        .zip(gaps)
        .flat_map(|(&a, &b)| [a, b])
        .collect()
}

fn line(points: &[PointF], closed: bool) -> Option<Path> {
    let (start, rest) = points.split_first()?;
    let mut p = PathBuilder::new();
    p.move_to(start.x, start.y);
    for v in rest {
        p.line_to(v.x, v.y)
    }
    if closed {
        p.close()
    }
    p.finish()
}

pub(crate) fn rect(r: RectF) -> Option<Rect> {
    Rect::from_ltrb(r.left(), r.top(), r.right(), r.bottom())
}

fn rounded(bounds: RectF, radius: f32) -> Option<Path> {
    let r = rect(bounds)?;
    let d = radius.min(r.width() * 0.5).min(r.height() * 0.5);
    if d <= 0. {
        return Some(PathBuilder::from_rect(r));
    }
    let (x, y, w, h) = (r.left(), r.top(), r.right(), r.bottom());
    // Control point inset for a circular quarter arc.
    let k = d * (1. - 0.5522848);
    let mut p = PathBuilder::new();
    p.move_to(x + d, y);
    p.line_to(w - d, y);
    p.cubic_to(w - k, y, w, y + k, w, y + d);
    p.line_to(w, h - d);
    p.cubic_to(w, h - k, w - k, h, w - d, h);
    p.line_to(x + d, h);
    p.cubic_to(x + k, h, x, h - k, x, h - d);
    p.line_to(x, y + d);
    p.cubic_to(x, y + k, x + k, y, x + d, y);
    p.close();
    p.finish()
}

fn shape(out: &mut impl Target, path: Option<Path>, fill: Rgba8, s: Stroke) {
    if let Some(path) = path {
        if fill.a > 0 {
            out.path(&path, fill, None)
        }
        if s.width > 0. && s.color.a > 0 {
            out.path(&path, s.color, Some(s))
        }
    }
}

/// Solid strokes use butt caps. Expand across the axis only, so two
/// adjoining segments still meet at their exact shared endpoint.
pub fn segment([a, b]: [PointF; 2], stroke: Stroke) -> Option<RectF> {
    if stroke.dash.is_some() || a == b || (a.x != b.x && a.y != b.y) || stroke.width <= 0. {
        return None;
    }
    let half = stroke.width * 0.5;
    let offset = if a.x == b.x {
        Vec2F::new(half, 0.)
    } else {
        Vec2F::new(0., half)
    };
    let r = RectF::from_points(a, b);
    Some(RectF::from_min_max(r.min - offset, r.max + offset))
}

fn polyline(out: &mut impl Target, points: &[PointF], closed: bool, stroke: Stroke) {
    if !closed
        && let [a, b] = points
        && let Some(r) = segment([*a, *b], stroke)
        && out.solid(r, stroke.color, Stroke::default(), 0.)
    {
        return;
    }
    shape(out, line(points, closed), Rgba8::TRANSPARENT, stroke)
}

fn oval(out: &mut impl Target, center: PointF, radii: Vec2F, fill: Rgba8, stroke: Stroke) {
    let path = rect(RectF::from_center_size(center, radii * 2.)).and_then(PathBuilder::from_oval);
    shape(out, path, fill, stroke);
}

pub(crate) fn replay<T: Target>(
    out: &mut T,
    ops: &[DrawOp],
    viewport: RectF,
    scale: f32,
    text: &mut TextSystem,
    rasters: &mut RasterCache,
) -> Result<(), &'static str> {
    let mut clip = viewport;
    let mut parents = Vec::new();
    let mut error = None;
    out.clip(clip);
    let mut remaining = ops;
    while let Some((op, rest)) = remaining.split_first() {
        let run = remaining;
        remaining = rest;
        match op {
            DrawOp::PushClip(r) => {
                parents.push(clip);
                clip = clip.intersect(*r);
                out.clip(clip);
            }
            DrawOp::PopClip => {
                clip = parents.pop().ok_or("Unmatched PopClip")?;
                out.clip(clip);
            }
            _ if clip.width() <= 0. || clip.height() <= 0. => continue,
            DrawOp::Line { points, stroke } => {
                let consumed = out.lines(run, clip);
                if consumed == 0 {
                    polyline(out, points, false, *stroke);
                } else {
                    remaining = &run[consumed..];
                }
            }
            DrawOp::Path {
                points,
                closed,
                stroke,
            } => polyline(out, points, *closed, *stroke),
            DrawOp::Convex {
                points,
                fill,
                stroke,
            } => shape(out, line(points, true), *fill, *stroke),
            DrawOp::Triangles {
                points,
                indices,
                fill,
            } => {
                let mut path = PathBuilder::new();
                for &[i, j, k] in indices {
                    let [Some(a), Some(b), Some(c)] = [i, j, k].map(|i| points.get(i)) else {
                        return Err("Invalid triangle index");
                    };
                    path.move_to(a.x, a.y);
                    path.line_to(b.x, b.y);
                    path.line_to(c.x, c.y);
                    path.close();
                }
                shape(out, path.finish(), *fill, Stroke::default());
            }
            DrawOp::Rect {
                rect,
                radius,
                fill,
                stroke,
            } => {
                let offset = match stroke.placement {
                    Placement::Inside => -0.5 * stroke.width,
                    Placement::Middle => 0.,
                    Placement::Outside => 0.5 * stroke.width,
                };
                if stroke.dash.is_none() && out.rectangle(*rect, *radius, *fill, *stroke, offset) {
                    continue;
                }
                if fill.a > 0 {
                    shape(out, rounded(*rect, *radius), *fill, Stroke::default());
                }
                if stroke.width > 0. {
                    let r = if *radius > 0. { radius + offset } else { 0. };
                    if rect.width().min(rect.height()) <= -2. * offset {
                        shape(
                            out,
                            rounded(*rect, *radius),
                            stroke.color,
                            Stroke::default(),
                        );
                    } else {
                        shape(
                            out,
                            rounded(rect.expand(offset), r),
                            Rgba8::TRANSPARENT,
                            *stroke,
                        );
                    }
                }
            }
            DrawOp::Circle {
                center,
                radius,
                fill,
                stroke,
            } => {
                if !out.circle(*center, *radius, *fill, *stroke) {
                    oval(out, *center, Vec2F::splat(*radius), *fill, *stroke)
                }
            }
            DrawOp::Ellipse {
                center,
                radii,
                fill,
                stroke,
            } => oval(out, *center, *radii, *fill, *stroke),
            DrawOp::Grid(grid) => {
                if !grid.spacing.is_finite() || grid.spacing < 1. {
                    return Err("Invalid grid spacing");
                }
                if out.grid(*grid) {
                    continue;
                }
                let mut batch = PathBuilder::new();
                for (i, p) in grid.centers().enumerate() {
                    if i % 1024 == 0 && i != 0 {
                        shape(out, batch.finish(), grid.color, Stroke::default());
                        batch = PathBuilder::new();
                    }
                    if let Some(dot) = Rect::from_xywh(p.x - 0.5, p.y - 0.5, 1., 1.) {
                        batch.push_rect(dot)
                    }
                }
                shape(out, batch.finish(), grid.color, Stroke::default());
            }
            DrawOp::Image(image) => rasters.draw(image, clip, scale, |p, b| out.bitmap(p, b)),
            DrawOp::Text(label) => {
                let ink = match text.label(label, scale, out.text_mode()) {
                    Ok(ink) => ink,
                    Err(e) => {
                        // Keep the remaining live canvas usable. Export will
                        // reject the incomplete frame when replay finishes.
                        error = Some(e);
                        continue;
                    }
                };
                for (dest, bitmap) in ink.destinations(label, scale) {
                    if dest.intersects(clip) {
                        out.bitmap_scaled(dest, bitmap);
                    }
                }
            }
        }
    }
    if parents.is_empty() {
        error.map_or(Ok(()), Err)
    } else {
        Err("Unclosed scene clip")
    }
}
