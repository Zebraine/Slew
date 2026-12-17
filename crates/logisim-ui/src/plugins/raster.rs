//! Full-frame textures are reused across snapshots; no uploads for unchanged images.
use egui::{Painter, TextureHandle, TextureOptions, epaint::Mesh};
use logisim_core::{Id, plugin::api::raster::Image};
use logisim_editor::scene::ImageOp;
use std::{collections::BTreeMap, sync::Arc};
#[cfg(test)]
mod tests;
#[derive(Clone)]
struct Entry {
    image: Arc<Image>,
    texture: TextureHandle,
    touched: u64,
}
#[derive(Clone, Default)]
struct Cache {
    entries: BTreeMap<Id, Entry>,
    frame: u64,
}

fn texture(ctx: &egui::Context, id: Id, image: &Arc<Image>) -> TextureHandle {
    let key = egui::Id::unique("plugin-raster-textures");
    let frame = ctx.cumulative_frame_nr();
    let entry = ctx.data_mut(|data| {
        let cache = data.get_temp_mut_or_default::<Cache>(key);
        if cache.frame != frame {
            cache
                .entries
                .retain(|_, e| e.touched.saturating_add(1) >= frame);
            cache.frame = frame;
        }
        cache.entries.remove(&id)
    });
    let texture = match entry {
        Some(mut old) => {
            if !Arc::ptr_eq(&old.image, image) {
                old.texture.set(
                    egui::ColorImage::from_rgba_unmultiplied(
                        [image.width as usize, image.height as usize],
                        &image.pixels,
                    ),
                    TextureOptions::NEAREST,
                );
            }
            old.texture
        }
        None => ctx.load_texture(
            "plugin raster",
            egui::ColorImage::from_rgba_unmultiplied(
                [image.width as usize, image.height as usize],
                &image.pixels,
            ),
            TextureOptions::NEAREST,
        ),
    };
    ctx.data_mut(|data| {
        data.get_temp_mut_or_default::<Cache>(key).entries.insert(
            id,
            Entry {
                image: Arc::clone(image),
                texture: texture.clone(),
                touched: frame,
            },
        );
    });
    texture
}
pub(crate) fn draw(p: &Painter, op: &ImageOp) {
    if !p.is_visible() {
        return;
    }
    let texture = texture(p.ctx(), op.component, &op.image);
    let mut mesh = Mesh::with_texture(texture.id());
    for (corner, uv) in op
        .corners
        .into_iter()
        .zip([[0., 0.], [1., 0.], [1., 1.], [0., 1.]])
    {
        mesh.vertices.push(egui::epaint::Vertex {
            pos: crate::canvas::position(corner),
            uv: uv.into(),
            color: crate::theme::color(op.tint),
        });
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    p.add(mesh);
}
