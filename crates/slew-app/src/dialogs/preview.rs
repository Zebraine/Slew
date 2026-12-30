//! An image draft owns its document snapshot and file transform. Only the
//! bounded presentation and its pointer mapping depend on the dialog layout.
mod resolution;
mod viewport;
pub use resolution::{InvalidSize, Preset, Resolution, Side};

use super::{DialogState, HostDialog};
use crate::{WorkspaceState, workspace::WorkspaceExt};
use slew_editor::{Vec2F, drawing::Viewport, editor::Context, i18n::tr, tf};
use slew_render::export::{
    BackgroundMode, ExportError, ExportFrame, ExportScene, MAX_ZOOM, MIN_ZOOM, RenderPolicy,
};
use slew_render::text::Fonts;
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    AspectLock,
    Preset(Preset),
    UseLargestSafeSize,
    MatchView,
    FitAll,
    Zoom(bool),
    Viewport,
    Pan(i8, i8),
    Background(BackgroundMode),
    Grid,
    Options(bool),
    ChoosePath,
}

#[derive(Clone)]
pub struct ExportPreview {
    initial_view: Viewport,
    context: Context,
    document: u64,
    circuit: u64,
    snapshot: u64,
    pub(crate) scene: Arc<ExportScene>,
    pub(crate) frame: Option<ExportFrame>,
    pub(crate) encoding: Option<u64>,
    pub(crate) failure: Option<Arc<ExportError>>,
    pub(crate) warning: Option<String>,
    preview_error: Option<ExportError>,
    slot: Vec2F,
    inset: f32,
    pub resolution: Resolution,
    pub zoom: String,
    zoom_pending: bool,
    pub policy: RenderPolicy,
    pub options: bool,
}

fn percent(zoom: f64) -> String {
    let value = zoom * 100.;
    // Keep tiny fit results editable in decimal notation, rounding upward
    // at the lower limit so the field always validates against its own fit.
    let precision = (4. - value.log10().floor()).clamp(2., 44.) as usize;
    let unit = 10f64.powi(precision as i32);
    let rounded = (value * unit).round() / unit;
    let shown = if zoom < MIN_ZOOM && rounded < value {
        rounded + 1. / unit
    } else {
        rounded
    };
    format!("{shown:.precision$}")
        .trim_end_matches('0')
        .trim_end_matches('.')
        .into()
}

impl ExportPreview {
    pub fn capture(
        m: &WorkspaceState,
        view: Viewport,
        physical: [u32; 2],
        scale: f32,
        snapshot: u64,
    ) -> Self {
        let scene = Arc::new(ExportScene::capture(
            &m.editor,
            &m.appearance,
            m.display_settings(),
        ));
        let resolution = Resolution::new(physical);
        let mut failure = None;
        let frame =
            resolution
                .size()
                .ok()
                .and_then(|size| match ExportFrame::capture(view, size) {
                    Ok(frame) => Some(frame),
                    Err(error) => {
                        failure = Some(Arc::new(error));
                        None
                    }
                });
        Self {
            initial_view: view,
            policy: scene.matched(scale).clean(),
            scene,
            context: m.editor.session.context.clone(),
            document: m.document_revision(),
            circuit: m.editor.session.circuit_revision(),
            snapshot,
            resolution,
            frame,
            zoom: percent(f64::from(view.camera.zoom)),
            zoom_pending: false,
            preview_error: None,
            slot: Vec2F::ZERO,
            inset: 0.,
            failure,
            warning: None,
            options: false,
            encoding: None,
        }
    }

    /// Follow the simulation presented by the workbench until Export freezes
    /// the scene. Never mix a different circuit or instance into this draft.
    pub fn follow(&mut self, m: &WorkspaceState, snapshot: u64) {
        if !self.encoding()
            && snapshot != self.snapshot
            && !self.context.appearance_mode
            && self.context == m.editor.session.context
            && self.document == m.document_revision()
            && self.circuit == m.editor.session.circuit_revision()
        {
            self.scene = Arc::new(self.scene.refreshed(&m.editor.simulation.view));
            self.snapshot = snapshot;
        }
    }

