use super::*;
use slew_app::dialogs::libraries::{
    Busy, Manager, Op, Page, Removal, RepositoryRow, RepositoryStatus, RowToken, StoreImpact,
    WINDOW, origin_label,
};
use slew_editor::{
    libraries::{LibraryPin, LibraryUpdatePreview},
    tf,
};

fn control(s: &State, t: Theme, caption: &str, key: &str, op: Op) -> El {
    event(s, t, tr(caption), key, E::Respond(R::Library(op)))
}

fn search(s: &State, t: Theme, m: &Manager, width: f32) -> (f32, El) {
    let width = width.min(300. * t.scale);
    let side = t.row.max(28.);
    // Register the clear action before the text stop so Tab from the
    // field enters the tabs, even while a query is present.
    let clear = (!m.query().is_empty()).then(|| {
        control(s, t, "×", "clearLibrarySearch", Op::ClearSearch)
            .label(tr("Clear search"))
            .help(tr("Clear search"))
            .px(0.)
            .size(side, side)
    });
    let mut tools = row()
        .key("librarySearchTools")
        .center_y()
        .gap(6.)
        .child(input(
            s,
            t,
            I::LibraryQuery,
            m.query(),
            "librarySearch",
            (width - side - 6.).max(0.),
        ));
    if let Some(clear) = clear {
        tools = tools.child(clear);
    }
    (width, tools)
}

fn badge(t: Theme, key: &str, caption: &str) -> El {
    row()
        .key(key)
        .fill(t.hover)
        .radius(6.)
        .px(8.)
        .py(4.)
        .child(label(t, tr(caption)).color(t.accent_text))
}

fn repository_bar(s: &State, t: Theme, m: &Manager, width: f32) -> El {
    let mut chips = line()
        .key("repositorySources")
        .scroll_x()
        .scroll_x_wheel(true);
    for (i, reference) in m.repositories.iter().enumerate() {
        let mut chip = event(
            s,
            t,
            &slew_app::dialogs::settings::middle(reference, 36),
            &format!("repositorySource{i}"),
            E::Respond(R::Library(Op::ChooseRepository(i))),
        )
        .help(reference.clone());
        if m.reference() == reference {
            chip = chip.fill(t.selected);
        }
        chips = chips.child(chip);
    }
    let (caption, key, op) = if m.busy == Some(Busy::Remote) {
        ("Cancel", "cancelRepository", Op::CancelRemote)
    } else {
        ("Fetch", "fetch", Op::Fetch)
    };
    let button_width = rune::text::measure(tr(caption), &[], t.font(type_::LABEL), None)
        .0
        .ceil()
        + 4. * t.gap;
    let field = input(
        s,
        t,
        I::RepositoryRef,
        m.reference(),
        "repositoryRef",
        (width - button_width - 12.).max(0.),
    )
    .unavailable(t, m.busy.is_some());
    stack().key("repositoryBar").child(chips).child(
        line()
            .key("source")
            .child(field)
            .child(el().grow(1.))
            .child(action_row(t, [control(s, t, caption, key, op)]).key("actions")),
    )
}

fn repository_item(s: &State, t: Theme, r: &RepositoryRow) -> El {
    let size = match r.size {
        n if n >= 1024 * 1024 => format!("{:.2} MiB", n as f64 / (1024. * 1024.)),
        n if n >= 1024 => format!("{:.1} KiB", n as f64 / 1024.),
        n => format!("{n} B"),
    };
    let mut card = stack()
        .child(
            line()
                .key("title")
                .flex_wrap()
                .child(
                    label(t, &r.name)
                        .key("name")
                        .grow(1.)
                        .min_w(0.)
                        .max_w_full()
                        .shrink()
                        .wrap(),
                )
                .child(badge(t, "status", r.status.label())),
        )
        .child(
            label(
                t,
                format!("{} · {} · {} · {size}", r.id, r.version, r.filename),
            )
            .key("identity")
            .color(t.text_secondary)
            .wrap(),
        );
    if let RepositoryStatus::Incompatible(reason) = &r.status {
        card = card.child(label(t, reason).key("reason").color(t.danger).wrap());
    } else if r.status.installable() {
        card = card.child(
            action_row(
                t,
                [control(
                    s,
                    t,
                    "Download & Install",
                    "download",
                    Op::Download(r.token),
                )],
            )
            .key("actions"),
        );
    }
    dialog::card(t, &r.token.widget_key(), card)
}

