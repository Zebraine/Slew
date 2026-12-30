//! Owned document input and exact CPU proof. Capture on the UI thread, share
//! the immutable snapshot and keep replay caches local to each target.
mod frame;
mod proof;
pub use frame::{Aspect, ExportFrame, MAX_ZOOM, MIN_ZOOM, OutputSize, SizeError};
pub use proof::Proof;
pub use slew_editor::scene::{BackgroundMode, DetailPolicy, RenderPolicy, StateProjection};

use crate::{
    SceneSink, cpu,
    text::{self, Fonts},
};
use slew_core::{Appearance, Circuit, Id, Kind};
use slew_editor::{
    Camera, Editor, EditorDisplay, PointF, RectF, Settings, SimulationView, Vec2F,
    appearance::AppearanceEditor,
    drawing::{self, Painter, Viewport},
    editor::ProjectObserver,
    i18n,
    scene::DrawOp,
};
use std::{collections::BTreeSet, sync::Arc};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExportError {
    InvalidTransform,
    PrecisionLoss,
    FitInfeasible,
    LabelBudget,
    GlyphBudget,
    MaskBudget,
    Render(String),
    Encode(String),
}

impl ExportError {
    pub fn render(message: String) -> Self {
        match message.as_str() {
            text::LABEL_LIMIT => Self::LabelBudget,
            text::GLYPH_LIMIT => Self::GlyphBudget,
            text::MASK_LIMIT => Self::MaskBudget,
            _ => Self::Render(message),
        }
    }
}

/// A snapshot of the working circuit, independent of subsequent edits,
/// simulation ticks and preference changes. No pointer or draft gestures.
pub struct ExportScene {
    circuit: Arc<Circuit>,
    selection: Arc<BTreeSet<Id>>,
    simulation: SimulationView,
    display: EditorDisplay,
    base_visibility: slew_editor::BaseVisibility,
    settings: Settings,
    appearance: Option<Arc<(Appearance, AppearanceEditor)>>,
}

impl ExportScene {
    pub fn capture(
        editor: &Editor<impl ProjectObserver>,
        appearance: &AppearanceEditor,
        settings: Settings,
    ) -> Self {
        let symbol = editor.session.context.appearance_mode.then(|| {
            let mut guides = AppearanceEditor::default();
            guides.selected.clone_from(&appearance.selected);
            guides.vertex = appearance.vertex;
            Arc::new((AppearanceEditor::current(editor), guides))
        });
        Self {
            circuit: Arc::new(editor.session.circuit.clone()),
            selection: Arc::new(editor.session.selection.clone()),
            simulation: editor.simulation.view.clone(),
            display: editor.display,
            base_visibility: editor.base_visibility,
            settings,
            appearance: symbol,
        }
    }

    /// Replace only the presented simulation projection. The caller verifies
    /// that it belongs to this document and instance before refreshing.
    pub fn refreshed(&self, simulation: &SimulationView) -> Self {
        Self {
            circuit: self.circuit.clone(),
            selection: self.selection.clone(),
            simulation: simulation.clone(),
            display: self.display,
            base_visibility: self.base_visibility,
            settings: self.settings.clone(),
            appearance: self.appearance.clone(),
        }
    }

    pub fn matched(&self, reference_scale: f32) -> RenderPolicy {
        RenderPolicy {
            base_visibility: self.base_visibility,
            ..RenderPolicy::matched(&self.settings, reference_scale)
        }
    }

    fn draw(
        &self,
        sink: &SceneSink,
        view: Viewport,
        policy: RenderPolicy,
        measure: bool,
        density: f32,
    ) -> Result<Vec<DrawOp>, ExportError> {
        if let DetailPolicy::Match { reference_scale } = policy.detail
            && (!reference_scale.is_finite() || reference_scale <= 0.)
        {
            return Err(ExportError::InvalidTransform);
        }
        // Keep the camera origin unchanged while disabling viewport culling.
        // This includes text and badges beyond nominal component bounds.
        let clip = if measure {
            RectF::from_center_size(PointF::ZERO, Vec2F::splat(1e25))
        } else {
            view.rect
        };
        let p = Painter::new(sink, clip, density, sink.theme(&self.settings))
            .with_policy(policy, view.camera.zoom);
        if !measure {
            drawing::background(&p, &view, policy.show_grid, policy.show_origin);
        }
        i18n::with_language(self.settings.language, || {
            if let Some((appearance, guides)) = self.appearance.as_deref() {
                drawing::appearance_ink(&p, &view, &self.circuit, self.display, guides, appearance);
            } else {
                drawing::circuit(
                    &p,
                    &view,
                    &self.circuit,
                    &self.selection,
                    &self.simulation,
                    &mut sink.cache.borrow_mut(),
                    self.display,
                );
            }
        });
        Ok(sink.take())
    }

