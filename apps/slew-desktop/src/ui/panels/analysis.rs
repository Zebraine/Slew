//! One document-local workspace. Navigation never changes the underlying representation.
use super::*;
use slew_app::dialogs::{
    generation::{Op as G, Prompt, Side},
    grid::Grid,
};
use slew_core::generation::{Error, Form as Simplify, Impact, MAX_TABLE_INPUTS};
use slew_editor::{
    analysis::Provenance,
    generation::{Section, Stage},
    tf,
};

const SECTIONS: [(Section, &str, &str); 5] = [
    (Section::CircuitAnalysis, "source", "Circuit analysis"),
    (Section::InputsOutputs, "inputs", "Inputs & outputs"),
    (Section::TruthTable, "table", "Truth table"),
    (Section::Expressions, "expressions", "Expressions"),
    (Section::BuildOptions, "buildOptions", "Build options"),
];

fn stage(stage: Stage) -> &'static str {
    match stage {
        Stage::Idle => "Ready",
        Stage::Analyzing => "Analyzing…",
        Stage::Minimizing => "Minimizing…",
        Stage::Simplifying => "Simplifying…",
        Stage::Converting => "Converting…",
        Stage::Preparing => "Preparing circuit…",
        Stage::AwaitingReplaceConfirm => "Review replacement",
        Stage::Installing => "Installing…",
    }
}

fn op(s: &State, t: Theme, name: &str, key: &str, cmd: G, on: bool) -> El {
    let mut view = action(t, tr(name), key, Action::Panel(E::Generation(cmd)), on);
    if let Some(reason) = s.panels.disabled_reason(cmd) {
        view = view.unavailable(t, true).help(tr(reason));
    }
    view
}
fn radio(s: &State, t: Theme, name: &str, key: &str, cmd: G, on: bool) -> El {
    op(s, t, name, key, cmd, on).role("radio").checked(on)
}
fn scroll(key: &str) -> El {
    stack()
        .key(key)
        .min_h(0.)
        .min_w(0.)
        .grow(1.)
        .scroll(ScrollSpec::default())
}
fn error(t: Theme, e: &Error) -> El {
    label(t, format!("{} {}", tr(e.message), e.detail))
        .wrap()
        .color(t.danger)
        .key("generatorError")
}
fn hint(t: Theme, text: impl Into<String>) -> El {
    label(t, text).wrap().color(t.text_secondary)
}

fn impact(t: Theme, info: Impact) -> El {
    let title = if info.interface_changed {
        "Interface changed"
    } else {
        "Interface unchanged"
    };
    stack().key("impact")
        .child(label(t,tr(title)).color(if info.interface_changed {t.danger} else {t.text}))
        .child(label(t,tf!("{} parent circuits · {} contacts removed · {} contacts moved or changed",info.parents,info.removed,info.changed)).wrap())
        .child(hint(t,tr("Parent wires stay at their current coordinates. Check changed contacts after replacement.")))
}

fn prompt(s: &State, t: Theme, p: Prompt) -> DialogSpec {
    let g = &s.panels.generator;
    let mut body = scroll("review");
    let mut buttons = vec![panel_command("Cancel", "cancel", E::Generation(G::Cancel))];
    let (name, key, cmd) = match p {
        Prompt::Pending(_) => {
            body = body
                .child(
                    label(
                        t,
                        tf!(
                            "Apply the pending expression for {} before switching?",
                            g.analysis.outputs()[g.output].name()
                        ),
                    )
                    .wrap(),
                )
                .child(hint(t, &g.draft));
            buttons[0].label = tr("Keep editing").into();
            buttons.push(panel_command("Revert", "revert", E::Generation(G::Revert)));
            ("Apply", "apply", G::Apply)
        }
        Prompt::Replace(info) => {
            let target = g.target.as_ref().unwrap();
            body = body
                .child(
                    label(
                        t,
                        tf!(
                            "Replace {} (#{}) with the generated circuit?",
                            target.name(),
                            target.id()
                        ),
                    )
                    .wrap(),
                )
                .child(impact(t, info))
                .child(hint(t, tr("Undo restores the previous circuit.")));
            ("Replace", "confirmReplace", G::Confirm)
        }
        Prompt::Discard(next) => {
            let text = if next == G::New {
                "Discard your edits and start a new draft?"
            } else {
                "Analyze the selected circuit and discard your edits if analysis succeeds?"
            };
            body = body.child(label(t, tr(text)).wrap());
            ("Discard edits", "discardDraft", G::Confirm)
        }
        Prompt::Loss(G::Remove(side), count) => {
            let name = side.name(&g.analysis, side.editor(g).selected.unwrap());
            let text = match side {
                Side::Input => tf!(
                    "Remove {}? {} differing row pairs will collapse to x.",
                    name,
                    count
                ),
                Side::Output if g.analysis.is_expression_mode() => {
                    tf!("Remove {} and its expression?", name)
                }
                Side::Output => tf!("Remove {} and its {} defined cells?", name, count),
            };
            body = body.child(label(t, text).wrap());
            ("Remove", "confirmRemove", G::Confirm)
        }
        Prompt::Loss(_, count) => {
            body = body.child(label(t,tf!("Convert to expressions? This resolves {} x cells and discards the dense table.",count)).wrap());
            ("Convert", "confirmConvert", G::Confirm)
        }
    };
    page(
        "generator",
        SizeClass::Wide,
        "Combinational analysis",
        Body::Panes(body),
        Some(footer(
            buttons,
            panel_command(name, key, E::Generation(cmd)),
        )),
    )
}

