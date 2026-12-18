//! Ordered, transparent, device-pixel component tiles. Never combine ink
//! across an intervening live op, even for overlapping component bodies.
use super::*;
use crate::{
    export,
    raster::{Cache, Texture, texture},
};
use logisim_core::Id;
use std::sync::Arc;

const NORMAL_ZOOM: f32 = 0.75;

const ZOOMS: &[f32] = &[
    0.2, 0.25, 0.35, 0.5, 0.65, 0.8, 1., 1.25, 1.5, 2., 2.5, 3., 4.,
];

struct Body {
    zoom: f32,
    visible_at: std::ops::Range<f32>,
    bytes: usize,
    offset: Vec2F,
    size: Vec2F,
    texture: Texture,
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
    pub(super) fn low_zoom(&self) -> bool {
        self.enabled && self.viewport.camera.zoom < NORMAL_ZOOM
    }
    fn budget(&self) -> usize {
        if self.low_zoom() {
            budget::SMALL_BODIES
        } else {
            budget::BODIES
        }
    }

    fn stamp(&mut self, entry: &Body, position: PointF) -> RectF {
        let ratio = self.viewport.camera.zoom / entry.zoom;
        let rect = RectF::from_min_size(position + entry.offset * ratio, entry.size * ratio);
        if rect.intersects(self.viewport.rect) {
            self.frame_bytes += entry.bytes;
            self.order.push(Stamp {
                index: self.start,
                rect,
                image: entry.texture.image.clone(),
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
            b.cache.clear();
            self.wires.take();
            b.key = Some(key);
        }
        if viewport.camera.zoom != b.viewport.camera.zoom
            || viewport.camera.offset != b.viewport.camera.offset
            || viewport.rect != b.viewport.rect
        {
            self.wires.borrow_mut().invalidate();
        }
        b.viewport = viewport;
        if b.low_zoom() {
            b.cache.trim_to(budget::SMALL_BODIES);
        } else {
            self.wires.take();
        }
        // Inverse wheel steps can return one float above Fit (0.20000002).
        // Keep the original tiles instead of rebuilding the sheet at 25%.
        let requested = viewport.camera.zoom;
        b.bucket = ZOOMS
            .iter()
            .copied()
            .find(|&z| z >= requested || (z < NORMAL_ZOOM && z.next_up() == requested));
    }
    pub(super) fn geometry(&self, generation: u64) {
        let mut b = self.retained.borrow_mut();
        if b.generation != generation {
            b.cache.clear();
            self.wires.take();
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
        if !entry.visible_at.contains(&b.viewport.camera.zoom)
            || b.frame_bytes + entry.bytes > b.budget()
        {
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
        // A body is rasterized at the bucket's upper resolution, but labels
        // must be filtered at the actual display scale. Reuse the tile only
        // while every label stays on the same side of the visibility floor.
        let mut visible_at = NORMAL_ZOOM..f32::INFINITY;
        if b.low_zoom() {
            visible_at = 0.0..NORMAL_ZOOM;
            ops.extract_if(start.., |op| {
                let DrawOp::Text(label) = op else {
                    return false;
                };
                let em = label.font.size * self.scale();
                let current = b.viewport.camera.zoom;
                let threshold = current * (crate::text::MIN_LIVE_EM / em);
                if em < crate::text::MIN_LIVE_EM {
                    visible_at.end = visible_at.end.min(threshold.max(current.next_up()));
                    true
                } else {
                    visible_at.start = visible_at.start.max(threshold);
                    false
                }
            })
            .for_each(drop);
        }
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
        if b.frame_bytes + bytes > b.budget() {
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
                visible_at,
                bytes,
                offset: offset / self.scale(),
                size: size / self.scale(),
                texture: texture(&map, &self.drops),
            },
            bytes,
        );
        let budget = b.budget();
        b.cache.trim_to(budget);
        ops.truncate(start);
        b.stamp(&entry, position);
    }
}