fn item(s: &State, t: Theme, m: &Manager, i: usize) -> El {
    let (token, kind, name, origin, path, status, error, circuits, actions) = match &m.page {
        Page::Repositories(rows) => return repository_item(s, t, &rows[i]),
        Page::Project(rows) => {
            let r = &rows[i];
            let name = if r.name == r.id {
                format!("{} · {}", r.name, r.version)
            } else {
                format!("{} · {} {}", r.name, r.id, r.version)
            };
            (
                r.token,
                r.kind,
                name,
                r.origin(),
                &r.path,
                r.status.label(),
                &r.error,
                &r.circuits,
                r.actions().collect::<Vec<_>>(),
            )
        }
        Page::Browse(rows) => {
            let r = &rows[i];
            let status = if r.error.is_none() {
                "Available"
            } else {
                "Invalid library"
            };
            (
                r.token,
                r.kind,
                r.title.clone(),
                r.authority.origin,
                &r.path,
                status,
                if r.error.is_some() {
                    &r.error
                } else {
                    &r.store_error
                },
                &r.circuits,
                r.actions().collect::<Vec<_>>(),
            )
        }
        Page::Preview { .. } | Page::Removal { .. } | Page::Deletion { .. } => unreachable!(),
    };
    let mut card = stack().child(
        line()
            .key("title")
            .flex_wrap()
            .child(
                label(t, tr(kind.label()))
                    .key("kind")
                    .color(t.text_secondary),
            )
            .child(
                label(t, name)
                    .key("name")
                    .grow(1.)
                    .min_w(0.)
                    .max_w_full()
                    .shrink()
                    .wrap(),
            )
            .child(badge(t, "origin", origin_label(origin)))
            .child(badge(t, "status", status)),
    );
    if !path.as_os_str().is_empty() {
        card = card.child(
            label(t, path.to_string_lossy())
                .key("path")
                .color(t.text_secondary)
                .wrap(),
        );
    }
    if !circuits.is_empty() {
        card = card.child(
            label(t, tf!("Public circuits · {}", circuits.join(", ")))
                .key("exports")
                .wrap(),
        );
    }
    if let Some(error) = error {
        card = card.child(label(t, error).key("error").color(t.danger).wrap());
    }
    if !actions.is_empty() {
        card = card.child(
            action_row(
                t,
                actions.into_iter().map(|op| {
                    let (caption, key) = match op {
                        Op::Preview(_) => ("Preview & Update", "preview"),
                        Op::Relink(_) => ("Relink…", "relink"),
                        Op::Remove(_) => ("Remove from Project…", "removeLibrary"),
                        Op::Detach(_) => ("Detach", "detach"),
                        Op::Add(_) => ("Add to Project", "add"),
                        Op::Delete(_) => ("Delete from Store…", "deleteFromStore"),
                        _ => unreachable!(),
                    };
                    control(s, t, caption, key, op)
                }),
            )
            .key("actions"),
        );
    }
    dialog::card(t, &token.widget_key(), card)
}

fn tabs(s: &State, t: Theme, m: &Manager) -> El {
    let project = matches!(m.page, Page::Project(_));
    let mut tabs = line().flex_wrap().key("tabs");
    for (key, name, op, on) in [
        (
            "projectLibraries",
            "Project Libraries",
            Op::Project,
            project,
        ),
        (
            "browse",
            "Browse libraries",
            Op::Browse,
            matches!(m.page, Page::Browse(_)),
        ),
        (
            "repositories",
            "Repositories",
            Op::Repositories,
            matches!(m.page, Page::Repositories(_)),
        ),
    ] {
        let mut tab = control(s, t, name, key, op);
        if on {
            tab = tab.fill(t.selected);
        }
        tabs = tabs.child(tab);
    }
    if matches!(m.page, Page::Repositories(_)) {
        return tabs;
    }
    let tool = if project {
        control(s, t, "Check Updates", "checkUpdates", Op::Check)
    } else {
        control(s, t, "Install Library File…", "install", Op::Install)
    };
    tabs.child(el().grow(1.)).child(tool)
}

fn feedback(t: Theme, m: &Manager) -> El {
    let mut notes = stack().key("libraryFeedback");
    if let Some(notice) = &m.notice {
        notes = notes.child(label(t, notice).key("notice").wrap().color(t.accent_text));
    }
    if matches!(m.page, Page::Repositories(_))
        && let Some(error) = &m.repository_error
    {
        notes = notes.child(
            label(t, error)
                .key("repositoryError")
                .wrap()
                .color(t.danger),
        );
    }
    if let Some(error) = &m.scan_error {
        notes = notes.child(
            label(t, tf!("Library scan failed. {}", error))
                .key("scanError")
                .wrap()
                .color(t.danger),
        );
    }
    notes.max_h(80.).scroll(ScrollSpec::default())
}