pub(super) fn workspace(s: &State, t: Theme, width: f32) -> DialogSpec {
    let p = &s.panels;
    let w = &p.workspace;
    if let Some(review) = w.prompt {
        return prompt(s, t, review);
    }
    let g = &p.generator;
    let a = &g.analysis;
    let n = a.inputs().len();
    let m = a.outputs().len();
    let narrow = width < 825. * t.scale;
    let section_name = |section: Section, name: &str| {
        let failed = match section {
            Section::CircuitAnalysis => p.analysis.error().is_some(),
            Section::BuildOptions => {
                if g.replace_target {
                    w.replace_error().is_some()
                } else {
                    w.name_error.is_some()
                }
            }
            _ => false,
        } || g.section == section && g.error.is_some();
        if failed {
            format!("{} !", tr(name))
        } else {
            tr(name).to_owned()
        }
    };
    let source = if g.section == Section::CircuitAnalysis {
        w.source
            .and_then(|id| s.m.project().circuit(id))
            .map(|d| d.name.as_str())
    } else {
        g.target.as_ref().map(|target| target.name())
    };
    let mode = if a.is_expression_mode() {
        "Expressions"
    } else {
        "Truth table"
    };
    let counts = tf!("{} inputs · {} outputs", n, m);
    let status = if g.section == Section::CircuitAnalysis && p.analysis.error().is_some() {
        "Analysis failed"
    } else if w.stopped && g.section == Section::CircuitAnalysis {
        "Analysis stopped"
    } else if g.pending() && g.stage == Stage::Idle {
        "Pending edits"
    } else {
        stage(g.stage)
    };
    let summary = format!(
        "{} · {} · {} · {}",
        source.unwrap_or(tr("Draft")),
        tr(mode),
        counts,
        tr(status)
    );
    let summary = label(t, &summary)
        .key("summary")
        .help(summary)
        .min_w(0.)
        .truncate()
        .color(t.text_secondary);
    let mut root = stack().key("generator");
    let current = SECTIONS
        .iter()
        .find(|(sec, _, _)| *sec == g.section)
        .unwrap();
    let chooser = narrow || w.choosing;
    if chooser {
        let title = format!("{}  ▾", section_name(g.section, current.2));
        root = root.child(
            line()
                .key("analysisTabs")
                .child(action_row(
                    t,
                    [op(s, t, &title, "sectionChooser", G::ChooseSection, true)
                        .label(tf!("Choose section · {}", title))],
                ))
                .child(summary.shrink()),
        );
    } else {
        root = root
            .child(
                action_row(
                    t,
                    SECTIONS.map(|(sec, key, name)| {
                        op(
                            s,
                            t,
                            &section_name(sec, name),
                            key,
                            G::Section(sec),
                            sec == g.section,
                        )
                        .role("tab")
                        .checked(sec == g.section)
                    }),
                )
                .key("analysisTabs")
                .justify_start(),
            )
            .child(summary);
    }
    let pane = if w.choosing {
        scroll("sections").children(SECTIONS.map(|(sec, key, name)| {
            dialog::list_choice(t, &section_name(sec, name), sec == g.section)
                .key(key)
                .on_press(move |s: &mut State| {
                    s.act(Action::Panel(E::Generation(G::Section(sec))), [0.; 2])
                })
        }))
    } else {
        match g.section {
            Section::CircuitAnalysis => source_pane(s, t),
            Section::InputsOutputs => variables(s, t, width, narrow),
            Section::TruthTable => truth(s, t, width),
            Section::Expressions => expressions(s, t, width, narrow),
            Section::BuildOptions => options(s, t, width),
        }
    };
    root = root.child(pane.min_h(0.).grow(1.));
    if let Some(e) = &g.error
        && !w.choosing
        && g.section != Section::Expressions
    {
        root = root.child(error(t, e));
    }
    let analyze = g.section == Section::CircuitAnalysis
        && (w.stopped
            || p.analysis.error().is_some()
            || a.outputs().is_empty()
            || w.source != g.target.as_ref().map(|t| t.id()));
    let (name, key, cmd) = if g.stage.running() {
        ("Stop", "stop", G::Stop)
    } else if analyze {
        ("Analyze", "analyze", G::Analyze)
    } else {
        ("Generate", "build", G::Build)
    };
    let mut actions = footer(vec![], panel_command(name, key, E::Generation(cmd)));
    let description = if g.stage.running() {
        tr(stage(g.stage)).to_owned()
    } else if analyze {
        source.unwrap_or_default().to_owned()
    } else if let Some(reason) = p.disabled_reason(G::Build) {
        tr(reason).to_owned()
    } else if let Some(target) = g.target.as_ref().filter(|_| g.replace_target) {
        tf!("Replace “{}” · {}", target.name(), counts)
    } else {
        tf!("Create “{}” · {}", g.name.trim(), counts)
    };
    actions.leading = Some(
        label(t, &description)
            .key("destination")
            .color(t.text_secondary)
            .truncate()
            .help(description)
            .max_w((width - 185. * t.scale).max(80.)),
    );
    page(
        "generator",
        SizeClass::Wide,
        "Combinational analysis",
        Body::Panes(root),
        Some(actions),
    )
}

