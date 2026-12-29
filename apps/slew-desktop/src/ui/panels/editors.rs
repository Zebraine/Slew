#![forbid(unsafe_code)]
use super::*;
use slew_app::dialogs::{
    generation::{self, Op as G},
    memory::Op as M,
    pla::{self, Op as L},
};
use slew_editor::{
    generation::Tab,
    memory::{Edit as Write, MemoryEditor},
};

pub(super) fn memory(s: &State, t: Theme) -> DialogSpec {
    let render = |body, actions| page("memory", SizeClass::Wide, "Memory editor", body, actions);
    let h = &s.panels.hex;
    let Some(target) = s.m.editor.memory_import_target() else {
        return render(Body::Scroll(label(t, tr("Memory unavailable"))), None);
    };
    let part = target.component();
    let data = if part.kind == slew_core::Kind::Ram {
        s.m.editor.simulation.view.memories.get(&part.id)
    } else {
        Some(&part.memory.contents)
    };
    let cap = part.memory_capacity();
    let page = s.m.memory.page();
    let mut c = stack().child(
        line()
            .flex_wrap()
            .key("controls")
            .child(label(
                t,
                slew_editor::tf!("{}    {} × {} bits", tr(part.kind.name()), cap, part.bits),
            ))
            .child(event(
                s,
                t,
                "‹",
                "previous",
                E::Memory(M::Page(page.saturating_sub(1))),
            ))
            .child(label(
                t,
                format!("{} / {}", page + 1, MemoryEditor::pages(cap)),
            ))
            .child(event(s, t, "›", "next", E::Memory(M::Page(page + 1))))
            .child(event(
                s,
                t,
                tr("Import"),
                "import",
                E::File(FileAction::ImportMemory),
            ))
            .child(
                event(
                    s,
                    t,
                    tr("Export"),
                    "exportMemory",
                    E::File(FileAction::ExportMemory),
                )
                .unavailable(t, data.is_none()),
            ),
    );
    let digits = part.bits.div_ceil(4) as usize;
    let addresses = s.m.memory.addresses(cap).collect::<Vec<_>>();
    let mut table = col()
        .gap(3.)
        .key("hexTable")
        .min_h(0.)
        .grow(1.)
        .scroll(ScrollSpec::default());
    for chunk in addresses.chunks(4) {
        let mut r = line()
            .key(format!("address{}", chunk[0]))
            .child(label(t, format!("{:08X}", chunk[0])).w(90.));
        for &a in chunk {
            let v = data.map_or_else(|| "—".into(), |d| format!("{:0digits$X}", d.get(a)));
            r = r.child(
                action(
                    t,
                    &format!("+{}      {v}", a % 4),
                    &format!("word{a}"),
                    Action::Panel(E::Memory(M::Select(a))),
                    s.m.memory.address == a,
                )
                .tab_index(if s.m.memory.address == a { 0 } else { -1 })
                .w(125.)
                .border(1., t.control_border),
            )
        }
        table = table.child(r)
    }
    c = c.child(table);
    if h.confirm.is_some() {
        let mut actions = footer(
            vec![panel_command("Cancel", "keep", E::Close)],
            panel_command("Clear", "confirm", E::Memory(M::Write(Write::Clear))),
        );
        actions.leading = Some(label(t, tr("Clear all memory?")).key("confirmation").wrap());
        return render(Body::Panes(c.key("memory").inert()), Some(actions));
    }
    let mut fields = line().flex_wrap().key("memoryFields");
    for (i, id, name, v) in [
        (I::Address, "address", "Address", &h.address),
        (I::Last, "through", "Through", &h.through),
        (I::Word, "word", "Word", &h.word),
    ] {
        fields = fields
            .child(label(t, tr(name)).key(format!("{id}Label")))
            .child(input(s, t, i, v, id, 105.))
    }
    c = c.child(fields);
    if let Err(e) = h.validate(part) {
        c = c.child(label(t, e).key("invalidRange"))
    } else if h.failed {
        c = c.child(label(t, tr("Write failed")).key("writeError"))
    }
    let actions = footer(
        vec![
            panel_command("Clear", "clear", E::Memory(M::Clear)),
            panel_command("Fill", "fill", E::Memory(M::Write(Write::Range))),
        ],
        panel_command("Write", "write", E::Memory(M::Write(Write::Word))),
    );
    render(Body::Panes(c.key("memory")), Some(actions))
}
fn arrows(s: &State, t: Theme, plane: usize) -> El {
    line()
        .key(format!("scroll{plane}"))
        .child(event(
            s,
            t,
            "‹",
            &format!("left{plane}"),
            E::Shift(plane, false),
        ))
        .child(event(
            s,
            t,
            "›",
            &format!("right{plane}"),
            E::Shift(plane, true),
        ))
}
fn plane_capacity(width: f32, cell: f32) -> usize {
    // Leave the row label and both sets of columns aligned, including gaps.
    ((width - 50.) / (2. * (cell + 6.))).floor().max(1.) as usize
}
pub(super) fn pla(s: &State, t: Theme, width: f32) -> DialogSpec {
    let p = s.panels.pla.draft();
    let (a, n, b) = p.dimensions();
    let grid = &s.panels.grid;
    let issues = pla::issues(p);
    let mut c = stack().child(
        line()
            .flex_wrap()
            .key("controls")
            .child(label(t, format!("{}  {a}", tr("Inputs"))))
            .child(arrows(s, t, 0))
            .child(label(t, format!("{}  {b}", tr("Outputs"))))
            .child(arrows(s, t, 1))
            .child(event(
                s,
                t,
                &format!("{}   {}", tr("Issues"), issues.len()),
                "issues",
                E::Pla(L::Next),
            )),
    );
    let capacity = plane_capacity(width, 39.);
    let cols = grid.window(0, 0..a as usize, capacity).chain(grid.window(
        1,
        a as usize..(a + b) as usize,
        capacity,
    ));
    let mut header = line().key("columns").child(label(t, tr("Term")).w(50.));
    for j in cols.clone() {
        header = header.child(
            label(
                t,
                if j < a as usize {
                    format!("I{j}")
                } else {
                    format!("O{}", j - a as usize)
                },
            )
            .w(39.)
            .key(format!("column{j}")),
        )
    }
    let table = virtual_list(
        t,
        "matrix",
        "row",
        n as usize,
        Some(grid.row),
        None,
        move |s, r| {
            let grid = &s.panels.grid;
            let p = s.panels.pla.draft();
            let mut row = line()
                .key(format!("row{r}"))
                .child(label(t, format!("{r:02}")).w(50.));
            for j in cols.clone() {
                let v = if j < a as usize {
                    match p.input(r as u8, j as u8) {
                        slew_core::PlaInput::Direct => "1",
                        slew_core::PlaInput::Inverted => "0",
                        slew_core::PlaInput::Disconnected => "–",
                    }
                } else if p.output(r as u8, j as u8 - a) {
                    "1"
                } else {
                    "0"
                };
                row = row.child(
                    action(
                        t,
                        v,
                        &format!("cell{r}-{j}"),
                        Action::Panel(E::Pla(L::Cycle(r, j, false))),
                        (r, j) == (grid.row, grid.col),
                    )
                    .tab_index(if (r, j) == (grid.row, grid.col) {
                        0
                    } else {
                        -1
                    })
                    .w(39.)
                    .border(
                        1.,
                        if j == a as usize {
                            t.indicator
                        } else {
                            t.separator
                        },
                    ),
                )
            }
            row
        },
    );
    c = c.child(header).child(table);
    let actions = if s.panels.discard {
        c = c.inert();
        let mut actions = footer(
            vec![panel_command("Cancel", "keep", E::Close)],
            panel_command("Discard", "discard", E::Pla(L::Discard)),
        );
        actions.leading = Some(label(t, tr("Discard changes?")).key("confirmation").wrap());
        actions
    } else {
        if s.panels.pla_failed {
            c = c.child(label(t, tr("Apply failed")).key("applyError"))
        }
        c = c.child(label(t, tr("1   0   −    ·    Space    ·    ← ↑ ↓ →")).key("hint"));
        footer(
            vec![
                panel_command("Clear", "clear", E::Pla(L::Clear)),
                panel_command("Undo clear", "undo", E::Pla(L::Undo)),
            ],
            panel_command("Apply", "apply", E::Pla(L::Apply)),
        )
    };
    page(
        "pla",
        SizeClass::Wide,
        "PLA editor",
        Body::Panes(c.key("pla")),
        Some(actions),
    )
}
pub(super) fn generator(s: &State, t: Theme, width: f32) -> DialogSpec {
    let render = |body, actions| {
        page(
            "generator",
            SizeClass::Wide,
            "Combinational analysis",
            body,
            actions,
        )
    };
    let g = &s.panels.generator;
    let a = &g.analysis;
    let err = |e: &slew_core::generation::Error| {
        label(t, format!("{}  {}", tr(e.message), e.detail)).wrap()
    };
    if let Some(e) = s.panels.analysis.error() {
        return render(Body::Scroll(err(e)), None);
    }
    if s.panels.analysis.open() {
        return render(
            Body::Scroll(label(t, tr("Analyzing…"))),
            Some(footer(vec![], command("Stop", "stop", Action::Close))),
        );
    }
    let op = move |name: &str, key: &str, z: G, on: bool| {
        action(t, tr(name), key, Action::Panel(E::Generation(z)), on)
    };
    let mut tabs = line().flex_wrap().key("tabs");
    for (tab, key, name) in [
        (Tab::Inputs, "inputs", "Inputs"),
        (Tab::Outputs, "outputs", "Outputs"),
        (Tab::Table, "table", "Truth table"),
        (Tab::Expression, "expressions", "Expression"),
    ] {
        tabs = tabs.child(op(name, key, G::Tab(tab), g.tab == tab))
    }
    let mut c = stack().child(tabs);
    match g.tab {
        Tab::Inputs | Tab::Outputs => {
            let input_var = g.tab == Tab::Inputs;
            let f = if input_var { &g.inputs } else { &g.outputs };
            let mut vars = col()
                .key(if input_var { "inputVars" } else { "outputVars" })
                .gap(2.)
                .min_h(0.)
                .grow(1.)
                .scroll(ScrollSpec::default());
            for (i, name) in generation::names(g, input_var).iter().enumerate() {
                vars = vars.child(action(
                    t,
                    name,
                    &format!("var{i}"),
                    Action::Panel(E::Generation(G::Variable(i))),
                    f.selected == Some(i),
                ))
            }
            c = c.child(vars).child(
                line()
                    .flex_wrap()
                    .key("variableActions")
                    .child(input(
                        s,
                        t,
                        I::Variable(input_var),
                        &f.name,
                        "variable",
                        180.,
                    ))
                    .child(op("Add", "add", G::Add, false))
                    .child(op("Rename", "rename", G::Rename, false))
                    .child(op("Remove", "remove", G::Remove, false))
                    .child(op("↑", "moveUp", G::Move(true), false))
                    .child(op("↓", "moveDown", G::Move(false), false)),
            )
        }
        Tab::Table if a.is_expression_mode() => {
            c = c.child(
                action_row(
                    t,
                    [op(
                        "Convert to truth table",
                        "convert",
                        G::Mode(false),
                        false,
                    )],
                )
                .key("tableMode"),
            )
        }
        Tab::Table => {
            let grid = &s.panels.grid;
            let n = a.inputs().len();
            let capacity = plane_capacity(width, 51.);
            let ins = grid.window(0, 0..n, capacity);
            let outs = grid.window(1, n..n + a.outputs().len(), capacity);
            let mut header = line().key("columns").child(label(t, "#").w(50.));
            for i in ins.clone() {
                header = header.child(
                    label(t, settings::middle(&a.inputs()[i], 6))
                        .w(51.)
                        .key(format!("input{i}")),
                )
            }
            for j in outs.clone() {
                header = header.child(
                    label(t, settings::middle(a.outputs()[j - n].name(), 6))
                        .key(format!("output{j}"))
                        .w(51.)
                        .color(t.indicator),
                )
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
                        .child(label(t, r.to_string()).w(50.));
                    for i in ins.clone() {
                        row = row.child(
                            label(
                                t,
                                if a.input_value(r, i) == Some(true) {
                                    "1"
                                } else {
                                    "0"
                                },
                            )
                            .w(51.)
                            .key(format!("input{i}")),
                        )
                    }
                    for j in outs.clone() {
                        let v = a.outputs()[j - n].values()[r];
                        row = row.child(
                            op(
                                v.text(),
                                &format!("value{r}-{j}"),
                                G::Cell(j - n, r),
                                grid.row == r && grid.col == j,
                            )
                            .tab_index(if grid.row == r && grid.col == j {
                                0
                            } else {
                                -1
                            })
                            .w(51.)
                            .border(1., t.control_border),
                        )
                    }
                    row
                },
            );
            c = c
                .child(
                    line()
                        .flex_wrap()
                        .key("truthControls")
                        .child(label(t, format!("{}  {n}", tr("Inputs"))))
                        .child(arrows(s, t, 0))
                        .child(label(
                            t,
                            format!("{}  {}", tr("Outputs"), a.outputs().len()),
                        ))
                        .child(arrows(s, t, 1)),
                )
                .child(header)
                .child(table)
        }
        Tab::Expression => {
            let mut outputs = line().key("outputList").flex_wrap();
            for (i, out) in a.outputs().iter().enumerate() {
                outputs = outputs.child(action(
                    t,
                    out.name(),
                    &format!("output{i}"),
                    Action::Panel(E::Generation(G::Output(i))),
                    i == g.output,
                ))
            }
            c = c
                .child(outputs)
                .child(input(s, t, I::Expression, &g.draft, "expression", 570.))
                .child(
                    line()
                        .flex_wrap()
                        .key("expressionActions")
                        .child(op("Apply", "apply", G::Apply, false))
                        .child(op("Revert", "revert", G::Revert, false))
                        .child(op("Simplify", "simplify", G::Simplify, false))
                        .child(op(
                            "SOP",
                            "sop",
                            G::Form(slew_core::generation::Form::SumOfProducts),
                            false,
                        ))
                        .child(op(
                            "POS",
                            "pos",
                            G::Form(slew_core::generation::Form::ProductOfSums),
                            false,
                        )),
                );
        }
    }
    if let Some(e) = &g.error {
        c = c.child(err(e).key("generatorError"))
    }
    let option = |name: &str, key: &str, op: G, on: bool| {
        labeled_checkbox(t, on, tr(name), key, move |s| {
            s.act(Action::Panel(E::Generation(op)), [0.; 2])
        })
    };
    let mut build = line()
        .flex_wrap()
        .key("buildControls")
        .child(input(s, t, I::Name, &g.name, "generatedName", 180.))
        .child(option("NAND", "nand", G::Nand, g.nand_only))
        .child(option("Two inputs", "two", G::Two, g.two_input_only));
    if g.target.is_some() {
        build = build.child(option("Replace", "replace", G::Replace, g.replace_target))
    }
    let primary = if g.computing {
        panel_command("Stop", "stop", E::Generation(G::Cancel))
    } else {
        let mut generate = panel_command("Generate", "build", E::Generation(G::Build));
        generate.enabled = !g.pending() && !a.outputs().is_empty();
        generate
    };
    c = c.child(build);
    let body = match g.tab {
        Tab::Expression => Body::Scroll(c),
        _ => Body::Panes(c.key("generator")),
    };
    render(body, Some(footer(vec![], primary)))
}
