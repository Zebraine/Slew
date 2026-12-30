#![forbid(unsafe_code)]
use super::*;
use slew_app::dialogs::{
    memory::Op as M,
    pla::{self, Op as L},
};
use slew_editor::memory::{Edit as Write, MemoryEditor};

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