fn source_pane(s: &State, t: Theme) -> El {
    let p = &s.panels;
    let g = &p.generator;
    let w = &p.workspace;
    let list: Vec<_> =
        s.m.project()
            .circuits
            .iter()
            .filter(|d| !d.is_transitive())
            .collect();
    let mut body = scroll("analysisPane");
    let Some(i) = list.iter().position(|d| Some(d.id) == w.source) else {
        return body
            .child(label(t, tr("Missing circuit to analyze.")))
            .child(
                action_row(
                    t,
                    [
                        op(s, t, "New draft", "newDraft", G::New, false),
                        op(s, t, "Return to draft", "returnDraft", G::Return, false),
                    ],
                )
                .justify_start(),
            );
    };
    let d = list[i];
    let mut counts = [0; 3];
    for c in &d.circuit.components {
        match c.kind {
            slew_core::Kind::Pin => counts[usize::from(c.output)] += 1,
            slew_core::Kind::Subcircuit(_) => counts[2] += 1,
            _ => {}
        }
    }
    let previous = list[i.saturating_sub(1)].id;
    let next = list[(i + 1).min(list.len() - 1)].id;
    let mut source = line()
        .key("sourceControls")
        .child(label(t, tr("Source circuit")))
        .child(
            label(t, format!("{}  #{}", d.name, d.id))
                .key("target")
                .min_w(0.)
                .truncate()
                .shrink()
                .help(&d.name),
        )
        .child(el().grow(1.))
        .child(action_row(
            t,
            [
                op(s, t, "‹", "previousSource", G::Source(previous), false)
                    .label(tr("Previous circuit"))
                    .unavailable(t, i == 0),
                op(s, t, "›", "nextSource", G::Source(next), false)
                    .label(tr("Next circuit"))
                    .unavailable(t, i + 1 == list.len()),
            ],
        ));
    if d.is_read_only() {
        source = source.child(label(t, tr("Read-only")).key("readOnly").color(t.danger));
    }
    let bound = g.target.as_ref().is_some_and(|target| target.id() == d.id);
    let provenance = match p.analysis.provenance {
        _ if !bound => "Not analyzed",
        Provenance::Draft => "Draft",
        Provenance::Analyzed => "Analyzed",
        Provenance::Empty => "Empty definition",
        Provenance::Remembered => "Remembered expressions",
    };
    body = body.child(source).child(
        line()
            .key("analysisInfo")
            .flex_wrap()
            .child(
                label(t, tr(provenance))
                    .key("provenance")
                    .px(8.)
                    .py(4.)
                    .radius(5.)
                    .fill(t.selected),
            )
            .child(hint(
                t,
                tf!(
                    "{} input Pins · {} output Pins · {} subcircuit instances",
                    counts[0],
                    counts[1],
                    counts[2]
                ),
            )),
    );
    if let Some(e) = p.analysis.error() {
        body = body.child(error(t, e));
    } else if w.stopped || g.stage == Stage::Analyzing {
        body = body.child(
            hint(
                t,
                tr(if w.stopped {
                    "Analysis stopped"
                } else {
                    "Analyzing…"
                }),
            )
            .key("analysisStatus"),
        );
    }
    let mut buttons = vec![];
    if g.stage == Stage::Analyzing {
        buttons.push(op(s, t, "Stop analysis", "stopAnalysis", G::Stop, false));
    } else {
        let title = if p.analysis.error().is_some() {
            "Retry"
        } else if bound {
            "Analyze again"
        } else {
            "Analyze"
        };
        buttons.push(op(s, t, title, "retry", G::Analyze, false));
        buttons.push(op(s, t, "New draft", "newDraft", G::New, false));
        buttons.push(op(s, t, "Return to draft", "returnDraft", G::Return, false));
    }
    body.child(
        action_row(t, buttons)
            .key("analysisActions")
            .justify_start(),
    )
}

