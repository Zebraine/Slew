use super::ExportError;
use crate::cpu;
use slew_editor::{Camera, PointF, RectF, Vec2F, drawing::Viewport};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SizeError {
    ZeroDimension,
    WidthTooLarge,
    HeightTooLarge,
    PixelCountTooLarge,
}

/// Only validated dimensions cross the allocation boundary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OutputSize {
    width: u32,
    height: u32,
}

impl OutputSize {
    pub fn new(width: u32, height: u32) -> Result<Self, SizeError> {
        if cpu::supported(width, height) {
            Ok(Self { width, height })
        } else if width == 0 || height == 0 {
            Err(SizeError::ZeroDimension)
        } else if width > cpu::MAX_SIDE {
            Err(SizeError::WidthTooLarge)
        } else if height > cpu::MAX_SIDE {
            Err(SizeError::HeightTooLarge)
        } else {
            Err(SizeError::PixelCountTooLarge)
        }
    }

    pub fn dimensions(self) -> (u32, u32) {
        (self.width, self.height)
    }

    pub fn max_opposite(side: u32) -> Result<u32, SizeError> {
        if side == 0 {
            return Err(SizeError::ZeroDimension);
        }
        Ok(cpu::MAX_SIDE.min((cpu::MAX_PIXELS / u64::from(side)) as u32))
    }

    pub fn aspect(self) -> Aspect {
        Aspect::reduced(self.width, self.height)
    }

    /// Search the original long side, rounding only the derived dimension.
    pub fn largest_safe(width: u32, height: u32) -> Result<Self, SizeError> {
        Aspect::new(width, height)?.largest_safe(width.max(height))
    }
}

/// Keep this fixed across edits to either side, even for an oversized draft.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Aspect(u32, u32);
impl Aspect {
    pub fn new(width: u32, height: u32) -> Result<Self, SizeError> {
        if width == 0 || height == 0 {
            return Err(SizeError::ZeroDimension);
        }
        Ok(Self::reduced(width, height))
    }

    fn reduced(width: u32, height: u32) -> Self {
        let (mut a, mut b) = (width, height);
        while b != 0 {
            (a, b) = (b, a % b);
        }
        Self(width / a, height / a)
    }

    fn derived(side: u32, numerator: u32, denominator: u32) -> u32 {
        let d = u64::from(denominator);
        // Even MAX² + MAX/2 fits u64. Saturation still fails side validation.
        ((u64::from(side) * u64::from(numerator) + d / 2) / d).clamp(1, u64::from(u32::MAX)) as u32
    }
    /// A long-edge preset always uses the fixed ratio, even after rounding
    /// an intermediate width or height in a locked draft.
    pub fn with_long_edge(self, side: u32) -> Result<OutputSize, SizeError> {
        if self.0 >= self.1 {
            self.with_width(side)
        } else {
            self.with_height(side)
        }
    }

    pub fn largest_safe(self, long_edge: u32) -> Result<OutputSize, SizeError> {
        if long_edge == 0 {
            return Err(SizeError::ZeroDimension);
        }
        let mut lo = 1;
        let mut hi = long_edge.min(cpu::MAX_SIDE);
        while lo < hi {
            let mid = lo + (hi - lo).div_ceil(2);
            if self.with_long_edge(mid).is_ok() {
                lo = mid;
            } else {
                hi = mid - 1;
            }
        }
        self.with_long_edge(lo)
    }

    /// Raw pixel drafts can be too large to render. Keep the same half-up
    /// rounding for error readouts, safe reductions and validated sizes.
    pub fn height_for_width(self, width: u32) -> u32 {
        Self::derived(width, self.1, self.0)
    }
    pub fn width_for_height(self, height: u32) -> u32 {
        Self::derived(height, self.0, self.1)
    }
    pub fn with_width(self, width: u32) -> Result<OutputSize, SizeError> {
        OutputSize::new(width, self.height_for_width(width))
    }
    pub fn with_height(self, height: u32) -> Result<OutputSize, SizeError> {
        OutputSize::new(self.width_for_height(height), height)
    }
}

pub const MIN_ZOOM: f64 = 0.0001;
pub const MAX_ZOOM: f64 = 64.;

/// Immutable and independent of the preview slot. Resolution edits preserve
/// the intent span, while gestures commit the currently visible rectangle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ExportFrame {
    center: [f64; 2],
    intent_span: [f64; 2],
    logical: [f64; 2],
    zoom: f64,
    min_zoom: f64,
    output: OutputSize,
}

impl ExportFrame {
    pub fn capture(view: Viewport, output: OutputSize) -> Result<Self, ExportError> {
        if !view.rect.is_finite() {
            return Err(ExportError::InvalidTransform);
        }
        let z = f64::from(view.camera.zoom);
        let offset = view.camera.offset;
        let span = [
            (f64::from(view.rect.max.x) - f64::from(view.rect.min.x)) / z,
            (f64::from(view.rect.max.y) - f64::from(view.rect.min.y)) / z,
        ];
        let center = [
            span[0] / 2. - f64::from(offset.x) / z,
            span[1] / 2. - f64::from(offset.y) / z,
        ];
        Self::contain(center, span, z, output)
    }

