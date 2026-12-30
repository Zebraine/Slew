use super::{DialogState, ExportPreview, HostDialog, Op};
use crate::input::PointerButton;
use slew_editor::{PointF, RectF, Vec2F, geometry::ZoomEvent};
use slew_render::export::{ExportError, MAX_ZOOM, OutputSize};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Sample {
    pub size: OutputSize,
    pub crop: Option<[u32; 2]>,
}

/// Premultiplied sRGBA. Only this bounded buffer may cross the GPU boundary.
pub struct Display {
    pub(crate) sample: Sample,
    pub(crate) output: OutputSize,
    pub pixels: Vec<u8>,
}
impl Display {
    pub fn dimensions(&self) -> (u32, u32) {
        self.sample.size.dimensions()
    }
}

#[derive(Clone, Copy)]
pub struct Slot {
    pub size: Vec2F,
    pub scale: f32,
}
impl Default for Slot {
    fn default() -> Self {
        Self {
            size: Vec2F::ZERO,
            scale: 1.,
        }
    }
}

impl Slot {
    fn fit(self, output: OutputSize) -> f32 {
        let (w, h) = output.dimensions();
        (self.size.x / w as f32).min(self.size.y / h as f32)
    }
    fn bounds(self, size: Vec2F) -> RectF {
        RectF::from_center_size((self.size * 0.5).to_point(), size)
    }

    fn sample(self, output: OutputSize, inspect: Option<[f64; 2]>) -> Option<Sample> {
        let (w, h) = output.dimensions();
        let k = if inspect.is_some() {
            1.
        } else {
            (self.fit(output) * self.scale).min(1.)
        };
        let side = |n: u32, length: f32| {
            let px = if inspect.is_some() {
                (length * self.scale).floor()
            } else {
                (n as f32 * k).round()
            };
            (px as u32).clamp(1, n)
        };
        let (x, y) = (side(w, self.size.x), side(h, self.size.y));
        let factor = (4096. / f64::from(x.max(y)))
            .min((4_194_304. / f64::from(x * y)).sqrt())
            .min(1.);
        let [a, b] = [x, y].map(|v| ((f64::from(v) * factor) as u32).max(1));
        let crop = inspect.map(|[cx, cy]| {
            let offset = |c: f64, n: u32, span: u32| {
                ((c - f64::from(span) / 2.).round() as u32).min(n - span)
            };
            [offset(cx, w, a), offset(cy, h, b)]
        });
        Some(Sample {
            size: OutputSize::new(a, b).ok()?,
            crop,
        })
    }
}

impl ExportPreview {
    pub fn resize_slot(&mut self, size: Vec2F, scale: f32) -> bool {
        if !size.is_finite()
            || !scale.is_finite()
            || scale <= 0.
            || size.x <= 0.
            || size.y <= 0.
            || (size == self.slot.size && self.slot.scale == scale)
        {
            return false;
        }
        self.slot = Slot { size, scale };
        if matches!(self.failure.as_deref(), Some(ExportError::InvalidPreview)) {
            self.failure = None;
        }
        true
    }
    pub(crate) fn sample(&self) -> Option<Sample> {
        if self.slot.size == Vec2F::ZERO {
            return None;
        }
        self.slot.sample(self.frame?.output(), self.inspect)
    }
    pub fn fit_percent(&self) -> f32 {
        self.frame
            .map_or(0., |f| self.slot.fit(f.output()) * self.slot.scale * 100.)
    }
    pub fn display(&self) -> Option<&Arc<Display>> {
        self.display.as_ref()
    }
    /// While stale, keep the old file's aspect and sampling mode.
    pub fn display_bounds(&self) -> Option<RectF> {
        let d = self.display.as_ref()?;
        let size = if d.sample.crop.is_some() {
            let (w, h) = d.dimensions();
            Vec2F::new(w as f32, h as f32) / self.slot.scale
        } else {
            let (w, h) = d.output.dimensions();
            Vec2F::new(w as f32, h as f32) * self.slot.fit(d.output)
        };
        Some(self.slot.bounds(size))
    }
    fn anchor(&self, at: PointF) -> Option<[f64; 2]> {
        let f = self.frame?;
        let k = self.slot.fit(f.output());
        if self.inspect.is_some() || k <= 0. || !at.to_vec().is_finite() {
            return None;
        }
        let delta = at - (self.slot.size * 0.5).to_point();
        let delta = [delta.x, delta.y];
        let logical = f.logical();
        let point = std::array::from_fn(|i| {
            logical[i] * 0.5 + f64::from(delta[i]) / (f64::from(k) * f.density())
        });
        (0..2)
            .all(|i| (0. ..=logical[i]).contains(&point[i]))
            .then_some(point)
    }

    pub(crate) fn pan(&mut self, delta: Vec2F) {
        if self.encoding || delta == Vec2F::ZERO || !delta.is_finite() {
            return;
        }
        let Some(f) = self.frame else {
            return;
        };
        if let Some(mut center) = self.inspect {
            let Some(sample) = self.sample() else {
                return;
            };
            let (w, h) = f.output().dimensions();
            let (x, y) = sample.size.dimensions();
            for (i, (n, d, change)) in [(w, x, delta.x), (h, y, delta.y)].into_iter().enumerate() {
                let lo = f64::from(d) * 0.5;
                let hi = f64::from(n) - lo;
                center[i] =
                    (center[i].clamp(lo, hi) - f64::from(change * self.slot.scale)).clamp(lo, hi);
            }
            self.inspect = Some(center);
        } else {
            let k = f64::from(self.slot.fit(f.output())) * f.density();
            if k > 0. {
                self.custom(f.pan([delta.x, delta.y].map(|d| f64::from(d) / k)));
            }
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
        if self.encoding || !multiplier.is_finite() || multiplier <= 0. || multiplier == 1. {
            return false;
        }
        self.custom(f.zoom_at(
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
        if p.encoding
            || self.pan.is_some()
            || !matches!(button, PointerButton::Left | PointerButton::Middle)
            || !(p.anchor(at).is_some()
                || p.inspect.is_some() && p.display_bounds().is_some_and(|r| r.contains(at)))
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
