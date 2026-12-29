#![forbid(unsafe_code)]
use super::*;
use dialog::{Body, Control, DialogSpec, DismissIntent, Footer, SizeClass, Tone, action_row};
use slew_app::dialogs::host_controls::Stop;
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
pub(crate) fn hex(bytes: &[u8]) -> String {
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
    let enabled = s.panels.enabled(&e);
    if enabled && s.panels.trap_buttons() {
        s.panels.ring.register(key, &e);
    }
    action(t, name, key, Action::Panel(e), false).unavailable(t, !enabled)
}

fn page(
    key: &'static str,
    size: SizeClass,
    title: &str,
    body: Body,
    footer: Option<Footer>,
) -> DialogSpec {
    DialogSpec {
        key,
        size,
        title: tr(title).into(),
        body,
        footer,
        header_tools: None,
        dismiss: DismissIntent {
            on_press: State::dismiss_dialog,
            help: tr("Close").into(),
        },
    }
}

fn command(label: &str, id: &str, action: Action) -> Control {
    Control {
        id: id.into(),
        label: tr(label).into(),
        action,
        enabled: true,
        tone: Tone::Secondary,
    }
}
fn panel_command(label: &str, id: &str, event: E) -> Control {
    command(label, id, Action::Panel(event))
}
fn response(label: &str, id: &str, r: R) -> Control {
    panel_command(label, id, E::Respond(r))
}
fn cancel() -> Control {
    response("Cancel", "cancel", R::Cancel)
}
fn footer(secondary: Vec<Control>, mut primary: Control) -> Footer {
    primary.tone = Tone::Primary;
    Footer {
        leading: None,
        secondary,
        primary: Some(primary),
    }
}

