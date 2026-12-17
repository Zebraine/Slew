use super::*;
use logisim_core::generation::{
    Analysis, Error, Form, MAX_EXPRESSION_BYTES, MAX_INPUTS, MAX_OUTPUTS, MAX_TABLE_INPUTS,
};
use logisim_editor::generation::{Build, Destination, Tab, VariableEditor};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

fn changed() -> Error {
    Error {
        message: "The circuit changed during analysis. Please analyze it again.",
        detail: String::new(),
    }
}

/// Owned by the host while the simulator analyzes an immutable snapshot.
/// Pass `|| request.cancelled()` to the simulation's cancellable evaluator.
pub struct AnalysisRequest {
    pub serial: u64,
    pub root: Id,
    pub project: Arc<logisim_core::Project>,
    cancel: Arc<AtomicBool>,
}
impl AnalysisRequest {
    pub fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
}
pub(super) struct AnalysisSnapshot {
    project: Arc<logisim_core::Project>,
    job: Job,
}
impl AnalysisSnapshot {
    pub fn new(project: &logisim_core::Project) -> Self {
        Self {
            project: Arc::new(project.clone()),
            job: Job(Arc::new(AtomicBool::new(false))),
        }
    }
}
impl State {
    pub(crate) fn take_analysis(&mut self) -> Option<AnalysisRequest> {
        let (serial, root) = self.analysis.take_analysis_request()?;
        let snapshot = self.analysis_snapshot.as_ref()?;
        Some(AnalysisRequest {
            serial,
            root,
            project: snapshot.project.clone(),
            cancel: snapshot.job.0.clone(),
        })
    }
}
pub(super) struct Job(Arc<AtomicBool>);
impl Drop for Job {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed)
    }
}