    /// Record at the file camera and ink density while retaining the preview's
    /// own measurement and raster caches. Live text is sized at replay time.
    pub fn record_into(
        &self,
        sink: &SceneSink,
        frame: ExportFrame,
        policy: RenderPolicy,
    ) -> Result<Vec<DrawOp>, ExportError> {
        self.draw(
            sink,
            frame.viewport(),
            policy,
            false,
            frame.density() as f32,
        )
    }

    fn validate_text(ops: &[DrawOp], sink: &SceneSink) -> Result<(), ExportError> {
        for op in ops {
            if let DrawOp::Text(label) = op {
                sink.validate_label(label)
                    .map_err(|_| ExportError::LabelBudget)?;
            }
        }
        Ok(())
    }

    /// A fresh, fully expanded display list for exact CPU or GPU replay.
    pub fn record(
        &self,
        frame: ExportFrame,
        policy: RenderPolicy,
        fonts: Fonts,
    ) -> Result<(SceneSink, Vec<DrawOp>), ExportError> {
        let sink = SceneSink::with_fonts(frame.density() as f32, fonts);
        let ops = self.record_into(&sink, frame, policy)?;
        Self::validate_text(&ops, &sink)?;
        Ok((sink, ops))
    }

    pub fn render(
        &self,
        frame: ExportFrame,
        policy: RenderPolicy,
        fonts: Fonts,
    ) -> Result<Proof, ExportError> {
        let sink = Self::output_sink(frame.density() as f32, policy, fonts);
        let ops = self.record_into(&sink, frame, policy)?;
        Self::validate_text(&ops, &sink)?;
        let (w, h) = frame.output().dimensions();
        let map = cpu::render_sized(&sink, frame.viewport().rect, &ops, w, h, sink.scale())
            .map_err(ExportError::render)?;
        Ok(Proof(map))
    }

    fn output_sink(scale: f32, policy: RenderPolicy, fonts: Fonts) -> SceneSink {
        match policy.detail {
            DetailPolicy::Match { .. } => SceneSink::for_screenshot(scale, fonts),
            DetailPolicy::Full => SceneSink::with_fonts(scale, fonts),
        }
    }

    /// Unit world ink. A second pass at the fitted zoom accounts for ink
    /// specified in screen points (including selection, badges and contacts).
    pub fn measure_ink_bounds(
        &self,
        policy: RenderPolicy,
        fonts: Fonts,
    ) -> Result<RectF, ExportError> {
        self.bounds_at(&Self::output_sink(1., policy, fonts), policy, 1.)
    }

    fn bounds_at(
        &self,
        sink: &SceneSink,
        policy: RenderPolicy,
        zoom: f32,
    ) -> Result<RectF, ExportError> {
        let view = Viewport {
            rect: RectF::from_min_size(PointF::ZERO, Vec2F::splat(1.)),
            camera: Camera {
                zoom,
                offset: Vec2F::ZERO,
            },
        };
        let ops = self.draw(sink, view, policy, true, sink.scale())?;
        Self::validate_text(&ops, sink)?;
        let mut bounds = RectF::EMPTY;
        for op in &ops {
            let ink = op.bounds(sink);
            if ink != RectF::EMPTY {
                bounds = bounds.union(ink);
            }
        }
        if self.appearance.is_none() {
            for c in &self.circuit.components {
                if c.kind == Kind::Plugin
                    && let Some(plugin) = &c.plugin
                {
                    for [x, y] in plugin.tool.bounds {
                        bounds.extend_with(
                            view.screen(
                                c.position + c.facing.transform(slew_core::Point::new(x, y)),
                            ),
                        );
                    }
                }
            }
        }
        if bounds == RectF::EMPTY {
            return Ok(RectF::from_center_size(
                PointF::ZERO,
                Vec2F::new(320., 200.),
            ));
        }
        if !bounds.is_finite() {
            return Err(ExportError::InvalidTransform);
        }
        Ok(RectF::from_min_max(
            view.world(bounds.min).to_point(),
            view.world(bounds.max).to_point(),
        ))
    }

    pub fn fit(
        &self,
        frame: ExportFrame,
        policy: RenderPolicy,
        fonts: Fonts,
    ) -> Result<ExportFrame, ExportError> {
        let sink = Self::output_sink(1., policy, fonts);
        let mut ink = self.bounds_at(&sink, policy, 1.)?;
        sink.set_scale(frame.density() as f32);
        for _ in 0..8 {
            let fit = frame.fit(ink)?;
            let actual = self.bounds_at(&sink, policy, fit.zoom() as f32)?;
            let next = frame.fit(actual)?;
            let change = (next.zoom() - fit.zoom()).abs() / fit.zoom();
            let drift = (0..2)
                .map(|i| (next.center()[i] - fit.center()[i]).abs() * fit.zoom())
                .fold(0_f64, f64::max);
            if change < 1e-5 && drift < 0.01 {
                return Ok(next);
            }
            ink = actual;
        }
        Err(ExportError::FitInfeasible)
    }
}

#[cfg(test)]
mod tests;
