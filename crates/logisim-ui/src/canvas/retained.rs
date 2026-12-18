//! Ordered, transparent, device-pixel component tiles. Never combine ink
//! across an intervening live op, even for overlapping component bodies.
use super::*;
use crate::{
    export,
    raster::{Cache, texture},
};
use logisim_core::Id;
use std::sync::Arc;

const ZOOMS: &[f32] = &[
    0.2, 0.25, 0.35, 0.5, 0.65, 0.8, 1., 1.25, 1.5, 2., 2.5, 3., 4.,
];

struct Body {
    zoom: f32,
    bytes: usize,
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
    cache: Cache<(Id, u32), Body, 4096, { budget::BODIES }>,
    pub order: Vec<Stamp>,
    start: usize,
    viewport: Viewport,
    bucket: Option<f32>,
}
impl Bodies {
    fn stamp(&mut self, entry: &Body, position: PointF) -> RectF {
        let ratio = self.viewport.camera.zoom / entry.zoom;
        let rect = RectF::from_min_size(position + entry.offset * ratio, entry.size * ratio);
        if rect.intersects(self.viewport.rect) {
            self.frame_bytes += entry.bytes;
            self.order.push(Stamp {
                index: self.start,
                rect,
                image: entry.image.clone(),
            });
        }
        rect
    }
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
        b.bucket = ZOOMS.iter().copied().find(|&z| z >= viewport.camera.zoom);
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
        let zoom = b.bucket?;
        let entry = b.cache.get(&(id, zoom.to_bits()))?;
        if b.frame_bytes + entry.bytes > budget::BODIES {
            return None;
        }
        Some(b.stamp(&entry, position))
    }
    pub(super) fn record_body(&self, id: Id, position: PointF) {
        let mut b = self.retained.borrow_mut();
        if !b.enabled {
            return;
        }
        let Some(zoom) = b.bucket else { return };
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
        // Rasterize the whole display list at the upper zoom. Quantize only
        // the tile edges relative to the component, independent of pan.
        let scale = self.scale() * (zoom / b.viewport.camera.zoom);
        let min = (r.min - position) * scale;
        let max = (r.max - position) * scale;
        let offset = Vec2F::new(min.x.floor(), min.y.floor()) - Vec2F::splat(2.);
        let size = Vec2F::new(max.x.ceil(), max.y.ceil()) + Vec2F::splat(2.) - offset;
        if size.x.max(size.y) > 512. || size.x * size.y > 65536. {
            return;
        }
        let bytes = size.x as usize * size.y as usize * 4;
        if b.frame_bytes + bytes > budget::BODIES {
            return;
        }
        let rect = RectF::from_min_size(position + offset / scale, size / scale);
        let Ok(map) = export::render_sized(self, rect, body, size.x as u32, size.y as u32, scale)
        else {
            return;
        };
        let entry = b.cache.insert(
            (id, zoom.to_bits()),
            Body {
                zoom,
                bytes,
                offset: offset / self.scale(),
                size: size / self.scale(),
                image: texture(&map),
            },
            bytes,
        );
        ops.truncate(start);
        b.stamp(&entry, position);
    }
}