pub(super) fn manager(s: &State, t: Theme, m: &Manager, viewport: [f32; 2]) -> DialogSpec {
    if let Page::Deletion { token, impact, .. } = &m.page {
        return deletion(t, m, *token, impact);
    }
    if let Page::Removal { token, impact, .. } = &m.page {
        return removal(s, t, m, *token, impact);
    }
    if let Page::Preview { name, diff, .. } = &m.page {
        let mut actions = footer(
            vec![],
            response("Apply Update", "applyUpdate", R::Library(Op::Apply)),
        );
        actions.leading = Some(control(s, t, "Back", "back", Op::Project));
        let mut body = stack();
        if m.notice.is_some() {
            body = body.child(feedback(t, m));
        }
        if m.busy.is_some() {
            body = body.child(label(t, tr("Preparing library…")).key("busy"));
        }
        return page(
            "libraryPreview",
            SizeClass::Libraries,
            "Preview & Update",
            Body::Scroll(body.child(preview_changes(s, t, name, diff))),
            Some(actions),
        );
    }
    let list = m.list_key().unwrap();
    let width = SizeClass::Libraries.layout(t, viewport).inner_width;
    let tools = search(s, t, m, width);
    let mut panes = stack().key("libraries").child(tabs(s, t, m));
    let repositories = matches!(m.page, Page::Repositories(_));
    if repositories {
        panes = panes.child(repository_bar(s, t, m, width));
    }
    let info = match m.busy {
        Some(Busy::Remote) => tr(m.progress_label()).into(),
        Some(Busy::Scanning) => tr("Scanning libraries…").into(),
        Some(Busy::Installing) => tr("Installing library…").into(),
        Some(Busy::Preparing | Busy::Inspecting) => tr("Preparing library…").into(),
        Some(Busy::Deleting) => tr("Deleting file…").into(),
        None => tf!("{} of {} libraries", m.match_count(), m.total()),
    };
    let mut status = line()
        .key("libraryStatus")
        .flex_wrap()
        .child(label(t, info).key("matchCount").color(t.text_secondary));
    if m.match_count() > WINDOW {
        status = status.child(
            label(
                t,
                tf!(
                    "{}–{} of {}",
                    m.first() + 1,
                    m.first() + m.visible().len(),
                    m.match_count()
                ),
            )
            .key("range"),
        );
        if m.first() > 0 {
            status = status.child(control(s, t, "Previous page", "previousPage", Op::Previous));
        }
        if m.first() + WINDOW < m.match_count() {
            status = status.child(control(s, t, "Next page", "nextPage", Op::Next));
        }
    }
    if !m.query().is_empty() && (m.notice.is_some() || m.match_count() == 0) {
        status = status.child(el().grow(1.)).child(control(
            s,
            t,
            "Clear search",
            "clearMatches",
            Op::ClearMatches,
        ));
    }
    panes = panes.child(status);
    if m.notice.is_some()
        || m.scan_error.is_some()
        || (repositories && m.repository_error.is_some())
    {
        panes = panes.child(feedback(t, m));
    }
    let mut body = stack()
        .key(list)
        .grow(1.)
        .min_h(0.)
        .scroll(ScrollSpec::default())
        .on_scroll_offset_state(move |s: &mut State, pos, tx| {
            if let Some(H::Libraries(m)) = &mut s.panels.host
                && m.list_key() == Some(list)
                && s.shell.library_scroll.is_none()
                && m.busy.is_none()
            {
                m.scrolled(pos.offset[1]);
            }
            tx.live_only();
        });
    if m.busy.is_none() && m.match_count() == 0 && (m.scan_error.is_none() || m.total() > 0) {
        let message = if m.total() > 0 {
            "No matching libraries."
        } else if repositories {
            "Choose a repository or enter a reference, then fetch its manifest."
        } else if matches!(m.page, Page::Project(_)) {
            "This project has no libraries."
        } else {
            "No libraries found. Add a directory in Settings or install a library file."
        };
        body = body.child(label(t, tr(message)).key("empty").wrap());
    }
    for &i in m.visible() {
        body = body.child(item(s, t, m, i));
    }
    let mut spec = page(
        "libraries",
        SizeClass::Libraries,
        "Manage Libraries…",
        Body::Panes(panes.child(body)),
        None,
    );
    spec.header_tools = Some(tools);
    spec
}

