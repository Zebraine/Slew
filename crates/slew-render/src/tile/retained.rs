//! Ordered, transparent, device-pixel component tiles. Never combine ink
//! across an intervening live op, even for overlapping component bodies.
use super::Wires;
use crate::{
    SceneSink, cpu,
    raster::{Bitmap, Cache, budget},
};
use slew_core::Id;
use slew_editor::{
    Editor, PointF, RectF, ResolvedTheme, Settings, Vec2F,
    drawing::Viewport,
    editor::ProjectObserver,
    scene::{DetailPolicy, DrawOp},
};
use std::rc::Rc;

/// A cache entry owns the release guard. Stamps hold only the handle needed
/// for submission, so eviction can schedule release even during prepaint.
pub trait RetainedTexture {
    type Handle;
    fn handle(&self) -> Self::Handle;
}

impl RetainedTexture for Rc<Bitmap> {
    type Handle = Self;

    fn handle(&self) -> Self {
        self.clone()
    }
}

const NORMAL_ZOOM: f32 = DetailPolicy::NORMAL_ZOOM;

const ZOOMS: &[f32] = &[
    0.2, 0.25, 0.35, 0.5, 0.65, 0.8, 1., 1.25, 1.5, 2., 2.5, 3., 4.,
];

struct Body<T> {
    zoom: f32,
    visible_at: std::ops::Range<f32>,
    bytes: usize,
    offset: Vec2F,
    size: Vec2F,
    texture: T,
}
#[derive(Clone)]
pub struct Stamp<T> {
    pub index: usize,
    pub rect: RectF,
    pub texture: T,
}

impl PartialEq for Stamp<Rc<Bitmap>> {
    fn eq(&self, other: &Self) -> bool {
        self.index == other.index
            && self.rect == other.rect
            && Rc::ptr_eq(&self.texture, &other.texture)
    }
}
pub struct Bodies<T: RetainedTexture> {
    enabled: bool,
    hidden_em: f32,
    detail: DetailPolicy,
    frame_bytes: usize,
    key: Option<(Id, ResolvedTheme, slew_editor::Language, bool, u32)>,
    generation: u64,
    cache: Cache<(Id, u32), Body<T>, 4096, { budget::BODIES }>,
    pub order: Vec<Stamp<T::Handle>>,
    start: usize,
    viewport: Viewport,
    bucket: Option<f32>,
}
impl<T: RetainedTexture> Default for Bodies<T> {
    fn default() -> Self {
        Self {
            enabled: false,
            hidden_em: 0.,
            detail: DetailPolicy::Full,
            frame_bytes: 0,
            key: None,
            generation: 0,
            cache: Cache::default(),
            order: Vec::new(),
            start: 0,
            viewport: Viewport::default(),
            bucket: None,
        }
    }
}

impl<T: RetainedTexture> Bodies<T> {
    pub fn low_zoom(&self) -> bool {
        self.enabled && self.viewport.camera.zoom < NORMAL_ZOOM
    }
    fn budget(&self) -> usize {
        if self.low_zoom() {
            budget::SMALL_BODIES
        } else {
            budget::BODIES
        }
    }

    fn stamp(&mut self, entry: &Body<T>, position: PointF) -> RectF {
        let ratio = self.viewport.camera.zoom / entry.zoom;
        let rect = RectF::from_min_size(position + entry.offset * ratio, entry.size * ratio);
        if rect.intersects(self.viewport.rect) {
            self.frame_bytes += entry.bytes;
            self.order.push(Stamp {
                index: self.start,
                rect,
                texture: entry.texture.handle(),
            });
        }
        rect
    }

