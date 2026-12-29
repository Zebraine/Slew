use super::*;
use slew_app::dialogs::libraries::{Kind, Manager, Op, Page, Status};
use slew_editor::{
    libraries::{LibraryPin, LibraryUpdatePreview},
    tf,
};

fn control(s: &State, t: Theme, caption: &str, key: &str, op: Op) -> El {
    event(s, t, tr(caption), key, E::Respond(R::Library(op)))
}

pub(super) fn manager(s: &State, t: Theme, m: &Manager) -> DialogSpec {
    let mut body = stack();
    let mut panes = stack();
    if !matches!(m.page, Page::Preview { .. }) {
        let mut tabs = line().flex_wrap().key("tabs");
        for (key, name, op, on) in [
            (
                "projectLibraries",
                "Project Libraries",
                Op::Project,
                matches!(m.page, Page::Project(_)),
            ),
            (
                "browse",
                "Browse Global & Bundled Libraries",
                Op::Browse,
                matches!(m.page, Page::Browse(_)),
            ),
        ] {
            let mut tab = control(s, t, name, key, op);
            if on {
                tab = tab.fill(t.selected);
            }
            tabs = tabs.child(tab);
        }
        let tool = if matches!(m.page, Page::Project(_)) {
            control(s, t, "Check Updates", "checkUpdates", Op::Check)
        } else {
            control(s, t, "Install Library File…", "install", Op::Install)
        };
        panes = panes.child(tabs.child(el().grow(1.)).child(tool));
    }
    if let Some(notice) = &m.notice {
        body = body.child(label(t, notice).key("notice").wrap().color(t.accent_text));
    }
    let card = |i| {
        stack()
            .key(format!("library{i}"))
            .padding(10.)
            .radius(7.)
            .border(1., t.card_border)
    };
    match &m.page {
        Page::Project(rows) => {
            if rows.is_empty() {
                body = body.child(label(t, tr("This project has no libraries.")).key("empty"));
            }
            for (i, r) in rows.iter().enumerate() {
                let title = if r.name == r.id {
                    r.id.clone()
                } else {
                    format!("{} · {}", r.name, r.id)
                };
                let mut item = card(i).child(
                    line()
                        .key("title")
                        .child(
                            label(t, tr(r.kind.label()))
                                .key("kind")
                                .color(t.text_secondary),
                        )
                        .child(
                            label(t, title)
                                .key("name")
                                .grow(1.)
                                .min_w(0.)
                                .shrink()
                                .wrap(),
                        )
                        .child(label(t, &r.version).key("version"))
                        .child(
                            row()
                                .key("status")
                                .fill(t.hover)
                                .radius(6.)
                                .px(8.)
                                .py(4.)
                                .child(label(t, tr(r.status.label())).color(t.accent_text)),
                        ),
                );
                if let Some(error) = &r.error {
                    item = item.child(label(t, error).key("reason").wrap());
                }
                let mut actions = line().flex_wrap().key("actions");
                if r.status == Status::UpdateAvailable {
                    actions =
                        actions.child(control(s, t, "Preview & Update", "preview", Op::Preview(i)));
                }
                if matches!(
                    r.status,
                    Status::Missing | Status::Offline | Status::Mismatch
                ) {
                    actions = actions.child(control(s, t, "Relink…", "relink", Op::Relink(i)));
                }
                if r.kind == Kind::Circuit {
                    actions = actions.child(control(s, t, "Detach", "detach", Op::Detach(i)));
                }
                if r.kind == Kind::Circuit || r.status != Status::Synced {
                    item = item.child(actions);
                }
                body = body.child(item);
            }
        }
        Page::Browse(rows) => {
            if rows.is_empty() {
                let empty = tr(
                    "No libraries found. Add a directory in Settings or install a library file.",
                );
                body = body.child(label(t, empty).key("empty").wrap());
            }
            for (i, r) in rows.iter().enumerate() {
                let mut header = line()
                    .key("title")
                    .child(
                        label(t, tr(r.kind.label()))
                            .key("kind")
                            .color(t.text_secondary),
                    )
                    .child(
                        label(t, &r.title)
                            .key("name")
                            .grow(1.)
                            .min_w(0.)
                            .shrink()
                            .wrap(),
                    );
                if r.error.is_none() {
                    header = header.child(control(s, t, "Add to Project", "add", Op::Add(i)));
                }
                let mut item = card(i).child(header).child(
                    label(t, r.path.to_string_lossy())
                        .key("path")
                        .color(t.text_secondary)
                        .wrap(),
                );
                if let Some(error) = &r.error {
                    item = item.child(label(t, error).key("error").wrap());
                }
                if !r.circuits.is_empty() {
                    item = item.child(
                        label(t, tf!("Public circuits · {}", r.circuits.join(", ")))
                            .key("exports")
                            .wrap(),
                    );
                }
                body = body.child(item);
            }
        }
        Page::Preview { name, diff, .. } => {
            body = body.child(preview_changes(s, t, name, diff));
        }
    }
    if matches!(m.page, Page::Preview { .. }) {
        let mut actions = footer(
            vec![],
            response("Apply Update", "applyUpdate", R::Library(Op::Apply)),
        );
        actions.leading = Some(control(s, t, "Back", "back", Op::Project));
        page(
            "libraryPreview",
            SizeClass::Libraries,
            "Preview & Update",
            Body::Scroll(body),
            Some(actions),
        )
    } else {
        let list = if matches!(m.page, Page::Project(_)) {
            "projectList"
        } else {
            "browseList"
        };
        panes = panes.child(
            body.key(list)
                .grow(1.)
                .min_h(0.)
                .scroll(ScrollSpec::default()),
        );
        page(
            "libraries",
            SizeClass::Libraries,
            "Manage Libraries…",
            Body::Panes(panes.key("libraries")),
            None,
        )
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
