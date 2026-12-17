//! Shared appearance drawing for the package editor and rotated circuit instances.
use crate::canvas::Canvas;
use egui::{Color32, Painter, Pos2, Shape, Stroke, Vec2, vec2};
use logisim_core::{Artwork, Facing, Geometry, Point, TextAnchor};

pub(crate) fn vector(p: Point) -> Vec2 {
    vec2(p.x as f32, p.y as f32)
}
pub(crate) fn rotate(f: Facing, p: Vec2) -> Vec2 {
    match f {
        Facing::East => p,
        Facing::South => vec2(-p.y, p.x),
        Facing::West => -p,
        Facing::North => vec2(p.y, -p.x),
    }
}
pub(crate) fn angle(f: Facing) -> f32 {
    match f {
        Facing::East => 0.0,
        Facing::South => std::f32::consts::FRAC_PI_2,
        Facing::West => std::f32::consts::PI,
        Facing::North => -std::f32::consts::FRAC_PI_2,
    }
}
fn color(c: [u8; 3]) -> Color32 {
    Color32::from_rgb(c[0], c[1], c[2])
}

pub(crate) fn outline(g: &Geometry) -> (Vec<Vec2>, bool) {
    let (path, closed) = logisim_editor::appearance::artwork::outline(g);
    (
        path.into_iter().map(crate::canvas::vector).collect(),
        closed,
    )
}
fn cross(a: Vec2, b: Vec2) -> f32 {
    a.x * b.y - a.y * b.x
}
/// Ear clipping handles concave artwork without assuming every polygon is convex.
fn triangles(points: &[Pos2]) -> Vec<[usize; 3]> {
    let mut indices: Vec<_> = (0..points.len()).collect();
    let mut out = vec![];
    let area: f32 = (0..points.len())
        .map(|i| {
            cross(
                points[i].to_vec2(),
                points[(i + 1) % points.len()].to_vec2(),
            )
        })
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
fn polygon_fill(points: &[Pos2], fill: Color32) -> Option<Shape> {
    if fill == Color32::TRANSPARENT || points.len() < 3 {
        return None;
    }
    let mut mesh = egui::epaint::Mesh::default();
    for point in points {
        mesh.colored_vertex(*point, fill);
    }
    for [a, b, c] in triangles(points) {
        mesh.add_triangle(a as u32, b as u32, c as u32);
    }
    (!mesh.indices.is_empty()).then(|| Shape::mesh(mesh))
}
pub(crate) fn fill_polygon(p: &Painter, points: &[Pos2], fill: Color32) {
    if let Some(shape) = polygon_fill(points, fill) {
        p.add(shape);
    }
}
pub(crate) fn paint(
    p: &Painter,
    canvas: &Canvas,
    art: &Artwork,
    map: impl Fn(Vec2) -> Vec2,
    text_angle: f32,
    contrast: Option<crate::theme::ArtworkContrast>,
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
        let style = crate::fonts::Text {
            text,
            font,
            color: fill,
            zoom: canvas.camera.zoom,
            angle: text_angle,
        };
        let galley = style.layout(p);
        let shift = match anchor {
            TextAnchor::Start => 0.0,
            TextAnchor::Middle => galley.size().x * 0.5,
            TextAnchor::End => galley.size().x,
        };
        let offset = vec2(-shift, -f32::from(font.size) * canvas.camera.zoom);
        let rot = egui::emath::Rot2::from_angle(text_angle);
        let origin = canvas.screen_vec(map(vector(*at))) + rot * offset;
        style.paint_galley(p, origin, galley);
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
            Shape::closed_line(points, stroke)
        } else {
            Shape::line(points, stroke)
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
            Stroke::new(width, rim.color),
            closed || stroke.is_none(),
        ));
        if !closed && mesh.is_some() && stroke.is_some() {
            // Filling an open path implicitly closes its last edge, without an author stroke there.
            p.line_segment(
                [points[0], points[points.len() - 1]],
                Stroke::new(2. * rim.width, rim.color),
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
fn hit(art: &Artwork, at: Vec2, tolerance: f32) -> bool {
    logisim_editor::appearance::artwork::hit(art, crate::canvas::logical(at), tolerance)
}
#[cfg(test)]
mod tests;
