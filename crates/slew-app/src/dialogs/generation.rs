use super::{AnalysisRequest, DialogState, Input};
use crate::WorkspaceState;
use slew_core::generation::{
    Analysis, Cell, Error, Form, MAX_EXPRESSION_BYTES, MAX_INPUTS, MAX_OUTPUTS, MAX_TABLE_INPUTS,
};
use slew_editor::generation::{Build, Destination, Generator, Reply, Tab, VariableEditor};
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

#[derive(Clone, Copy)]
pub enum Op {
    Tab(Tab),
    Mode(bool),
    Variable(usize),
    Add,
    Rename,
    Remove,
    Move(bool),
    Cell(usize, usize),
    Set(usize, usize, Cell),
    Output(usize),
    Form(Form),
    Simplify,
    Clear,
    Apply,
    Revert,
    Nand,
    Two,
    Replace,
    Build,
    Cancel,
}
pub fn variable(g: &mut Generator, input: bool) -> &mut VariableEditor {
    if input { &mut g.inputs } else { &mut g.outputs }
}
pub fn names(g: &Generator, input: bool) -> Vec<String> {
    if input {
        g.analysis.inputs().to_vec()
    } else {
        g.analysis
            .outputs()
            .iter()
            .map(|o| o.name().into())
            .collect()
    }
}
pub fn limit(g: &Generator, input: bool) -> usize {
    if !input {
        MAX_OUTPUTS
    } else if g.analysis.is_expression_mode() {
        MAX_INPUTS
    } else {
        MAX_TABLE_INPUTS
    }
}
pub fn apply(g: &mut Generator, op: Op) {
    if matches!(op, Op::Cancel) {
        g.cancel_computation();
        return;
    }
    if g.building {
        return;
    }
    let input = g.tab == Tab::Inputs;
    match op {
        Op::Tab(t) if !g.pending() => {
            g.tab = t;
            g.error = None
        }
        Op::Mode(expr) if !g.computing && !g.pending() => g.request_mode(expr),
        Op::Cell(out, r) | Op::Set(out, r, _) if !g.pending() => {
            if let Some(c) = g
                .analysis
                .outputs()
                .get(out)
                .and_then(|o| o.values().get(r))
            {
                let result = g.analysis.set_cell(
                    out,
                    r,
                    if let Op::Set(_, _, v) = op {
                        v
                    } else {
                        c.next()
                    },
                );
                g.result(result)
            }
        }
        Op::Variable(i) => {
            let f = variable(g, input);
            f.selected = Some(i);
        }
        Op::Add | Op::Remove | Op::Rename | Op::Move(_) => {
            let len = names(g, input).len();
            let f = if input { &mut g.inputs } else { &mut g.outputs };
            let mut selected = f.selected;
            let i = selected.unwrap_or_default();
            let result = match op {
                Op::Add => {
                    selected = Some(len);
                    if input {
                        g.analysis.add_input(f.name.clone())
                    } else {
                        g.analysis.add_output(f.name.clone())
                    }
                }
                Op::Remove => {
                    selected = None;
                    g.analysis.remove(input, i)
                }
                Op::Move(up) => {
                    let j = if up { i.saturating_sub(1) } else { i + 1 };
                    selected = Some(j);
                    g.analysis.swap(input, i, j)
                }
                _ => g.analysis.rename(input, i, f.name.clone()),
            };
            if result.is_ok() {
                if matches!(op, Op::Add | Op::Rename) {
                    f.name.clear()
                }
                f.selected = selected
            }
            g.result(result)
        }
        Op::Output(i) if !g.pending() => {
            g.output = i;
            g.refresh()
        }
        Op::Apply if g.pending() && !g.computing && g.draft.len() <= MAX_EXPRESSION_BYTES => {
            let result = g.analysis.apply_expression(g.output, &g.draft);
            g.result(result)
        }
        Op::Revert => g.refresh(),
        Op::Clear => {
            g.draft.clear();
            g.error = None
        }
        Op::Form(f) => g.form = f,
        Op::Simplify if !g.computing => g.request_simplify(),
        Op::Nand => g.nand_only ^= true,
        Op::Two => g.two_input_only ^= true,
        Op::Replace => g.replace_target ^= true,
        Op::Build if !g.pending() && !g.analysis.outputs().is_empty() => g.request_build(),
        _ => {}
    }
}