fn variables(s: &State, t: Theme, width: f32, narrow: bool) -> El {
    let w = &s.panels.workspace;
    let g = &s.panels.generator;
    let a = &g.analysis;
    let card = |side: Side| {
        let f = side.editor(g);
        let count = side.count(a);
        let (key, name, add, field, prefix) = match side {
            Side::Input => ("inputVars", "Inputs", "add", "variable", "var"),
            Side::Output => (
                "outputVars",
                "Outputs",
                "addOutput",
                "outputVariable",
                "outVar",
            ),
        };
        let inner = if narrow { width } else { (width - 12.) / 2. } - 2. * dialog::CARD_PADDING;
        let field_width = (inner - 245. * t.scale).clamp(95., 260.);
        let top = line()
            .flex_wrap()
            .child(label(
                t,
                format!("{}  {count} / {}", tr(name), side.limit(a)),
            ))
            .child(el().grow(1.))
            .child(
                input(s, t, I::Variable(side), &f.name, field, field_width)
                    .unavailable(t, !s.panels.generation_field(I::Variable(side))),
            )
            .child(action_row(t, [op(s, t, "Add", add, G::Add(side), false)]));
        let mut rows = scroll(key).gap(2.);
        for i in 0..count {
            let name = side.name(a, i);
            let selected = f.selected == Some(i);
            if selected
                && let Some((target, value)) = &w.rename
                && *target == side
            {
                rows = rows.child(
                    line()
                        .key("renaming")
                        .child(input(
                            s,
                            t,
                            I::Rename(side),
                            value,
                            "renameField",
                            (inner - 120. * t.scale).max(90.),
                        ))
                        .child(action_row(
                            t,
                            [op(s, t, "Apply", "commitRename", G::Commit(side), false)],
                        )),
                );
            } else {
                let cmd = G::Variable(side, i);
                rows = rows.child(
                    dialog::list_choice(t, name, selected)
                        .key(format!("{prefix}{i}"))
                        .help(name)
                        .unavailable(t, s.panels.disabled_reason(cmd).is_some())
                        .on_press(move |s: &mut State| {
                            s.act(Action::Panel(E::Generation(cmd)), [0.; 2])
                        }),
                );
            }
        }
        let commands = [
            ("Rename", "rename", G::Rename(side)),
            ("Move up", "moveUp", G::Move(side, true)),
            ("Move down", "moveDown", G::Move(side, false)),
            ("Remove", "remove", G::Remove(side)),
        ];
        let buttons = action_row(
            t,
            commands.map(|(name, id, cmd)| {
                let key = if side == Side::Output {
                    format!("{id}Output")
                } else {
                    id.into()
                };
                op(s, t, name, &key, cmd, false)
            }),
        )
        .justify_start()
        .key(format!("{key}Actions"));
        dialog::card(
            t,
            &format!("{key}Card"),
            col().child(top).child(rows).child(buttons),
        )
        .min_h(0.)
        .grow(1.)
    };
    if narrow {
        stack()
            .child(
                action_row(
                    t,
                    [
                        radio(
                            s,
                            t,
                            "Inputs",
                            "showInputs",
                            G::Side(Side::Input),
                            w.side == Side::Input,
                        ),
                        radio(
                            s,
                            t,
                            "Outputs",
                            "outputs",
                            G::Side(Side::Output),
                            w.side == Side::Output,
                        ),
                    ],
                )
                .justify_start(),
            )
            .child(card(w.side))
    } else {
        row()
            .gap(12.)
            .child(card(Side::Input).w((width - 12.) / 2.))
            .child(card(Side::Output).w((width - 12.) / 2.))
    }
}

