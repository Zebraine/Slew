//! Hollow picking and snapped, opposite-corner frame gestures.
use super::*;
use slew_core::FrameOptions;
use std::collections::BTreeMap;

/// Screen measurements are derived from the current renderer, never serialized.
/// Before the first draw, picking uses the core document estimate.
#[derive(Default)]
pub(crate) struct FrameBadges {
    pub revision: u64,
    pub view: (f32, f32, Option<f32>),
    pub bounds: BTreeMap<Id, RectF>,
}

#[derive(Clone, Copy)]
pub(crate) struct Corner {
    left: bool,
    top: bool,
}

impl Corner {
    pub(crate) fn nwse(self) -> bool {
        self.left == self.top
    }

    fn at(r: RectF, point: PointF, tolerance: f32) -> Option<Self> {
        let left = point.x < r.center().x;
        let top = point.y < r.center().y;
        let x = if left { r.left() } else { r.right() };
        let y = if top { r.top() } else { r.bottom() };
        ((point.x - x).abs() <= tolerance && (point.y - y).abs() <= tolerance)
            .then_some(Self { left, top })
    }

    pub(super) fn resize(self, c: &mut Component, at: Point) {
        let (min, max) = c.grid_bounds();
        let fixed = Point::new(
            if self.left { max.x } else { min.x },
            if self.top { max.y } else { min.y },
        );
        self.stretch(c, fixed, at);
    }

    fn stretch(self, c: &mut Component, fixed: Point, at: Point) {
        let axis = |fixed: i32, at: i32, reverse: bool| {
            let length = if reverse { fixed - at } else { at - fixed }
                .clamp(FrameOptions::MIN, FrameOptions::MAX);
            (if reverse { fixed - length } else { fixed }, length)
        };
        (c.position.x, c.frame.width) = axis(fixed.x, at.x, self.left);
        (c.position.y, c.frame.height) = axis(fixed.y, at.y, self.top);
        c.position = c.frame.clamp_position(c.position);
    }
}

impl<O: ProjectObserver> Editor<O> {
    pub(crate) fn selected_frame(&self) -> Option<&Component> {
        if self.tool != Tool::Select || self.session.selection.len() != 1 || self.is_read_only() {
            return None;
        }
        self.session
            .circuit
            .component(*self.session.selection.first()?)
            .filter(|c| c.kind == Kind::Frame)
    }

    pub(crate) fn frame_handle(
        &self,
        hit: Option<Id>,
        world: Vec2F,
        tolerance: f32,
    ) -> Option<(Id, Corner)> {
        if let Some(Gesture::ResizeFrame { id, corner, .. }) = self.gesture {
            return Some((id, corner));
        }
        let c = self.selected_frame().filter(|c| Some(c.id) == hit)?;
        let r = bounds::bounds(c);
        Corner::at(r, world.to_point(), edge_tolerance(r, tolerance)).map(|corner| (c.id, corner))
    }

    fn frame_badge(&self, c: &Component) -> Option<RectF> {
        if c.label.is_empty() {
            return None;
        }
        let badges = self.frame_badges.borrow();
        if badges.revision == self.session.circuit_revision()
            && let Some(&r) = badges.bounds.get(&c.id)
        {
            return Some(r);
        }
        c.label_bounds()
            .map(|(a, b)| RectF::from_min_max(bounds::pos(a), bounds::pos(b)))
    }

    pub(super) fn frame_hit(&self, c: &Component, point: PointF, tolerance: f32) -> bool {
        let r = bounds::bounds(c);
        let t = edge_tolerance(r, tolerance);
        (r.expand(t).contains(point) && !strictly_inside(r.shrink(t), point))
            || self.frame_badge(c).is_some_and(|b| b.contains(point))
    }

    pub(super) fn marquee_hits(&self, c: &Component, rect: RectF) -> bool {
        let r = bounds::bounds(c);
        if c.kind != Kind::Frame {
            return r.intersects(rect);
        }
        (rect.intersects(r) && !(strictly_inside(r, rect.min) && strictly_inside(r, rect.max)))
            || self.frame_badge(c).is_some_and(|b| b.intersects(rect))
    }

    pub(crate) fn placement_at(&self, at: Point) -> Component {
        let mut c = self.template.clone();
        c.position = at;
        if c.kind == Kind::Frame {
            if let Some(Gesture::PlaceFrame { start }) = self.gesture {
                let corner = Corner {
                    left: at.x < start.x,
                    top: at.y < start.y,
                };
                corner.stretch(&mut c, start, at);
            } else {
                c.position = c.frame.clamp_position(at);
            }
        }
        c
    }
}

fn strictly_inside(r: RectF, p: PointF) -> bool {
    p.x > r.left() && p.x < r.right() && p.y > r.top() && p.y < r.bottom()
}

fn edge_tolerance(r: RectF, tolerance: f32) -> f32 {
    tolerance.max(6.).min(r.width().min(r.height()) * 0.35)
}
