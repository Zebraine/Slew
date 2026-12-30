use super::{AnalysisRequest, DialogState, Input};
use crate::WorkspaceState;
use slew_core::generation::{
    Analysis, Cell, Error, Form, Impact, MAX_INPUTS, MAX_OUTPUTS, MAX_TABLE_INPUTS,
};
use slew_editor::generation::{
    Build, Destination, Generator, Reply, Section, Stage, VariableEditor,
};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

pub fn changed() -> Error {
    Error {
        message: "The circuit changed during analysis. Please analyze it again.",
        detail: String::new(),
    }
}

pub struct AnalysisSnapshot {
    project: Arc<slew_core::Project>,
    job: CancelFlag,
}
impl AnalysisSnapshot {
    pub fn new(project: &slew_core::Project) -> Self {
        Self {
            project: Arc::new(project.clone()),
            job: CancelFlag(Arc::new(AtomicBool::new(false))),
        }
    }
}
impl DialogState {
    pub fn take_analysis(&mut self) -> Option<AnalysisRequest> {
        let (serial, root) = self.analysis.take_analysis_request()?;
        let snapshot = self.analysis_snapshot.as_ref()?;
        Some(AnalysisRequest::new(
            serial,
            root,
            snapshot.project.clone(),
            snapshot.job.0.clone(),
        ))
    }
}
pub struct CancelFlag(Arc<AtomicBool>);
impl Drop for CancelFlag {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Side {
    #[default]
    Input,
    Output,
}
impl Side {
    pub fn editor(self, g: &Generator) -> &VariableEditor {
        match self {
            Self::Input => &g.inputs,
            Self::Output => &g.outputs,
        }
    }
    pub fn editor_mut(self, g: &mut Generator) -> &mut VariableEditor {
        match self {
            Self::Input => &mut g.inputs,
            Self::Output => &mut g.outputs,
        }
    }
    pub fn name(self, a: &Analysis, i: usize) -> &str {
        match self {
            Self::Input => &a.inputs()[i],
            Self::Output => a.outputs()[i].name(),
        }
    }
    pub fn count(self, a: &Analysis) -> usize {
        match self {
            Self::Input => a.inputs().len(),
            Self::Output => a.outputs().len(),
        }
    }
    pub fn limit(self, a: &Analysis) -> usize {
        match self {
            Self::Output => MAX_OUTPUTS,
            Self::Input if a.is_expression_mode() => MAX_INPUTS,
            Self::Input => MAX_TABLE_INPUTS,
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Op {
    Section(Section),
    ChooseSection,
    Source(slew_core::Id),
    Analyze,
    New,
    Return,
    Mode(bool),
    Side(Side),
    Variable(Side, usize),
    Add(Side),
    Rename(Side),
    Commit(Side),
    Remove(Side),
    Move(Side, bool),
    Cell(usize, usize),
    Set(usize, usize, Cell),
    Output(usize),
    Form(Form),
    Simplify,
    Apply,
    Revert,
    Nand(bool),
    Two,
    Replace(bool),
    Build,
    Stop,
    Cancel,
    Confirm,
}
#[derive(Clone, Copy)]
pub enum Prompt {
    Pending(Op),
    Discard(Op),
    Loss(Op, usize),
    Replace(Impact),
}

#[derive(Default)]
pub struct Workspace {
    pub source: Option<slew_core::Id>,
    pub side: Side,
    pub choosing: bool,
    pub prompt: Option<Prompt>,
    pub rename: Option<(Side, String)>,
    pub reset_scroll: bool,
    pub reveal_variable: Option<(Side, usize)>,
    pub name_error: Option<&'static str>,
    pub impact: Option<Result<Impact, Error>>,
    pub stopped: bool,
    partial: bool,
    retained: Section,
    prepared: Option<Build>,
}
impl Workspace {
    fn validate_name(&mut self, m: &WorkspaceState, g: &Generator) {
        let project = &m.editor.session.project;
        self.name_error = if !project.valid_name(g.name.trim(), None) {
            Some("Choose a nonempty, unique circuit name (at most 1024 bytes).")
        } else if project.circuits.len() >= slew_core::MAX_CIRCUITS {
            Some("At most 128 circuits are supported.")
        } else if m.editor.is_read_only() {
            Some(slew_editor::libraries::READ_ONLY)
        } else {
            None
        };
    }
    pub fn replace_error(&self) -> Option<&'static str> {
        match &self.impact {
            None => Some("Analyze a circuit before replacing it."),
            Some(Err(e)) => Some(e.message),
            Some(Ok(_)) => None,
        }
    }
    fn validate(&mut self, m: &WorkspaceState, g: &Generator) {
        self.validate_name(m, g);
        self.impact = g
            .target
            .as_ref()
            .map(|t| t.preview(&m.editor.session.project, &g.analysis));
    }
}
pub enum Key {
    Ignore,
    Handled,
    Apply(Op),
}
impl DialogState {
    pub(super) fn open_generation(
        &mut self,
        m: &mut WorkspaceState,
        id: Option<slew_core::Id>,
        partial: bool,
    ) {
        let w = &mut self.workspace;
        w.partial = partial;
        // An explicit menu target must never silently fall back to a different circuit.
        w.source = id
            .or_else(|| {
                w.source
                    .filter(|id| m.editor.session.project.circuit(*id).is_some())
            })
            .or(Some(m.editor.session.context.active));
        let g = &mut self.generator;
        g.open = true;
        g.show_truth_table = m.settings.truth_table;
        w.validate(m, g);
        if id.is_some() {
            self.generation_action(m, Op::Analyze);
        } else {
            self.resume(m);
        }
    }

    fn resume(&mut self, m: &WorkspaceState) {
        let g = &mut self.generator;
        g.open_for_project(&m.editor.session.project, m.settings.truth_table);
        self.workspace.validate(m, g);
        self.workspace.reset_scroll = true;
        self.workspace.reveal_variable = None;
        self.grid = Default::default();
        self.grid.col = g.analysis.inputs().len();
    }

    fn analyze(&mut self, m: &WorkspaceState) {
        let Some(id) = self.workspace.source else {
            return;
        };
        let g = &mut self.generator;
        if g.section != Section::CircuitAnalysis {
            self.workspace.retained = g.section;
        }
        g.section = Section::CircuitAnalysis;
        self.workspace.stopped = false;
        self.workspace.reset_scroll = true;
        let project = &m.editor.session.project;
        if self
            .analysis
            .request(project, id, self.workspace.partial, &self.expressions, g)
        {
            self.workspace.retained = Section::InputsOutputs;
            self.workspace.rename = None;
            self.resume(m);
        } else if self.analysis.error().is_none() {
            self.analysis_snapshot = Some(AnalysisSnapshot::new(project));
        }
    }

    pub fn receive_analysis(
        &mut self,
        m: &WorkspaceState,
        serial: u64,
        result: Result<Analysis, Error>,
    ) -> bool {
        if !self.analysis.analysis_pending(serial) || self.generator.stage != Stage::Analyzing {
            return false;
        }
        let project = &m.editor.session.project;
        let result = if self
            .analysis_snapshot
            .take()
            .is_some_and(|snapshot| snapshot.project.as_ref() == project)
        {
            result
        } else {
            Err(changed())
        };
        if self
            .analysis
            .receive(project, &mut self.generator, serial, result)
        {
            self.workspace.retained = Section::InputsOutputs;
            self.workspace.rename = None;
            self.resume(m);
            return true;
        }
        false
    }

    fn install(&mut self, m: &mut WorkspaceState, build: Build) -> bool {
        let g = &mut self.generator;
        g.stage = Stage::Installing;
        let e = &mut m.editor;
        let result = match build.destination {
            Destination::New(n) => e.install_generated(n, *build.circuit),
            Destination::Replace(t) => e.install_rebuilt(t, *build.circuit),
        };
        g.stage = Stage::Idle;
        if let Err(error) = result {
            g.error = Some(error);
            self.workspace.validate(m, g);
            return false;
        }
        self.expressions.remember(
            e.session.project.circuit(e.session.context.active).unwrap(),
            build.expressions,
        );
        m.appearance.reset_context();
        g.modified = false;
        g.replace_target = false;
        true
    }

    /// A successful installation requires closing the page and fitting the circuit.
    pub fn receive_generation(
        &mut self,
        m: &mut WorkspaceState,
        serial: u64,
        result: Result<Reply, Error>,
    ) -> bool {
        let g = &mut self.generator;
        if !g.generation_pending(serial) {
            return false;
        }
        let converting = g.stage == Stage::Converting;
        if let Some(build) = g.receive(serial, result, m.settings.truth_table) {
            if let Destination::Replace(t) = &build.destination {
                match t.preview(&m.editor.session.project, &g.analysis) {
                    Ok(impact) => {
                        self.workspace.prepared = Some(build);
                        self.workspace.prompt = Some(Prompt::Replace(impact));
                        g.stage = Stage::AwaitingReplaceConfirm;
                    }
                    Err(error) => g.error = Some(error),
                }
            } else {
                return self.install(m, build);
            }
        } else if converting && g.error.is_none() {
            self.resume(m);
        }
        false
    }

    pub fn generation_field(&self, field: Input) -> bool {
        let g = &self.generator;
        if !g.open
            || self.host.is_some()
            || self.workspace.prompt.is_some()
            || self.workspace.choosing
        {
            return false;
        }
        match field {
            Input::Expression => {
                g.section == Section::Expressions
                    && !g.analysis.outputs().is_empty()
                    && g.stage.editing()
            }
            Input::Name => {
                g.section == Section::BuildOptions && !g.replace_target && g.stage == Stage::Idle
            }
            Input::Variable(_) => {
                g.section == Section::InputsOutputs
                    && self.workspace.rename.is_none()
                    && g.stage == Stage::Idle
            }
            Input::Rename(side) => {
                g.section == Section::InputsOutputs
                    && g.stage == Stage::Idle
                    && self
                        .workspace
                        .rename
                        .as_ref()
                        .is_some_and(|(s, _)| side == *s)
            }
            _ => false,
        }
    }

    pub(super) fn generation_typing(&mut self, m: &WorkspaceState, field: Input, text: &str) {
        if !self.generation_field(field) {
            return;
        }
        let g = &mut self.generator;
        match field {
            Input::Variable(side) => {
                side.editor_mut(g).name = text.into();
                self.workspace.side = side;
                g.error = None;
            }
            Input::Rename(_) => {
                self.workspace.rename.as_mut().unwrap().1 = text.into();
                g.error = None;
            }
            Input::Name if g.name != text => {
                g.name = text.into();
                g.mark_modified();
                g.error = None;
                self.workspace.validate_name(m, g);
            }
            Input::Expression => g.edit_expression(text),
            _ => {}
        }
    }

    pub fn table_active(&self) -> bool {
        let g = &self.generator;
        g.open
            && self.host.is_none()
            && g.stage == Stage::Idle
            && self.workspace.prompt.is_none()
            && !self.workspace.choosing
            && g.section == Section::TruthTable
            && g.show_truth_table
            && !g.analysis.is_expression_mode()
            && !g.pending()
    }

    /// The same reason gates rendering, dispatch, and keyboard shortcuts.
    pub fn disabled_reason(&self, op: Op) -> Option<&'static str> {
        let g = &self.generator;
        let w = &self.workspace;
        let a = &g.analysis;
        let unavailable = Some("Unavailable in this section.");
        if !g.open || self.host.is_some() {
            return unavailable;
        }
        if let Some(prompt) = w.prompt {
            return match (prompt, op) {
                (_, Op::Cancel) | (Prompt::Pending(_), Op::Apply | Op::Revert) => None,
                (Prompt::Pending(_), _) => unavailable,
                (_, Op::Confirm) => None,
                _ => unavailable,
            };
        }
        if w.choosing && !matches!(op, Op::Section(_) | Op::ChooseSection) {
            return unavailable;
        }
        if g.stage.running() {
            return if op == Op::Stop {
                None
            } else {
                Some("Stop the current job first.")
            };
        }
        if let Some((side, _)) = w.rename.as_ref()
            && g.section == Section::InputsOutputs
            && !matches!(op, Op::Analyze | Op::New)
            && op != Op::Commit(*side)
        {
            return Some("Finish or cancel the rename first.");
        }
        match op {
            Op::Cancel | Op::Confirm | Op::Stop => unavailable,
            Op::Source(_) | Op::Return if g.section != Section::CircuitAnalysis => unavailable,
            Op::Analyze if w.source.is_none() => Some("Missing circuit to analyze."),
            Op::Mode(expr) if expr == a.is_expression_mode() || (!expr && !g.show_truth_table) => {
                unavailable
            }
            Op::Mode(false) | Op::Simplify if a.inputs().len() > MAX_TABLE_INPUTS => {
                Some("Truth tables and Simplify support at most 12 inputs.")
            }
            Op::Output(i) if g.section != Section::Expressions || i >= a.outputs().len() => {
                unavailable
            }
            Op::Variable(..)
            | Op::Add(_)
            | Op::Rename(_)
            | Op::Commit(_)
            | Op::Move(..)
            | Op::Remove(_)
            | Op::Side(_)
                if g.section != Section::InputsOutputs || g.pending() =>
            {
                unavailable
            }
            Op::Variable(side, i) if i >= side.count(a) => unavailable,
            Op::Add(side) if side.count(a) >= side.limit(a) => Some(match side {
                Side::Input if !a.is_expression_mode() => {
                    "At most 12 inputs are supported. Switch to expression mode for more inputs."
                }
                Side::Input => "At most 32 expression inputs are supported.",
                Side::Output => "At most 32 outputs are supported.",
            }),
            Op::Add(side) if side.editor(g).name.is_empty() => Some("Enter a variable name."),
            Op::Rename(side) | Op::Move(side, _) | Op::Remove(side) | Op::Commit(side) => {
                let Some(i) = side.editor(g).selected.filter(|&i| i < side.count(a)) else {
                    return Some("Select a variable first.");
                };
                match op {
                    Op::Move(_, true) if i == 0 => Some("Already first."),
                    Op::Move(_, false) if i + 1 >= side.count(a) => Some("Already last."),
                    Op::Commit(_) if w.rename.is_none() => unavailable,
                    _ => None,
                }
            }
            Op::Cell(c, r) | Op::Set(c, r, _)
                if !self.table_active() || c >= a.outputs().len() || r >= a.rows() =>
            {
                unavailable
            }
            Op::Form(_) | Op::Simplify | Op::Apply | Op::Revert
                if g.section != Section::Expressions =>
            {
                unavailable
            }
            Op::Build | Op::Simplify | Op::Apply | Op::Revert if a.outputs().is_empty() => {
                Some("Add an output first.")
            }
            Op::Apply | Op::Revert if !g.pending() => Some("No pending edits."),
            Op::Build if g.pending() => Some("Apply or revert the expression first."),
            Op::Build if g.replace_target => w.replace_error(),
            Op::Build => w.name_error,
            Op::Replace(_) | Op::Nand(_) | Op::Two if g.section != Section::BuildOptions => {
                unavailable
            }
            Op::Replace(true) => w.replace_error(),
            _ => None,
        }
    }

    pub fn generation_key(&mut self, k: &str, cmd: bool, editing: Option<Input>) -> Key {
        let g = &self.generator;
        let op = match (k, editing) {
            ("enter", Some(Input::Expression)) => Op::Apply,
            ("enter", Some(Input::Variable(side))) => Op::Add(side),
            ("enter", Some(Input::Rename(side))) => Op::Commit(side),
            ("f2", _) if g.section == Section::InputsOutputs => Op::Rename(self.workspace.side),
            (_, None) if !cmd && self.table_active() && !g.analysis.outputs().is_empty() => {
                let grid = &mut self.grid;
                let inputs = g.analysis.inputs().len();
                let outputs = inputs..inputs + g.analysis.outputs().len();
                let rows = g.analysis.rows();
                if grid.navigate(k, rows, outputs.clone()) {
                    return Key::Handled;
                }
                let c = grid.col.clamp(inputs, outputs.end - 1) - inputs;
                let r = grid.row.min(rows - 1);
                match k {
                    "0" => Op::Set(c, r, Cell::Zero),
                    "1" => Op::Set(c, r, Cell::One),
                    "X" | "x" => Op::Set(c, r, Cell::DontCare),
                    "space" => Op::Cell(c, r),
                    _ => return Key::Ignore,
                }
            }
            _ => return Key::Ignore,
        };
        if self.disabled_reason(op).is_some() {
            Key::Handled
        } else {
            Key::Apply(op)
        }
    }

    pub fn cancel_prompt(&mut self) {
        self.workspace.prompt = None;
        self.workspace.prepared = None;
        self.generator.cancel_computation();
        self.ring = Default::default();
    }

    fn guard(&self, op: Op) -> Option<Prompt> {
        let g = &self.generator;
        let a = &g.analysis;
        match op {
            Op::Analyze | Op::New if g.dirty() || self.workspace.rename.is_some() => {
                Some(Prompt::Discard(op))
            }
            Op::Section(_) | Op::Output(_) | Op::Mode(_) if g.pending() => {
                Some(Prompt::Pending(op))
            }
            Op::Mode(true) => Some(Prompt::Loss(
                op,
                a.outputs()
                    .iter()
                    .flat_map(|o| o.values())
                    .filter(|&&v| v == Cell::DontCare)
                    .count(),
            )),
            Op::Remove(side) => {
                let i = side.editor(g).selected?;
                let loss = match side {
                    Side::Input => a.collapsed_cells(i),
                    Side::Output if a.is_expression_mode() => {
                        usize::from(a.supplied_expression(i)?.text(a.inputs()) != "0")
                    }
                    Side::Output => a.outputs()[i]
                        .values()
                        .iter()
                        .filter(|&&v| v != Cell::DontCare)
                        .count(),
                };
                (loss > 0).then_some(Prompt::Loss(op, loss))
            }
            _ => None,
        }
    }

    /// True only for a completed replacement. A guard never changes selection,
    /// the scroll window or the user's pending expression.
    pub fn generation_action(&mut self, m: &mut WorkspaceState, op: Op) -> bool {
        if matches!(op, Op::Build | Op::Replace(true)) {
            self.workspace.validate(m, &self.generator);
        }
        if self.disabled_reason(op).is_some() {
            return false;
        }
        if op == Op::Cancel {
            self.cancel_prompt();
            return false;
        }
        if let Some(prompt) = self.workspace.prompt.take() {
            self.ring = Default::default();
            match prompt {
                Prompt::Replace(impact) => {
                    let build = self.workspace.prepared.take().unwrap();
                    self.generator.stage = Stage::Idle;
                    self.workspace.validate(m, &self.generator);
                    if self.workspace.impact != Some(Ok(impact)) {
                        self.generator.error = Some(changed());
                        return false;
                    }
                    return self.install(m, build);
                }
                Prompt::Pending(next) => {
                    self.execute(m, op);
                    if !self.generator.pending() {
                        self.generator.cancel_computation();
                        self.generation_action(m, next);
                    }
                }
                Prompt::Discard(next) | Prompt::Loss(next, _) => self.execute(m, next),
            }
        } else if matches!(op,Op::Section(s) if s == self.generator.section)
            || op == Op::Output(self.generator.output)
        {
            self.workspace.choosing = false;
        } else if let Some(prompt) = self.guard(op) {
            self.workspace.prompt = Some(prompt);
            self.workspace.choosing = false;
        } else {
            self.execute(m, op);
        }
        false
    }

    fn execute(&mut self, m: &WorkspaceState, op: Op) {
        let g = &mut self.generator;
        let w = &mut self.workspace;
        match op {
            Op::Stop => {
                if g.stage == Stage::Analyzing {
                    self.analysis.cancel();
                    self.analysis_snapshot = None;
                    w.stopped = true;
                }
                g.cancel_computation();
            }
            Op::ChooseSection => w.choosing ^= true,
            Op::Source(id) => {
                if m.editor
                    .session
                    .project
                    .circuit(id)
                    .is_some_and(|d| !d.is_transitive())
                {
                    w.source = Some(id);
                    w.stopped = false;
                    self.analysis.cancel();
                }
            }
            Op::Analyze => self.analyze(m),
            Op::New => {
                self.analysis.cancel();
                self.analysis.provenance = Default::default();
                *w = Workspace {
                    source: w.source,
                    partial: w.partial,
                    ..Default::default()
                };
                g.new_draft();
                self.resume(m);
            }
            Op::Section(_) | Op::Return => {
                w.choosing = false;
                let next = if let Op::Section(s) = op {
                    s
                } else {
                    w.retained
                };
                if g.section != Section::CircuitAnalysis {
                    w.retained = g.section;
                }
                g.section = next;
                if !g.pending() {
                    g.error = None;
                }
                g.ensure_expression();
                if next == Section::BuildOptions {
                    w.validate(m, g);
                }
                w.reset_scroll = true;
                if next == Section::TruthTable {
                    self.grid = Default::default();
                    self.grid.col = g.analysis.inputs().len();
                }
            }
            Op::Mode(expr) => g.request_mode(expr),
            Op::Cell(out, r) | Op::Set(out, r, _) => {
                self.grid.select(r, out + g.analysis.inputs().len());
                let old = g.analysis.outputs()[out].values()[r];
                let value = if let Op::Set(_, _, v) = op {
                    v
                } else {
                    old.next()
                };
                if old != value {
                    let result = g.analysis.set_cell(out, r, value);
                    g.result(result);
                }
            }
            Op::Side(side) => w.side = side,
            Op::Variable(side, i) => {
                w.side = side;
                side.editor_mut(g).selected = Some(i);
                g.error = None;
            }
            Op::Rename(side) => {
                let Some(i) = side.editor(g).selected else {
                    return;
                };
                w.side = side;
                w.rename = Some((side, side.name(&g.analysis, i).into()));
                g.error = None;
            }
            Op::Add(side) | Op::Remove(side) | Op::Commit(side) | Op::Move(side, _) => {
                let input = side == Side::Input;
                let len = side.count(&g.analysis);
                let f = side.editor(g);
                let mut selected = f.selected;
                let result = if op == Op::Add(side) {
                    selected = Some(len);
                    let name = f.name.clone();
                    if input {
                        g.analysis.add_input(name)
                    } else {
                        g.analysis.add_output(name)
                    }
                } else {
                    let Some(i) = selected else { return };
                    match op {
                        Op::Remove(_) => {
                            selected = (len > 1).then(|| i.min(len - 2));
                            g.analysis.remove(input, i)
                        }
                        Op::Move(_, up) => {
                            let j = if up {
                                i.saturating_sub(1)
                            } else {
                                (i + 1).min(len - 1)
                            };
                            selected = Some(j);
                            g.analysis.swap(input, i, j)
                        }
                        _ => g
                            .analysis
                            .rename(input, i, w.rename.as_ref().unwrap().1.clone()),
                    }
                };
                if result.is_ok() {
                    let f = side.editor_mut(g);
                    if matches!(op, Op::Add(_)) {
                        f.name.clear();
                    }
                    f.selected = selected;
                    w.side = side;
                    w.rename = None;
                    w.reveal_variable = selected.map(|i| (side, i));
                    w.validate(m, g);
                }
                g.result(result);
            }
            Op::Output(i) => {
                g.output = i;
                g.refresh();
            }
            Op::Apply => {
                let result = if g.draft.len() > slew_core::generation::MAX_EXPRESSION_BYTES {
                    Err(Error {
                        message: "Expression exceeds the 16,384-byte limit.",
                        detail: String::new(),
                    })
                } else {
                    g.analysis.apply_expression(g.output, &g.draft)
                };
                g.result(result);
            }
            Op::Revert => {
                g.draft.clone_from(&g.applied);
                g.error = None;
                g.ensure_expression();
            }
            Op::Form(f) => g.form = f,
            Op::Simplify => g.request_simplify(),
            Op::Nand(n) if n == g.nand_only => {}
            Op::Replace(r) if r == g.replace_target => {}
            Op::Nand(_) | Op::Two | Op::Replace(_) => {
                match op {
                    Op::Nand(n) => g.nand_only = n,
                    Op::Replace(r) => g.replace_target = r,
                    _ => g.two_input_only ^= true,
                }
                g.mark_modified();
                g.error = None;
            }
            Op::Build => g.request_build(),
            Op::Cancel | Op::Confirm => unreachable!(),
        }
    }
}

#[cfg(test)]
mod tests;