    pub fn contain(
        center: [f64; 2],
        intent_span: [f64; 2],
        zoom: f64,
        output: OutputSize,
    ) -> Result<Self, ExportError> {
        Self::checked(center, intent_span, zoom, output, MIN_ZOOM)
    }

    fn checked(
        center: [f64; 2],
        intent_span: [f64; 2],
        zoom: f64,
        output: OutputSize,
        min_zoom: f64,
    ) -> Result<Self, ExportError> {
        let positive = |x: f64| x.is_finite() && x > 0.;
        if !positive(zoom)
            || !(min_zoom..=MAX_ZOOM).contains(&zoom)
            || !intent_span.into_iter().all(positive)
            || !center.into_iter().all(f64::is_finite)
        {
            return Err(ExportError::InvalidTransform);
        }
        let ratio = f64::from(output.width) / f64::from(output.height);
        let [x, y] = intent_span;
        let span = [x.max(y * ratio), y.max(x / ratio)];
        let logical = span.map(|v| zoom * v);
        let frame = Self {
            center,
            intent_span,
            logical,
            zoom,
            min_zoom,
            output,
        };
        let density = frame.density();
        let step = 1. / (zoom * density);
        let representable =
            |v: f64| positive(v) && v <= f64::from(f32::MAX) && v >= f64::from(f32::MIN_POSITIVE);
        if ![zoom, density, 1. / density, logical[0], logical[1]]
            .into_iter()
            .all(representable)
            || !positive(step)
        {
            return Err(ExportError::InvalidTransform);
        }
        for i in 0..2 {
            let edge = center[i].abs() + span[i] / 2.;
            if !edge.is_finite() || edge.max(edge * zoom) > f64::from(f32::MAX) {
                return Err(ExportError::InvalidTransform);
            }
            // The largest magnitude has the widest spacing between f32s.
            let outer = edge as f32;
            if outer == (edge - step) as f32 || f64::from(outer - outer.next_down()) > step {
                return Err(ExportError::PrecisionLoss);
            }
        }
        Ok(frame)
    }
    pub fn center(self) -> [f64; 2] {
        self.center
    }
    pub fn intent_span(self) -> [f64; 2] {
        self.intent_span
    }
    pub fn visible_span(self) -> [f64; 2] {
        self.logical.map(|v| v / self.zoom)
    }
    pub fn logical(self) -> [f64; 2] {
        self.logical
    }
    pub fn output(self) -> OutputSize {
        self.output
    }
    pub fn zoom(self) -> f64 {
        self.zoom
    }
    pub fn min_zoom(self) -> f64 {
        self.min_zoom
    }
    pub fn density(self) -> f64 {
        f64::from(self.output.width) / self.logical[0]
    }
    pub fn viewport(self) -> Viewport {
        let offset = |i: usize| (self.logical[i] / 2. - self.zoom * self.center[i]) as f32;
        let [w, h] = self.logical.map(|v| v as f32);
        Viewport {
            rect: RectF::from_min_size(PointF::ZERO, Vec2F::new(w, h)),
            camera: Camera {
                zoom: self.zoom as f32,
                offset: Vec2F::new(offset(0), offset(1)),
            },
        }
    }
    pub fn resized(self, output: OutputSize) -> Result<Self, ExportError> {
        Self::checked(
            self.center,
            self.intent_span,
            self.zoom,
            output,
            self.min_zoom,
        )
    }
    pub fn world_at(self, logical: [f64; 2]) -> [f64; 2] {
        std::array::from_fn(|i| self.center[i] + (logical[i] - self.logical[i] / 2.) / self.zoom)
    }
    pub fn zoom_at(self, zoom: f64, anchor: [f64; 2]) -> Result<Self, ExportError> {
        let world = self.world_at(anchor);
        let center = std::array::from_fn(|i| world[i] - (anchor[i] - self.logical[i] / 2.) / zoom);
        Self::checked(
            center,
            self.logical.map(|v| v / zoom),
            zoom,
            self.output,
            self.min_zoom,
        )
    }
    pub fn pan(self, delta: [f64; 2]) -> Result<Self, ExportError> {
        let center = std::array::from_fn(|i| self.center[i] - delta[i] / self.zoom);
        Self::checked(
            center,
            self.visible_span(),
            self.zoom,
            self.output,
            self.min_zoom,
        )
    }
    pub fn fit(self, bounds: RectF) -> Result<Self, ExportError> {
        if !bounds.is_finite() || bounds.width() < 0. || bounds.height() < 0. {
            return Err(ExportError::InvalidTransform);
        }
        let min = [bounds.min.x, bounds.min.y].map(f64::from);
        let max = [bounds.max.x, bounds.max.y].map(f64::from);
        let center = std::array::from_fn(|i| (min[i] + max[i]) / 2.);
        let zoom = (0..2).fold(MAX_ZOOM, |z, i| {
            z.min(0.9 * self.logical[i] / (max[i] - min[i]))
        });
        Self::checked(
            center,
            self.logical.map(|v| v / zoom),
            zoom,
            self.output,
            zoom.min(MIN_ZOOM),
        )
    }
}