fn truth(s: &State, t: Theme, width: f32) -> El {
    let p = &s.panels;
    let g = &p.generator;
    let a = &g.analysis;
    let n = a.inputs().len();
    if !g.show_truth_table {
        return scroll("hiddenTable")
            .child(
                label(
                    t,
                    tr("Truth table generation is off. Your table data is preserved."),
                )
                .key("hiddenReason")
                .wrap(),
            )
            .child(hint(
                t,
                tr("Open Settings → Circuit generation and turn on Enable truth table generation."),
            ))
            .child(
                action_row(
                    t,
                    [op(
                        s,
                        t,
                        "Expressions",
                        "editExpressions",
                        G::Section(Section::Expressions),
                        false,
                    )],
                )
                .justify_start(),
            );
    }
    if a.is_expression_mode() {
        let mut view = scroll("tableMode").child(
            label(
                t,
                tf!("{} inputs · {} rows · limit of 12 inputs", n, 1u64 << n),
            )
            .wrap(),
        );
        if let Some(reason) = p.disabled_reason(G::Mode(false)) {
            view = view.child(hint(t, tr(reason)).key("modeReason"));
        }
        return view.child(
            action_row(
                t,
                [op(
                    s,
                    t,
                    "Convert to truth table",
                    "convert",
                    G::Mode(false),
                    false,
                )],
            )
            .justify_start(),
        );
    }
    let grid = &p.grid;
    let count = a.outputs().len();
    let spine = (48. * t.scale).max(42.);
    let cell = (52. * t.scale).max(45.);
    let budget = ((width - spine - 18.) / (cell + 6.)).floor().max(1.) as usize;
    let [left, right] = Grid::capacities(n, count, budget);
    let ins = grid.window(0, 0..n, left);
    let outs = grid.window(1, n..n + count, right);
    let mut header = line().key("columns").child(label(t, "#").w(spine));
    for i in ins.clone().chain(outs.clone()) {
        let (name, key, color) = if i < n {
            (&a.inputs()[i][..], format!("input{i}"), t.text_secondary)
        } else {
            (a.outputs()[i - n].name(), format!("output{i}"), t.text)
        };
        header = header.child(
            row()
                .center()
                .w(cell)
                .child(label(t, name).truncate().min_w(0.).shrink())
                .key(key)
                .label(name)
                .help(name)
                .color(color),
        );
    }
    let mut controls = line().key("truthControls").flex_wrap();
    for (plane, range, total, base, title) in
        [(0, &ins, n, 0, "Inputs"), (1, &outs, count, n, "Outputs")]
    {
        if total == 0 {
            continue;
        }
        let range = format!(
            "{} {}–{} / {total}",
            tr(title),
            range.start + 1 - base,
            range.end - base
        );
        controls = controls
            .child(label(t, &range).key(format!("range{plane}")))
            .child(action_row(
                t,
                [false, true].map(|right| {
                    let (key, arrow, desc) = if right {
                        ("right", "›", "Next column")
                    } else {
                        ("left", "‹", "Previous column")
                    };
                    event(
                        s,
                        t,
                        arrow,
                        &format!("{key}{plane}"),
                        E::Shift(plane, right),
                    )
                    .label(format!("{} · {}", tr(desc), range))
                }),
            ));
    }
    let table = virtual_list(
        t,
        "truth",
        "row",
        a.rows(),
        Some(grid.row),
        None,
        move |s, r| {
            let grid = &s.panels.grid;
            let a = &s.panels.generator.analysis;
            let mut row = line()
                .key(format!("row{r}"))
                .child(label(t, r.to_string()).w(spine).color(t.text_secondary));
            for i in ins.clone() {
                let v = if a.input_value(r, i) == Some(true) {
                    "1"
                } else {
                    "0"
                };
                row = row.child(
                    rune::row()
                        .center()
                        .w(cell)
                        .key(format!("input{i}"))
                        .help(&a.inputs()[i])
                        .child(label(t, v).color(t.text_secondary)),
                );
            }
            for j in outs.clone() {
                let output = &a.outputs()[j - n];
                let value = output.values()[r].text();
                let active = grid.row == r && grid.col == j;
                row = row.child(
                    op(
                        s,
                        t,
                        value,
                        &format!("value{r}-{j}"),
                        G::Cell(j - n, r),
                        active,
                    )
                    .label(tf!("Row {} · output {} · {}", r, output.name(), value))
                    .help(output.name())
                    .tab_index(if active { 0 } else { -1 })
                    .w(cell),
                );
            }
            row
        },
    );
    col()
        .key("tablePane")
        .gap(4.)
        .child(controls)
        .child(header)
        .child(table)
        .child(
            line()
                .flex_wrap()
                .child(hint(t, tr("0 · 1 · x (don’t care)")))
                .child(el().grow(1.))
                .child(action_row(
                    t,
                    [op(
                        s,
                        t,
                        "Convert to expressions",
                        "toExpressions",
                        G::Mode(true),
                        false,
                    )],
                )),
        )
}

