//! Normalized document geometry, rasterized for the current display density and theme.
//! Running signals and canvas camera changes never touch this cache.
use crate::theme;
use egui::{ColorImage, Painter, Pos2, Rect, Stroke, StrokeKind, TextureHandle, Vec2, pos2};
use logisim_core::{Circuit, Id, Project};
use logisim_editor::{
    drawing::thumbnails::{SIZE as LOGICAL_SIZE, Thumbnail},
    scene::DrawOp,
};
use std::collections::BTreeMap;
pub(crate) const SIZE: Vec2 = Vec2::new(LOGICAL_SIZE.x, LOGICAL_SIZE.y);

#[derive(Default)]
pub(crate) struct Thumbnails {
    epoch: u64,
    entries: BTreeMap<Id, Preview>,
}

struct Preview {
    geometry: Thumbnail,
    texture: Option<((f32, crate::ThemeMode), TextureHandle)>,
}

impl Thumbnails {
    /// Called only at document transaction boundaries. Carry unchanged definitions
    /// into the next epoch, including a definition whose row was merely renamed.
    pub fn advance(&mut self, before: &Project, after: &Project) {
        self.epoch += 1;
        self.entries.retain(|id,_| matches!((before.circuit(*id),after.circuit(*id)),(Some(a),Some(b)) if a.circuit==b.circuit));
    }

    pub fn paint(
        &mut self,
        p: &Painter,
        id: Id,
        circuit: &Circuit,
        rect: Rect,
        active: bool,
    ) -> bool {
        let preview = self
            .entries
            .entry(id)
            .or_insert_with(|| Preview::new(circuit));
        let density = p.pixels_per_point();
        let paint = theme::palette(p.ctx());
        let key = (density, paint.mode);
        if !matches!(preview.texture,Some((k,_)) if k==key) {
            let texture = p.ctx().load_texture(
                format!("circuit-{id}-{}", self.epoch),
                preview.image(density, paint),
                egui::TextureOptions::LINEAR,
            );
            preview.texture = Some((key, texture));
        }
        let texture = &preview.texture.as_ref().expect("rasterized preview").1;
        p.image(
            texture.id(),
            rect,
            Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
            egui::Color32::WHITE,
        );
        p.rect_stroke(
            rect,
            3,
            Stroke::new(
                1.0,
                if active {
                    theme::colors(p.ctx()).base
                } else {
                    paint.border
                },
            ),
            StrokeKind::Inside,
        );
        preview.geometry.missing
    }
}

impl Preview {
    fn new(circuit: &Circuit) -> Self {
        Self {
            geometry: Thumbnail::new(circuit),
            texture: None,
        }
    }

    fn image(&self, density: f32, paint: &theme::Palette) -> ColorImage {
        let size = (SIZE * density).round().max(Vec2::splat(1.0));
        let mut image = ColorImage::filled([size.x as usize, size.y as usize], paint.surface);
        let spacing = (6.0 * density).round().max(1.0) as usize;
        for y in (spacing / 2..image.size[1]).step_by(spacing) {
            for x in (spacing / 2..image.size[0]).step_by(spacing) {
                image[(x, y)] = paint.border;
            }
        }
        for op in self.geometry.lines(paint.mode) {
            let DrawOp::Line { points, stroke } = op else {
                unreachable!("thumbnail strokes")
            };
            let [a, b] = points.map(crate::canvas::position);
            let radius = stroke.width * 0.5 * density;
            let color = theme::color(stroke.color);
            let (a, b) = (a * density, b * density);
            let bounds = Rect::from_two_pos(a, b).expand(radius + 0.5);
            let delta = b - a;
            let length = delta.length_sq().max(f32::EPSILON);
            for y in bounds.top() as usize..(bounds.bottom().ceil() as usize).min(image.size[1]) {
                for x in bounds.left() as usize..(bounds.right().ceil() as usize).min(image.size[0])
                {
                    let offset = pos2(x as f32 + 0.5, y as f32 + 0.5) - a;
                    let distance =
                        (offset - delta * (offset.dot(delta) / length).clamp(0.0, 1.0)).length();
                    let coverage = (radius + 0.5 - distance).clamp(0.0, 1.0);
                    image[(x, y)] = image[(x, y)].lerp_to_gamma(color, coverage);
                }
            }
        }
        image
    }
}

#[cfg(test)]
mod tests;