fn deletion(t: Theme, m: &Manager, token: RowToken, impact: &StoreImpact) -> DialogSpec {
    let mut body = stack().key("storeDeletion");
    if let Some(row) = m.deletion_row() {
        body = body
            .child(label(t, format!("{} · {}", tr(row.kind.label()), row.title))
                .wrap().key("identity").color(t.accent_text))
            .child(label(t, row.path.to_string_lossy()).wrap().key("path"))
            .child(label(t, tr("This permanently deletes the file. Project Undo cannot restore it. Other projects and open sessions may also use it."))
                .wrap().color(t.danger).key("permanent"));
        match impact {
            StoreImpact::Blocked(reason) => {
                body = body
                    .child(label(t, tr("This project needs the Wasm file. Remove or relink the dependency before deleting it."))
                        .wrap().color(t.danger).key("blocked"))
                    .child(label(t, reason).wrap().key("references"));
            }
            StoreImpact::Circuit => {
                body = body.child(label(t, tr("Embedded snapshots stay usable. Updates, Open Source and bundle export with locked sources may fail until you relink. Slew may find another matching file in the search paths."))
                    .wrap().key("offlineWarning"));
            }
            StoreImpact::Unreferenced => {}
        }
    } else {
        body = body.child(
            label(
                t,
                tr("The library file changed. Review it again before deleting."),
            )
            .wrap()
            .key("changed"),
        );
    }
    if m.notice.is_some() {
        body = body.child(feedback(t, m));
    }
    if m.busy.is_some() {
        body = body.child(label(t, tr("Deleting file…")).key("busy"));
    }
    page(
        "libraryDeletion",
        SizeClass::Libraries,
        "Delete from Store…",
        Body::Scroll(body),
        Some(footer(
            vec![cancel()],
            response(
                "Delete File",
                "confirmDelete",
                R::Library(Op::ConfirmDelete(token)),
            ),
        )),
    )
}

fn removal(s: &State, t: Theme, m: &Manager, token: RowToken, impact: &Removal) -> DialogSpec {
    let mut body = stack().key("removal");
    if m.notice.is_some() {
        body = body.child(feedback(t, m));
    }
    let blocked = !impact.removable();
    let mut secondary = vec![if blocked {
        response("Back", "cancel", R::Cancel)
    } else {
        cancel()
    }];
    let (name, detail, explanation, dictionary) = match impact {
        Removal::Circuit(c) => {
            if blocked {
                secondary.push(response(
                    "Detach to Local",
                    "detachLocal",
                    R::Library(Op::Detach(token)),
                ));
            }
            (
                &c.name,
                tf!(
                    "Circuit library · {} · Public exports {} · Helpers {}",
                    c.id,
                    c.exports,
                    c.helpers
                ),
                if blocked {
                    "Removing these snapshots would break existing connections. Detach to Local makes the entire library editable and keeps all instances and wires. Helpers may become visible. You can undo the detach."
                } else {
                    "This removes all embedded snapshots of this library from this project. Files on disk stay unchanged. Use Undo to restore the snapshots."
                },
                None,
            )
        }
        Removal::Plugin(p) => {
            if m.enabled(Op::Relink(token)) {
                secondary.push(response(
                    "Relink…",
                    "relinkPlugin",
                    R::Library(Op::Relink(token)),
                ));
            }
            let dictionary =
                s.m.libraries
                    .iter()
                    .find(|l| l.manifest.id == p.id && l.manifest.version == p.version)
                    .map(|l| &l.presentation);
            (
                &p.name,
                tf!("Wasm plugin · {} · Version {}", p.id, p.version),
                if blocked {
                    "Remove the listed instances before removing this plugin. Detaching a circuit keeps its plugin instances."
                } else {
                    "This removes only the plugin registration from this project. The module file stays unchanged. Use Undo to restore the registration."
                },
                dictionary,
            )
        }
    };
    body = body
        .child(label(t, name).wrap().key("name").color(t.accent_text))
        .child(label(t, detail).key("identity").wrap())
        .child(label(t, tr(explanation)).key("effect").wrap());
    if matches!(impact, Removal::Plugin(p) if !p.explicit) {
        body = body.child(
            label(
                t,
                tr("This dependency comes from instances and has no saved registration."),
            )
            .key("inferred")
            .wrap(),
        );
    }
    if blocked {
        body = body.child(
            label(
                t,
                tf!(
                    "Removal blocked · Instances in use {}",
                    impact.usage().instances
                ),
            )
            .key("blocked")
            .color(t.danger)
            .wrap(),
        );
        for parent in &impact.usage().parents {
            let count = parent.targets.values().map(Vec::len).sum::<usize>();
            let mut card = stack().child(
                label(
                    t,
                    tf!("{} · #{} · Instances {}", parent.name, parent.parent, count),
                )
                .key("parent")
                .wrap(),
            );
            for (i, (target, ids)) in parent.targets.iter().enumerate() {
                let name = slew_editor::plugins::text(dictionary, target);
                let ids = ids
                    .iter()
                    .map(|id| format!("#{id}"))
                    .collect::<Vec<_>>()
                    .join(", ");
                card = card.child(
                    label(t, format!("{name} · {ids}"))
                        .key(format!("target{i}"))
                        .wrap(),
                );
            }
            body = body.child(dialog::card(t, &format!("parent{}", parent.parent), card));
        }
    }
    let actions = footer(
        secondary,
        response(
            "Remove from Project",
            "confirmRemove",
            R::Library(Op::ConfirmRemove(token)),
        ),
    );
    page(
        "libraryRemoval",
        SizeClass::Libraries,
        "Remove from Project",
        Body::Scroll(body),
        Some(actions),
    )
}

