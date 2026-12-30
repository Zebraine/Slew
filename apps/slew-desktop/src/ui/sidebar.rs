#![forbid(unsafe_code)]
use super::*;
use slew_app::workspace::LayoutTab;
use slew_editor::{BaseVisibility, FileAction, editor::Tool, plugins, tf};
const HANDLE: f32 = 6.;

pub(super) fn workspace(s: &State, t: Theme, width: f32, height: f32) -> El {
    let layout = slew_app::workspace::layout::bounded(s.m.layout);
    let metrics = s.m.settings.density.metrics();
    let canonical = slew_editor::Density::Comfortable.metrics().sidebar;
    let right = width;
    let limit = width * 0.46;
    let width = (canonical.project(layout.sidebar_width, metrics.sidebar) * t.scale).min(limit);
    let usable = (height - HANDLE).max(1.);
    let top = (usable * layout.split)
        .round()
        .max(96.)
        .min((usable - 80.).max(1.));
    let split = |across: bool| {
        let handle = if across {
            el().key("columnSplitter")
                .w(HANDLE)
                .h_full()
                .cursor(Cursor::ResizeColumn)
        } else {
            el().key("rowSplitter")
                .h(HANDLE)
                .w_full()
                .cursor(Cursor::ResizeRow)
        };
        // Rune captures the pointer for the gesture. Deltas are in window
        // points even as the handle itself moves underneath the pointer.
        handle
            .hit()
            .fill(t.separator)
            .hover_fill(t.focus)
            .on_drag(move |s: &mut State, d, tx| {
                if d.phase == Phase::Down {
                    d.data = if across {
                        layout.sidebar_width
                    } else {
                        layout.split
                    };
                    return;
                }
                tx.instant();
                let mut start = s.m.layout;
                if across {
                    start.sidebar_width = d.data
                } else {
                    start.split = d.data
                }
                s.shell.layout = Some(if d.cancelled() {
                    start
                } else if d.phase == Phase::Up && d.clicks == 2 && d.dx.abs().max(d.dy.abs()) < 4. {
                    let defaults = slew_app::workspace::WorkspaceLayout::default();
                    if across {
                        start.sidebar_width = defaults.sidebar_width;
                    } else {
                        start.split = defaults.split;
                    }
                    start
                } else {
                    // Pulling a clamped sidebar inward must move the visible handle
                    // immediately, even when a wider saved width is in effect.
                    if across && d.dx < 0. {
                        start.sidebar_width = start
                            .sidebar_width
                            .min(metrics.sidebar.project(limit / t.scale, canonical));
                    }
                    slew_app::workspace::layout::resize(
                        start,
                        across,
                        slew_editor::Vec2F::new(d.dx / t.scale, d.dy),
                        usable,
                        metrics,
                    )
                });
                s.sync(slew_app::Trigger::Workspace);
            })
    };
    let nav = &s.shell.nav;
    let v = &s.m.editor.simulation.view;
    let project_key = (
        s.m.version,
        s.m.editor.base_visibility,
        s.generation,
        width.to_bits(),
        top.to_bits(),
        s.shell.issues,
        nav.focused,
        nav.query(layout.tab),
        &nav.toggled,
        v.issues.len(),
        s.shell.issues.then_some(s.revision),
    );
    // Wires as well as components can report live values. Invalidate the
    // whole selected form on every delivery, including plugin action state.
    let live = !s.m.editor.session.selection.is_empty();
    let inspector_key = (
        s.m.version,
        s.generation,
        live.then_some(s.revision),
        &s.shell.ports,
        &s.shell.collapsed,
        &s.shell.number_preview,
    );
    let workspace = row()
        .grow(1.)
        .min_h(0.)
        .child(
            col()
                .key("sidebar")
                .w(width)
                .h_full()
                .child(if s.placement.is_some() {
                    project(s, t, width).h(top)
                } else {
                    s.fields.memo("project", s.edit, project_key, || {
                        project(s, t, width).h(top)
                    })
                })
                .child(split(false))
                .child(
                    s.fields
                        .memo("inspector", s.edit, inspector_key, || inspector(s, t)),
                ),
        )
        .child(split(true))
        .child(if let Some(b) = s.m.library_banner() {
            let title = tf!("Referenced from {} (read-only)", b.library_name);
            let banner = row()
                .key("libraryBanner")
                .min_h(t.row + 12.)
                .px(10.)
                .gap(t.gap)
                .center_y()
                .fill(t.card)
                .child(
                    label(t, &title)
                        .key("origin")
                        .help(&title)
                        .min_w(0.)
                        .grow(1.)
                        .shrink()
                        .truncate()
                        .color(t.accent_text),
                )
                .child(
                    item(
                        t,
                        Item::new(tr("Detach to Local"), Action::Detach(b.circuit_id)),
                        None,
                        [0.; 2],
                    )
                    .key("detachLocal"),
                )
                .child(
                    item(
                        t,
                        Item::new(
                            tr("Open Source"),
                            Action::File(FileAction::OpenLibrarySource),
                        ),
                        None,
                        [0.; 2],
                    )
                    .key("openSource")
                    .help(tr(if b.source_available {
                        "Open Source"
                    } else {
                        "Source offline"
                    })),
                );
            col()
                .key("libraryCanvas")
                .grow(1.)
                .min_w(0.)
                .h_full()
                .child(banner)
                .child(canvas(s).min_h(0.).shrink())
        } else {
            canvas(s)
        });
    if let Some(overlay) = &s.performance {
        workspace.child(overlay.card(s, t, right, right - width - HANDLE, height))
    } else {
        workspace
    }
}

