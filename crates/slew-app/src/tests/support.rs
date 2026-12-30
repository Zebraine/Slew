pub(crate) use crate::test_support::Temp;
pub(crate) mod plugins;

use crate::workspace::{Workspace, WorkspaceExt};
use slew_core::{
    Id, Project,
    generation::{Analysis, Error},
};
use slew_editor::{analysis::AnalysisController, generation::Generator};

/// Use the same editor controllers and pending serials as the desktop dialogs.
#[derive(Default)]
pub(crate) struct Draft {
    pub model: Workspace,
    analysis: AnalysisController,
    generator: Generator,
}
impl std::ops::Deref for Draft {
    type Target = Workspace;
    fn deref(&self) -> &Workspace {
        &self.model
    }
}
impl std::ops::DerefMut for Draft {
    fn deref_mut(&mut self) -> &mut Workspace {
        &mut self.model
    }
}
impl Draft {
    pub fn replace_project(&mut self, p: Project) {
        self.analysis.cancel();
        self.generator.cancel_computation();
        self.model.replace_project(p);
    }
    pub fn request_analysis(&mut self) {
        self.request_circuit_analysis(self.model.active_circuit())
    }
    pub fn request_circuit_analysis(&mut self, id: Id) {
        self.analysis.request(
            self.model.project(),
            id,
            false,
            &Default::default(),
            &mut self.generator,
        );
    }
    pub fn analysis_pending(&self, serial: u64) -> bool {
        self.analysis.analysis_pending(serial)
    }
    pub fn take_analysis_request(&mut self) -> Option<(u64, Id)> {
        self.analysis.take_analysis_request()
    }
    pub fn receive_analysis(&mut self, serial: u64, result: Result<Analysis, Error>) {
        if self
            .analysis
            .receive(self.model.project(), &mut self.generator, serial, result)
        {
            self.generator
                .open_for_project(self.model.project(), self.model.settings.truth_table);
        }
    }
    pub fn show_expressions(&mut self) {
        self.generator.section = slew_editor::generation::Section::Expressions;
        self.generator.ensure_expression();
    }
    pub fn take_generation_request(&mut self) -> Option<slew_editor::generation::Request> {
        self.generator.take_request()
    }
    pub fn generation_pending(&self, serial: u64) -> bool {
        self.generator.generation_pending(serial)
    }
    pub fn receive_generation(
        &mut self,
        serial: u64,
        result: Result<slew_editor::generation::Reply, Error>,
    ) {
        assert!(
            self.generator
                .receive(serial, result, self.model.settings.truth_table)
                .is_none()
        );
    }
    pub fn error(&self) -> Option<&'static str> {
        self.analysis
            .error()
            .or(self.generator.error.as_ref())
            .map(|e| e.message)
    }
}
