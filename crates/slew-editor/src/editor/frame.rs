//! Hollow annotation picking and snapped gestures with a pinned opposite handle.
use super::*;
use slew_core::FrameOptions;
use std::collections::BTreeMap;

/// Screen measurements are derived from the current renderer, never serialized.
/// Before the first draw, picking uses the core document estimate.
#[derive(Default)]
pub(crate) struct AnnotationBadges {
    pub revision: u64,
    pub view: (f32, f32, Option<f32>),
    pub bounds: BTreeMap<Id, Option<RectF>>,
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

#[derive(Clone, Copy)]
pub(crate) enum Handle {
    Frame(Corner),
    Tail,
    Head,
}

impl Handle {
    pub(crate) fn cursor(self) -> crate::drawing::CanvasCursor {
        use crate::drawing::CanvasCursor;
        match self {
            Self::Frame(c) if c.nwse() => CanvasCursor::ResizeNwse,
            Self::Frame(_) => CanvasCursor::ResizeNesw,
            Self::Tail | Self::Head => CanvasCursor::Grab,
        }
    }

    pub(super) fn resize(self, c: &mut Component, at: Point) {
        if let Self::Frame(corner) = self {
            return corner.resize(c, at);
        }
        let tail = matches!(self, Self::Tail);
        let fixed = if tail {
            c.callout.head(c.position)
        } else {
            c.position
        };
        let axis = |a: i32, b: i32| {
            b.clamp(-FrameOptions::LIMIT, FrameOptions::LIMIT)
                .clamp(a - FrameOptions::MAX, a + FrameOptions::MAX)
        };
        let at = Point::new(axis(fixed.x, at.x), axis(fixed.y, at.y));
        if fixed == at {
            return;
        }
        let (start, end) = if tail { (at, fixed) } else { (fixed, at) };
        c.position = start;
        c.callout.dx = end.x - start.x;
        c.callout.dy = end.y - start.y;
    }
}

impl<O: ProjectObserver> Editor<O> {
    pub(crate) fn selected_annotation(&self) -> Option<&Component> {
        if self.tool != Tool::Select || self.session.selection.len() != 1 || self.is_read_only() {
            return None;
        }
        self.session
            .circuit
            .component(*self.session.selection.first()?)
            .filter(|c| {
                matches!(c.kind, Kind::Frame | Kind::Callout) && self.base_visibility.shows(c.kind)
            })
    }

    pub(crate) fn annotation_handle(
        &self,
        hit: Option<Id>,
        world: Vec2F,
        tolerance: f32,
    ) -> Option<(Id, Handle)> {
        if let Some(Gesture::ResizeAnnotation { id, handle, .. }) = self.gesture {
            return self
                .session
                .circuit
                .component(id)
                .filter(|c| self.base_visibility.shows(c.kind))
                .map(|_| (id, handle));
        }
        let c = self.selected_annotation()?;
        if c.kind == Kind::Callout {
            let tail = (bounds::pos(c.position).to_vec() - world).length();
            let head = (bounds::pos(c.callout.head(c.position)).to_vec() - world).length();
            return (tail.min(head) <= tolerance).then_some((
                c.id,
                if tail < head {
                    Handle::Tail
                } else {
                    Handle::Head
                },
            ));
        }
        if hit != Some(c.id) {
            return None;
        }
        let r = bounds::bounds(c);
        Corner::at(r, world.to_point(), edge_tolerance(r, tolerance))
            .map(|corner| (c.id, Handle::Frame(corner)))
    }

    fn annotation_badge(&self, c: &Component) -> Option<RectF> {
        if c.label.is_empty() {
            return None;
        }
        let badges = self.annotation_badges.borrow();
        if badges.revision == self.session.circuit_revision()
            && let Some(&r) = badges.bounds.get(&c.id)
        {
            return r;
        }
        c.label_bounds()
            .map(|(a, b)| RectF::from_min_max(bounds::pos(a), bounds::pos(b)))
    }

    pub(super) fn annotation_hit(&self, c: &Component, point: PointF, tolerance: f32) -> bool {
        if !self.base_visibility.shows(c.kind) {
            return false;
        }
        if c.kind == Kind::Callout {
            let badge = self.annotation_badge(c);
            return badge.is_some_and(|b| b.contains(point))
                || bounds::callout_segments(c, badge).iter().any(|&[a, b]| {
                    bounds::segment_distance(a, b, point.to_vec()) <= tolerance.max(1.)
                });
        }
        let r = bounds::bounds(c);
        let t = edge_tolerance(r, tolerance);
        (r.expand(t).contains(point) && !strictly_inside(r.shrink(t), point))
            || self.annotation_badge(c).is_some_and(|b| b.contains(point))
    }

    pub(super) fn marquee_hits(&self, c: &Component, rect: RectF) -> bool {
        if !self.base_visibility.shows(c.kind) {
            return false;
        }
        let r = bounds::bounds(c);
        if c.kind == Kind::Callout {
            let badge = self.annotation_badge(c);
            return badge.is_some_and(|b| b.intersects(rect))
                || bounds::callout_segments(c, badge).iter().any(|&[a, b]| {
                    // The box axes and the segment normal are the separating axes.
                    let normal = Vec2F::new(a.y - b.y, b.x - a.x);
                    rect.intersects(RectF::from_points(a.to_point(), b.to_point()))
                        && (rect.center().to_vec() - a).dot(normal).abs()
                            <= rect.size().dot(normal.abs()) * 0.5
                });
        }
        if c.kind != Kind::Frame {
            return r.intersects(rect);
        }
        (rect.intersects(r) && !(strictly_inside(r, rect.min) && strictly_inside(r, rect.max)))
            || self.annotation_badge(c).is_some_and(|b| b.intersects(rect))
    }

    pub(crate) fn placement_at(&self, at: Point) -> Component {
        let mut c = self.template.clone();
        c.position = at;
        if c.kind == Kind::Callout {
            if let Some(Gesture::PlaceAnnotation { start }) = self.gesture {
                let limit = FrameOptions::LIMIT;
                c.position = Point::new(start.x.clamp(-limit, limit), start.y.clamp(-limit, limit));
                Handle::Head.resize(&mut c, at);
            }
            c.position = c.callout.clamp_position(c.position);
        } else if c.kind == Kind::Frame {
            if let Some(Gesture::PlaceAnnotation { start }) = self.gesture {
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
