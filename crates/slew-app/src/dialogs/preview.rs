//! An image draft owns its document snapshot and file transform. Only the
//! bounded presentation and its pointer mapping depend on the dialog layout.
mod display;
mod resolution;
pub use display::Display;
pub(crate) use display::Sample;
pub use resolution::{InvalidSize, Preset, Resolution, Side};

use super::{DialogState, HostDialog};
use crate::{WorkspaceState, workspace::WorkspaceExt};
use slew_editor::{Vec2F, drawing::Viewport, editor::Context, i18n::tr, tf};
use slew_render::export::{
    BackgroundMode, DetailPolicy, ExportError, ExportFrame, ExportScene, MAX_ZOOM, MIN_ZOOM, Proof,
    RenderPolicy, StateProjection,
};
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameMode {
    Match,
    Fit,
    Custom,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    AspectLock,
    Preset(Preset),
    UseLargestSafeSize,
    FrameMode(FrameMode),
    Zoom(bool),
    Inspect,
    Viewport,
    Pan(i8, i8),
    Background(BackgroundMode),
    Grid,
    Origin,
    Detail(bool),
    CleanOutput,
    StateMode(StateProjection),
    Refresh,
    Options(bool),
    ChoosePath,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Key {
    session: u64,
    serial: u64,
    document: u64,
    circuit: u64,
    snapshot: u64,
}

#[derive(Clone)]
pub struct ExportPreview {
    initial_scene: Arc<ExportScene>,
    initial_view: Viewport,
    initial_frame: Option<ExportFrame>,
    scale: f32,
    context: Context,
    pub(crate) key: Key,
    pub(crate) scene: Arc<ExportScene>,
    pub(crate) frame: Option<ExportFrame>,
    pub(crate) fit_pending: bool,
    pub(crate) proof: Option<Arc<Proof>>,
    pub(crate) encoding: bool,
    pub(crate) failure: Option<Arc<ExportError>>,
    pub(crate) warning: Option<String>,
    slot: display::Slot,
    pub(crate) display: Option<Arc<Display>>,
    inspect: Option<[f64; 2]>,
    pub resolution: Resolution,
    pub zoom: String,
    zoom_pending: bool,
    pub mode: FrameMode,
    pub policy: RenderPolicy,
    pub tick: u64,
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
        static NEXT: AtomicU64 = AtomicU64::new(1);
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
            initial_scene: scene.clone(),
            initial_view: view,
            initial_frame: frame,
            policy: scene.matched(scale),
            scene,
            scale,
            context: m.editor.session.context.clone(),
            key: Key {
                session: NEXT.fetch_add(1, Ordering::Relaxed),
                serial: 0,
                document: m.document_revision(),
                circuit: m.editor.session.circuit_revision(),
                snapshot,
            },
            resolution,
            frame,
            zoom: percent(f64::from(view.camera.zoom)),
            zoom_pending: false,
            mode: FrameMode::Match,
            tick: m.editor.simulation.view.ticks,
            slot: Default::default(),
            display: None,
            inspect: None,
            proof: None,
            failure,
            warning: None,
            options: false,
            encoding: false,
            fit_pending: false,
        }
    }
    pub fn frame(&self) -> Option<ExportFrame> {
        self.frame
    }
    pub fn scene(&self) -> &ExportScene {
        &self.scene
    }
    pub fn appearance(&self) -> bool {
        self.context.appearance_mode
    }
    pub fn inspecting(&self) -> bool {
        self.inspect.is_some()
    }
    pub(crate) fn failed(&mut self, error: ExportError) {
        if self.encoding {
            self.encoding = false;
            self.warning = Some(error_message(&error));
        } else {
            self.fit_pending = false;
            self.failure = Some(Arc::new(error));
        }
    }
    pub fn display_failed(&mut self) {
        self.display = None;
        self.failure = Some(Arc::new(ExportError::InvalidPreview));
    }
    pub fn encoding(&self) -> bool {
        self.encoding
    }
    pub fn enabled(&self, op: Op) -> bool {
        !self.encoding
            && match op {
                Op::ChoosePath => self.ready(),
                Op::Zoom(_) => !self.inspecting(),
                Op::UseLargestSafeSize => self.resolution.safe_size().is_some(),
                Op::Inspect => self.frame.is_some(),
                Op::StateMode(_) | Op::Refresh => !self.appearance(),
                _ => true,
            }
    }
    pub fn ready(&self) -> bool {
        !self.encoding
            && self.proof.is_some()
            && self.validate().is_ok()
            && self
                .display
                .as_ref()
                .is_some_and(|d| Some(d.sample) == self.sample())
    }
    pub fn validate(&self) -> Result<(), String> {
        let size = self.resolution.size().map_err(InvalidSize::message)?;
        if let Some(e) = &self.failure {
            return Err(error_message(e));
        }
        if self.zoom_factor().is_none() {
            return Err(tf!(
                "Enter a framing zoom from {}% to 6,400%.",
                percent(self.minimum())
            ));
        }
        if self.zoom_pending || self.frame.map(ExportFrame::output) != Some(size) {
            return Err(error_message(&ExportError::PrecisionLoss));
        }
        Ok(())
    }
    pub fn message(&self) -> Option<String> {
        self.validate().err().or_else(|| self.warning.clone())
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
        self.key.serial = self.key.serial.wrapping_add(1);
        self.proof = None;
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
                if self.inspect.is_some() {
                    self.center_crop();
                }
            }
            Err(e) => self.failure = Some(Arc::new(e)),
        }
    }
    pub fn edit_size(&mut self, side: Side, text: &str) {
        if self.encoding {
            return;
        }
        self.resolution.edit(side, text);
        self.resize();
    }
    pub fn edit_zoom(&mut self, text: &str) {
        if self.encoding || self.inspecting() || self.zoom == text {
            return;
        }
        self.invalidate();
        self.fit_pending = false;
        self.zoom = text.into();
        self.zoom_pending = true;
        self.apply_typed_zoom();
    }
    fn apply_typed_zoom(&mut self) {
        if let (Some(f), Some(z)) = (self.frame, self.zoom_factor()) {
            self.set_frame(
                f.zoom_at(z, f.logical().map(|l| l * 0.5)),
                FrameMode::Custom,
                false,
            );
        }
    }
    fn set_frame(
        &mut self,
        result: Result<ExportFrame, ExportError>,
        mode: FrameMode,
        format: bool,
    ) {
        self.fit_pending = false;
        match result {
            Ok(f) => {
                self.frame = Some(f);
                self.mode = mode;
                self.zoom_pending = false;
                if format {
                    self.zoom = percent(f.zoom());
                }
            }
            Err(e) => self.failure = Some(Arc::new(e)),
        }
    }
    pub(crate) fn fitted(&mut self, frame: ExportFrame) {
        self.set_frame(Ok(frame), FrameMode::Fit, true);
    }
    fn custom(&mut self, result: Result<ExportFrame, ExportError>) {
        self.invalidate();
        self.set_frame(result, FrameMode::Custom, true);
    }
    fn center_crop(&mut self) {
        self.inspect = self.frame.map(|f| {
            let (w, h) = f.output().dimensions();
            [w, h].map(|n| f64::from(n) * 0.5)
        });
    }

    fn refresh(&mut self, m: &WorkspaceState, snapshot: u64) {
        if self.appearance() {
            return;
        }
        if self.context != m.editor.session.context
            || self.key.document != m.document_revision()
            || self.key.circuit != m.editor.session.circuit_revision()
            || m.editor.simulation.view.awaiting_snapshot
        {
            self.warning =
                Some(tr("Simulation is updating. Try Refresh again or reopen the image.").into());
            return;
        }
        self.invalidate();
        self.scene = Arc::new(self.initial_scene.refreshed(&m.editor.simulation.view));
        self.key.snapshot = snapshot;
        self.tick = m.editor.simulation.view.ticks;
        self.policy.state = StateProjection::Captured;
    }

    pub fn apply(&mut self, op: Op, shift: bool, m: &WorkspaceState, snapshot: u64) {
        if !self.enabled(op) {
            return;
        }
        match op {
            Op::ChoosePath => {
                self.warning = None;
                self.encoding = true;
            }
            Op::Options(v) => self.options = v,
            Op::Viewport | Op::FrameMode(FrameMode::Custom) => {}
            Op::Refresh => self.refresh(m, snapshot),
            Op::Inspect => {
                if self.inspect.is_some() {
                    self.inspect = None;
                } else {
                    self.center_crop();
                }
            }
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
                    self.resolution.set(w, h, Preset::Custom);
                    self.resize();
                }
            }
            Op::FrameMode(mode) => {
                let Ok(size) = self.resolution.size() else {
                    return;
                };
                self.invalidate();
                self.inspect = None;
                if mode == FrameMode::Match {
                    let result = match self.initial_frame {
                        Some(f) => f.resized(size),
                        None => ExportFrame::capture(self.initial_view, size),
                    };
                    self.set_frame(result, mode, true);
                } else {
                    // Fitting needs the extent alone. It must be possible
                    // to recover from a center beyond pixel precision.
                    let result = self.frame.and_then(|f| f.resized(size).ok()).map_or_else(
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
                    match result {
                        Ok(f) => {
                            self.frame = Some(f);
                            self.fit_pending = true;
                            self.zoom_pending = false;
                            self.zoom = percent(f.zoom());
                        }
                        Err(e) => self.failure = Some(Arc::new(e)),
                    }
                }
            }
            Op::Zoom(inward) => {
                if let Some(f) = self.frame {
                    let step = if shift { 2. } else { 1.1 };
                    let z = f.zoom() * if inward { step } else { 1. / step };
                    self.custom(f.zoom_at(
                        z.clamp(f.min_zoom(), MAX_ZOOM),
                        f.logical().map(|l| l * 0.5),
                    ));
                }
            }
            Op::Background(mode) => self.change_policy(|p| p.background = mode),
            Op::Grid => self.change_policy(|p| p.show_grid = !p.show_grid),
            Op::Origin => self.change_policy(|p| p.show_origin = !p.show_origin),
            Op::StateMode(mode) => self.change_policy(|p| p.state = mode),
            Op::Detail(full) => {
                let detail = if full {
                    DetailPolicy::Full
                } else {
                    self.initial_scene.matched(self.scale).detail
                };
                self.change_policy(|p| p.detail = detail);
            }
            Op::CleanOutput => {
                let defaults = self.initial_scene.matched(self.scale);
                self.change_policy(|p| {
                    if p.include_selection {
                        *p = p.clean();
                    } else {
                        p.include_selection = defaults.include_selection;
                        p.include_appearance_guides = defaults.include_appearance_guides;
                        p.include_keyboard_focus = defaults.include_keyboard_focus;
                    }
                });
            }
        }
    }
    fn change_policy(&mut self, change: impl FnOnce(&mut RenderPolicy)) {
        let old = self.policy;
        change(&mut self.policy);
        if self.policy != old {
            self.invalidate();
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
            tr("Glyph memory limit reached. Reduce the resolution or use Match detail.")
        }
        ExportError::MaskBudget => {
            tr("Text mask limit reached. Zoom out or reduce the resolution.")
        }
        ExportError::InvalidPreview => {
            tr("Cannot display the preview. Resize the window or reduce the resolution.")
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
    pub(crate) key: Key,
    pub(crate) png: Vec<u8>,
}