    pub fn frame(&self) -> Option<ExportFrame> {
        self.frame
    }
    pub fn scene(&self) -> &ExportScene {
        &self.scene
    }
    pub(crate) fn failed(&mut self, error: ExportError) {
        self.encoding = None;
        self.warning = Some(error_message(&error));
    }
    pub fn encoding(&self) -> bool {
        self.encoding.is_some()
    }
    pub fn enabled(&self, op: Op) -> bool {
        !self.encoding()
            && match op {
                Op::ChoosePath => self.ready(),
                Op::UseLargestSafeSize => self.resolution.safe_size().is_some(),
                _ => true,
            }
    }
    pub fn ready(&self) -> bool {
        !self.encoding() && self.validate().is_ok()
    }
    pub fn validate(&self) -> Result<(), String> {
        let size = self.resolution.size().map_err(InvalidSize::message)?;
        if let Some(e) = &self.failure {
            return Err(error_message(e));
        }
        if self.zoom_factor().is_none() {
            return Err(tf!(
                "Enter a framing zoom from {}% to {}%.",
                percent(self.minimum()),
                percent(MAX_ZOOM)
            ));
        }
        if self.zoom_pending || self.frame.map(ExportFrame::output) != Some(size) {
            return Err(error_message(&ExportError::PrecisionLoss));
        }
        Ok(())
    }
    pub fn set_preview_error(&mut self, error: Option<ExportError>) -> bool {
        if self.preview_error == error {
            return false;
        }
        self.preview_error = error;
        true
    }
    pub fn message(&self) -> Option<String> {
        self.validate()
            .err()
            .or_else(|| self.warning.clone())
            .or_else(|| self.preview_error.as_ref().map(error_message))
    }
    fn minimum(&self) -> f64 {
        self.frame.map_or(MIN_ZOOM, ExportFrame::min_zoom)
    }
    fn zoom_factor(&self) -> Option<f64> {
        let text = self.zoom.trim();
        let text = text.strip_suffix('%').unwrap_or(text);
        if !text.bytes().all(|c| c.is_ascii_digit() || c == b'.') {
            return None;
        }
        let value = text.parse::<f64>().ok()? / 100.;
        (self.minimum()..=MAX_ZOOM)
            .contains(&value)
            .then_some(value)
    }
    fn invalidate(&mut self) {
        self.failure = None;
        self.warning = None;
    }
    fn resize(&mut self) {
        self.invalidate();
        let Ok(size) = self.resolution.size() else {
            return;
        };
        let resized = match self.frame {
            Some(f) => f.resized(size),
            None => ExportFrame::capture(self.initial_view, size),
        };
        match resized {
            Ok(f) => {
                self.frame = Some(f);
                if self.zoom_pending {
                    self.apply_typed_zoom();
                }
            }
            Err(e) => self.failure = Some(Arc::new(e)),
        }
    }
    pub fn edit_size(&mut self, side: Side, text: &str) {
        if self.encoding() {
            return;
        }
        self.resolution.edit(side, text);
        self.resize();
    }
    pub fn edit_zoom(&mut self, text: &str) {
        if self.encoding() || self.zoom == text {
            return;
        }
        self.invalidate();
        self.zoom = text.into();
        self.zoom_pending = true;
        self.apply_typed_zoom();
    }
    fn apply_typed_zoom(&mut self) {
        if let (Some(f), Some(z)) = (self.frame, self.zoom_factor()) {
            self.set_frame(f.zoom_at(z, f.logical().map(|l| l * 0.5)), false);
        }
    }
    fn set_frame(&mut self, result: Result<ExportFrame, ExportError>, format: bool) {
        match result {
            Ok(f) => {
                self.frame = Some(f);
                self.zoom_pending = false;
                if format {
                    self.zoom = percent(f.zoom());
                }
            }
            Err(e) => self.failure = Some(Arc::new(e)),
        }
    }
    fn reframe(&mut self, result: Result<ExportFrame, ExportError>) {
        self.invalidate();
        self.set_frame(result, true);
    }

