//! Appearance drawing for both the package editor and rotated circuit instances.
use super::*;
pub(super) use crate::appearance::artwork::{outline, vector};
use logisim_core::{Artwork, Geometry, TextAnchor};

pub(super) fn rotate(f: Facing, p: Vec2F) -> Vec2F {
    Rotation::facing(f).rotate(p)
}
fn color(c: [u8; 3]) -> Rgba8 {
    Rgba8::from_rgb(c[0], c[1], c[2])
}

fn cross(a: Vec2F, b: Vec2F) -> f32 {
    a.x * b.y - a.y * b.x
}
/// Ear clipping handles concave artwork without assuming every polygon is convex.
fn triangles(points: &[PointF]) -> Vec<[usize; 3]> {
    let mut indices: Vec<_> = (0..points.len()).collect();
    let mut out = vec![];
    let area: f32 = (0..points.len())
        .map(|i| cross(points[i].to_vec(), points[(i + 1) % points.len()].to_vec()))
        .sum();
    let sign = area.signum();
    if sign == 0.0 {
        return out;
    }
    while indices.len() > 2 {
        let mut found = false;
        for i in 0..indices.len() {
            let [a, b, c] = [
                indices[(i + indices.len() - 1) % indices.len()],
                indices[i],
                indices[(i + 1) % indices.len()],
            ];
            let (pa, pb, pc) = (points[a], points[b], points[c]);
            if cross(pb - pa, pc - pb) * sign <= 0.0001 {
                continue;
            }
            let contains = indices
                .iter()
                .copied()
                .filter(|v| ![a, b, c].contains(v))
                .any(|v| {
                    let p = points[v];
                    cross(pb - pa, p - pa) * sign >= 0.0
                        && cross(pc - pb, p - pb) * sign >= 0.0
                        && cross(pa - pc, p - pc) * sign >= 0.0
                });
            if !contains {
                out.push([a, b, c]);
                indices.remove(i);
                found = true;
                break;
            }
        }
        if !found {
            break;
        }
    }
    out
}
fn polygon_fill(points: &[PointF], fill: Rgba8) -> Option<DrawOp> {
    if fill == Rgba8::TRANSPARENT || points.len() < 3 {
        return None;
    }
    let indices = triangles(points);
    (!indices.is_empty()).then(|| DrawOp::Triangles {
        points: points.to_vec(),
        indices,
        fill,
    })
}
pub(super) fn fill_polygon(p: &Painter, points: &[PointF], fill: Rgba8) {
    if let Some(shape) = polygon_fill(points, fill) {
        p.add(shape);
    }
}
pub(super) fn paint(
    p: &Painter,
    canvas: &Viewport,
    art: &Artwork,
    map: impl Fn(Vec2F) -> Vec2F,
    rotation: Rotation,
    contrast: Option<ArtworkContrast>,
) {
    if let Geometry::Text {
        at,
        text,
        font,
        anchor,
    } = &art.geometry
    {
        let Some(fill) = art.paint.fill else {
            return;
        };
        let fill = color(fill);
        let style = Label {
            text,
            font,
            color: fill,
            zoom: canvas.camera.zoom,
            rotation,
        };
        let mut op = style.op(canvas.screen_vec(map(vector(*at))), Align::LeftTop);
        let size = p.measure(&op).size;
        let shift = match anchor {
            TextAnchor::Start => 0.0,
            TextAnchor::Middle => size.x * 0.5,
            TextAnchor::End => size.x,
        };
        let offset = vec2(-shift, -f32::from(font.size) * canvas.camera.zoom);
        op.anchor = op.anchor + rotation.rotate(offset);
        p.add(DrawOp::Text(op));
        return;
    }
    let (outline, closed) = outline(&art.geometry);
    let points: Vec<_> = outline
        .into_iter()
        .map(|v| canvas.screen_vec(map(v)))
        .collect();
    if points.len() < 2 {
        return;
    }
    let fill = art.paint.fill.map(color);
    let mesh = fill.and_then(|ink| polygon_fill(&points, ink));
    let stroke = art
        .paint
        .stroke
        .map(|ink| Stroke::new(f32::from(art.paint.width) * canvas.camera.zoom, color(ink)));
    let path = |points, stroke, closed| {
        if closed {
            DrawOp::closed_line(points, stroke)
        } else {
            DrawOp::line(points, stroke)
        }
    };
    if let Some(contrast) = contrast
        && (stroke.is_some() || mesh.is_some())
        && stroke.is_none_or(|s| contrast.low_contrast(s.color))
        && (mesh.is_none() || fill.is_none_or(|c| contrast.low_contrast(c)))
    {
        let rim = contrast.edge;
        // Painting first leaves exactly one pixel outside the authored stroke or fill.
        let width = stroke.map_or(0., |s| s.width) + 2. * rim.width;
        p.add(path(
            points.clone(),
            Stroke { width, ..rim },
            closed || stroke.is_none(),
        ));
        if !closed && mesh.is_some() && stroke.is_some() {
            // Filling an open path implicitly closes its last edge, without an author stroke there.
            p.line_segment(
                [points[0], points[points.len() - 1]],
                Stroke {
                    width: 2. * rim.width,
                    ..rim
                },
            );
        }
    }
    if let Some(mesh) = mesh {
        p.add(mesh);
    }
    if let Some(stroke) = stroke {
        p.add(path(points, stroke, closed));
    }
}

#[cfg(test)]
mod tests;
