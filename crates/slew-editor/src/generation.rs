//! Session-local draft. Only a successful build may be installed as a document edit.
pub mod jobs;
pub mod memory;
pub use jobs::{Build, Destination, Reply, Request};
pub use memory::Memory;
use slew_core::{
    Circuit,
    generation::{Analysis, Error, Form, GateBasis, GenerationOptions, RebuildTarget},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Section {
    CircuitAnalysis,
    #[default]
    InputsOutputs,
    TruthTable,
    Expressions,
    BuildOptions,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Stage {
    #[default]
    Idle,
    Analyzing,
    Converting,
    Minimizing,
    Simplifying,
    Preparing,
    AwaitingReplaceConfirm,
    Installing,
}
impl Stage {
    pub fn running(self) -> bool {
        !matches!(self, Self::Idle | Self::AwaitingReplaceConfirm)
    }
    pub fn editing(self) -> bool {
        matches!(self, Self::Idle | Self::Minimizing | Self::Simplifying)
    }
}

#[derive(Default)]
pub struct VariableEditor {
    pub selected: Option<usize>,
    pub name: String,
}

pub struct Generator {
    pub open: bool,
    pub serial: u64,
    pub stage: Stage,
    pub source_revision: u64,
    pub draft_revision: u64,
    pub modified: bool,
    pub show_truth_table: bool,
    job_revision: (u64, u64),
    requested: Option<Request>,
    cache: slew_core::generation::Minimizer,
    pub analysis: Analysis,
    pub section: Section,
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
            stage: Stage::Idle,
            source_revision: 0,
            draft_revision: 0,
            modified: false,
            show_truth_table: false,
            job_revision: (0, 0),
            requested: None,
            cache: Default::default(),
            analysis,
            section: Section::InputsOutputs,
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
    pub fn open_for_project(&mut self, project: &slew_core::Project, truth_table: bool) {
        self.show_truth_table = truth_table;
        if !self.modified && project.named(self.name.trim()).is_some() {
            let mut i = 2;
            while project.named(&format!("generated{i}")).is_some() {
                i += 1;
            }
            self.name = format!("generated{i}");
        }
        self.open = true;
        self.ensure_expression();
    }

    pub fn new_draft(&mut self) {
        *self = Self {
            serial: self.serial.wrapping_add(1),
            source_revision: self.source_revision.wrapping_add(1),
            draft_revision: self.draft_revision.wrapping_add(1),
            ..Self::default()
        };
    }
    pub fn load_analysis(&mut self, analysis: Analysis) {
        self.new_draft();
        self.analysis = analysis;
        self.section = Section::CircuitAnalysis;
        self.refresh();
    }

    pub fn dirty(&self) -> bool {
        self.modified
            || self.pending()
            || !self.inputs.name.is_empty()
            || !self.outputs.name.is_empty()
    }
    pub fn edit_expression(&mut self, text: &str) {
        if self.stage.editing() && self.draft != text {
            self.cancel_computation();
            self.draft_revision = self.draft_revision.wrapping_add(1);
            self.draft = text.to_owned();
            self.error = None;
        }
    }
    pub fn mark_modified(&mut self) {
        self.draft_revision = self.draft_revision.wrapping_add(1);
        self.modified = true;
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
        self.ensure_expression();
    }
    pub fn ensure_expression(&mut self) {
        if self.section == Section::Expressions
            && self.stage == Stage::Idle
            && self.applied.is_empty()
            && !self.pending()
        {
            self.request_minimize();
        }
    }
    pub fn result(&mut self, result: Result<(), Error>) {
        match result {
            Ok(()) => {
                self.mark_modified();
                self.refresh();
            }
            Err(error) => self.error = Some(error),
        }
    }
}
