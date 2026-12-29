#![forbid(unsafe_code)]
use super::*;
use slew_app::{
    dialogs::{
        Event as E, HostDialog as H, Input as I, Response as R,
        picker::{self, Op as P},
        preview::Op as Z,
        project_options,
    },
    workspace::interaction::Modal,
};
use slew_editor::FileAction;
mod bundle;
mod editors;
mod libraries;
pub(super) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02X}")).collect()
}
pub(super) fn swatch(bytes: &[u8]) -> El {
    let mut c = Color::srgb(u32::from_be_bytes([0, bytes[0], bytes[1], bytes[2]]));
    c.a = f32::from(bytes.get(3).copied().unwrap_or(255)) / 255.;
    el().size(24., 19.)
        .fill(c)
        .radius(4.)
        .border(1., Color::srgb(0x959aaa))
}
pub(super) use crate::fields::field;
fn input(s: &State, t: Theme, i: I, v: &str, id: &str, w: f32) -> El {
    field(s, t, Edit::Panel(i), v, id, w)
}
fn line() -> El {
    row().min_h(29.).center_y().gap(6.)
}
fn stack() -> El {
    col().gap(7.)
}
fn action(t: Theme, name: &str, key: &str, a: Action, on: bool) -> El {
    button(t, name, on)
        .key(key)
        .on_press(move |s: &mut State| s.act(a.clone(), [0.; 2]))
}
fn event(s: &State, t: Theme, name: &str, key: &str, e: E) -> El {
    let on = s.panels.trap_buttons() && s.panels.ring.register(&e, s.edit.is_some());
    action(t, name, key, Action::Panel(e), on)
}
fn modal(s: &State, t: Theme, m: &Modal) -> (&'static str, El) {
    let mut c = stack();
    let title = match m {
        Modal::Name(n) => {
            c = c
                .child(field(s, t, Edit::Modal, &n.name, "name", 310.))
                .child(label(t, tr(&n.error)).key("nameError"));
            if n.rename {
                "Rename circuit"
            } else {
                "Add circuit"
            }
        }
        Modal::Rate(v) => {
            c = c
                .child(field(s, t, Edit::Modal, v, "rate", 205.))
                .child(label(t, tr("0 = Unlimited")).key("rateHelp"));
            "Tick frequency (Hz)"
        }
        Modal::Remove(id) => {
            if let Some(v) = s.m.project().circuit(*id) {
                c = c.child(label(t, &v.name))
            }
            "Remove circuit?"
        }
        Modal::Package(true) => "Generate package?",
        Modal::Package(false) => "Restore default appearance?",
        Modal::Error(v) => {
            c = c.child(label(t, tr(v)).wrap());
            "Error"
        }
        Modal::About => {
            c = c
                .child(label(t, tr("Slew   /   Rune desktop")))
                .child(label(t, tr("Stable simulation   ·   Wasm ABI 5")));
            "About Slew"
        }
        Modal::Color(_, initial, bytes) => {
            c = c.child(
                line()
                    .key("swatches")
                    .child(swatch(initial))
                    .child(label(t, "→"))
                    .child(swatch(bytes))
                    .child(label(t, "#"))
                    .child(field(s, t, Edit::Modal, &hex(bytes), "hex", 154.)),
            );
            let mut r = line();
            for (i, b) in bytes.iter().enumerate() {
                r = r
                    .child(label(t, ["R", "G", "B", "A"][i]).key(format!("channelLabel{i}")))
                    .child(field(
                        s,
                        t,
                        Edit::Channel(i),
                        &b.to_string(),
                        &format!("channel{i}"),
                        66.,
                    ))
            }
            c = c.child(r.key("channels"));
            "Color"
        }
    };
    if s.shell.invalid && s.edit.is_none() {
        c = c.child(label(t, tr("Invalid number · Esc to cancel")).key("invalid"))
    }
    (
        title,
        c.child(
            line()
                .key("modalActions")
                .child(action(t, tr("Cancel"), "cancel", Action::Close, false))
                .child(action(t, tr("OK"), "accept", Action::Accept, true)),
        ),
    )
}
// Keys and extents depend only on the row index. Read cell contents from
// the current state when Rune mounts the visible window, including wheel-only frames.
pub(super) fn virtual_list(
    t: Theme,
    scope: &'static str,
    prefix: &'static str,
    count: usize,
    selected: Option<usize>,
    height: f32,
    build: impl Fn(&State, usize) -> El + 'static,
) -> El {
    let row_height = t.row + 5.;
    let key = move |i| format!("{prefix}{i}");
    col()
        .key(scope)
        .h(height)
        .min_h(height)
        .w_full()
        .scroll(ScrollSpec::default())
        .child(
            col()
                .key("rows")
                .w_full()
                .growth(rune::GrowthSpec::default())
                .virtual_rows(
                    count,
                    row_height,
                    move |_: &State, i| key(i).into(),
                    move |s: &State, i| build(s, i).h(row_height),
                )
                .virtual_rows_version(prefix)
                .virtual_row_heights(move |_: &State, _| row_height)
                .virtual_row_heights_version(row_height.to_bits())
                .reveal_selected(true)
                .virtual_selected_row(selected.map(key).as_deref()),
        )
}
fn picker_view(s: &State, t: Theme, p: &picker::Picker, height: f32) -> (&'static str, El) {
    let (title, _) = p.mode.text();
    let ok = if p.mode.extension().is_none() {
        tr("Use this folder")
    } else if p.mode.saving() {
        tr("Save")
    } else {
        tr("Open")
    };
    let mut nav = line();
    for (key, name, op) in [
        ("back", "←", P::Back),
        ("forward", "→", P::Forward),
        ("up", "↑", P::Up),
        ("home", "Home", P::Home),
        ("refresh", "Refresh", P::Refresh),
        ("raw", "Location", P::Raw),
    ] {
        nav = nav.child(event(s, t, tr(name), key, E::Picker(op)))
    }
    let mut c = stack().child(nav.key("navigation"));
    if p.raw {
        c = c.child(
            line()
                .key("location")
                .child(input(s, t, I::Directory, &p.path, "rawPath", 530.))
                .child(event(s, t, tr("Go"), "go", E::Picker(P::Go))),
        )
    } else {
        let mut crumbs = line().key("breadcrumbs").h(t.row + 9.).w_full().scroll_x();
        let dirs = p.directory.ancestors().collect::<Vec<_>>();
        for (i, d) in dirs.iter().rev().enumerate() {
            let v = d
                .file_name()
                .map_or_else(|| d.to_string_lossy(), |n| n.to_string_lossy());
            crumbs = crumbs.child(event(
                s,
                t,
                &v,
                &format!("crumb{i}"),
                E::Picker(P::Visit(d.to_path_buf())),
            ))
        }
        c = c.child(crumbs)
    }
    let entries = virtual_list(
        t,
        "listing",
        "entry",
        p.entries().len(),
        p.cursor(),
        (height - 8. * (t.row + 8.) - 34.).clamp(86., 310.),
        move |s, i| {
            let Some(p) = s.panels.picker() else {
                return el();
            };
            let Some((path, folder)) = p.entries().get(i) else {
                return el();
            };
            let name = format!(
                "{}   {}",
                if *folder { "▸" } else { "·" },
                path.file_name().unwrap_or_default().to_string_lossy()
            );
            let selected = p.cursor() == Some(i);
            button(t, &name, selected)
                .key(format!("entry{i}"))
                .on_press(move |s: &mut State, tx: &mut rune::Tx| {
                    s.act(
                        Action::Panel(E::Picker(P::Select(i, tx.press_clicks() == 2))),
                        [0.; 2],
                    );
                })
                .w_full()
                .justify_start()
        },
    );
    c = c.child(entries);
    if let picker::Mode::Save(fmt) = p.mode {
        let mut formats = line().key("formats");
        for f in [picker::Format::Lrs, picker::Format::Circ] {
            formats = formats.child(event(
                s,
                t,
                f.label(),
                f.extension(),
                E::Picker(P::Format(f)),
            ))
        }
        c = c.child(formats);
        if fmt == picker::Format::Circ {
            c = c.child(
                label(t, tr(picker::LEGACY_WARNING))
                    .key("legacyWarning")
                    .wrap(),
            )
        }
    }
    if let Some(e) = &p.error {
        c = c.child(label(t, tr(e)).key("error").wrap())
    }
    (
        title,
        c.child(
            line()
                .key("pickerActions")
                .child(label(t, format!("{} {}", p.total, tr("items"))))
                .child(input(s, t, I::Path, &p.filename, "filename", 325.))
                .child(
                    event(s, t, ok, "submit", E::Picker(P::Submit))
                        .unavailable(t, p.raw || p.pending),
                )
                .child(event(s, t, tr("Cancel"), "cancel", E::Respond(R::Cancel))),
        ),
    )
}
fn preview(s: &State, t: Theme, v: &slew_app::dialogs::ExportPreview, height: f32) -> El {
    let mut r = line();
    for (key, name, op) in [
        ("out", "−", Z::Out),
        ("in", "+", Z::In),
        ("fit", "Fit", Z::Fit),
        ("actual", "Actual size", Z::Actual),
        ("match", "Match", Z::Match),
    ] {
        r = r.child(event(s, t, tr(name), key, E::Preview(op)))
    }
    let mut grid = labeled_checkbox(t, v.grid, tr("Show grid"), "grid", |s| {
        s.act(Action::Panel(E::Preview(Z::Grid)), [0.; 2])
    });
    if s.panels
        .ring
        .register(&E::Preview(Z::Grid), s.edit.is_some())
    {
        grid = grid.radius(4.).border(1., t.focus);
    }
    r = r
        .child(grid)
        .child(input(s, t, I::ViewZoom, &v.zoom, "previewZoom", 86.))
        .child(label(t, "%"));
    let canvas = rune::effect(crate::PREVIEW_SLOT)
        .key("preview")
        .label(tr("Export preview"))
        .w_full()
        .h((height - 142. - 4. * t.row).max(110.))
        .hit()
        .cursor(Cursor::Grab)
        .pointer_buttons([PointerButton::Middle])
        .on_drag(|s: &mut State, d, tx| {
            if d.cancelled() {
                s.panels.pan = Default::default();
                return;
            }
            let at = PointF::new(d.x, d.y);
            let b = if tx.button() == PointerButton::Middle {
                B::Middle
            } else {
                B::Left
            };
            match d.phase {
                Phase::Down => s.panels.start_preview_pan(b, at),
                Phase::Move => s.panels.move_preview_pan(at),
                Phase::Up => s.panels.release_preview_pan(b, d.clicks as usize, at),
            };
        })
        .on_magnify(|s: &mut State, e, _| {
            s.panels.preview_zoom(
                PointF::new(e.x, e.y),
                slew_editor::geometry::ZoomEvent::Pinch(1. + e.delta),
                s.m.settings.invert_wheel_zoom,
            )
        })
        .on_wheel(|s: &mut State, w, _| {
            s.panels.preview_zoom(
                PointF::new(w.x, w.y),
                input::scroll(
                    w.ticks
                        .map_or(ScrollDelta::Pixels(w.dy), ScrollDelta::Lines),
                ),
                s.m.settings.invert_wheel_zoom,
            )
        });
    let mut c = stack().child(r.key("previewTools")).child(canvas);
    if let Err(e) = v.validate() {
        c = c.child(label(t, tr(e)).key("previewError"))
    }
    let mut scale = line()
        .key("previewScale")
        .child(label(t, tr("Export scale")));
    for n in 1..=4 {
        scale = scale.child(
            event(
                s,
                t,
                &format!("{n}×"),
                &format!("exportScale{n}"),
                E::Preview(Z::Scale(n)),
            )
            .checked(v.factor() == Some(f32::from(n))),
        );
    }
    scale = scale.child(input(s, t, I::ExportScale, &v.scale, "scale", 70.));
    if let Some(factor) = v.factor() {
        let (width, height) = slew_render::cpu::dimensions(v.rect.get(), factor);
        scale = scale.child(label(t, format!("{width} × {height} px")).key("dimensions"));
    }
    c.child(scale).child(
        line()
            .key("previewActions")
            .child(
                event(
                    s,
                    t,
                    tr("Choose path"),
                    "capture",
                    E::Preview(Z::ChoosePath),
                )
                .unavailable(t, v.validate().is_err()),
            )
            .child(event(s, t, tr("Cancel"), "cancel", E::Respond(R::Cancel))),
    )
}
fn host(s: &State, t: Theme, d: &H, height: f32) -> (String, El) {
    let mut c = stack();
    let mut choices = vec![];
    let title = match d {
        H::Picker(p)
        | H::PluginPicker { picker: p, .. }
        | H::MemoryPicker { picker: p, .. }
        | H::PluginImportPicker { picker: p, .. } => {
            let (title, c) = picker_view(s, t, p, height);
            return (tr(title).into(), c);
        }
        H::ExportPreview(v) => return (tr("Export image").into(), preview(s, t, v, height)),
        H::Bundle(b) => return bundle::panel(s, t, b),
        H::Libraries(m) => return (tr("Manage Libraries…").into(), libraries::manager(s, t, m)),
        H::Plugins(rows) => {
            for (i, row) in rows.iter().enumerate() {
                c = c
                    .child(
                        label(
                            t,
                            format!("{}  ·  {}", row.source.plugin, row.source.version),
                        )
                        .key(format!("pluginTitle{i}")),
                    )
                    .child(
                        line()
                            .key(format!("pluginLocation{i}"))
                            .child(input(
                                s,
                                t,
                                I::Location(i),
                                &row.location,
                                &format!("location{i}"),
                                380.,
                            ))
                            .child(event(
                                s,
                                t,
                                tr("Browse"),
                                &format!("browse{i}"),
                                E::Respond(R::BrowsePlugin(i)),
                            ))
                            .child(event(
                                s,
                                t,
                                tr("Check"),
                                &format!("check{i}"),
                                E::Respond(R::CheckPlugin(i)),
                            )),
                    );
                let edit = Edit::Panel(I::Location(i));
                let status = if row.changed
                    || (s.edit == Some(edit) && s.fields.changed(edit, &row.location))
                {
                    tr("Location changed; Check or Confirm to validate.")
                } else {
                    tr(row.error.as_deref().unwrap_or("Plugin ready"))
                };
                c = c.child(label(t, status).key(format!("pluginStatus{i}")).wrap());
            }
            c = c.child(event(s, t, tr("Next error"), "nextError", E::NextError));
            choices.extend([
                (
                    "Manage Libraries…",
                    "manageLibraries",
                    R::Library(slew_app::dialogs::libraries::Op::Project),
                ),
                ("Check all", "all", R::CheckAll),
                ("Apply", "apply", R::ConfirmPlugins),
            ]);
            tr("Resolve plugins")
        }
        H::Unsaved => {
            choices.extend([
                ("Save", "save", R::Save),
                ("Discard", "discard", R::Discard),
            ]);
            c = c.child(label(t, s.doc.display_title()));
            tr("Unsaved changes")
        }
        H::Recovery(v) => {
            if let slew_editor::SnapshotState::Available { source, saved_at } = &v.state {
                choices.push(("Recover", "recover", R::Recover));
                c = c
                    .child(
                        label(t, source.as_deref().unwrap_or(tr("Untitled")))
                            .key("source")
                            .wrap(),
                    )
                    .child(
                        label(t, slew_editor::settings::recovery::utc_time(*saved_at)).key("time"),
                    )
            } else {
                let detail = v
                    .error
                    .clone()
                    .unwrap_or_else(|| tr("Damaged recovery snapshot").into());
                c = c
                    .child(label(t, tr(&detail)).key("error").wrap())
                    .child(event(
                        s,
                        t,
                        tr("Copy details"),
                        "copyDetails",
                        E::Settings(Op::Copy(detail)),
                    ));
            }
            // Startup observes an unowned snapshot. The host checks the lease
            // and the observed file pair again before deleting it.
            choices.push(("Discard", "discard", R::Discard));
            c = c.child(
                label(t, tr("Discard deletes the recovery copy."))
                    .key("warning")
                    .wrap(),
            );
            tr("Recovery")
        }
        H::Replace(path)
        | H::ReplaceImage(path)
        | H::ReplaceSettings(path)
        | H::ConfirmLegacy(path) => {
            c = c.child(label(t, path.display().to_string()).wrap());
            if matches!(d, H::ConfirmLegacy(_)) {
                c = c.child(
                    label(t, tr(picker::LEGACY_WARNING))
                        .key("legacyWarning")
                        .wrap(),
                );
                choices.push(("Save", "save", R::Save));
                tr("Legacy Logisim (*.circ)")
            } else {
                choices.push(("Replace", "replace", R::Replace));
                tr("Replace existing file?")
            }
        }
        H::ImportSettings { path } => {
            choices.push(("Import", "import", R::Import));
            c = c.child(label(t, path.display().to_string()));
            tr("Import settings")
        }
        H::SettingsMessage { title, body } | H::ImageMessage { title, body } => {
            c = c.child(label(t, body).wrap());
            tr(title)
        }
        H::Message { title, body } => {
            c = c.child(label(t, tr(body)).wrap());
            tr(title)
        }
    };
    match d {
        H::Recovery(_) => {}
        H::SettingsMessage { .. } | H::ImageMessage { .. } | H::Message { .. } => {
            choices.push(("OK", "cancel", R::Cancel))
        }
        _ => choices.push(("Cancel", "cancel", R::Cancel)),
    }
    let mut r = line();
    for (name, key, response) in choices {
        r = r.child(event(s, t, tr(name), key, E::Respond(response)))
    }
    (title.to_string(), c.child(r.key("hostActions")))
}
pub(super) fn visibility(t: Theme, circ: &slew_core::CircuitDefinition) -> El {
    if circ.is_read_only() {
        label(t, tr("Read-only")).color(t.text_secondary)
    } else {
        use slew_core::CircuitVisibility::{Private, Public};
        let private = circ.visibility == Private;
        action(
            t,
            tr(if private { "Private" } else { "Public" }),
            &format!("visibility{}", circ.id),
            Action::Visibility(circ.id, if private { Public } else { Private }),
            private,
        )
        .help(tr("Toggle circuit visibility"))
    }
}
fn options(s: &State, t: Theme) -> El {
    let overview = project_options::project_options(&s.m);
    let (deps, n) = project_options::dependencies(overview);
    let mut c = stack().child(
        line()
            .child(event(
                s,
                t,
                tr("Manage Libraries…"),
                "manageLibraries",
                E::File(FileAction::ManageLibraries),
            ))
            .child(event(
                s,
                t,
                tr("Load Plugin…"),
                "loadPlugin",
                E::File(FileAction::LoadPlugin),
            ))
            .child(event(
                s,
                t,
                tr("Resolve plugins"),
                "resolve",
                E::File(FileAction::ResolvePlugins),
            ))
            .child(label(t, format!("{}   ·   {n}", tr("Issues")))),
    );
    for (i, (name, count)) in overview.imported_library_counts().enumerate() {
        c = c.child(
            label(t, format!("{name}  ·  {} {count}", tr("Circuits")))
                .key(format!("library{i}"))
                .wrap(),
        );
    }
    for (i, d) in deps.into_iter().enumerate() {
        c = c.child(
            label(
                t,
                format!(
                    "{}   {}   {}",
                    d.source.plugin,
                    d.source.version,
                    tr(d.status)
                ),
            )
            .key(format!("dependency{i}"))
            .wrap(),
        )
    }
    for circ in s.m.project().circuits.iter().filter(|c| !c.is_transitive()) {
        c = c.child(
            line()
                .key(format!("circuitRow{}", circ.id))
                .child(
                    label(t, &circ.name)
                        .grow(1.)
                        .min_w(0.)
                        .shrink()
                        .truncate()
                        .color(if circ.id == overview.project.main {
                            t.accent_text
                        } else {
                            t.text
                        }),
                )
                .child(visibility(t, circ))
                .child(event(
                    s,
                    t,
                    tr("Open"),
                    &format!("open{}", circ.id),
                    E::Project(circ.id, false),
                ))
                .child(
                    event(
                        s,
                        t,
                        tr("Set as main"),
                        &format!("main{}", circ.id),
                        E::Project(circ.id, true),
                    )
                    .unavailable(t, circ.id == overview.project.main || circ.is_read_only()),
                ),
        )
    }
    c
}
pub(super) fn dialog(s: &State, t: Theme, w: f32, h: f32) -> El {
    s.panels.ring.stops.borrow_mut().clear();
    let scope = if let Some(host) = &s.panels.host {
        format!("host-{:?}", std::mem::discriminant(host))
    } else if let Some(modal) = &s.shell.modal {
        format!("modal-{:?}", std::mem::discriminant(modal))
    } else {
        format!("page-{:?}", s.panels.page)
    };
    let preview = matches!(s.panels.host, Some(H::ExportPreview(_)));
    let scale = if preview { t.scale.max(1.) } else { 1. };
    let page_width = (w - 28.).min(834. * scale);
    let page_height = (h - 30.).min(618. * scale);
    let header_action = match &s.panels.host {
        Some(H::Libraries(m)) => libraries::header_action(s, t, m),
        _ => None,
    };
    let (title, body) = if let Some(d) = &s.panels.host {
        host(s, t, d, page_height)
    } else if let Some(m) = &s.shell.modal {
        let (name, c) = modal(s, t, m);
        (tr(name).into(), c)
    } else {
        let (name, c) = match s.panels.page {
            Some(Dialog::Memory { .. }) => ("Memory editor", editors::memory(s, t)),
            Some(Dialog::Pla { .. }) => ("PLA editor", editors::pla(s, t, page_width - 40.)),
            Some(Dialog::Analysis(_) | Dialog::Generator) => (
                "Combinational analysis",
                editors::generator(s, t, page_width - 40.),
            ),
            Some(Dialog::ProjectOptions) => ("Project options", options(s, t)),
            _ => (
                "Loading…",
                action(t, tr("Cancel"), "cancelLoad", Action::CancelLoad, false),
            ),
        };
        (tr(name).into(), c)
    };
    let footer = match &s.panels.host {
        Some(H::Libraries(m)) => Some(libraries::footer(s, t, m)),
        _ => None,
    };
    let compact = s.shell.modal.is_some()
        || matches!(
            s.panels.host,
            Some(H::Unsaved | H::Recovery(_) | H::Message { .. })
        );
    let width = if compact {
        page_width.min(515.)
    } else {
        page_width
    };
    let height = if compact {
        page_height.min(252.)
    } else {
        page_height
    };
    let mut header = line()
        .key("header")
        .child(text(&title).font(type_::TITLE).color(t.text))
        .child(el().grow(1.));
    if let Some(control) = header_action {
        header = header.child(control);
    } else if s.panels.host.is_none() && s.panels.page.is_some() && s.shell.modal.is_none() {
        header = header.child(action(t, tr("Close"), "closePage", Action::Close, false))
    }
    let mut dialog = col()
        .absolute((w - width) / 2., (h - height) / 2.)
        .size(width, height)
        .key("dialog")
        .label(title)
        .fill(t.card)
        .radius(11.)
        .border(1., t.card_border)
        .hit()
        .on_press(|_: &mut State| {})
        .padding(20.)
        .gap(13.)
        .shadow(10., 28., t.shadow)
        .child(header)
        .child(el().key("divider").h(1.).fill(t.separator))
        .child(
            col()
                .key(scope)
                .grow(1.)
                .min_h(0.)
                .scroll(ScrollSpec::default())
                .child(body),
        );
    if let Some(footer) = footer {
        dialog = dialog.child(footer);
    }
    dialog
}
