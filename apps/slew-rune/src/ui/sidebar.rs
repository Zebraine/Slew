#![forbid(unsafe_code)]
use super::*;
use slew_app::workspace::{LayoutTab, catalogue};
use slew_editor::{editor::Tool, plugins, workspace::library::groups};
pub(super) fn project(s: &State, t: Theme) -> El {
    let tab = s.m.layout.tab;
    let nav = &s.shell.nav;
    nav.begin();
    let mut p = col()
        .key("project")
        .w(205.)
        .h_full()
        .padding(9.)
        .gap(3.)
        .fill(t.card)
        .scroll(ScrollSpec::default());
    let mut tabs = row().gap(2.).min_h(28.);
    for (key, name, id) in [
        ("circuits", "Project", LayoutTab::Circuits),
        ("components", "Components", LayoutTab::Components),
    ] {
        tabs = tabs.child(
            button(t, tr(name), tab == id && !s.shell.issues)
                .key(key)
                .on_press(move |s: &mut State| {
                    s.shell.issues = false;
                    s.act(Action::Tab(id), [0.; 2])
                }),
        )
    }
    p = p.child(tabs.key("tabs"));
    let issues = &s.m.editor.simulation.view.issues;
    p = p.child(
        item(
            t,
            Item::new(
                format!("{}   {}", tr("Issues"), issues.len()),
                Action::Issues,
            )
            .selected(s.shell.issues),
            None,
            [0.; 2],
        )
        .key("diagnostics"),
    );
    if s.shell.issues {
        if issues.is_empty() {
            p = p.child(label(t, tr("No issues")).key("noIssues"))
        }
        for (i, v) in issues.iter().enumerate() {
            p = p.child(
                item(
                    t,
                    Item::new(
                        settings::middle(&v.message, 22),
                        Action::Issue(v.targets.clone()),
                    ),
                    None,
                    [0.; 2],
                )
                .help(v.message.clone())
                .key(format!("issue{i}")),
            )
        }
        return p;
    }
    let q = nav.query(tab).to_lowercase();
    p = p.child(
        row()
            .key(if tab == LayoutTab::Components {
                "componentFilter"
            } else {
                "projectFilter"
            })
            .min_h(28.)
            .gap(3.)
            .child(
                panels::field(
                    s,
                    t,
                    Edit::Catalogue,
                    nav.query(tab),
                    "catalogueSearch",
                    141.,
                )
                .help(tr("Search")),
            )
            .child(item(t, Item::new("×", Action::Clear), None, [0.; 2]).key("clearSearch")),
    );
    let entry = |name: &str, id: String, a: Action, on: bool| {
        let i = nav.add(a.clone());
        button(t, &settings::middle(name, 23), on || nav.focused == Some(i))
            .key(id)
            .help(name.to_owned())
            .on_press(move |s: &mut State| {
                s.act(a.clone(), [0.; 2]);
                s.shell.nav.focused = Some(i);
            })
    };
    let group = |key: &str, title: &str, n: usize| {
        let id = if q.is_empty() {
            key.to_owned()
        } else {
            format!("search/{key}")
        };
        let open = !q.is_empty() ^ nav.toggled.contains(&id);
        (
            entry(
                &format!("{}  {title}   {n}", if open { "▾" } else { "▸" }),
                format!("group{key}"),
                Action::Group(id),
                false,
            ),
            open,
        )
    };
    if tab == LayoutTab::Components {
        for g in groups() {
            let tools = g
                .tools
                .iter()
                .copied()
                .filter(|k| catalogue::builtin(*k, g.key, &q))
                .collect::<Vec<_>>();
            if tools.is_empty() {
                continue;
            }
            let (header, open) = group(g.key, tr(g.key), tools.len());
            p = p.child(header);
            if open {
                for k in tools {
                    let tool = Tool::Place(k);
                    p = p.child(entry(
                        tr(k.name()),
                        format!("kind{}", k.name()),
                        Action::Tool(tool),
                        tool == s.m.editor.tool,
                    ))
                }
            }
        }
        for (i, lib) in s.m.libraries.iter().enumerate() {
            let name = |v| plugins::text(Some(&lib.presentation), v);
            let m = &lib.manifest;
            let tools = m
                .tools
                .iter()
                .enumerate()
                .filter(|(_, tool)| {
                    [name(&tool.name), &tool.id, name(&m.name), &m.id]
                        .iter()
                        .any(|n| catalogue::matches(n, &q))
                })
                .collect::<Vec<_>>();
            if tools.is_empty() {
                continue;
            }
            let (header, open) = group(&m.id, name(&m.name), tools.len());
            p = p.child(header);
            if open {
                for (j, v) in tools {
                    p = p.child(entry(
                        name(&v.name),
                        format!("plugin-{}-{}", m.id, v.id),
                        Action::Plugin(i, j),
                        false,
                    ))
                }
            }
        }
        return p;
    }
    for c in &s.m.project().circuits {
        if !s.m.groups.iter().any(|g| g.circuits.contains(&c.id)) && catalogue::matches(&c.name, &q)
        {
            p = p.child(entry(
                &c.name,
                format!("circuit{}", c.id),
                Action::Open(c.id, false),
                s.m.active_circuit() == c.id,
            ))
        }
    }
    for g in &s.m.groups {
        let Some(first) = g.circuits.first() else {
            continue;
        };
        let children = g
            .circuits
            .iter()
            .filter_map(|id| s.m.project().circuit(*id))
            .filter(|c| catalogue::matches(&c.name, &q) || catalogue::matches(&g.name, &q))
            .collect::<Vec<_>>();
        if children.is_empty() {
            continue;
        }
        let (header, open) = group(&format!("lib/{first}"), &g.name, children.len());
        p = p.child(header);
        if open {
            for c in children {
                p = p.child(entry(
                    &c.name,
                    format!("circuit{}", c.id),
                    Action::Open(c.id, false),
                    s.m.active_circuit() == c.id,
                ))
            }
        }
    }
    p.child(section(t, tr("View")).key("modeHeading"))
        .child(
            item(
                t,
                Item::new(tr("Circuit layout"), Action::Mode(false)).selected(!s.art()),
                None,
                [0.; 2],
            )
            .key("layout"),
        )
        .child(
            item(
                t,
                Item::new(tr("Appearance"), Action::Mode(true)).selected(s.art()),
                None,
                [0.; 2],
            )
            .key("appearance"),
        )
}
pub(super) fn extra(s: &State, t: Theme, n: usize, r: Row) -> El {
    use slew_editor::shortcuts::Command::*;
    match r {
        Row::Mapping(n) => section(t, &format!("{}   {n}", tr("Mapping"))),
        Row::Coordinates => section(t, tr("Coordinates")),
        Row::Paint(stroke) => section(t, tr(if stroke { "Stroke" } else { "Fill" })),
        Row::Ports => col()
            .child(label(t, tr("Search ports")))
            .child(panels::field(
                s,
                t,
                Edit::Ports,
                &s.shell.ports,
                "ports",
                220.,
            )),
        Row::Order => [
            ("↑", AppearanceRaise),
            ("↓", AppearanceLower),
            ("⇈", AppearanceFront),
            ("⇊", AppearanceBack),
        ]
        .into_iter()
        .fold(row().gap(5.).min_h(28.), |r, (title, cmd)| {
            r.child(item(t, Item::new(title, Action::Command(cmd)), None, [0.; 2]).key(cmd.id()))
        }),
        Row::Bits(bits) => bits
            .chunks(6)
            .enumerate()
            .fold(col().gap(2.), |c, (i, chunk)| {
                c.child(chunk.iter().enumerate().fold(
                    row().key(format!("bits{i}")).gap(1.).min_h(28.),
                    |r, (j, (v, a))| {
                        r.child(
                            item(t, Item::new(v, a.clone()), None, [0.; 2])
                                .key(format!("bit{}", i * 6 + j)),
                        )
                    },
                ))
            }),
        Row::Argument(_, _, title, v) => col().child(label(t, title)).child(panels::field(
            s,
            t,
            Edit::Argument(n),
            &v,
            &format!("argument{n}"),
            215.,
        )),
        Row::Input(id, bits, v) => col()
            .child(label(t, tr("Input (hex)")))
            .child(panels::field(
                s,
                t,
                Edit::Input(id, bits),
                &v,
                &format!("input{id}"),
                170.,
            )),
        Row::Hold(id) => {
            row()
                .min_h(29.)
                .child(button(t, tr("Hold to press"), false).key("hold").on_drag(
                    move |s: &mut State, d, _| {
                        if d.cancelled() || matches!(d.phase, Phase::Up) {
                            s.m.editor.simulation.release_momentary()
                        } else if matches!(d.phase, Phase::Down) {
                            s.m.editor.simulation.press_button(id)
                        }
                        s.sync(slew_app::Trigger::Workspace)
                    },
                ))
        }
        _ => unreachable!(),
    }
}
