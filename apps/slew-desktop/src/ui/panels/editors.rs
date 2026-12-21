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

pub(super) fn memory(s: &State, t: Theme) -> El {
    let h = &s.panels.hex;
    let Some(target) = s.m.editor.memory_import_target() else {
        return label(t, tr("Memory unavailable"));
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
    let mut table = col().gap(3.).key("hexTable");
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
                .w(125.)
                .border(1., t.control_border),
            )
        }
        table = table.child(r)
    }
    c = c.child(table);
    if h.confirm.is_some() {
        return c.child(
            line()
                .key("confirmation")
                .child(label(t, tr("Clear all memory?")))
                .child(event(s, t, tr("Cancel"), "keep", E::Memory(M::Cancel)))
                .child(event(
                    s,
                    t,
                    tr("Clear"),
                    "confirm",
                    E::Memory(M::Write(Write::Clear)),
                )),
        );
    }
    let mut fields = line().key("memoryFields");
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
    c.child(
        line()
            .key("actions")
            .child(event(
                s,
                t,
                tr("Write"),
                "write",
                E::Memory(M::Write(Write::Word)),
            ))
            .child(event(
                s,
                t,
                tr("Fill"),
                "fill",
                E::Memory(M::Write(Write::Range)),
            ))
            .child(event(s, t, tr("Clear"), "clear", E::Memory(M::Clear))),
    )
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
pub(super) fn pla(s: &State, t: Theme, width: f32) -> El {
    let p = s.panels.pla.draft();
    let (a, n, b) = p.dimensions();
    let grid = &s.panels.grid;
    let issues = pla::issues(p);
    let mut c = stack().child(
        line()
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
        304.,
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
    if s.panels.discard {
        return c.child(
            line()
                .key("confirmation")
                .child(label(t, tr("Discard changes?")))
                .child(event(s, t, tr("Cancel"), "keep", E::Close))
                .child(event(s, t, tr("Discard"), "discard", E::Pla(L::Discard))),
        );
    }
    if s.panels.pla_failed {
        c = c.child(label(t, tr("Apply failed")).key("applyError"))
    }
    c.child(
        line()
            .key("actions")
            .child(event(s, t, tr("Clear"), "clear", E::Pla(L::Clear)))
            .child(event(s, t, tr("Undo clear"), "undo", E::Pla(L::Undo)))
            .child(event(s, t, tr("Apply"), "apply", E::Pla(L::Apply)))
            .child(label(t, tr("1   0   −    ·    Space    ·    ← ↑ ↓ →"))),
    )
}
pub(super) fn generator(s: &State, t: Theme, width: f32) -> El {
    let g = &s.panels.generator;
    let a = &g.analysis;
    let err = |e: &slew_core::generation::Error| {
        label(t, format!("{}  {}", tr(e.message), e.detail)).wrap()
    };
    if let Some(e) = s.panels.analysis.error() {
        return err(e);
    }
    if s.panels.analysis.open() {
        return label(t, tr("Analyzing…"));
    }
    let op = move |name: &str, key: &str, z: G, on: bool| {
        action(t, tr(name), key, Action::Panel(E::Generation(z)), on)
    };
    let mut tabs = line().key("tabs");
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
                .min_h(145.)
                .h(206.)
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
            c = c.child(op(
                "Convert to truth table",
                "convert",
                G::Mode(false),
                false,
            ))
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
                256.,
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
            let mut outputs = line().key("outputList");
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
        .key("buildControls")
        .child(input(s, t, I::Name, &g.name, "generatedName", 180.))
        .child(option("NAND", "nand", G::Nand, g.nand_only))
        .child(option("Two inputs", "two", G::Two, g.two_input_only));
    if g.target.is_some() {
        build = build.child(option("Replace", "replace", G::Replace, g.replace_target))
    }
    c.child(build.child(if g.computing {
        op("Cancel", "stop", G::Cancel, false)
    } else {
        op("Build", "build", G::Build, true)
    }))
}
