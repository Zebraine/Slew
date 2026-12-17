//! Analysis presentation and host requests; evaluation belongs to logisim-sim.
use crate::{Workspace, i18n::tr};
use logisim_core::{
    Id,
    generation::{Analysis, Error},
};

pub(crate) use logisim_editor::analysis::AnalysisController as AnalysisUi;
impl Workspace {
    pub fn request_analysis(&mut self) {
        self.request_circuit_analysis(self.active_circuit());
    }
    /// Analyze a definition without changing the circuit currently on the canvas.
    pub fn request_circuit_analysis(&mut self, id: Id) {
        self.finish_edit();

        if self.analysis.request(
            &self.editor.session.project,
            id,
            self.document.partial,
            &self.generated_expressions,
            &mut self.generator,
        ) {
            self.open_generator();
        }
    }
    pub fn take_analysis_request(&mut self) -> Option<(u64, Id)> {
        self.analysis.take_analysis_request()
    }
    pub fn analysis_pending(&self, serial: u64) -> bool {
        self.analysis.analysis_pending(serial)
    }
    pub fn receive_analysis(&mut self, serial: u64, result: Result<Analysis, Error>) {
        if self.analysis.receive(
            &self.editor.session.project,
            &mut self.generator,
            serial,
            result,
        ) {
            self.open_generator();
        }
    }
    pub(crate) fn analysis_dialog(&mut self, ctx: &egui::Context) {
        if !self.analysis.open() {
            return;
        }
        let dismiss = crate::dialog::Dialog::report("circuit-analysis", ctx).show(ctx, tr("Analyze Circuit"), |dialog| {
            dialog.body(|ui| {
                if let Some(error) = self.analysis.error() {
                    ui.colored_label(crate::theme::palette(ui.ctx()).danger, tr(error.message));
                    ui.label(&error.detail);
                } else {
                    ui.horizontal(|ui| { ui.spinner(); ui.label(tr("Analyzing circuit…")); });
                    ui.weak(tr("Only stateless combinational circuits are supported. The current simulation is unchanged."));
                }
            });
            dialog.footer(if self.analysis.error().is_some() { "Close" } else { "Cancel" }, |_| {});
        });
        if dismiss != crate::dialog::Dismiss::Open {
            self.analysis.cancel();
        }
    }
}
