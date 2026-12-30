use super::*;
use slew_app::dialogs::libraries::{
    Busy, Guard, Kind, Manager, Op, Page, Repository, RepositoryRow, RepositoryStatus, RowToken,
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
    let caption = "Fetch";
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
    line()
        .key("repositoryBar")
        .child(field)
        .child(el().key("spacer").grow(1.))
        .child(action_row(t, [control(s, t, caption, "fetch", Op::Fetch)]).key("actions"))
}

fn repository_card(s: &State, t: Theme, m: &Manager, i: usize) -> El {
    let repo = &m.repositories[i];
    let (arrow, action) = if repo.expanded {
        ("▾", tf!("Collapse {}", repo.reference))
    } else {
        ("▸", tf!("Expand {}", repo.reference))
    };
    let toggle = event(
        s,
        t,
        arrow,
        &format!("toggleRepository{i}"),
        E::Respond(R::Library(Op::ToggleRepository(i))),
    )
    .label(action.clone())
    .help(action);
    let mut header = line().key("header").child(toggle).child(
        label(t, &repo.reference)
            .key("reference")
            .grow(1.)
            .min_w(0.)
            .shrink()
            .wrap(),
    );
    if repo.busy {
        header = header.child(control(
            s,
            t,
            "Cancel",
            "cancelRepository",
            Op::CancelRemote,
        ));
    } else if repo.expanded {
        header = header.child(control(
            s,
            t,
            "Refresh",
            &format!("refreshRepository{i}"),
            Op::RefreshRepository(i),
        ));
    }
    let mut card = stack().child(header);
    if repo.busy {
        card = card.child(
            label(t, tr("Fetching manifest…"))
                .key("progress")
                .color(t.text_secondary),
        );
    } else if repo.expanded {
        if let Some(error) = &repo.error {
            card = card.child(
                label(t, error)
                    .key("repositoryError")
                    .color(t.danger)
                    .wrap(),
            );
        } else {
            let mut rows = m.visible_plugins(i).peekable();
            if rows.peek().is_none() && !repo.rows.is_empty() {
                card = card.child(
                    label(t, tr("No matching plugins on this page."))
                        .key("empty")
                        .color(t.text_secondary)
                        .wrap(),
                );
            }
            for row in rows {
                card = card.child(repository_item(s, t, m, row));
            }
        }
    }
    dialog::card(t, &Repository::widget_key(i), card)
}

fn repository_item(s: &State, t: Theme, m: &Manager, r: &RepositoryRow) -> El {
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
    } else {
        let mut actions = vec![];
        if r.status.installable() {
            actions.push(control(
                s,
                t,
                "Download & Install",
                "download",
                Op::Download(r.token),
            ));
        }
        actions.push(control(
            s,
            t,
            "Stage for Project",
            "stageProject",
            Op::Stage(r.token),
        ));
        card = pending(s, t, m, r.token, card, &mut actions);
        card = card.child(action_row(t, actions).key("actions"));
    }
    dialog::card(t, &r.token.widget_key(), card)
}

fn pending(
    s: &State,
    t: Theme,
    m: &Manager,
    token: RowToken,
    mut card: El,
    actions: &mut Vec<El>,
) -> El {
    if let Some(change) = m.pending_row(token) {
        let mut info = line()
            .key("pending")
            .flex_wrap()
            .child(badge(t, "change", change.label));
        if change.download {
            info = info.child(badge(t, "downloadPending", "Pending download"));
        }
        if let Some(path) = change.path {
            info = info.child(
                label(t, format!("→ {}", path.display()))
                    .key("target")
                    .min_w(0.)
                    .shrink()
                    .wrap(),
            );
        }
        card = card.child(info);
        actions.push(control(s, t, "Undo change", "undoChange", Op::Undo(token)));
    }
    card
}

