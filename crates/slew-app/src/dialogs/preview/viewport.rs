use super::{DialogState, ExportPreview, HostDialog, Op};
use crate::input::PointerButton;
use slew_editor::{PointF, RectF, Vec2F, geometry::ZoomEvent};
use slew_render::export::MAX_ZOOM;

impl ExportPreview {
    /// The input handler and GPU pass use the same centered, letterboxed
    /// rectangle. Reserve one device pixel on every edge for the border.
    pub fn resize_slot(&mut self, size: Vec2F, scale: f32) {
        if size.is_finite() && scale.is_finite() && scale > 0. {
            self.slot = size;
            self.inset = 1. / scale;
        }
    }

    pub fn bounds(&self) -> Option<RectF> {
        let (w, h) = self.frame?.output().dimensions();
        let available = self.slot - Vec2F::splat(2. * self.inset);
        let k = (available.x / w as f32).min(available.y / h as f32);
        (k > 0.).then(|| {
            RectF::from_center_size(
                (self.slot * 0.5).to_point(),
                Vec2F::new(w as f32, h as f32) * k,
            )
        })
    }

    fn anchor(&self, at: PointF) -> Option<[f64; 2]> {
        let bounds = self.bounds()?;
        if !bounds.contains(at) {
            return None;
        }
        let logical = self.frame?.logical();
        let offset = at - bounds.min;
        Some([
            logical[0] * f64::from(offset.x / bounds.width()),
            logical[1] * f64::from(offset.y / bounds.height()),
        ])
    }

    pub(crate) fn pan(&mut self, delta: Vec2F) {
        if self.encoding() || delta == Vec2F::ZERO || !delta.is_finite() {
            return;
        }
        if let (Some(frame), Some(bounds)) = (self.frame, self.bounds()) {
            let k = frame.logical()[0] / f64::from(bounds.width());
            self.reframe(frame.pan([delta.x, delta.y].map(|d| f64::from(d) * k)));
        }
    }

    pub fn scroll(&mut self, at: PointF, event: ZoomEvent, invert: bool) -> bool {
        let (Some(f), Some(anchor)) = (self.frame, self.anchor(at)) else {
            return false;
        };
        let wheel = |steps: f32| {
            if !steps.is_finite() {
                return f64::NAN;
            }
            1.1_f64.powf(f64::from(if invert { -steps } else { steps }).clamp(-8., 8.))
        };
        let multiplier = match event {
            ZoomEvent::Pinch(factor) => f64::from(factor),
            ZoomEvent::Lines(v) => wheel(v),
            ZoomEvent::Points(v) => wheel(v / 40.),
            ZoomEvent::Pages(v) => wheel(v * 5.),
        };
        if self.encoding() || !multiplier.is_finite() || multiplier <= 0. || multiplier == 1. {
            return false;
        }
        self.reframe(f.zoom_at(
            (f.zoom() * multiplier).clamp(f.min_zoom(), MAX_ZOOM),
            anchor,
        ));
        true
    }
}

impl DialogState {
    pub fn preview_zoom(&mut self, at: PointF, event: ZoomEvent, invert: bool) -> bool {
        let Some(HostDialog::ExportPreview(p)) = &mut self.host else {
            return false;
        };
        p.scroll(at, event, invert)
    }
    pub fn start_preview_pan(&mut self, button: PointerButton, at: PointF) -> bool {
        let Some(HostDialog::ExportPreview(p)) = &self.host else {
            return false;
        };
        if p.encoding()
            || self.pan.is_some()
            || !matches!(button, PointerButton::Left | PointerButton::Middle)
            || p.anchor(at).is_none()
        {
            return false;
        }
        self.ring.active = Some(super::super::host_controls::Stop::Preview(Op::Viewport));
        self.pan = Some((button, at));
        true
    }
    pub fn move_preview_pan(&mut self, at: PointF) -> bool {
        let (Some(HostDialog::ExportPreview(p)), Some((_, last))) = (&mut self.host, &mut self.pan)
        else {
            return false;
        };
        if !at.to_vec().is_finite() {
            return false;
        }
        p.pan(at - *last);
        *last = at;
        true
    }
    pub fn release_preview_pan(&mut self, button: PointerButton, at: PointF) -> bool {
        if !self.pan.is_some_and(|(b, _)| b == button) {
            return false;
        }
        self.move_preview_pan(at);
        self.pan = None;
        true
    }
}