fn expressions(s: &State, t: Theme, width: f32, narrow: bool) -> El {
    let p = &s.panels;
    let g = &p.generator;
    let outputs = g.analysis.outputs();
    if outputs.is_empty() {
        return scroll("expressionPane")
            .child(hint(t, tr("Add an output first.")))
            .child(
                action_row(
                    t,
                    [op(
                        s,
                        t,
                        "Inputs & outputs",
                        "goInputs",
                        G::Section(Section::InputsOutputs),
                        false,
                    )],
                )
                .justify_start(),
            );
    }
    let side = (width * 0.23).clamp(180., 240.);
    let inner = width - if narrow { 24. } else { side + 36. };
    let output_name = |i: usize| {
        let marker = if i != g.output {
            ""
        } else if g.error.is_some() {
            "  !"
        } else if g.pending() {
            "  •"
        } else {
            ""
        };
        format!("{}{marker}", outputs[i].name())
    };
    let list = if narrow {
        let last = outputs.len() - 1;
        line()
            .key("outputList")
            .child(
                label(t, output_name(g.output))
                    .help(outputs[g.output].name())
                    .truncate()
                    .shrink(),
            )
            .child(el().grow(1.))
            .child(action_row(
                t,
                [
                    op(
                        s,
                        t,
                        "‹",
                        "previousOutput",
                        G::Output(g.output.saturating_sub(1)),
                        false,
                    )
                    .label(tr("Previous output"))
                    .unavailable(t, g.output == 0),
                    op(
                        s,
                        t,
                        "›",
                        "nextOutput",
                        G::Output((g.output + 1).min(last)),
                        false,
                    )
                    .label(tr("Next output"))
                    .unavailable(t, g.output == last),
                ],
            ))
    } else {
        stack()
            .key("outputList")
            .w(side)
            .min_w(side)
            .min_h(0.)
            .scroll(ScrollSpec::default())
            .children((0..outputs.len()).map(|i| {
                dialog::list_choice(t, &output_name(i), i == g.output)
                    .key(format!("output{i}"))
                    .help(outputs[i].name())
                    .unavailable(t, p.disabled_reason(G::Output(i)).is_some())
                    .on_press(move |s: &mut State| {
                        s.act(Action::Panel(E::Generation(G::Output(i))), [0.; 2])
                    })
            }))
    };
    let applied = g.applied.clone();
    let mut editor = scroll("expressionPane")
        .child(
            line()
                .child(label(t, tr("Applied expression")))
                .child(el().grow(1.))
                .child(action_row(
                    t,
                    [button(t, tr("Copy"), false)
                        .key("copyExpression")
                        .unavailable(t, applied.is_empty())
                        .on_press(move |s: &mut State| s.shell.copy = Some(applied.clone()))],
                )),
        )
        .child(label(t, &g.applied).key("applied").wrap().max_w(inner))
        .child(
            line()
                .child(label(t, tr("Draft")))
                .child(el().grow(1.))
                .child(
                    label(t, format!("{} / 16,384 B", g.draft.len()))
                        .key("bytes")
                        .color(
                            if g.draft.len() > slew_core::generation::MAX_EXPRESSION_BYTES {
                                t.danger
                            } else {
                                t.text_secondary
                            },
                        ),
                ),
        )
        .child(
            input(s, t, I::Expression, &g.draft, "expression", inner)
                .unavailable(t, !p.generation_field(I::Expression)),
        );
    if let Some(e) = &g.error {
        editor = editor.child(error(t, e));
    }
    editor = editor
        .child(hint(t, tr("Operators   ~   &   ^   |   ( )   0   1")))
        .child(
            line()
                .flex_wrap()
                .child(label(t, tr("Simplify form")))
                .child(action_row(
                    t,
                    [
                        radio(
                            s,
                            t,
                            "SOP",
                            "sop",
                            G::Form(Simplify::SumOfProducts),
                            g.form == Simplify::SumOfProducts,
                        ),
                        radio(
                            s,
                            t,
                            "POS",
                            "pos",
                            G::Form(Simplify::ProductOfSums),
                            g.form == Simplify::ProductOfSums,
                        ),
                        op(s, t, "Simplify", "simplify", G::Simplify, false),
                    ],
                )),
        );
    if g.analysis.inputs().len() > MAX_TABLE_INPUTS {
        editor = editor.child(hint(
            t,
            tr("Truth tables and Simplify support at most 12 inputs."),
        ));
    }
    let mut actions = vec![];
    if !g.analysis.is_expression_mode() {
        actions.push(op(
            s,
            t,
            "Convert to expressions",
            "toExpressions",
            G::Mode(true),
            false,
        ));
    }
    actions.push(op(s, t, "Revert", "revert", G::Revert, false));
    actions.push(op(s, t, "Apply", "apply", G::Apply, true));
    editor = editor.child(action_row(t, actions).key("expressionActions"));
    if narrow {
        stack().key("expressionLayout").child(list).child(editor)
    } else {
        row()
            .key("expressionLayout")
            .gap(12.)
            .child(list)
            .child(editor)
    }
}