fn item(s: &State, t: Theme, m: &Manager, i: usize) -> El {
    let (token, kind, name, origin, path, status, error, circuits, actions) = match &m.page {
        Page::Repositories => unreachable!(),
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
        Page::Preview { .. } => unreachable!(),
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
    let mut buttons = actions
        .into_iter()
        .map(|op| {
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
        })
        .collect::<Vec<_>>();
    card = pending(s, t, m, token, card, &mut buttons);
    if !buttons.is_empty() {
        card = card.child(action_row(t, buttons).key("actions"));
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
            matches!(m.page, Page::Repositories),
        ),
    ] {
        let mut tab = control(s, t, name, key, op);
        if on {
            tab = tab.fill(t.selected);
        }
        tabs = tabs.child(tab);
    }
    if matches!(m.page, Page::Repositories) {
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
    if let Some(error) = &m.error {
        notes = notes.child(label(t, error).key("libraryError").wrap().color(t.danger));
    }
    if let Some(notice) = &m.notice {
        notes = notes.child(label(t, notice).key("notice").wrap().color(t.accent_text));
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
    if let Some(guard) = &m.guard {
        return confirmation(t, guard);
    }
    if let Page::Preview { name, diff, .. } = &m.page {
        let mut actions = footer(
            vec![],
            response("Stage update", "applyUpdate", R::Library(Op::Apply)),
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
    let repositories = matches!(m.page, Page::Repositories);
    if repositories {
        panes = panes.child(repository_bar(s, t, m, width));
    }
    let info = match m.busy {
        Some(Busy::Remote) => tr(m.progress_label()).into(),
        Some(Busy::Scanning) => tr("Scanning libraries…").into(),
        Some(Busy::Validating) => tr("Checking changes…").into(),
        Some(Busy::Preparing) => tr("Preparing library…").into(),
        Some(Busy::Applying) => tr("Applying changes…").into(),
        None if repositories
            && !m.repositories.is_empty()
            && m.repositories.iter().all(|r| !r.expanded) =>
        {
            tr("Expand a repository to fetch its plugin list.").into()
        }
        None if repositories => tf!("{} of {} plugins", m.match_count(), m.total()),
        None => tf!("{} of {} libraries", m.match_count(), m.total()),
    };
    let summary = if m.busy.is_some() {
        info.clone()
    } else if m.error.is_some() {
        tr("Changes not applied").to_owned()
    } else if m.pending_count() == 1 {
        tr("1 pending change").to_owned()
    } else {
        tf!("{} pending changes", m.pending_count())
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
    if m.notice.is_some() || m.error.is_some() || m.scan_error.is_some() {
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
    if repositories && !m.repositories.is_empty() {
        for i in 0..m.repositories.len() {
            body = body.child(repository_card(s, t, m, i));
        }
    } else if m.busy.is_none() && m.match_count() == 0 && (m.scan_error.is_none() || m.total() > 0)
    {
        let message = if m.total() > 0 {
            "No matching libraries."
        } else if repositories {
            "Enter a repository reference and choose Fetch."
        } else if matches!(m.page, Page::Project(_)) {
            "This project has no libraries."
        } else {
            "No libraries found. Add a directory in Settings or install a library file."
        };
        body = body.child(label(t, tr(message)).key("empty").wrap());
    }
    if matches!(m.page, Page::Browse(_)) {
        for (i, path) in m.installs().iter().enumerate() {
            let pending = stack()
                .child(badge(t, "change", "Pending install"))
                .child(label(t, path.to_string_lossy()).key("path").wrap())
                .child(
                    action_row(
                        t,
                        [control(
                            s,
                            t,
                            "Undo change",
                            &format!("undoInstall{i}"),
                            Op::UndoInstall(i),
                        )],
                    )
                    .key("actions"),
                );
            body = body.child(dialog::card(t, &format!("install{i}"), pending));
        }
    }
    if !repositories {
        let mut group = None;
        for &i in m.visible() {
            if let Page::Browse(rows) = &m.page {
                let kind = rows[i].kind;
                let origin = rows[i].authority.origin;
                if group.map(|(k, _)| k) != Some(kind) {
                    let title = match kind {
                        Kind::Circuit => "Circuit libraries",
                        Kind::Plugin => "Wasm plugins",
                    };
                    body = body.child(
                        label(t, tr(title))
                            .key(format!("browseKind{kind:?}"))
                            .font(t.font(type_::TITLE))
                            .mt(6.),
                    );
                }
                if group != Some((kind, origin)) {
                    body = body.child(
                        label(t, tr(origin_label(origin)))
                            .key(format!("browseGroup-{kind:?}-{origin:?}"))
                            .font(t.font(type_::SECTION))
                            .color(t.accent_text),
                    );
                    group = Some((kind, origin));
                }
            }
            body = body.child(item(s, t, m, i));
        }
    }
    let mut secondary = vec![];
    if m.busy == Some(Busy::Remote) && !m.repositories.iter().any(|r| r.busy) {
        secondary.push(response(
            "Cancel",
            "cancelRepository",
            R::Library(Op::CancelRemote),
        ));
    }
    if m.pending_count() > 0 {
        secondary.push(response(
            "Discard changes",
            "discardChanges",
            R::Library(Op::Discard),
        ));
    }
    let mut actions = footer(
        secondary,
        response("Confirm", "confirm", R::Library(Op::Confirm)),
    );
    actions.leading = Some(
        label(t, summary)
            .key("pendingSummary")
            .color(if m.error.is_some() {
                t.danger
            } else {
                t.text_secondary
            })
            .shrink()
            .wrap(),
    );
    let mut spec = page(
        "libraries",
        SizeClass::Libraries,
        "Manage Libraries…",
        Body::Panes(panes.child(body)),
        Some(actions),
    );
    spec.header_tools = Some(tools);
    spec
}

fn confirmation(t: Theme, guard: &Guard) -> DialogSpec {
    match guard {
        Guard::Discard => page(
            "libraryDiscard",
            SizeClass::Compact,
            "Discard changes?",
            Body::Scroll(
                label(
                    t,
                    tr("Close Manage Libraries and discard all pending changes?"),
                )
                .wrap(),
            ),
            Some(footer(
                vec![cancel()],
                response(
                    "Discard & Close",
                    "discardClose",
                    R::Library(Op::DiscardClose),
                ),
            )),
        ),
        Guard::Store {
            files, snapshots, ..
        } => {
            let mut body = stack().key("storeDeletion")
                .child(label(t,tr("These file changes are permanent. Project Undo cannot restore the files. Other projects or sessions may also use them.")).wrap().color(t.danger).key("permanent"));
            if *snapshots {
                body = body.child(label(t, tr("Embedded snapshots stay usable. Updates, Open Source and bundle export with locked sources may fail until you relink. Slew may find another matching file in the search paths."))
                    .wrap().key("offlineWarning"));
            }
            for (i, (path, replace)) in files.iter().enumerate() {
                let caption = if *replace {
                    tf!("Replace {}", path.display())
                } else {
                    tf!("Delete {}", path.display())
                };
                body = body.child(label(t, caption).key(format!("file{i}")).wrap());
            }
            page(
                "libraryDeletion",
                SizeClass::Libraries,
                "Confirm permanent changes",
                Body::Scroll(body),
                Some(footer(
                    vec![cancel()],
                    response("Apply changes", "confirmDelete", R::Library(Op::Commit)),
                )),
            )
        }
    }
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