pub enum Key {
    Ignore,
    Handled,
    Rename(bool, String),
    Apply(Op),
}
impl DialogState {
    pub fn receive_analysis(
        &mut self,
        m: &WorkspaceState,
        serial: u64,
        result: Result<Analysis, Error>,
    ) -> bool {
        if !self.analysis.analysis_pending(serial) {
            return false;
        }
        let s = self;
        let project = &m.editor.session.project;
        let result = if s
            .analysis_snapshot
            .take()
            .is_some_and(|snapshot| snapshot.project.as_ref() == project)
        {
            result
        } else {
            Err(changed())
        };
        if s.analysis
            .receive(project, &mut s.generator, serial, result)
        {
            s.generator
                .open_for_project(project, m.settings.truth_table);
            return true;
        }
        false
    }
    /// A successful build requires closing the page and fitting the new circuit.
    pub fn receive_generation(
        &mut self,
        m: &mut WorkspaceState,
        serial: u64,
        result: Result<Reply, Error>,
    ) -> bool {
        if !self.generator.generation_pending(serial) {
            return false;
        }
        let truth = m.settings.truth_table;
        let g = &mut self.generator;
        if let Some(Build {
            destination,
            circuit,
            expressions,
        }) = g.receive(serial, result, truth)
        {
            let installed = (|| {
                let e = &mut m.editor;
                match destination {
                    Destination::New(n) => e.install_generated(n, *circuit),
                    Destination::Replace(t) => e.install_rebuilt(t, *circuit),
                }?;
                self.expressions.remember(
                    e.session.project.circuit(e.session.context.active).unwrap(),
                    expressions,
                );
                m.appearance.reset_context();
                Ok(())
            })();
            match installed {
                Ok(()) => return true,
                Err(e) => g.error = Some(e),
            }
        }
        false
    }
    pub fn generation_key(&mut self, k: &str, cmd: bool, editing: Option<Input>) -> Key {
        let s = self;
        let g = &mut s.generator;
        if s.analysis.open() || g.building {
            return Key::Ignore;
        }
        let input = g.tab == Tab::Inputs;
        let op = match g.tab {
            Tab::Expression if k == "enter" && cmd && !g.computing => Op::Apply,
            Tab::Inputs | Tab::Outputs
                if k == "enter" && matches!(editing, Some(Input::Variable(_))) =>
            {
                if s.rename {
                    Op::Rename
                } else {
                    Op::Add
                }
            }
            Tab::Inputs | Tab::Outputs if k == "f2" => {
                let list = names(g, input);
                let f = variable(g, input);
                let Some(name) = f.selected.and_then(|i| list.get(i)) else {
                    return Key::Ignore;
                };
                if !f.name.is_empty() || s.rename {
                    return Key::Handled;
                }
                f.name = name.clone();
                s.rename = true;
                return Key::Rename(input, name.clone());
            }
            Tab::Table
                if editing.is_none()
                    && !g.analysis.is_expression_mode()
                    && !g.analysis.outputs().is_empty() =>
            {
                let grid = &mut s.grid;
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

        Key::Apply(op)
    }
    /// Reports a new grid, so the shell can reset its scroll handle.
    pub fn generation_action(&mut self, op: Op) -> bool {
        let s = self;
        if s.rename && matches!(op, Op::Variable(_)) {
            return false;
        }
        if let Op::Cell(c, r) | Op::Set(c, r, _) = op {
            s.grid.select(r, c + s.generator.analysis.inputs().len())
        }
        let reset = matches!(op, Op::Tab(_) | Op::Remove | Op::Mode(_));
        if reset {
            s.grid = Default::default();
            s.rename = false
        }
        apply(&mut s.generator, op);
        if matches!(op, Op::Rename) && s.generator.error.is_none() {
            s.rename = false
        }

        reset
    }
    pub fn start_generation(&mut self, m: &WorkspaceState) -> Option<(Request, Arc<AtomicBool>)> {
        if !self.generator.computing {
            self.computation = None;
            return None;
        }
        let task = self.generator.take_request()?;
        let cancel = Arc::new(AtomicBool::new(false));
        self.computation = Some(CancelFlag(cancel.clone()));
        Some((Request::new(m, task), cancel))
    }
}
pub use crate::generation::Request;
#[cfg(test)]
mod tests {
    use super::*;
    use slew_core::generation::Cell;
    #[test]
    fn navigation_and_last_assignment_are_independent_of_visible_rows() {
        let mut a = Analysis::default();
        for i in 0..MAX_TABLE_INPUTS {
            a.add_input(format!("B{i}")).unwrap()
        }
        for i in 0..MAX_OUTPUTS {
            a.add_output(format!("Q{i}")).unwrap()
        }
        assert_eq!(a.rows(), 4096);
        let mut grid = crate::dialogs::grid::Grid::default();
        assert_eq!(grid.window(0, 0..44, 12), 0..12);
        grid.navigate("end", 4096, 12..44);
        for _ in 0..31 {
            grid.navigate("right", 4096, 12..44);
        }
        assert_eq!((grid.row, grid.col), (4095, 43));
        assert_eq!(grid.window(0, 0..44, 12), 32..44);
        let mut g = Generator::default();
        g.load_analysis(a);
        for v in [Cell::Zero, Cell::One, Cell::DontCare] {
            apply(&mut g, Op::Cell(31, 4095));
            assert_eq!(g.analysis.outputs()[31].values()[4095], v);
            assert_eq!(g.analysis.outputs()[31].values()[4094], Cell::DontCare);
        }
    }
    #[test]
    fn multibyte_draft_over_budget_cannot_be_applied() {
        let mut g = Generator::default();
        g.draft = "电".repeat(MAX_EXPRESSION_BYTES / 3 + 1);
        assert!(g.draft.chars().count() < MAX_EXPRESSION_BYTES);
        apply(&mut g, Op::Apply);
        assert!(g.pending() && g.error.is_none());
        assert_eq!(g.applied, "0");
    }
    #[test]
    fn invalid_draft_blocks_build_and_revert_preserves_applied_logic() {
        let mut s = DialogState::default();
        s.generator.open = true;
        s.typing(&mut WorkspaceState::default(), Input::Expression, "A & (");
        let g = &mut s.generator;
        apply(g, Op::Apply);
        assert!(g.error.is_some() && g.pending());
        apply(g, Op::Build);
        assert!(g.take_request().is_none());
        apply(g, Op::Revert);
        assert_eq!(g.draft, "0");
        g.draft = "A ^\nB".into();
        apply(g, Op::Apply);
        assert!(!g.pending() && g.error.is_none());
        apply(g, Op::Build);
        let request = g.take_request().unwrap();
        apply(g, Op::Cancel);
        assert!(
            g.receive(request.serial, request.execute(|| false), true)
                .is_none()
        );
        apply(g, Op::Build);
        let request = g.take_request().unwrap();
        let build = g
            .receive(request.serial, request.execute(|| false), true)
            .unwrap();
        let mut editor: slew_editor::Editor = Default::default();
        let before = editor.session.project.clone();
        let Destination::New(name) = build.destination else {
            panic!()
        };
        editor.install_generated(name, *build.circuit).unwrap();
        assert_eq!(editor.session.project.circuits.len(), 2);
        editor.undo();
        assert_eq!(editor.session.project, before);
    }
    #[test]
    fn switching_modes_and_output_selection_respect_pending_edits() {
        let mut g = Generator::default();
        g.open = true;
        apply(&mut g, Op::Tab(Tab::Outputs));
        g.outputs.name = "Carry".into();
        apply(&mut g, Op::Add);
        apply(&mut g, Op::Output(1));
        g.draft = "A & B".into();
        apply(&mut g, Op::Mode(false));
        apply(&mut g, Op::Output(0));
        assert_eq!(g.output, 1);
        assert!(!g.computing);
        apply(&mut g, Op::Apply);
        apply(&mut g, Op::Mode(false));
        let req = g.take_request().unwrap();
        g.receive(req.serial, req.execute(|| false), true);
        assert_eq!(g.tab, Tab::Table);
        assert_eq!(
            g.analysis.outputs()[1].values(),
            [Cell::Zero, Cell::Zero, Cell::Zero, Cell::One]
        );
    }

    #[test]
    fn generation_validates_snapshot_before_installing_and_remembering_expressions() {
        let mut m = WorkspaceState::default();
        let mut s = DialogState::default();
        assert!(s.open_page(&mut m, crate::workspace::Dialog::Generator, false));
        for stale in [true, false] {
            s.generation_action(Op::Build);
            let (request, cancel) = s.start_generation(&m).unwrap();
            let result = request.task.execute(|| cancel.load(Ordering::Relaxed));
            if stale {
                m.editor.session.project.circuits[0].name = "New name".into();
            }
            let result = request.validate(&m, result);
            assert_eq!(result.is_err(), stale);
            assert_eq!(
                s.receive_generation(&mut m, request.task.serial, result),
                !stale
            );
            assert_eq!(
                m.editor.session.project.circuits.len(),
                if stale { 1 } else { 2 }
            );
        }
    }
}
