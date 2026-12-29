use super::*;
use slew_app::dialogs::bundle::{Bundle, Op};
use slew_editor::tf;

pub(super) fn panel(s: &State, t: Theme, b: &Bundle) -> (String, El) {
    let control = |name: &str, key: &str, op| event(s, t, tr(name), key, E::Respond(R::Bundle(op)));
    let destination = |path: &Option<std::path::PathBuf>| {
        let text = path
            .as_ref()
            .map_or_else(|| tr("Not set").to_owned(), |p| p.display().to_string());
        line()
            .key("destination")
            .child(
                label(t, text)
                    .key("path")
                    .grow(1.)
                    .min_w(0.)
                    .shrink()
                    .wrap(),
            )
            .child(control("Choose…", "chooseDestination", Op::Destination))
    };
    let mut body = stack();
    let mut actions = line().key("actions");
    let title = match b {
        Bundle::Export {
            destination: path,
            include_library_sources,
        } => {
            let mut toggle = labeled_checkbox(
                t,
                *include_library_sources,
                tr("Include source circuit libraries"),
                "includeSources",
                |s| s.answer(R::Bundle(Op::IncludeSources)),
            );
            if s.panels
                .ring
                .register(&E::Respond(R::Bundle(Op::IncludeSources)), s.edit.is_some())
            {
                toggle = toggle.radius(4.).border(1., t.focus);
            }
            body=body.child(section(t,tr("Bundle destination")).key("heading"))
                .child(destination(path)).child(toggle)
                .child(label(t,tr("The bundle includes the current project and its required Wasm modules.")).key("hint").wrap());
            if path.is_some() {
                actions = actions.child(control("Export", "exportBundle", Op::Export));
            }
            "Export Portable Bundle…"
        }
        Bundle::Import {
            summary,
            destination: path,
            global,
        } => {
            body = body
                .child(section(t, &summary.project_name).key("name"))
                .child(
                    label(
                        t,
                        tf!(
                            "{} circuits · Main circuit {}",
                            summary.circuits.count,
                            summary.circuits.main
                        ),
                    )
                    .key("summary")
                    .wrap(),
                )
                .child(
                    section(t, &tf!("Wasm modules · {}", summary.wasm_modules.len()))
                        .key("wasmHeading"),
                );
            for (i, m) in summary.wasm_modules.iter().enumerate() {
                body = body.child(
                    label(t, format!("{} · {} · {}", m.plugin, m.version, m.filename))
                        .key(format!("wasm{i}"))
                        .wrap(),
                );
            }
            body = body.child(
                section(
                    t,
                    &tf!(
                        "Source circuit libraries · {}",
                        summary.circuit_libraries.len()
                    ),
                )
                .key("sources"),
            );
            for (i, m) in summary.circuit_libraries.iter().enumerate() {
                body = body.child(
                    label(t, format!("{} · {}", m.name, m.filename))
                        .key(format!("source{i}"))
                        .wrap(),
                );
            }
            body = body
                .child(section(t, tr("Destination folder")).key("folder"))
                .child(destination(path))
                .child(section(t, tr("Install dependencies")).key("mode"));
            let mut modes = line().key("modes");
            for (value, name, key) in [
                (false, "Local (beside project)", "local"),
                (true, "Global Library Store", "global"),
            ] {
                let mut choice = control(name, key, Op::Global(value));
                if *global == value {
                    choice = choice
                        .fill(t.selected)
                        .child(label(t, "✓").key("selected").color(t.accent_text));
                }
                modes = modes.child(choice);
            }
            body = body.child(modes);
            if path.is_some() {
                actions = actions.child(control("Import", "importBundle", Op::Import));
            }
            "Import Portable Bundle…"
        }
        Bundle::Imported(result) => {
            body = body.child(
                label(t, result.project_path.display().to_string())
                    .key("importedProject")
                    .wrap(),
            );
            for (i, f) in result
                .wasm_modules
                .iter()
                .chain(&result.circuit_libraries)
                .enumerate()
            {
                body = body.child(
                    label(
                        t,
                        format!(
                            "{} · {}",
                            tr(slew_app::dialogs::bundle::status(f)),
                            f.path.display()
                        ),
                    )
                    .key(format!("file{i}"))
                    .wrap(),
                );
            }
            actions = actions.child(control("Open Project", "openImported", Op::Open));
            "Portable bundle imported"
        }
    };
    let close = if matches!(b, Bundle::Imported(_)) {
        "Close"
    } else {
        "Cancel"
    };
    (
        tr(title).into(),
        body.child(actions.child(event(s, t, tr(close), "cancel", E::Respond(R::Cancel)))),
    )
}