    pub fn apply(&mut self, op: Op, shift: bool, fonts: &Fonts) {
        if !self.enabled(op) {
            return;
        }
        match op {
            Op::ChoosePath => {
                static NEXT: AtomicU64 = AtomicU64::new(1);
                self.warning = None;
                self.encoding = Some(NEXT.fetch_add(1, Ordering::Relaxed));
            }
            Op::Options(v) => self.options = v,
            Op::Viewport => {}
            Op::Pan(x, y) => {
                self.pan(Vec2F::new(f32::from(x), f32::from(y)) * if shift { 100. } else { 20. })
            }
            Op::AspectLock => self.resolution.toggle_lock(),
            Op::Preset(p) => {
                self.resolution.select(p);
                self.resize();
            }
            Op::UseLargestSafeSize => {
                if let Some(size) = self.resolution.safe_size() {
                    let (w, h) = size.dimensions();
                    self.resolution.set(w, h);
                    self.resize();
                }
            }
            Op::MatchView => {
                if let Ok(size) = self.resolution.size() {
                    self.reframe(ExportFrame::capture(self.initial_view, size));
                }
            }
            Op::FitAll => {
                let Ok(size) = self.resolution.size() else {
                    return;
                };
                // Fit only needs the extent. Allow recovery even when the
                // original center is beyond the requested pixel precision.
                let base = self.frame.and_then(|f| f.resized(size).ok()).map_or_else(
                    || {
                        ExportFrame::contain(
                            [0.; 2],
                            [
                                self.initial_view.rect.width(),
                                self.initial_view.rect.height(),
                            ]
                            .map(f64::from),
                            1.,
                            size,
                        )
                    },
                    Ok,
                );
                self.reframe(base.and_then(|f| self.scene.fit(f, self.policy, fonts.clone())));
            }
            Op::Zoom(inward) => {
                if let Some(f) = self.frame {
                    let step = if shift { 2. } else { 1.1 };
                    let z = f.zoom() * if inward { step } else { 1. / step };
                    self.reframe(f.zoom_at(
                        z.clamp(f.min_zoom(), MAX_ZOOM),
                        f.logical().map(|l| l * 0.5),
                    ));
                }
            }
            Op::Background(mode) => {
                self.policy.background = mode;
                self.warning = None;
            }
            Op::Grid => {
                self.policy.show_grid = !self.policy.show_grid;
                self.warning = None;
            }
        }
    }
}

pub(crate) fn error_message(e: &ExportError) -> String {
    match e {
        ExportError::InvalidTransform => tr("Invalid framing. Use Match view or Fit all."),
        ExportError::PrecisionLoss => {
            tr("Pixel precision lost. Recenter with Fit all or reduce the resolution.")
        }
        ExportError::FitInfeasible => {
            tr("The artwork cannot fit at this size. Increase the resolution or frame it manually.")
        }
        ExportError::LabelBudget => tr("Text is too large. Zoom out or reduce the resolution."),
        ExportError::GlyphBudget => {
            tr("Glyph memory limit reached. Zoom out or reduce the resolution.")
        }
        ExportError::MaskBudget => {
            tr("Text mask limit reached. Zoom out or reduce the resolution.")
        }
        ExportError::Render(detail) => {
            return tf!(
                "Rendering failed. Reduce the resolution and retry. {}",
                tr(detail)
            );
        }
        ExportError::Encode(detail) => {
            return tf!(
                "PNG encoding failed. Retry or reduce the resolution. {}",
                tr(detail)
            );
        }
    }
    .into()
}

/// Only the worker can mint this continuation. The picker accepts it once
/// and only for the frozen draft which requested the encoding.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Encoded {
    pub(crate) key: u64,
    pub(crate) png: Vec<u8>,
}