fn point(p: Option<slew_core::Point>) -> String {
    p.map_or_else(|| "—".into(), |p| format!("({}, {})", p.x, p.y))
}
fn pin(p: &LibraryPin) -> String {
    format!(
        "{} · {} · {} · {} · {}",
        p.label,
        p.source_pin_agent_id,
        tr(if p.output { "Output" } else { "Input" }),
        tf!("{} bits", p.bits),
        point(Some(p.offset))
    )
}
fn preview_changes(s: &State, t: Theme, name: &str, diff: &LibraryUpdatePreview) -> El {
    let state = |compatible| {
        tr(if compatible {
            "Interface compatible"
        } else {
            "Breaking changes"
        })
    };
    let mut body = stack()
        .key("review")
        .child(section(t, name).key("library"))
        .child(
            label(t, state(diff.interface_compatible))
                .key("compatibility")
                .color(t.accent_text),
        );
    if !diff.interface_compatible {
        body = body.child(
            label(
                t,
                tr("Review the affected contacts before applying. Existing wires stay in place."),
            )
            .key("warning")
            .wrap(),
        );
    }
    let circuit_name = |id| s.m.project().circuit(id).map_or("—", |c| c.name.as_str());
    for c in &diff.circuits {
        let mut card = stack()
            .key(format!("diff{}", c.circuit))
            .padding(10.)
            .radius(7.)
            .border(1., t.card_border)
            .child(
                label(
                    t,
                    format!(
                        "{} · {}",
                        circuit_name(c.circuit),
                        state(c.interface_compatible)
                    ),
                )
                .key("circuit")
                .wrap(),
            );
        if c.removed_upstream {
            card = card.child(
                label(
                    t,
                    tr(if c.retained_as_local {
                        "Removed upstream · retained locally"
                    } else {
                        "Removed upstream"
                    }),
                )
                .key("removed"),
            );
        }
        for (key, title, pins) in [
            ("added", "Added pins", &c.added_pins),
            ("removedPins", "Removed pins", &c.removed_pins),
        ] {
            if pins.is_empty() {
                continue;
            }
            card = card.child(section(t, tr(title)).key(key));
            for (i, p) in pins.iter().enumerate() {
                card = card.child(label(t, pin(p)).key(format!("{key}{i}")).wrap());
            }
        }
        if !c.changed_pins.is_empty() {
            card = card.child(section(t, tr("Changed pins")).key("changes"));
            for (i, p) in c.changed_pins.iter().enumerate() {
                card = card.child(
                    label(t, format!("{} → {}", pin(&p.old), pin(&p.new)))
                        .key(format!("change{i}"))
                        .wrap(),
                );
            }
        }
        if !c.parent_contacts.is_empty() {
            card = card.child(section(t, tr("Parent instances and contacts")).key("contacts"));
            for (i, p) in c.parent_contacts.iter().enumerate() {
                let mut info = format!(
                    "{} · #{} · {} · {} · {} → {}",
                    circuit_name(p.parent_circuit),
                    p.instance,
                    p.label,
                    p.source_pin_agent_id,
                    point(p.old_world),
                    point(p.new_world)
                );
                for (on, key) in [
                    (p.disconnects, "Disconnects"),
                    (p.width_mismatch, "Width mismatch"),
                ] {
                    if on {
                        info.push_str(" · ");
                        info.push_str(tr(key));
                    }
                }
                card = card.child(label(t, info).key(format!("contact{i}")).wrap());
            }
        }
        body = body.child(card);
    }
    body
}
