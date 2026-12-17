//! Session-local draft. Only a successful build may be installed as a document edit.
pub mod jobs;
pub mod memory;
pub use jobs::{Build, Destination, Reply, Request};
use logisim_core::{
    Circuit,
    generation::{Analysis, Error, Form, GateBasis, GenerationOptions, RebuildTarget},
};
pub use memory::Memory;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Inputs,
    Outputs,
    Table,
    Expression,
}

#[derive(Default)]
pub struct VariableEditor {
    pub selected: Option<usize>,
    pub name: String,
}

pub struct Generator {
    pub open: bool,
    pub serial: u64,
    pub computing: bool,
    pub building: bool,
    requested: Option<Request>,
    cache: logisim_core::generation::Minimizer,
    pub analysis: Analysis,
    pub tab: Tab,
    pub inputs: VariableEditor,
    pub outputs: VariableEditor,
    pub output: usize,
    pub draft: String,
    pub applied: String,
    pub form: Form,
    pub nand_only: bool,
    pub two_input_only: bool,
    pub name: String,
    pub target: Option<RebuildTarget>,
    pub replace_target: bool,
    pub error: Option<Error>,
}
impl Default for Generator {
    fn default() -> Self {
        let mut analysis = Analysis::expressions();
        for name in ["A", "B"] {
            analysis.add_input(name.into()).unwrap();
        }
        analysis.add_output("Y".into()).unwrap();
        Self {
            open: false,
            serial: 0,
            computing: false,
            building: false,
            requested: None,
            cache: Default::default(),
            analysis,
            tab: Tab::Inputs,
            inputs: Default::default(),
            outputs: Default::default(),
            output: 0,
            draft: "0".into(),
            applied: "0".into(),
            form: Form::default(),
            nand_only: false,
            two_input_only: false,
            name: "generated".into(),
            target: None,
            replace_target: false,
            error: None,
        }
    }
}
impl Generator {
    pub fn open_for_project(&mut self, project: &logisim_core::Project, truth_table: bool) {
        if !truth_table {
            self.hide_truth_table();
        }
        if project.named(&self.name).is_some() {
            let mut i = 2;
            while project.named(&format!("generated{i}")).is_some() {
                i += 1;
            }
            self.name = format!("generated{i}");
        }
        self.open = true;
    }

    /// Hide the table without converting or discarding its contents or a pending draft.
    pub fn hide_truth_table(&mut self) {
        if self.tab == Tab::Table {
            self.tab = Tab::Expression;
        }
    }
    pub fn load_analysis(&mut self, analysis: Analysis) {
        self.cancel_computation();
        *self = Self {
            serial: self.serial,
            tab: if analysis.outputs().is_empty() {
                Tab::Inputs
            } else if analysis.is_expression_mode() {
                Tab::Expression
            } else {
                Tab::Table
            },
            analysis,
            name: "analyzed".into(),
            ..Self::default()
        };
        self.refresh();
    }
    pub fn pending(&self) -> bool {
        self.draft != self.applied
    }
    pub fn refresh(&mut self) {
        self.cancel_computation();
        self.output = self
            .output
            .min(self.analysis.outputs().len().saturating_sub(1));
        self.applied = self
            .analysis
            .supplied_expression(self.output)
            .map(|e| e.text(self.analysis.inputs()))
            .unwrap_or_default();
        self.draft.clone_from(&self.applied);
        self.error = None;
        if self.applied.is_empty() {
            self.request_minimize();
        }
    }
    pub fn result(&mut self, result: Result<(), Error>) {
        match result {
            Ok(()) => self.refresh(),
            Err(error) => self.error = Some(error),
        }
    }
}