impl GpuiWorkspace {
    pub fn generator(&self) -> Option<&Generator> {
        self.panels.generator.open.then_some(&self.panels.generator)
    }
    /// Hosts can stop work when the user cancels or changes projects.
    pub fn analysis_pending(&self, serial: u64) -> bool {
        self.panels.analysis.analysis_pending(serial)
    }
    pub fn receive_analysis(
        &mut self,
        serial: u64,
        result: Result<Analysis, Error>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.analysis_pending(serial) {
            return;
        }
        let s = &mut self.panels;
        let m = self.model.read(cx);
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
            self.run_generation(w, cx);
        }
        cx.notify()
    }
    /// Delegate generation to a host that owns worker shutdown and snapshot validation.
    pub fn use_host_generation(&mut self) {
        self.host_generation = true;
    }
    pub fn take_generation_request(&mut self) -> Option<logisim_editor::generation::Request> {
        self.panels.generator.take_request()
    }
    pub fn generation_pending(&self, serial: u64) -> bool {
        self.panels.generator.generation_pending(serial)
    }
    pub fn receive_generation(
        &mut self,
        serial: u64,
        result: Result<logisim_editor::generation::Reply, Error>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.generation_pending(serial) {
            return;
        }
        let truth = self.settings(cx).truth_table;
        let g = &mut self.panels.generator;
        if let Some(Build {
            destination,
            circuit,
            expressions,
        }) = g.receive(serial, result, truth)
        {
            let installed = self.model.update(cx, |m, cx| {
                let e = &mut m.editor;
                match destination {
                    Destination::New(n) => e.install_generated(n, *circuit),
                    Destination::Replace(t) => e.install_rebuilt(t, *circuit),
                }?;
                self.panels.expressions.remember(
                    e.session.project.circuit(e.session.context.active).unwrap(),
                    expressions,
                );
                m.appearance.reset_context();
                cx.notify();
                Ok(())
            });
            match installed {
                Ok(()) => {
                    self.close_page(w, cx);
                    self.zoom(Zoom::Fit, cx)
                }
                Err(e) => g.error = Some(e),
            }
        }
        // A table conversion can schedule expression minimization.
        self.run_generation(w, cx);
        cx.notify()
    }
    pub(super) fn run_generation(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.host_generation {
            return;
        }
        let state = &mut self.panels;
        if !state.generator.computing {
            state.computation = None;
            return;
        }
        let Some(request) = state.generator.take_request() else {
            return;
        };
        let session = &self.model.read(cx).editor.session;
        let active = session.context.active;
        let project = session.project.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        state.computation = Some(Job(cancel.clone()));
        let serial = request.serial;
        let flag = cancel.clone();
        let task = cx
            .background_executor()
            .spawn(async move { request.execute(|| flag.load(Ordering::Relaxed)) });
        cx.spawn_in(w, async move |weak, cx| {
            let result = task.await;
            let _ = cx.update(|w, cx| {
                if cancel.load(Ordering::Relaxed) {
                    return;
                }
                let _ = weak.update(cx, |v, cx| {
                    let session = &v.model.read(cx).editor.session;
                    let result = if session.project == project && session.context.active == active {
                        result
                    } else {
                        Err(changed())
                    };
                    v.receive_generation(serial, result, w, cx);
                });
            });
        })
        .detach();
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Op {
    Tab(Tab),
    Mode(bool),
    Variable(usize),
    Add,
    Rename,
    Remove,
    Move(bool),
    Cell(usize, usize),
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
fn action(op: Op) -> Action {
    Action::Panel(Event::Generation(op))
}
pub(super) fn variable(g: &mut Generator, input: bool) -> &mut VariableEditor {
    if input { &mut g.inputs } else { &mut g.outputs }
}
fn names(g: &Generator, input: bool) -> Vec<String> {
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
fn limit(g: &Generator, input: bool) -> usize {
    if !input {
        MAX_OUTPUTS
    } else if g.analysis.is_expression_mode() {
        MAX_INPUTS
    } else {
        MAX_TABLE_INPUTS
    }
}
pub(super) fn apply(g: &mut Generator, op: Op) {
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
        Op::Cell(out, r) if !g.pending() => {
            if let Some(c) = g
                .analysis
                .outputs()
                .get(out)
                .and_then(|o| o.values().get(r))
            {
                let result = g.analysis.set_cell(out, r, c.next());
                g.result(result)
            }
        }
        Op::Variable(i) => {
            let name = names(g, input)[i].clone();
            let f = variable(g, input);
            f.selected = Some(i);
            f.name = name;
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
                f.selected = selected
            }
            g.result(result)
        }
        Op::Output(i) if !g.pending() => {
            g.output = i;
            g.refresh()
        }
        Op::Apply if g.pending() && !g.computing => {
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

// One uniform-list item per truth assignment. A wide assignment wraps
// into equal-height bands, so the list never materializes offscreen rows.
#[derive(Clone, Copy)]
struct Grid {
    columns: usize,
    per_line: usize,
    width: f32,
}
impl Grid {
    fn new(width: f32, columns: usize) -> Self {
        let per_line = ((width / 44.) as usize).clamp(1, columns.max(1));
        Self {
            columns,
            per_line,
            width: (width / per_line as f32).clamp(1., 64.),
        }
    }
    fn bands(self) -> impl Iterator<Item = std::ops::Range<usize>> {
        (0..self.columns)
            .step_by(self.per_line)
            .map(move |start| start..(start + self.per_line).min(self.columns))
    }
}
impl Ui<'_> {
    pub(super) fn generation_view(&self) -> Div {
        let s = &self.ws.panels;
        if s.analysis.open() {
            let mut b = self.stack();
            if let Some(e) = s.analysis.error() {
                b = b.child(self.warning(tr(e.message))).child(e.detail.clone())
            } else {
                let help = "Only stateless combinational circuits are supported. The current simulation is unchanged.";
                b = b.child(tr("Analyzing circuit…")).child(self.note(tr(help)))
            }
            return self.frame(
                tr("Analyze Circuit"),
                b,
                self.line().child(self.btn(
                    if s.analysis.error().is_some() {
                        "Close"
                    } else {
                        "Cancel"
                    },
                    true,
                    Event::Close,
                )),
            );
        }
        let g = &s.generator;
        let table = self.model.settings.truth_table;
        let mut b = column().gap(self.skin.gap());
        let mut tabs = self.line();
        for (t, k) in [
            (Tab::Inputs, "Input variables"),
            (Tab::Outputs, "Output variables"),
            (Tab::Table, "Truth Table"),
            (Tab::Expression, "Expression"),
        ] {
            if t != Tab::Table || table {
                tabs = tabs.child(self.button(
                    tr(k),
                    if g.tab == t {
                        Button::Selected
                    } else {
                        Button::Ghost
                    },
                    !g.pending() && !g.building,
                    action(Op::Tab(t)),
                ))
            }
        }
        if table {
            let expr = g.analysis.is_expression_mode();
            b = b.child(self.note(tr(
                "Truth tables: 12 inputs · Expressions: 32 inputs · Outputs: 32",
            )));
            tabs = tabs.child(hint(
                self.button(
                    tr("Expression mode"),
                    if expr {
                        Button::Selected
                    } else {
                        Button::Secondary
                    },
                    !g.pending() && !g.computing,
                    action(Op::Mode(!expr)),
                ),
                self.skin,
                tr("Switching to expressions resolves all x entries to 0 or 1.").into(),
            ))
        } else {
            b = b.child(self.note(tf!("Inputs: {} · Outputs: {}", limit(g, true), MAX_OUTPUTS)))
        }
        b = b.child(tabs);
        if !g.building {
            b = b.child(match g.tab {
                Tab::Inputs | Tab::Outputs => self.variables(g, g.tab == Tab::Inputs),
                Tab::Table => self.table(g),
                Tab::Expression => self.expression(g),
            });
            let nand_hint = tr(
                "Convert all logic gates, including XOR, to NAND gates. Pins and constants are retained.",
            );
            let mut options = self
                .line()
                .child(self.checkbox(
                    tr("Use two-input gates only"),
                    g.two_input_only,
                    action(Op::Two),
                ))
                .child(hint(
                    self.checkbox(tr("Use NAND gates only"), g.nand_only, action(Op::Nand)),
                    self.skin,
                    nand_hint.into(),
                ));
            if let Some(target) = &g.target {
                options = options.child(self.checkbox(
                    &tf!("Replace circuit: {}", target.name()),
                    g.replace_target,
                    action(Op::Replace),
                ))
            }
            b = b.child(options);
            if !g.replace_target {
                b = b.child(self.line().child(tr("New circuit name")).child(self.field(
                    Input::Name,
                    &g.name,
                    1024,
                )))
            }
        }
        if g.pending() {
            b = b.child(self.note(tr("Apply or revert the expression before continuing.")))
        }
        if let Some(e) = &g.error {
            b = b.child(self.warning(format!("{} {}", tr(e.message), e.detail)))
        }
        let mut footer = self.line();
        if g.computing {
            footer = footer.child(tr("Computing…")).child(self.btn(
                "Cancel",
                true,
                Event::Generation(Op::Cancel),
            ))
        }
        footer = footer
            .child(self.btn("Close", true, Event::Close))
            .child(self.primary(
                "Build Circuit",
                !g.pending() && !g.building && !g.analysis.outputs().is_empty(),
                Event::Generation(Op::Build),
            ));
        self.frame(tr("Combinational Circuit Generator"), b, footer)
    }
    fn variables(&self, g: &Generator, input: bool) -> Div {
        let field = if input { &g.inputs } else { &g.outputs };
        let list = names(g, input);
        let n = list.len();
        let i = field.selected;
        let mut vars = self.line();
        for (idx, name) in list.into_iter().enumerate() {
            vars = vars.child(self.toggle(name, Some(idx) == i, action(Op::Variable(idx))))
        }
        if n == 0 {
            vars = vars.child(tr("No variables"))
        }
        let mut b = self
            .section(tr(if input {
                "Input variables"
            } else {
                "Output variables"
            }))
            .child(vars)
            .child(self.line().child(tr("Variable name")).child(self.field(
                Input::Variable(input),
                &field.name,
                32,
            )));
        let mut buttons = self.line();
        for (key, enabled, op) in [
            ("Add", n < limit(g, input), Op::Add),
            ("Rename", i.is_some(), Op::Rename),
            ("Remove", i.is_some(), Op::Remove),
            ("Move Up", i.is_some_and(|x| x > 0), Op::Move(true)),
            ("Move Down", i.is_some_and(|x| x + 1 < n), Op::Move(false)),
        ] {
            buttons = buttons.child(self.btn(key, enabled, Event::Generation(op)))
        }
        b = b.child(buttons);
        if input && !g.analysis.is_expression_mode() {
            let help = "The first input is the most significant table bit. Removing an input turns conflicting rows into x.";
            b = b.child(self.note(tr(help)))
        }
        b
    }
    fn expression(&self, g: &Generator) -> Div {
        if g.analysis.outputs().is_empty() {
            return self.note(tr("Add at least one output before building a circuit."));
        }
        let mut outputs = self.line().child(tr("Output"));
        for (i, o) in g.analysis.outputs().iter().enumerate() {
            outputs = outputs.child(self.button(
                o.name(),
                if g.output == i {
                    Button::Selected
                } else {
                    Button::Ghost
                },
                !g.pending(),
                action(Op::Output(i)),
            ))
        }
        let mut bar = self.line().child(tr("Format"));
        for (f, k) in [
            (Form::SumOfProducts, "Sum of products"),
            (Form::ProductOfSums, "Product of sums"),
        ] {
            bar = bar.child(self.toggle(tr(k), g.form == f, action(Op::Form(f))))
        }
        let syntax = "NOT: ~A, !A, A' · AND: A & B, A B · XOR: A ^ B · OR: A | B, A + B";
        let precedence =
            "Precedence: NOT > AND > XOR > OR. Use parentheses to group; constants are 0 and 1.";
        self.stack()
            .child(outputs)
            .child(tf!("Applied: {}", g.applied))
            .child(bar.child(self.btn("Simplify", !g.computing, Event::Generation(Op::Simplify))))
            .child(if g.computing {
                div().child(g.draft.clone())
            } else {
                row().child(self.field(Input::Expression, &g.draft, MAX_EXPRESSION_BYTES))
            })
            .child(self.note(tr(syntax)))
            .child(self.note(tr(precedence)))
            .child(
                self.line()
                    .child(self.btn("Clear", !g.computing, Event::Generation(Op::Clear)))
                    .child(self.btn("Revert", g.pending(), Event::Generation(Op::Revert)))
                    .child(self.primary(
                        "Apply",
                        g.pending() && !g.computing,
                        Event::Generation(Op::Apply),
                    )),
            )
    }
    fn table(&self, g: &Generator) -> Div {
        let a = &g.analysis;
        if a.is_expression_mode() {
            let help = "Expressions are stored without enumerating inputs. Generate a complete table only when needed.";
            let b = self.stack().child(tr(help));
            return if a.inputs().len() > MAX_TABLE_INPUTS {
                let limit = "Complete truth tables support at most 12 inputs. The expressions are preserved.";
                b.child(self.note(tr(limit)))
            } else {
                b.child(self.line().child(self.btn(
                    "Create Truth Table",
                    !g.computing,
                    Event::Generation(Op::Mode(false)),
                )))
            };
        }
        let s = self.skin;
        let grid = Grid::new(
            self.panel_width() - 48.,
            a.inputs().len() + a.outputs().len(),
        );
        let mut header = column();
        for band in grid.bands() {
            header = header.child(row().children(band.map(|c| {
                let name = if c < a.inputs().len() {
                    &a.inputs()[c]
                } else {
                    a.outputs()[c - a.inputs().len()].name()
                };
                label(name)
                    .w(s.px(grid.width))
                    .text_center()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
            })));
        }
        let owner = self.owner.clone();
        let list = gpui::uniform_list("truth-table", a.rows(), move |range, _, cx| {
            let Some(view) = owner.upgrade() else {
                return vec![];
            };
            let a = &view.read(cx).panels.generator.analysis;
            if a.is_expression_mode() || grid.columns != a.inputs().len() + a.outputs().len() {
                return vec![];
            }
            range
                .map(|r| {
                    let mut item = column();
                    for band in grid.bands() {
                        item = item.child(row().h(s.height()).children(band.map(|c| {
                            let cell = row().w(s.px(grid.width)).h_full().justify_center();
                            if c < a.inputs().len() {
                                return cell
                                    .child(if a.input_value(r, c) == Some(true) {
                                        "1"
                                    } else {
                                        "0"
                                    })
                                    .into_any_element();
                            }
                            let o = c - a.inputs().len();
                            let owner = owner.clone();
                            let output = &a.outputs()[o];
                            let button = cell
                                .id(("truth-cell", r * MAX_OUTPUTS + o))
                                .border_1()
                                .border_color(color(s.p.surface))
                                .bg(color(s.p.sunken))
                                .cursor_pointer()
                                .hover(move |d| d.bg(color(s.a.selected)))
                                .child(output.values()[r].text())
                                .on_click(move |e, w, cx| {
                                    let _ = owner.update(cx, |v, cx| {
                                        v.act(action(Op::Cell(o, r)), e.position(), w, cx)
                                    });
                                    cx.stop_propagation()
                                });
                            hint(button, s, output.name().into()).into_any_element()
                        })));
                    }
                    item
                })
                .collect()
        })
        .h(s.px((self.panel_height() - 320.).clamp(100., 380.)))
        .w_full()
        .flex_shrink_0();
        let help = "Click an output: 0 → 1 → x. x is a don't-care and will become 0 or 1 in the generated circuit.";
        self.stack()
            .child(self.note(tr(help)))
            .child(header)
            .child(list)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use logisim_core::generation::Cell;
    #[test]
    fn reflow_and_last_assignment_are_independent_of_visible_rows() {
        let mut a = Analysis::default();
        for i in 0..MAX_TABLE_INPUTS {
            a.add_input(format!("B{i}")).unwrap()
        }
        for i in 0..MAX_OUTPUTS {
            a.add_output(format!("Q{i}")).unwrap()
        }
        assert_eq!(a.rows(), 4096);
        for width in [24., 216., 482., 900., 2100.] {
            let grid = Grid::new(width, 44);
            assert!(grid.bands().flatten().eq(0..44));
            assert_eq!(grid.bands().count(), 44usize.div_ceil(grid.per_line));
        }
        let mut g = Generator::default();
        g.load_analysis(a);
        for v in [Cell::Zero, Cell::One, Cell::DontCare] {
            apply(&mut g, Op::Cell(31, 4095));
            assert_eq!(g.analysis.outputs()[31].values()[4095], v);
            assert_eq!(g.analysis.outputs()[31].values()[4094], Cell::DontCare);
        }
    }
    #[test]
    fn invalid_draft_blocks_build_and_revert_preserves_applied_logic() {
        let mut s = State::default();
        s.generator.open = true;
        s.typing(
            &mut crate::CanvasModel::default(),
            Input::Expression,
            "A & (",
        );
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
        let mut editor: logisim_editor::Editor = Default::default();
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
}