fn options(s: &State, t: Theme, width: f32) -> El {
    let p = &s.panels;
    let g = &p.generator;
    let w = &p.workspace;
    let mut dest = stack().child(label(t, tr("Destination"))).child(
        action_row(
            t,
            [
                radio(
                    s,
                    t,
                    "Create new circuit",
                    "create",
                    G::Replace(false),
                    !g.replace_target,
                ),
                radio(
                    s,
                    t,
                    "Replace analyzed circuit",
                    "replace",
                    G::Replace(true),
                    g.replace_target,
                ),
            ],
        )
        .justify_start()
        .role("radiogroup"),
    );
    if !g.replace_target {
        dest = dest.child(label(t, tr("Circuit name"))).child(
            input(
                s,
                t,
                I::Name,
                &g.name,
                "generatedName",
                (width - 60.).min(440.),
            )
            .unavailable(t, !p.generation_field(I::Name)),
        );
        if let Some(reason) = w.name_error {
            dest = dest.child(label(t, tr(reason)).key("nameError").wrap().color(t.danger));
        }
    }
    if let Some(target) = &g.target {
        dest = dest.child(
            label(
                t,
                tf!("Analyzed circuit · {} (#{})", target.name(), target.id()),
            )
            .wrap()
            .key("analyzedTarget"),
        );
    }
    if let Some(reason) = w.replace_error() {
        dest = dest.child(hint(t, tr(reason)).key("replaceReason"));
    } else if let Some(Ok(info)) = w.impact {
        dest = dest.child(impact(t, info));
    }
    let gates=stack().child(label(t,tr("Gate basis")))
        .child(action_row(t,[
            radio(s,t,"Standard gates","standard",G::Nand(false),!g.nand_only),
            radio(s,t,"NAND only","nand",G::Nand(true),g.nand_only),
        ]).justify_start().role("radiogroup"))
        .child(labeled_checkbox(t,g.two_input_only,tr("Two-input gates only"),"two",|s|{
            s.act(Action::Panel(E::Generation(G::Two)),[0.;2])
        }).unavailable(t,p.disabled_reason(G::Two).is_some()))
        .child(hint(t,tr("Generation uses supplied expressions and minimizes other columns as SOP. Multi-input gates are allowed by default.")));
    scroll("buildPane")
        .child(dialog::card(t, "destinationCard", dest))
        .child(dialog::card(t, "basisCard", gates))
}
