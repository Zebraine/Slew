use super::*;
use logisim_core::generation::{
    Analysis, Cell, Error, Form, MAX_EXPRESSION_BYTES, MAX_INPUTS, MAX_OUTPUTS, MAX_TABLE_INPUTS,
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

impl GpuiWorkspace {
    pub(super) fn generation_key(
        &mut self,
        k: &str,
        cmd: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let s = &mut self.panels;
        let g = &mut s.generator;
        if s.analysis.open() || g.building {
            return false;
        }
        let input = g.tab == Tab::Inputs;
        let op = match g.tab {
            Tab::Expression if k == "enter" && cmd && !g.computing => Op::Apply,
            Tab::Inputs | Tab::Outputs
                if k == "enter"
                    && matches!(self.edit, Some((Field::Panel(Input::Variable(_)), _))) =>
            {
                if s.rename { Op::Rename } else { Op::Add }
            }
            Tab::Inputs | Tab::Outputs if k == "f2" => {
                let list = names(g, input);
                let f = variable(g, input);
                let Some(name) = f.selected.and_then(|i| list.get(i)) else {
                    return false;
                };
                if !f.name.is_empty() || s.rename {
                    return true;
                }
                f.name = name.clone();
                s.rename = true;
                self.start_text(
                    Field::Panel(Input::Variable(input)),
                    name.clone(),
                    32,
                    false,
                    w,
                    cx,
                );
                return true;
            }
            Tab::Table
                if self.edit.is_none()
                    && !g.analysis.is_expression_mode()
                    && !g.analysis.outputs().is_empty() =>
            {
                let grid = &mut s.grid;
                let inputs = g.analysis.inputs().len();
                let outputs = inputs..inputs + g.analysis.outputs().len();
                let rows = g.analysis.rows();
                if grid.navigate(k, rows, outputs.clone()) {
                    cx.notify();
                    return true;
                }
                let c = grid.col.clamp(inputs, outputs.end - 1) - inputs;
                let r = grid.row.min(rows - 1);
                match k {
                    "0" => Op::Set(c, r, Cell::Zero),
                    "1" => Op::Set(c, r, Cell::One),
                    "X" | "x" => Op::Set(c, r, Cell::DontCare),
                    "space" => Op::Cell(c, r),
                    _ => return false,
                }
            }
            _ => return false,
        };
        self.panel_event(Event::Generation(op), w, cx);
        true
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
            b = b.child(
                self.line()
                    .child(tr("Representation"))
                    .children([(false, "Truth Table"), (true, "Expression mode")].map(
                        |(value, key)| {
                            self.button(
                                tr(key),
                                if value == expr {
                                    Button::Selected
                                } else {
                                    Button::Secondary
                                },
                                value != expr && !g.pending() && !g.computing,
                                action(Op::Mode(value)),
                            )
                            .debug_selector(|| format!("representation-{value}"))
                        },
                    ))
                    .when(!expr, |v| {
                        v.child(self.note(tr(
                            "Switching to expressions resolves all x entries to 0 or 1.",
                        )))
                    }),
            );
        } else {
            b = b.child(self.note(tf!("Inputs: {} · Outputs: {}", limit(g, true), MAX_OUTPUTS)))
        }
        b = b.child(tabs);
        {
            let work = match g.tab {
                Tab::Inputs | Tab::Outputs => self.variables(g, g.tab == Tab::Inputs),
                Tab::Table => self.table(g),
                Tab::Expression => self.expression(g),
            };
            b = b.child(if g.building {
                div()
                    .relative()
                    .child(work.opacity(0.65))
                    .child(div().absolute().inset_0().occlude())
            } else {
                work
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
            if !g.building {
                b = b.child(options);
                if !g.replace_target {
                    b = b.child(self.line().child(tr("New circuit name")).child(self.field(
                        Input::Name,
                        &g.name,
                        1024,
                    )))
                }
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
                "Cancel computation",
                true,
                Event::Generation(Op::Cancel),
            ))
        }
        let dest = if let Some(target) = g.target.as_ref().filter(|_| g.replace_target) {
            tf!("Replace circuit: {}", target.name())
        } else {
            tf!("New circuit · {}", g.name)
        };
        footer = footer
            .child(label(dest).max_w(self.skin.px(260.)))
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
        let mut vars = column().gap(self.skin.small());
        for (idx, name) in list.into_iter().enumerate() {
            let significance = if !input {
                ""
            } else if n == 1 {
                "MSB / LSB"
            } else if idx == 0 {
                "MSB"
            } else if idx == n - 1 {
                "LSB"
            } else {
                ""
            };
            let mut line = row().flex_shrink_0().gap(self.skin.gap()).child(
                label(format!("{idx:02}  {significance}"))
                    .font_family(mono())
                    .w(self.skin.px(100.)),
            );
            if self.ws.panels.rename && i == Some(idx) {
                line = line.child(self.field(Input::Variable(input), &field.name, 32))
            } else {
                line = line.child(self.toggle(name, Some(idx) == i, action(Op::Variable(idx))))
            }
            vars = vars.child(line)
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
            .child(
                vars.id("variables")
                    .max_h(self.skin.px(184.))
                    .overflow_y_scroll(),
            )
            .when(!self.ws.panels.rename, |v| {
                v.child(self.line().child(tr("Variable name")).child(self.field(
                    Input::Variable(input),
                    &field.name,
                    32,
                )))
            });
        let mut buttons = self.line();
        for (key, enabled, op) in [
            (
                "Add",
                !self.ws.panels.rename && n < limit(g, input),
                Op::Add,
            ),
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
                row().child(self.field(Input::Expression, &g.draft, MAX_EXPRESSION_BYTES + 1))
            })
            .child({
                let counter = tf!("{} / {} UTF-8 bytes", g.draft.len(), MAX_EXPRESSION_BYTES);
                if g.draft.len() > MAX_EXPRESSION_BYTES {
                    self.warning(counter)
                } else {
                    self.note(counter)
                }
            })
            .child(self.note(tr(syntax)))
            .child(self.note(tr(precedence)))
            .child(
                self.line()
                    .child(self.btn("Clear", !g.computing, Event::Generation(Op::Clear)))
                    .child(self.btn("Revert", g.pending(), Event::Generation(Op::Revert)))
                    .child(self.apply_hint())
                    .child(self.primary(
                        "Apply",
                        g.pending() && !g.computing && g.draft.len() <= MAX_EXPRESSION_BYTES,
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
        let grid = &self.ws.panels.grid;
        let inputs = a.inputs().len();
        let columns = inputs + a.outputs().len();
        let width = 54.;
        let shown = grid.window(
            0,
            0..columns,
            ((self.panel_width() - 120.) / width) as usize,
        );
        let bar = self.grid_scroll(0, tr("Truth Table"), 0..columns, shown.clone());
        let header = row()
            .child(label("#").w(s.px(64.)))
            .children(shown.clone().map(|c| {
                let name = if c < inputs {
                    &a.inputs()[c]
                } else {
                    a.outputs()[c - inputs].name()
                };
                label(name)
                    .w(s.px(width))
                    .text_center()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .when(c == inputs, |v| {
                        v.border_l_2().border_color(color(s.p.outline))
                    })
            }));
        let owner = self.owner.clone();
        let list = gpui::uniform_list("truth-table", a.rows(), move |range, _, cx| {
            let Some(view) = owner.upgrade() else {
                return vec![];
            };
            let panels = &view.read(cx).panels;
            let grid = &panels.grid;
            let a = &panels.generator.analysis;
            if a.is_expression_mode()
                || inputs != a.inputs().len()
                || columns != inputs + a.outputs().len()
            {
                return vec![];
            }
            range
                .map(|r| {
                    let line = row()
                        .h(s.height())
                        .font_family(mono())
                        .bg(color(if r % 2 == 0 { s.p.surface } else { s.p.sunken }))
                        .child(
                            label(format!("{r:04}"))
                                .text_color(color(s.p.muted))
                                .w(s.px(64.)),
                        )
                        .children(shown.clone().map(|c| {
                            let cell = row()
                                .w(s.px(width))
                                .h_full()
                                .justify_center()
                                .when(grid.cross(r, c), |v| v.bg(color(s.a.soft)))
                                .when(c == inputs, |v| {
                                    v.border_l_2().border_color(color(s.p.outline))
                                });
                            if c < inputs {
                                return grid::hover(
                                    cell.id(("truth-input", r * MAX_TABLE_INPUTS + c)).child(
                                        if a.input_value(r, c) == Some(true) {
                                            "1"
                                        } else {
                                            "0"
                                        },
                                    ),
                                    owner.clone(),
                                    r,
                                    c,
                                );
                            }
                            let o = c - inputs;
                            let output = &a.outputs()[o];
                            let click = owner.clone();
                            let cell = cell
                                .id(("truth-cell", r * MAX_OUTPUTS + o))
                                .cursor_pointer()
                                .when(
                                    grid.row == r && grid.col.clamp(inputs, columns - 1) == c,
                                    |v| v.border_2().border_color(color(s.a.focus_ring)),
                                )
                                .child(output.values()[r].text())
                                .on_click(move |e, w, cx| {
                                    let _ = click.update(cx, |v, cx| {
                                        v.act(action(Op::Cell(o, r)), e.position(), w, cx)
                                    });
                                    cx.stop_propagation()
                                });
                            hint(
                                grid::hover(cell, owner.clone(), r, c),
                                s,
                                output.name().into(),
                            )
                        }));
                    grid::plane(line, owner.clone(), 0)
                })
                .collect()
        })
        .track_scroll(&grid.list)
        .h(s.px((self.panel_height() - 400.).clamp(100., 340.)))
        .w_full()
        .flex_shrink_0();
        let help = "Click an output: 0 → 1 → x. x is a don't-care and will become 0 or 1 in the generated circuit.";
        self.stack()
            .child(self.note(tr(help)))
            .child(bar)
            .child(header)
            .child(list)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use logisim_core::generation::Cell;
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
        let mut grid = grid::Grid::default();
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