fn modal(s: &State, t: Theme, m: &Modal) -> DialogSpec {
    let mut c = stack();
    let (key, title, verb) = match m {
        Modal::Name(n) => {
            c = c
                .child(field(s, t, Edit::Modal, &n.name, "name", 310.))
                .child(label(t, tr(&n.error)).key("nameError").wrap());
            if n.rename {
                ("rename", "Rename circuit", Some("Rename"))
            } else {
                ("add", "Add circuit", Some("Add"))
            }
        }
        Modal::Rate(v) => {
            c = c
                .child(field(s, t, Edit::Modal, v, "rate", 205.))
                .child(label(t, tr("0 = Unlimited")).key("rateHelp"));
            ("rateForm", "Tick frequency (Hz)", Some("Apply"))
        }
        Modal::Remove(id) => {
            if let Some(v) = s.m.project().circuit(*id) {
                c = c.child(label(t, &v.name).wrap())
            }
            ("remove", "Remove circuit?", Some("Remove"))
        }
        Modal::Package(generate) => {
            let effect = if *generate {
                "Replace the current appearance with a package built from the circuit pins."
            } else {
                "Remove the custom appearance and restore the default pin layout."
            };
            c = c.child(label(t, tr(effect)).wrap());
            if *generate {
                ("package", "Generate package?", Some("Generate package"))
            } else {
                ("restore", "Restore default appearance?", Some("Restore"))
            }
        }
        Modal::Error(v) => {
            c = c.child(label(t, tr(v)).wrap());
            ("modalError", "Error", None)
        }
        Modal::About => {
            c = c
                .child(label(t, tr("Slew   /   Rune desktop")).wrap())
                .child(label(t, tr("Stable simulation   ·   Wasm ABI 5")).wrap());
            ("about", "About Slew", None)
        }
        Modal::Color(_, initial, bytes) => {
            c = c.child(
                line()
                    .flex_wrap()
                    .key("swatches")
                    .child(swatch(initial))
                    .child(label(t, "→"))
                    .child(swatch(bytes))
                    .child(label(t, "#"))
                    .child(field(s, t, Edit::Modal, &hex(bytes), "hex", 154.)),
            );
            let mut channels = line().flex_wrap().key("channels");
            for (i, b) in bytes.iter().enumerate() {
                channels = channels.child(
                    line()
                        .key(format!("channelGroup{i}"))
                        .child(label(t, ["R", "G", "B", "A"][i]).key(format!("channelLabel{i}")))
                        .child(field(
                            s,
                            t,
                            Edit::Channel(i),
                            &b.to_string(),
                            &format!("channel{i}"),
                            66.,
                        )),
                );
            }
            c = c.child(channels);
            ("colorForm", "Color", Some("Apply"))
        }
    };
    if s.shell.invalid && s.edit.is_none() {
        c = c.child(
            label(t, tr("Invalid number · Esc to cancel"))
                .key("invalid")
                .wrap(),
        )
    }
    let actions = verb.map(|name| {
        let mut secondary = vec![];
        if matches!(m, Modal::Remove(_) | Modal::Package(_)) {
            secondary.push(command("Cancel", "cancel", Action::Close));
        }
        footer(secondary, command(name, "accept", Action::Accept))
    });
    page(key, SizeClass::Compact, title, Body::Scroll(c), actions)
}
// Keys and extents depend only on the row index. Read cell contents from
// the current state when Rune mounts the visible window, including wheel-only frames.
pub(super) fn virtual_list(
    t: Theme,
    scope: &'static str,
    prefix: &'static str,
    count: usize,
    selected: Option<usize>,
    height: Option<f32>,
    build: impl Fn(&State, usize) -> El + 'static,
) -> El {
    let row_height = t.row + 5.;
    let key = move |i| format!("{prefix}{i}");
    let list = col().key(scope);
    match height {
        Some(h) => list.h(h).min_h(h),
        None => list.min_h(0.).grow(1.),
    }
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
fn picker_view(s: &State, t: Theme, p: &picker::Picker) -> DialogSpec {
    let (title, hint) = p.mode.text();
    let ok = if p.mode.extension().is_none() {
        tr("Use this folder")
    } else if p.mode.saving() {
        tr("Save")
    } else {
        tr("Open")
    };
    let mut nav = line().flex_wrap();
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
    let enabled = p.enabled(&P::Select(0, false));
    if enabled {
        s.panels.ring.register_stop("listing", Stop::Listing);
    }
    let entries = virtual_list(
        t,
        "listing",
        "entry",
        p.entries().len(),
        p.cursor(),
        None,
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
            dialog::list_choice(t, &name, selected)
                .focusable(false)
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
    c = c.child(
        entries
            .focusable(enabled)
            .focus_ring(2., 1., t.focus)
            .unavailable(t, !enabled),
    );
    if let picker::Mode::Save(fmt) = p.mode {
        let mut formats = line().key("formats").flex_wrap();
        for f in [picker::Format::Lrs, picker::Format::Circ] {
            formats = formats.child(
                event(s, t, f.label(), f.extension(), E::Picker(P::Format(f))).checked(f == fmt),
            )
        }
        c = c.child(formats);
        if fmt == picker::Format::Circ {
            c = c.child(
                label(t, tr(picker::LEGACY_WARNING))
                    .key("legacyWarning")
                    .wrap(),
            )
        }
    } else {
        c = c.child(label(t, tr(hint)).key("modeHint").wrap());
    }
    if let Some(e) = &p.error {
        c = c.child(label(t, tr(e)).key("error").wrap())
    }
    let mut fields = line()
        .key("pickerFields")
        .child(label(t, format!("{} {}", p.total, tr("items"))));
    if !p.raw {
        fields = fields.child(input(s, t, I::Path, &p.filename, "filename", 325.));
    }
    c = c.child(fields);
    page(
        "picker",
        SizeClass::Standard,
        title,
        Body::Panes(c.key("picker")),
        Some(footer(
            vec![cancel()],
            panel_command(ok, "submit", E::Picker(P::Submit)),
        )),
    )
}
fn preview(s: &State, t: Theme, v: &slew_app::dialogs::ExportPreview) -> DialogSpec {
    let mut r = line().flex_wrap();
    for (key, name, op) in [
        ("out", "−", Z::Out),
        ("in", "+", Z::In),
        ("fit", "Fit", Z::Fit),
        ("actual", "Actual size", Z::Actual),
        ("match", "Match", Z::Match),
    ] {
        r = r.child(event(s, t, tr(name), key, E::Preview(op)))
    }
    let grid = labeled_checkbox(t, v.grid, tr("Show grid"), "grid", |s| {
        s.act(Action::Panel(E::Preview(Z::Grid)), [0.; 2])
    });
    s.panels.ring.register("grid", &E::Preview(Z::Grid));
    r = r
        .child(grid)
        .child(input(s, t, I::ViewZoom, &v.zoom, "previewZoom", 86.))
        .child(label(t, "%"));
    let canvas = rune::effect(crate::PREVIEW_SLOT)
        .key("preview")
        .label(tr("Export preview"))
        .w_full()
        .min_h(0.)
        .grow(1.)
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
        c = c.child(label(t, tr(e)).key("previewError").wrap())
    }
    let mut scale = line()
        .flex_wrap()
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
    page(
        "imagePreview",
        SizeClass::Wide,
        "Export image",
        Body::Panes(c.child(scale).key("imagePreview")),
        Some(footer(
            vec![],
            panel_command("Choose Path…", "capture", E::Preview(Z::ChoosePath)),
        )),
    )
}
fn host(s: &State, t: Theme, d: &H, viewport: [f32; 2]) -> DialogSpec {
    let mut c = stack();
    let (key, title, actions) = match d {
        H::Picker(p)
        | H::PluginPicker { picker: p, .. }
        | H::MemoryPicker { picker: p, .. }
        | H::PluginImportPicker { picker: p, .. } => return picker_view(s, t, p),
        H::ExportPreview(v) => return preview(s, t, v),
        H::Bundle(b) => return bundle::panel(s, t, b),
        H::Libraries(m) => return libraries::manager(s, t, m, viewport),
        H::Plugins(rows) => {
            for (i, row) in rows.iter().enumerate() {
                c = c
                    .child(
                        label(
                            t,
                            format!("{}  ·  {}", row.source.plugin, row.source.version),
                        )
                        .key(format!("pluginTitle{i}"))
                        .wrap(),
                    )
                    .child(
                        line()
                            .flex_wrap()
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
            let tools = action_row(
                t,
                [
                    event(s, t, tr("Next error"), "nextError", E::NextError),
                    event(
                        s,
                        t,
                        tr("Manage Libraries…"),
                        "manageLibraries",
                        E::Respond(R::Library(slew_app::dialogs::libraries::Op::Project)),
                    ),
                    event(s, t, tr("Check all"), "all", E::Respond(R::CheckAll)),
                ],
            )
            .key("pluginTools");
            return page(
                "resolver",
                SizeClass::Standard,
                "Resolve plugins",
                Body::Panes(
                    stack()
                        .key("resolver")
                        .child(
                            c.key("pluginRows")
                                .grow(1.)
                                .min_h(0.)
                                .scroll(ScrollSpec::default()),
                        )
                        .child(tools),
                ),
                Some(footer(
                    vec![cancel()],
                    response("Apply", "apply", R::ConfirmPlugins),
                )),
            );
        }
        H::Unsaved => {
            c = c.child(label(t, s.doc.display_title()).wrap());
            (
                "unsaved",
                "Unsaved changes",
                Some(footer(
                    vec![response("Discard", "discard", R::Discard), cancel()],
                    response("Save", "save", R::Save),
                )),
            )
        }
        H::Recovery(v) => {
            let recover = if let slew_editor::SnapshotState::Available { source, saved_at } =
                &v.state
            {
                c = c
                    .child(
                        label(t, source.as_deref().unwrap_or(tr("Untitled")))
                            .key("source")
                            .wrap(),
                    )
                    .child(
                        label(t, slew_editor::settings::recovery::utc_time(*saved_at)).key("time"),
                    );
                if let Some(error) = &v.error {
                    c = c.child(label(t, tr(error)).key("error").wrap());
                }
                Some(response("Recover", "recover", R::Recover))
            } else {
                let detail = v
                    .error
                    .clone()
                    .unwrap_or_else(|| tr("Damaged recovery snapshot").into());
                c = c.child(label(t, tr(&detail)).key("error").wrap()).child(
                    action_row(
                        t,
                        [event(
                            s,
                            t,
                            tr("Copy details"),
                            "copyDetails",
                            E::Settings(Op::Copy(detail)),
                        )],
                    )
                    .key("details"),
                );
                None
            };
            c = c
                .child(
                    label(t, tr("Discard deletes the recovery copy."))
                        .key("warning")
                        .wrap(),
                )
                .child(
                    label(
                        t,
                        tr("Closing this window exits Slew and keeps the recovery copy."),
                    )
                    .key("exitHelp")
                    .wrap(),
                );
            let discard = response("Discard", "discard", R::Discard);
            let actions = match recover {
                Some(primary) => footer(vec![discard], primary),
                None => Footer {
                    leading: None,
                    secondary: vec![discard],
                    primary: None,
                },
            };
            ("recovery", "Recovery", Some(actions))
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
                (
                    "legacy",
                    "Legacy Logisim (*.circ)",
                    Some(footer(vec![cancel()], response("Save", "save", R::Save))),
                )
            } else {
                (
                    "replaceFile",
                    "Replace existing file?",
                    Some(footer(
                        vec![cancel()],
                        response("Replace", "replace", R::Replace),
                    )),
                )
            }
        }
        H::ImportSettings { path } => {
            c = c.child(label(t, path.display().to_string()).wrap());
            (
                "importSettings",
                "Import settings",
                Some(footer(
                    vec![cancel()],
                    response("Import", "import", R::Import),
                )),
            )
        }
        H::SettingsMessage { title, body } | H::ImageMessage { title, body } => {
            c = c.child(label(t, body).wrap());
            ("notice", *title, None)
        }
        H::Message { title, body } => {
            c = c.child(label(t, tr(body)).wrap());
            ("message", title.as_str(), None)
        }
    };
    page(key, SizeClass::Compact, title, Body::Scroll(c), actions)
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
            .flex_wrap()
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
pub(super) fn spec(s: &State, t: Theme, viewport: [f32; 2]) -> DialogSpec {
    if let Some(d) = &s.panels.host {
        return host(s, t, d, viewport);
    }
    if let Some(m) = &s.shell.modal {
        return modal(s, t, m);
    }
    let width = SizeClass::Wide.layout(t, viewport).inner_width;
    match s.panels.page {
        Some(Dialog::Settings) => preferences::spec(s, t, viewport),
        Some(Dialog::Memory { .. }) => editors::memory(s, t),
        Some(Dialog::Pla { .. }) => editors::pla(s, t, width),
        Some(Dialog::Analysis(_) | Dialog::Generator) => editors::generator(s, t, width),
        Some(Dialog::ProjectOptions) => page(
            "projectOptions",
            SizeClass::Standard,
            "Project options",
            Body::Scroll(options(s, t)),
            None,
        ),
        None => {
            let mut loading = page(
                "loading",
                SizeClass::Compact,
                "Loading…",
                Body::Scroll(
                    label(t, tr("Please wait while the operation completes."))
                        .key("status")
                        .wrap(),
                ),
                None,
            );
            loading.dismiss.help =
                tr("Request cancellation. An operation already being published will finish.")
                    .into();
            loading
        }
    }
}
