//! Ordered, transparent, device-pixel component tiles. Never combine ink
//! across an intervening live op, even for overlapping component bodies.
use super::*;
use crate::{
    export,
    raster::{Cache, texture},
};
use logisim_core::Id;
use std::sync::Arc;

struct Body {
    zoom: f32,
    preview: bool,
    phase: Vec2F,
    offset: Vec2F,
    size: Vec2F,
    image: Arc<gpui::RenderImage>,
}
pub(super) struct Stamp {
    pub index: usize,
    pub rect: RectF,
    pub image: Arc<gpui::RenderImage>,
}
#[derive(Default)]
pub(super) struct Bodies {
    enabled: bool,
    frame_bytes: usize,
    key: Option<(Id, ResolvedTheme, logisim_editor::Language, bool, u32)>,
    generation: u64,
    cache: Cache<Id, Body, 4096, { budget::BODIES }>,
    pub order: Vec<Stamp>,
    start: usize,
    viewport: Viewport,
}
fn phase(p: PointF, s: f32) -> Vec2F {
    Vec2F::new((p.x * s).rem_euclid(1.), (p.y * s).rem_euclid(1.))
}
impl GpuiCanvasSink {
    pub(crate) fn enable_retention(&self, yes: bool) {
        let mut b = self.retained.borrow_mut();
        b.order.clear();
        b.frame_bytes = 0;
        b.enabled = yes;
    }
    pub(super) fn prepare_bodies(
        &self,
        editor: &Editor<impl ProjectObserver>,
        settings: &Settings,
        viewport: Viewport,
    ) {
        let mut b = self.retained.borrow_mut();
        if !b.enabled {
            return;
        }
        let key = (
            editor.session.context.active,
            self.theme(settings),
            settings.language,
            editor.display.dark_artwork_contrast,
            self.scale().to_bits(),
        );
        if b.key != Some(key) {
            b.cache = Cache::default();
            b.key = Some(key);
        }
        b.viewport = viewport;
    }
    pub(super) fn geometry(&self, generation: u64) {
        let mut b = self.retained.borrow_mut();
        if b.generation != generation {
            b.cache = Cache::default();
            b.generation = generation;
        }
    }
    pub(super) fn try_body(&self, id: Id, position: PointF) -> Option<RectF> {
        let mut b = self.retained.borrow_mut();
        if !b.enabled {
            return None;
        }
        b.start = self.ops.borrow().len();
        let entry = b.cache.get(&id)?;
        let bytes = (entry.size.x * self.scale()).round() as usize
            * (entry.size.y * self.scale()).round() as usize
            * 4;
        if b.frame_bytes + bytes > budget::BODIES {
            return None;
        }
        let ratio = b.viewport.camera.zoom / entry.zoom;
        let moving = self.text.borrow().moving;
        if !(if moving {
            (0.65..=1.55).contains(&ratio)
        } else {
            !entry.preview && ratio == 1. && phase(position, self.scale()) == entry.phase
        }) {
            return None;
        }
        let rect = RectF::from_min_size(position + entry.offset * ratio, entry.size * ratio);
        if rect.intersects(b.viewport.rect) {
            b.frame_bytes += bytes;
            let index = b.start;
            b.order.push(Stamp {
                index,
                rect,
                image: entry.image.clone(),
            });
        }
        Some(rect)
    }
    pub(super) fn record_body(&self, id: Id, position: PointF) {
        let mut b = self.retained.borrow_mut();
        if !b.enabled {
            return;
        }
        let mut ops = self.ops.borrow_mut();
        let start = b.start;
        let body = &ops[start..];
        if body.is_empty() {
            return;
        }
        let r = body
            .iter()
            .fold(RectF::EMPTY, |r, op| r.union(op.bounds(self)));
        if !r.is_finite() || !r.intersects(b.viewport.rect) {
            return;
        }
        let s = self.scale();
        let left = (r.left() * s).floor() - 2.;
        let top = (r.top() * s).floor() - 2.;
        let size = Vec2F::new(
            (r.right() * s).ceil() + 2. - left,
            (r.bottom() * s).ceil() + 2. - top,
        );
        if size.x.max(size.y) > 512. || size.x * size.y > 65536. {
            return;
        }
        let bytes = size.x as usize * size.y as usize * 4;
        if b.frame_bytes + bytes > budget::BODIES {
            return;
        }
        let origin = PointF::new(left / s, top / s);
        let rect = RectF::from_min_size(origin, size / s);
        let Ok(map) = export::render_sized(self, rect, body, size.x as u32, size.y as u32) else {
            return;
        };
        b.frame_bytes += bytes;
        let image = texture(&map);
        let zoom = b.viewport.camera.zoom;
        b.cache.insert(
            id,
            Body {
                phase: phase(position, s),
                zoom,
                preview: self.text.borrow().moving,
                offset: origin - position,
                size: size / s,
                image: image.clone(),
            },
            map.data().len(),
        );
        ops.truncate(start);
        b.order.push(Stamp {
            index: start,
            rect,
            image,
        });
    }
}