    pub fn enable_retention(&mut self, yes: bool) {
        self.order.clear();
        self.frame_bytes = 0;
        self.enabled = yes;
    }
    pub fn prepare_bodies(
        &mut self,
        scene: &SceneSink,
        wires: &mut Wires<T>,
        editor: &Editor<impl ProjectObserver>,
        settings: &Settings,
        viewport: Viewport,
        detail: DetailPolicy,
    ) {
        if !self.enabled {
            return;
        }
        let key = (
            editor.session.context.active,
            scene.theme(settings),
            settings.language,
            editor.display.dark_artwork_contrast,
            scene.scale().to_bits(),
        );
        if self.key != Some(key) || self.detail != detail {
            self.detail = detail;
            self.cache.clear();
            *wires = Wires::default();
            self.key = Some(key);
        }
        if viewport.camera.zoom != self.viewport.camera.zoom
            || viewport.camera.offset != self.viewport.camera.offset
            || viewport.rect != self.viewport.rect
        {
            wires.invalidate();
        }
        self.viewport = viewport;
        if self.low_zoom() {
            self.cache.trim_to(budget::SMALL_BODIES);
        } else {
            *wires = Wires::default();
        }
        // Inverse wheel steps can return one float above Fit (0.20000002).
        // Keep the original tiles instead of rebuilding the sheet at 25%.
        let requested = viewport.camera.zoom;
        self.bucket = ZOOMS
            .iter()
            .copied()
            .find(|&z| z >= requested || (z < NORMAL_ZOOM && z.next_up() == requested));
    }
    pub fn geometry(&mut self, wires: &mut Wires<T>, generation: u64) {
        if self.generation != generation {
            self.cache.clear();
            *wires = Wires::default();
            self.generation = generation;
        }
    }
    pub fn try_body(&mut self, scene: &SceneSink, id: Id, position: PointF) -> Option<RectF> {
        if !self.enabled {
            return None;
        }
        self.hidden_em = 0.;
        self.start = scene.ops.borrow().len();
        let zoom = self.bucket?;
        let entry = self.cache.get(&(id, zoom.to_bits()))?;
        if !entry.visible_at.contains(&self.viewport.camera.zoom)
            || self.frame_bytes + entry.bytes > self.budget()
        {
            return None;
        }
        Some(self.stamp(&entry, position))
    }
    pub fn hidden_text(&mut self, em: f32) {
        self.hidden_em = self.hidden_em.max(em);
    }
    pub fn record_body(
        &mut self,
        scene: &SceneSink,
        id: Id,
        position: PointF,
        upload: impl FnOnce(&tiny_skia::Pixmap) -> T,
    ) {
        if !self.enabled {
            return;
        }
        let Some(zoom) = self.bucket else { return };
        let mut ops = scene.ops.borrow_mut();
        let start = self.start;
        // The painter already filtered the labels. Expire this bucket when
        // zoom crosses either the first hidden or the smallest visible em.
        let current = self.viewport.camera.zoom;
        let mut visible_at = match self.detail {
            DetailPolicy::Full => 0.0..f32::INFINITY,
            DetailPolicy::Match { .. } => NORMAL_ZOOM..f32::INFINITY,
        };
        if let Some(scale) = self.detail.compact_scale(current) {
            let threshold = |em| current * (DetailPolicy::MIN_EM / em);
            visible_at = 0.0..NORMAL_ZOOM.min(threshold(self.hidden_em).max(current.next_up()));
            for op in &ops[start..] {
                if let DrawOp::Text(label) = op {
                    visible_at.start = visible_at.start.max(threshold(label.font.size * scale));
                }
            }
        }
        let body = &ops[start..];
        if body.is_empty() {
            return;
        }
        let r = body
            .iter()
            .fold(RectF::EMPTY, |r, op| r.union(op.bounds(scene)));
        if !r.is_finite() || !r.intersects(self.viewport.rect) {
            return;
        }
        // Rasterize the whole display list at the upper zoom. Quantize only
        // the tile edges relative to the component, independent of pan.
        let scale = scene.scale() * (zoom / self.viewport.camera.zoom);
        let min = (r.min - position) * scale;
        let max = (r.max - position) * scale;
        let offset = Vec2F::new(min.x.floor(), min.y.floor()) - Vec2F::splat(2.);
        let size = Vec2F::new(max.x.ceil(), max.y.ceil()) + Vec2F::splat(2.) - offset;
        if size.x.max(size.y) > 512. || size.x * size.y > 65536. {
            return;
        }
        let bytes = size.x as usize * size.y as usize * 4;
        if self.frame_bytes + bytes > self.budget() {
            return;
        }
        let rect = RectF::from_min_size(position + offset / scale, size / scale);
        let Ok(map) = cpu::render_sized(scene, rect, body, size.x as u32, size.y as u32, scale)
        else {
            return;
        };
        let entry = self.cache.insert(
            (id, zoom.to_bits()),
            Body {
                zoom,
                visible_at,
                bytes,
                offset: offset / scene.scale(),
                size: size / scene.scale(),
                texture: upload(&map),
            },
            bytes,
        );
        let budget = self.budget();
        self.cache.trim_to(budget);
        ops.truncate(start);
        self.stamp(&entry, position);
    }
}