fn project(s: &State, t: Theme, width: f32) -> El {
    let tab = s.m.layout.tab;
    let nav = &s.shell.nav;
    nav.begin();
    let mut pane = col()
        .key("project")
        .w_full()
        .padding(t.gap * 1.5)
        .gap(t.gap)
        .fill(t.card);
    let mut tabs = row().gap(2.).min_h(t.row + 1.).center_y();
    for (key, name, id) in [
        ("circuits", "Project", LayoutTab::Circuits),
        ("components", "Components", LayoutTab::Components),
    ] {
        tabs = tabs.child(
            button(t, tr(name), tab == id && !s.shell.issues)
                .key(key)
                .px(5.)
                .grow(1.)
                .on_key(|s: &mut State, e, tx| {
                    let (next, key) = match e.key {
                        rune::Key::Left => (LayoutTab::Circuits, "circuits"),
                        rune::Key::Right => (LayoutTab::Components, "components"),
                        _ => return false,
                    };
                    s.shell.issues = false;
                    s.act(Action::Tab(next), [0.; 2]);
                    tx.focus(key, true);
                    true
                })
                .on_press(move |s: &mut State| {
                    s.shell.issues = false;
                    s.act(Action::Tab(id), [0.; 2])
                }),
        )
    }
    let issues = &s.m.editor.simulation.view.issues;
    let count = issues.len();
    let name = if width >= 266. {
        format!("{} {count}", tr("Issues"))
    } else {
        format!("! {count}")
    };
    tabs = tabs.child(
        button(t, &name, s.shell.issues)
            .px(5.)
            .key("diagnostics")
            .help(tr("Issues"))
            .on_press(|s: &mut State| s.shell.issues = !s.shell.issues),
    );
    pane = pane.child(tabs.key("tabs"));
    let mut p = col()
        .grow(1.)
        .min_h(0.)
        .shrink()
        .gap(3.)
        .scroll(ScrollSpec::default());
    if s.shell.issues {
        if issues.is_empty() {
            p = p.child(label(t, tr("No issues")).key("noIssues"))
        }
        for (i, v) in issues.iter().enumerate() {
            p = p.child(issue_button(
                t,
                v.message.clone(),
                Action::Issue(v.targets.clone()),
                format!("issue{i}"),
            ));
        }
        return pane.child(p.key("issueList"));
    }
    let q = nav.query(tab).to_lowercase();
    pane = pane.child(
        row()
            .key(if tab == LayoutTab::Components {
                "componentFilter"
            } else {
                "projectFilter"
            })
            .min_h(t.row + 1.)
            .gap(3.)
            .child(
                panels::field(
                    s,
                    t,
                    Edit::Catalogue,
                    nav.query(tab),
                    "catalogueSearch",
                    width - 44.,
                )
                .help(tr("Search")),
            )
            .child(item(t, Item::new("×", Action::Clear), None, [0.; 2]).key("clearSearch")),
    );
    const INSET: f32 = 7.;
    const CHEVRON: f32 = 10.;
    const GAP: f32 = 6.;
    let entry = |name: &str, id: String, a: Action, on: bool, disclosure: Option<El>| {
        let i = nav.add(a.clone());
        let symbol = match a {
            Action::Tool(Tool::Place(k)) => Some(Symbol::Builtin(k)),
            Action::Plugin(l, j) => Some(Symbol::Plugin(l, j)),
            Action::Open(id, _) => Some(Symbol::Circuit(id)),
            _ => None,
        };
        let selected = on || nav.focused == Some(i);
        let mut b =
            Hint::Text(name.to_owned()).attach(flat_control(t, name, false).gap(GAP).px(INSET), id);
        if selected {
            b = b.fill(t.selected).hover_fill(t.selected)
        }
        if let Some(disclosure) = disclosure {
            b = b.child(disclosure);
        }
        if let Some(symbol) = symbol {
            let height = if matches!(symbol, Symbol::Circuit(_)) {
                44.
            } else {
                b = b.pl(INSET + CHEVRON + GAP + 14.);
                29.
            };
            b = crate::placement::source(
                s,
                b.h(height).min_h(height).child(symbol.view(s, false)),
                symbol,
            );
        }
        b.child(
            label(t, name)
                .key("entryTitle")
                .grow(1.)
                .min_w(0.)
                .shrink()
                .truncate()
                .color(if selected { t.accent_text } else { t.text }),
        )
        .on_press(move |s: &mut State, tx: &mut rune::Tx| {
            if !matches!(a, Action::Open(..))
                || tx.press_clicks() == 0
                || (tx.press_clicks() == 2 && s.shell.nav.focused == Some(i))
            {
                s.act(a.clone(), [0.; 2]);
            }
            s.shell.nav.focused = Some(i);
        })
    };
    let group = |key: &str, title: &str, n: usize, icon: Option<Symbol>| {
        let id = if q.is_empty() {
            key.to_owned()
        } else {
            format!("search/{key}")
        };
        let open = !q.is_empty() ^ nav.toggled.contains(&id);
        let mut disclosure = row().key("disclosure").center_y().gap(GAP).child(
            label(t, if open { "▾" } else { "▸" })
                .key("chevron")
                .w(CHEVRON),
        );
        if let Some(icon) = icon {
            disclosure = disclosure.child(icon.view(s, false));
        }
        (
            entry(
                &format!("{title}   {n}"),
                format!("group{key}"),
                Action::Group(id),
                false,
                Some(disclosure),
            )
            .expanded(open),
            open,
        )
    };
    let view = s.m.explorer(tab, &q);
    if !view.builtins.is_empty() {
        p = p.child(section(t, tr("Built-in")).key("builtinHeading"));
    }
    for (key, tools) in view.builtins {
        let (header, open) = group(key, tr(key), tools.len(), Some(Symbol::Builtin(tools[0])));
        p = p.child(header);
        if open {
            for k in tools {
                let tool = Tool::Place(k);
                let button = entry(
                    tr(k.name()),
                    format!("kind{}", k.name()),
                    Action::Tool(tool),
                    tool == s.m.editor.tool,
                    None,
                );
                p = p.child(if BaseVisibility::is_base(k) {
                    let visible = s.m.editor.base_visibility.shows(k);
                    let name = tf!("Show {} on canvas", tr(k.name()));
                    let toggle = checkbox(t, visible, &name).on_press(move |s: &mut State| {
                        s.act(Action::ToggleBaseVisibility(k), [0.; 2])
                    });
                    row()
                        .key(format!("baseRow{}", k.name()))
                        .center_y()
                        .gap(t.gap)
                        .pr(INSET)
                        .min_h(29.)
                        .child(button.min_w(0.).grow(1.).shrink())
                        .child(Hint::Text(name).attach(toggle, format!("show{}", k.name())))
                } else {
                    button
                });
            }
        }
    }
    let circuit = |c: &slew_core::CircuitDefinition| {
        let mut b = entry(
            &c.name,
            format!("circuit{}", c.id),
            Action::Open(c.id, false),
            s.m.active_circuit() == c.id,
            None,
        );
        if c.visibility == slew_core::CircuitVisibility::Private {
            b = b.child(
                label(t, tr("Private"))
                    .key("private")
                    .color(t.text_secondary),
            );
        }
        b
    };
    let shelf_heading = |key: &str, title: &str, show_add: bool| {
        let mut heading = row().key(key).gap(t.gap).center_y().child(
            section(t, tr(title))
                .key("title")
                .grow(1.)
                .min_w(0.)
                .truncate(),
        );
        if show_add {
            heading = heading.child(
                item(
                    t,
                    Item::new("+", Action::File(FileAction::ManageLibraries)),
                    None,
                    [0.; 2],
                )
                .key("manageShelf")
                .help(tr("Manage Libraries…")),
            );
        }
        heading
    };
    if !view.local.is_empty() || !view.snapshots.is_empty() {
        p = p.child(section(t, tr("Project Circuits")).key("projectHeading"));
        for c in view.local {
            p = p.child(circuit(c));
        }
    }
    for (libraries, groups) in [(false, view.snapshots), (true, view.libraries)] {
        let show_heading =
            libraries && ((tab == LayoutTab::Circuits && q.is_empty()) || !groups.is_empty());
        if show_heading {
            p = p.child(shelf_heading(
                "librariesHeading",
                "Libraries",
                tab == LayoutTab::Circuits,
            ));
        }
        for g in groups {
            let (header, open) = group(&g.key, g.name, g.circuits.len(), None);
            p = p.child(header);
            if open {
                for c in g.circuits {
                    p = p.child(circuit(c));
                }
            }
        }
    }
    if (tab == LayoutTab::Components && q.is_empty()) || !view.plugins.is_empty() {
        p = p.child(shelf_heading(
            "pluginsHeading",
            "Plugins",
            tab == LayoutTab::Components,
        ));
    }
    for (i, tools) in view.plugins {
        let lib = &s.m.libraries[i];
        let name = |v| plugins::text(Some(&lib.presentation), v);
        let m = &lib.manifest;
        let (header, open) = group(
            &m.id,
            name(&m.name),
            tools.len(),
            Some(Symbol::Plugin(i, 0)),
        );
        p = p.child(header);
        if open {
            for j in tools {
                let v = &m.tools[j];
                p = p.child(entry(
                    name(&v.name),
                    format!("plugin-{}-{}", m.id, v.id),
                    Action::Plugin(i, j),
                    false,
                    None,
                ));
            }
        }
    }
    if tab == LayoutTab::Components {
        return pane.child(p.key("componentList"));
    }
    pane.child(
        p.key("circuitList")
            .child(section(t, tr("View")).key("modeHeading"))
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
            ),
    )
}
pub(super) fn extra(s: &State, t: Theme, r: Row) -> El {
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
        .fold(row().gap(5.).min_h(t.row + 1.), |r, (title, cmd)| {
            r.child(
                item(t, Item::new(title, Action::Command(cmd)), None, [0.; 2])
                    .help(tr(cmd.label()))
                    .key(cmd.id())
                    .grow(1.),
            )
        }),
        Row::Bits(bits) => {
            let mut strip = col().gap(3.).child(
                row()
                    .key("significance")
                    .justify_between()
                    .child(label(t, tr("MSB")).key("msb").color(t.text_secondary))
                    .child(label(t, tr("LSB")).key("lsb").color(t.text_secondary)),
            );
            for (i, chunk) in bits.chunks(8).enumerate() {
                let mut line = row().key(format!("bits{i}")).gap(2.).min_h(t.row);
                for j in 0..8 {
                    if j == 4 {
                        line = line.child(el().key("nibble").w(6.));
                    }
                    let cell = if let Some((v, a)) = chunk.get(j) {
                        item(t, Item::new(v, a.clone()).selected(v == "1"), None, [0.; 2])
                            .px(0.)
                            .key(format!("bit{}", i * 8 + j))
                    } else {
                        el().key(format!("empty{j}"))
                    };
                    line = line.child(cell.w(0.).grow(1.));
                }
                strip = strip.child(line);
            }
            strip
        }
        Row::Argument(id, key, title, v) => {
            // Identify the action independently of optional status and error rows.
            let index = Form::target(&s.m)
                .and_then(|c| c.plugin.as_ref())
                .and_then(|p| p.tool.actions.iter().position(|a| a.id == key))
                .expect("plugin action in inspector");
            col().child(label(t, title)).child(panels::field(
                s,
                t,
                Edit::Argument(id, index),
                &v,
                &format!("argument-{id}-{index}"),
                215.,
            ))
        }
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

pub(super) fn facing(t: Theme, slot: usize, selected: usize, allow_center: bool) -> El {
    let side = (24. * t.scale).round();
    let cell = |index, name: &str, glyph: &str| {
        let on = selected == index;
        flat_control(t, tr(name), on)
            .key(format!("facing{slot}-{}", name.to_ascii_lowercase()))
            .help(tr(name))
            .role("radio")
            .checked(on)
            .px(0.)
            .size(side, side)
            .min_h(side)
            .child(
                label(t, glyph)
                    .key("arrow")
                    .color(if on { t.knob } else { t.text }),
            )
            .on_press(move |s: &mut State| {
                s.act(Action::Property(slot, Value::Index(index)), [0.; 2])
            })
    };
    let center = if allow_center {
        cell(4, "Center", "•")
    } else {
        el().key("spacer").size(side, side)
    };
    col()
        .center()
        .gap(2.)
        .child(cell(3, "North", "↑"))
        .child(
            row()
                .key("middle")
                .gap(2.)
                .child(cell(2, "West", "←"))
                .child(center)
                .child(cell(0, "East", "→")),
        )
        .child(cell(1, "South", "↓"))
}

pub(super) fn choice(t: Theme, slot: usize, names: Vec<String>, selected: usize) -> El {
    let title = names.get(selected).map_or("", String::as_str);
    let caption = format!("{}  ▾", settings::middle(title, 16));
    let enabled = !names.is_empty();
    let items = names
        .into_iter()
        .enumerate()
        .map(|(index, name)| {
            Item::new(name, Action::Property(slot, Value::Index(index))).selected(index == selected)
        })
        .collect();
    item(
        t,
        Item::new(caption, Action::Menu(menus::Trigger::Property(slot), items)).enabled(enabled),
        None,
        [0.; 2],
    )
    .key(format!("choice{slot}"))
}

pub(super) fn number(
    s: &State,
    t: Theme,
    target: &str,
    slot: usize,
    mut n: slew_app::inspector::Number,
) -> El {
    if let Some((owner, index, value)) = &s.shell.number_preview
        && *index == slot
        && owner == target
    {
        n.value = *value;
    }
    let input = edit_field(s, t, slot, Edit::Number(slot, n), n.format());
    let input = if let Some(unit) = n.unit {
        row().center_y().gap(3.).child(input).child(label(t, unit))
    } else {
        input
    };
    if n.min >= n.max || (!n.hex && n.max.saturating_sub(n.min) > 255) {
        return input;
    }
    let fraction = (n.value as f64 - n.min as f64) / (n.max as f64 - n.min as f64);
    let owner = target.to_owned();
    // Preview in the field only. A cancelled gesture or a change of target
    // cannot modify the circuit, the simulator or the undo stack.
    col().gap(1.).child(input).child(
        slider(t, fraction as f32, move |s, f, phase, cancel| {
            if cancel || slew_app::inspector::target_id(&s.m) != owner {
                s.shell.number_preview = None;
                return;
            }
            let value = n.at(f).clamp(n.min, n.max);
            if phase == Phase::Up {
                s.shell.number_preview = None;
                s.act(Action::Property(slot, Value::Number(value)), [0.; 2]);
            } else {
                s.shell.number_preview = Some((owner.clone(), slot, value));
            }
        })
        .key(format!("slider{slot}")),
    )
}
