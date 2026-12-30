//! Ordered drawing commands in logical points. Colors are straight sRGB.
//! A sink can paint as commands arrive or retain the same stream for replay.
//! No font resources, runtime state or device handles are part of a display list.
use crate::{Font, PointF, RectF, Rgba8, Vec2F};
pub use slew_core::plugin::api::raster::Image as PluginRaster;
use slew_core::{Facing, Id, Kind};
use std::{cell::RefCell, sync::Arc};

/// The viewport zoom is the reference zoom. Output density may differ from
/// the captured device scale and never changes label eligibility.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum DetailPolicy {
    Match {
        reference_scale: f32,
    },
    #[default]
    Full,
}

impl DetailPolicy {
    pub const NORMAL_ZOOM: f32 = 0.75;
    pub const MIN_EM: f32 = 3.;

    pub fn compact_scale(self, reference_zoom: f32) -> Option<f32> {
        match self {
            Self::Match { reference_scale } if reference_zoom < Self::NORMAL_ZOOM => {
                Some(reference_scale)
            }
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BackgroundMode {
    #[default]
    Canvas,
    Transparent,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StateProjection {
    #[default]
    Captured,
    Neutral,
}

/// Workbench-only visibility for the three tools in the Base group.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BaseVisibility {
    pub text: bool,
    pub frame: bool,
    pub callout: bool,
}

impl Default for BaseVisibility {
    fn default() -> Self {
        Self {
            text: true,
            frame: true,
            callout: true,
        }
    }
}

impl BaseVisibility {
    pub fn is_base(kind: Kind) -> bool {
        matches!(kind, Kind::Text | Kind::Frame | Kind::Callout)
    }

    pub fn shows(self, kind: Kind) -> bool {
        match kind {
            Kind::Text => self.text,
            Kind::Frame => self.frame,
            Kind::Callout => self.callout,
            _ => true,
        }
    }

    pub fn set(&mut self, kind: Kind, visible: bool) {
        match kind {
            Kind::Text => self.text = visible,
            Kind::Frame => self.frame = visible,
            Kind::Callout => self.callout = visible,
            _ => {}
        }
    }

    pub fn toggle(&mut self, kind: Kind) -> bool {
        self.set(kind, !self.shows(kind));
        self.shows(kind)
    }

    pub(crate) fn intersect(self, other: Self) -> Self {
        Self {
            text: self.text && other.text,
            frame: self.frame && other.frame,
            callout: self.callout && other.callout,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RenderPolicy {
    pub base_visibility: BaseVisibility,
    pub detail: DetailPolicy,
    pub background: BackgroundMode,
    pub state: StateProjection,
    pub show_grid: bool,
    pub show_origin: bool,
    pub include_selection: bool,
    pub include_appearance_guides: bool,
    pub include_keyboard_focus: bool,
}

impl Default for RenderPolicy {
    fn default() -> Self {
        Self {
            base_visibility: BaseVisibility::default(),
            detail: DetailPolicy::Full,
            background: BackgroundMode::Canvas,
            state: StateProjection::Captured,
            show_grid: false,
            show_origin: false,
            include_selection: true,
            include_appearance_guides: true,
            include_keyboard_focus: true,
        }
    }
}
impl RenderPolicy {
    pub fn full(settings: &crate::Settings) -> Self {
        Self {
            show_grid: settings.show_grid,
            show_origin: settings.show_origin_marker,
            ..Self::default()
        }
    }
    pub fn matched(settings: &crate::Settings, reference_scale: f32) -> Self {
        Self {
            detail: DetailPolicy::Match { reference_scale },
            ..Self::full(settings)
        }
    }
    pub fn clean(self) -> Self {
        Self {
            include_selection: false,
            include_appearance_guides: false,
            include_keyboard_focus: false,
            ..self
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Placement {
    Inside,
    #[default]
    Middle,
    Outside,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DashPattern {
    Error,
    WidthMismatch,
}
impl DashPattern {
    /// Alternating dash and gap lengths, starting with a dash at the first point.
    pub const fn segments(self) -> (&'static [f32], &'static [f32]) {
        match self {
            Self::Error => (&[5.], &[3.]),
            Self::WidthMismatch => (&[9., 2.], &[3., 3.]),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Stroke {
    pub width: f32,
    pub color: Rgba8,
    pub placement: Placement,
    pub dash: Option<DashPattern>,
    /// An underlay already widened to leave one device pixel of contrast.
    pub contrast_rim: bool,
}
impl Stroke {
    pub fn new(width: f32, color: Rgba8) -> Self {
        Self {
            width,
            color,
            ..Self::default()
        }
    }
    fn outset(self) -> f32 {
        match self.placement {
            Placement::Inside => 0.,
            Placement::Middle => self.width * 0.5,
            Placement::Outside => self.width,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Rotation {
    #[default]
    Zero,
    Clockwise,
    Half,
    CounterClockwise,
}
impl Rotation {
    pub fn then(self, next: Self) -> Self {
        [
            Self::Zero,
            Self::Clockwise,
            Self::Half,
            Self::CounterClockwise,
        ][(self as usize + next as usize) % 4]
    }
    pub fn vertical(f: Facing) -> Self {
        if matches!(f, Facing::South | Facing::North) {
            Self::facing(f)
        } else {
            Self::Zero
        }
    }

    pub fn facing(f: Facing) -> Self {
        match f {
            Facing::East => Self::Zero,
            Facing::South => Self::Clockwise,
            Facing::West => Self::Half,
            Facing::North => Self::CounterClockwise,
        }
    }
    pub fn rotate(self, v: Vec2F) -> Vec2F {
        match self {
            Self::Zero => v,
            Self::Clockwise => Vec2F::new(-v.y, v.x),
            Self::Half => -v,
            Self::CounterClockwise => Vec2F::new(v.y, -v.x),
        }
    }
    pub fn radians(self) -> f32 {
        use std::f32::consts::{FRAC_PI_2, PI};
        match self {
            Self::Zero => 0.,
            Self::Clockwise => FRAC_PI_2,
            Self::Half => PI,
            Self::CounterClockwise => -FRAC_PI_2,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    LeftTop,
    LeftCenter,
    LeftBottom,
    CenterTop,
    Center,
    CenterBottom,
    RightCenter,
}
impl Align {
    /// Vector from the origin of the unrotated layout to the anchor.
    pub fn offset(self, size: Vec2F) -> Vec2F {
        match self {
            Self::LeftTop => Vec2F::ZERO,
            Self::LeftCenter => Vec2F::new(0., size.y * 0.5),
            Self::LeftBottom => Vec2F::new(0., size.y),
            Self::CenterTop => Vec2F::new(size.x * 0.5, 0.),
            Self::Center => size * 0.5,
            Self::CenterBottom => Vec2F::new(size.x * 0.5, size.y),
            Self::RightCenter => Vec2F::new(size.x, size.y * 0.5),
        }
    }
}
#[derive(Clone, Debug, PartialEq)]
pub struct TextOp {
    pub anchor: PointF,
    pub text: String,
    pub font: Font,
    pub color: Rgba8,
    pub align: Align,
    pub rotation: Rotation,
    /// Synthetic bold displacement along the local baseline, in logical points.
    pub bold_offset: f32,
}
impl TextOp {
    pub fn new(
        anchor: PointF,
        align: Align,
        text: impl Into<String>,
        font: Font,
        color: Rgba8,
    ) -> Self {
        Self {
            anchor,
            align,
            text: text.into(),
            font,
            color,
            rotation: Rotation::Zero,
            bold_offset: 0.,
        }
    }
    pub fn origin(&self, size: Vec2F) -> PointF {
        self.anchor - self.rotation.rotate(self.align.offset(size))
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextMetrics {
    /// Layout size before anchoring or rotation.
    pub size: Vec2F,
    /// Conservative unclipped ink in scene coordinates, including style and rotation.
    pub ink: RectF,
}

/// Nearest-filtered Raster v1. The revision is scoped to the current instance
/// configuration. Keep the Arc to distinguish resets and reused component IDs.
#[derive(Clone, Debug, PartialEq)]
pub struct ImageOp {
    pub component: Id,
    pub image: Arc<PluginRaster>,
    /// UV order (0,0), (1,0), (1,1), (0,1).
    pub corners: [PointF; 4],
    pub tint: Rgba8,
}
impl ImageOp {
    pub fn revision_key(&self) -> (Id, u64) {
        (self.component, self.image.revision)
    }
}

/// One-point square grid dots. The procedural batch avoids allocating a vertex
/// array until the backend builds its mesh or rasterizes individual dots.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GridDots {
    pub viewport: RectF,
    pub first: PointF,
    pub spacing: f32,
    pub color: Rgba8,
}
impl GridDots {
    pub fn centers(self) -> impl Iterator<Item = PointF> {
        let columns = (self.viewport.width() / self.spacing).ceil() as usize;
        let rows = (self.viewport.height() / self.spacing).ceil() as usize;
        (0..=columns)
            .flat_map(move |column| {
                (0..=rows).map(move |row| {
                    self.first + Vec2F::new(column as f32, row as f32) * self.spacing
                })
            })
            .filter(move |&dot| self.viewport.contains(dot))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum DrawOp {
    Line {
        points: [PointF; 2],
        stroke: Stroke,
    },
    Path {
        points: Vec<PointF>,
        closed: bool,
        stroke: Stroke,
    },
    Convex {
        points: Vec<PointF>,
        fill: Rgba8,
        stroke: Stroke,
    },
    Triangles {
        points: Vec<PointF>,
        indices: Vec<[usize; 3]>,
        fill: Rgba8,
    },
    Rect {
        rect: RectF,
        radius: f32,
        fill: Rgba8,
        stroke: Stroke,
    },
    Circle {
        center: PointF,
        radius: f32,
        fill: Rgba8,
        stroke: Stroke,
    },
    Ellipse {
        center: PointF,
        radii: Vec2F,
        fill: Rgba8,
        stroke: Stroke,
    },
    Grid(GridDots),
    Text(TextOp),
    Image(ImageOp),
    /// Intersect with the current clip until the corresponding PopClip.
    PushClip(RectF),
    PopClip,
}

impl DrawOp {
    pub fn line(points: Vec<PointF>, stroke: Stroke) -> Self {
        Self::Path {
            points,
            closed: false,
            stroke,
        }
    }
    pub fn closed_line(points: Vec<PointF>, stroke: Stroke) -> Self {
        Self::Path {
            points,
            closed: true,
            stroke,
        }
    }
    pub fn convex_polygon(points: Vec<PointF>, fill: Rgba8, stroke: Stroke) -> Self {
        Self::Convex {
            points,
            fill,
            stroke,
        }
    }

    /// Cache geometry deliberately ignores clips so a later pan can reveal ink.
    pub fn bounds(&self, sink: &dyn CanvasSink) -> RectF {
        fn hull(points: &[PointF]) -> RectF {
            let mut r = RectF::EMPTY;
            for &p in points {
                r.extend_with(p);
            }
            r
        }
        match self {
            Self::Line { points, stroke } => hull(points).expand(stroke.outset()),
            Self::Path { points, stroke, .. } | Self::Convex { points, stroke, .. } => {
                hull(points).expand(stroke.outset())
            }
            Self::Triangles { points, .. } => hull(points),
            Self::Rect { rect, stroke, .. } => rect.expand(stroke.outset()),
            Self::Circle {
                center,
                radius,
                stroke,
                ..
            } => {
                RectF::from_center_size(*center, Vec2F::splat(2. * radius)).expand(stroke.outset())
            }
            Self::Ellipse {
                center,
                radii,
                stroke,
                ..
            } => RectF::from_center_size(*center, *radii * 2.).expand(stroke.outset()),
            Self::Grid(grid) => grid.viewport.expand(0.5),
            Self::Text(text) => sink.measure(text).ink,
            Self::Image(image) => hull(&image.corners),
            Self::PushClip(_) | Self::PopClip => RectF::EMPTY,
        }
    }
}

/// Balanced, disjoint runs of operations whose ink depends on a snapshot.
/// Bodies exclude contacts and selection marks.
#[derive(Clone, Copy, Debug)]
pub enum LiveInk {
    Wire {
        id: Id,
        highlighted: bool,
    },
    Junction(Id),
    Port(Id, usize),
    Badge {
        id: Id,
        segment: [PointF; 2],
    },
    /// When the only state-dependent ink is a value label, a backend
    /// hiding text below its visibility threshold can retain the entire body.
    Component {
        index: usize,
        value_em: Option<f32>,
    },
}

/// Backends provide the same layout for measurement and painting. The commands
/// are owned so the recording backend can retain paths and images without copying.
pub trait CanvasSink {
    /// A retained body containing hidden text expires when zoom reveals it.
    fn hidden_text(&self, _physical_em: f32) {}
    /// Identifies changes to working geometry, including previews.
    fn begin_geometry(&self, _generation: u64) {}
    /// A live backend can replay a previous body at this exact position in
    /// the stream. Ports, selection and runtime graphics are never included.
    fn reuse_body(&self, _id: Id, _position: PointF) -> Option<RectF> {
        None
    }
    fn finish_body(&self, _id: Id, _position: PointF) {}
    fn begin_live(&self, _ink: LiveInk) {}
    fn end_live(&self) {}
    fn emit(&self, op: DrawOp);
    fn measure(&self, text: &TextOp) -> TextMetrics;
}

#[derive(Default)]
pub struct RecordingCanvasSink<'a> {
    metrics: Option<&'a dyn CanvasSink>,
    ops: RefCell<Vec<DrawOp>>,
}
impl<'a> RecordingCanvasSink<'a> {
    /// Record using the same measurements as a live renderer. Default uses
    /// deterministic stub metrics for headless tests.
    pub fn with_metrics(sink: &'a dyn CanvasSink) -> Self {
        Self {
            metrics: Some(sink),
            ..Self::default()
        }
    }
    /// Finish one frame and reset the recorder.
    pub fn take(&self) -> Vec<DrawOp> {
        self.ops.take()
    }
    pub fn into_ops(self) -> Vec<DrawOp> {
        self.ops.into_inner()
    }
    pub fn replay(&self, sink: &dyn CanvasSink) {
        for op in self.ops.borrow().iter() {
            sink.emit(op.clone());
        }
    }
    pub fn bounds(&self) -> RectF {
        self.ops
            .borrow()
            .iter()
            .fold(RectF::EMPTY, |r, op| r.union(op.bounds(self)))
    }
}
impl CanvasSink for RecordingCanvasSink<'_> {
    fn emit(&self, op: DrawOp) {
        self.ops.borrow_mut().push(op);
    }
    fn measure(&self, text: &TextOp) -> TextMetrics {
        if let Some(sink) = self.metrics {
            return sink.measure(text);
        }
        // Deliberately independent of the installed fonts and platform DPI.
        let mut lines = 0;
        let mut columns = 0;
        for line in text.text.split('\n') {
            lines += 1;
            columns = columns.max(line.chars().count());
        }
        let size = Vec2F::new(columns as f32 * 0.6, lines as f32 * 1.2) * text.font.size;
        let origin = text.origin(size);
        let slant = if text.font.italic {
            text.font.size * 0.25
        } else {
            0.
        };
        let extent = size + Vec2F::new(slant + text.bold_offset, 0.);
        TextMetrics {
            size,
            ink: RectF::from_points(origin, origin + text.rotation.rotate(extent)),
        }
    }
}
