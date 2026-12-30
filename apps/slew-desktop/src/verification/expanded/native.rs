#![forbid(unsafe_code)]
use super::*;
use rune::FileDialogKind::{self, Folder, Open, Save};
use slew_app::test_support::Temp;
use slew_editor::{FileDialogMode, SettingsFileAction};

fn request(w: &mut TestWindow, action: F, kind: FileDialogKind) -> rune::FileDialogOptions {
    w.act(A::File(action));
    w.frame(None);
    assert!(w.rt.presented("filename").is_none());
    assert!(w.rt.state.native_dialog_active());
    let (actual, options) = w.rt.file_dialog().unwrap();
    assert_eq!(actual, kind);
    let picker = w.rt.state.panels.picker().unwrap();
    assert_eq!(options.directory.as_ref(), Some(&picker.directory));
    assert!(!picker.pending && !picker.scanned);
    assert!(!options.title.is_empty());
    options.clone()
}

fn answer(w: &mut TestWindow, path: Option<PathBuf>) {
    w.rt.resolve_file_dialog(path).unwrap();
    w.until(|s| !s.native_dialog_active());
    assert!(w.rt.file_dialog().is_none());
}

#[test]
fn native_picker_open_save_folder_and_cancel() {
    let temp = Temp::new();
    let root = temp.0.canonicalize().unwrap();
    let mut w = TestWindow::with_state(State::new(None, None));
    assert_eq!(
        w.rt.state.m.settings.files.file_dialog,
        FileDialogMode::System
    );
    for (action, kind) in [
        (F::Open, Open),
        (F::Save, Save),
        (F::ChoosePluginFallback, Folder),
    ] {
        request(&mut w, action, kind);
        // An extra command while the OS owns input cannot stack another picker.
        w.act(A::File(F::ImportLibrary));
        assert_eq!(w.rt.file_dialog().unwrap().0, kind);
        answer(&mut w, None);
        assert!(w.rt.state.panels.host.is_none());
    }
    let options = request(&mut w, F::ChoosePluginFallback, Folder);
    assert!(options.filters.is_empty() && options.file_name.is_none());
    answer(&mut w, Some(root.clone()));
    assert_eq!(w.rt.state.m.host.fallback_directory.as_ref(), Some(&root));
    let options = request(&mut w, F::SaveAs, Save);
    assert_eq!(options.file_name.as_deref(), Some("Untitled.lrs"));
    assert_eq!(options.filters[0].1, ["lrs"]);
    assert_eq!(options.filters[1].1, ["circ"]);
    answer(&mut w, Some(root.join("untitled")));
    let saved = root.join("untitled.lrs");
    assert_eq!(w.rt.state.doc.path.as_ref(), Some(&saved));
    assert!(fs::read(saved).unwrap().starts_with(b"LRS\0"));
    let options = request(&mut w, F::Open, Open);
    assert_eq!(options.filters[0].1, ["lrs", "circ", "lrsb"]);
    answer(&mut w, Some(example(0)));
    w.until(|s| !s.session.loading());
    assert_eq!(w.rt.state.doc.path, Some(example(0)));
    w.close();
}

#[test]
fn native_picker_filters_extensions_and_replace_guards() {
    let temp = Temp::new();
    let root = temp.0.canonicalize().unwrap();
    let mut w = TestWindow::new(0);
    w.rt.state.m.settings.files.file_dialog = FileDialogMode::System;
    for (action, extension) in [
        (F::LoadPlugin, "wasm"),
        (F::ImportLibrary, "circ"),
        (F::Settings(SettingsFileAction::Import), "json"),
    ] {
        assert_eq!(request(&mut w, action, Open).filters[0].1, [extension]);
        answer(&mut w, None);
    }
    let options = request(&mut w, F::Settings(SettingsFileAction::Export), Save);
    assert_eq!(options.filters[0].1, ["json"]);
    answer(&mut w, Some(root.join("settings")));
    assert!(root.join("settings.json").is_file());
    w.click("dismiss");
    w.act(A::File(F::ExportImage));
    w.rt.invalidate();
    w.frame(None);
    w.image_ready();
    let frame = w.image().frame();
    w.click("capture");
    w.until(|s| s.native_dialog_active());
    assert!(w.rt.state.native_dialog_active());
    assert_eq!(w.rt.file_dialog().unwrap().1.filters[0].1, ["png"]);
    let suggested = w.rt.file_dialog().unwrap().1.file_name.clone().unwrap();
    w.rt.refuse_file_dialog("No session portal");
    w.picker_ready();
    assert!(w.rt.file_dialog().is_none());
    assert_eq!(w.rt.state.panels.picker().unwrap().filename, suggested);
    w.click("cancel");
    w.image_ready();
    assert_eq!(w.image().frame(), frame);
    w.click("capture");
    w.until(|s| s.native_dialog_active());
    answer(&mut w, None);
    w.image_ready();
    assert_eq!(w.image().frame(), frame);
    w.click("capture");
    w.until(|s| s.native_dialog_active());
    answer(&mut w, Some(root.join("view")));
    assert!(root.join("view.png").is_file());
    w.click("dismiss");
    let existing = root.join("existing.lrs");
    fs::write(&existing, "original").unwrap();
    request(&mut w, F::SaveAs, Save);
    answer(&mut w, Some(root.join("existing")));
    assert!(matches!(w.rt.state.panels.host, Some(H::Replace(_))));
    w.dialog_shell(&["cancel", "replace"]);
    w.key(Key::Tab, Mods::NONE);
    w.key(Key::Enter, Mods::NONE);
    assert_eq!(fs::read(&existing).unwrap(), b"original");
    w.click("cancel");
    request(&mut w, F::SaveAs, Save);
    answer(&mut w, Some(existing.clone()));
    assert!(w.rt.state.panels.host.is_none());
    assert!(fs::read(&existing).unwrap().starts_with(b"LRS\0"));
    request(&mut w, F::SaveAs, Save);
    w.rt.resolve_save_file_dialog(Some(rune::SaveFileChoice {
        path: root.join("legacy"),
        filter_index: Some(1),
    }))
    .unwrap();
    w.until(|s| !s.native_dialog_active());
    assert!(
        matches!(&w.rt.state.panels.host, Some(H::ConfirmLegacy(path)) if path.ends_with("legacy.circ"))
    );
    w.click("cancel");
    request(&mut w, F::Open, Open);
    answer(&mut w, Some(root.join("not-a-project.json")));
    w.picker_ready();
    assert!(w.rt.state.panels.picker().unwrap().error.is_some());
    w.click("cancel");
    w.close();
}

#[test]
fn native_picker_memory_import_and_export() {
    let temp = Temp::new();
    let root = temp.0.canonicalize().unwrap();
    let mut circuit = slew_core::Circuit::default();
    let id = circuit.add_component(Component::new(Kind::Rom, Point::new(250, 150)));
    let mut w = fixture("native-memory", &Project::single("Memory", circuit));
    w.rt.state.m.settings.files.file_dialog = FileDialogMode::System;
    w.act(A::Dialog(D::Memory { placing: false, id }));
    let path = root.join("input.hex");
    fs::write(&path, "v2.0 raw\nAA 12").unwrap();
    w.click("import");
    w.frame(None);
    assert_eq!(w.rt.file_dialog().unwrap().0, Open);
    answer(&mut w, Some(path));
    assert_eq!(w.rt.state.panels.hex.word, "AA");
    w.click("exportMemory");
    w.frame(None);
    let (kind, options) = w.rt.file_dialog().unwrap();
    assert_eq!(kind, Save);
    assert_eq!(options.filters[0].1, ["hex"]);
    answer(&mut w, Some(root.join("output")));
    let text = fs::read_to_string(root.join("output.hex")).unwrap();
    assert_eq!(slew_file::parse_hex(&text, 8, 8).unwrap().get(0), 0xaa);
    w.click("dismiss");
    w.close();
}

#[test]
fn library_browser_windows_long_results_and_restores_each_tab_at_narrow_width() {
    use slew_app::dialogs::libraries::WINDOW;
    use slew_editor::{Density, UiScale};
    let temp = Temp::new();
    let root = temp.0.canonicalize().unwrap();
    let mut source = Project::default();
    source.main_circuit_mut().circuit.agent_ids.circuit = Some(100);
    source.main_circuit_mut().name = "模块 Ω".into();
    let bytes = slew_file::serialize_native(&source).unwrap();
    for i in 0..WINDOW + 3 {
        fs::write(
            root.join(format!("組件 kit{i:02} {}.lrs", "Ω".repeat(45))),
            &bytes,
        )
        .unwrap();
    }
    let mut w = TestWindow::with_state(State::new(None, None));
    w.until(|s| !s.session.loading());
    w.rt.state
        .m
        .host
        .libraries
        .directories
        .push(root.to_string_lossy().into_owned());
    w.act(A::File(F::ManageLibraries));
    w.until(|s| !s.session.loading());
    assert!(w.rt.a11y_json().contains("This project has no libraries."));
    w.click("browse");
    w.until(|s| !s.session.loading());
    assert!(matches!(&w.rt.state.panels.host,Some(H::Libraries(m)) if m.visible().len()==WINDOW));
    for language in Language::ALL {
        for (size, ui_scale, density, theme) in [
            (
                (720., 480.),
                UiScale::P150,
                Density::Comfortable,
                ThemeMode::Dark,
            ),
            (
                (1280., 800.),
                UiScale::P100,
                Density::Comfortable,
                ThemeMode::Light,
            ),
            (
                (1600., 1000.),
                UiScale::P80,
                Density::Compact,
                ThemeMode::Dark,
            ),
        ] {
            w.rt.update(|s, _| {
                s.m.apply_settings(slew_editor::Settings {
                    language,
                    ui_scale,
                    density,
                    theme,
                    reduce_motion: true,
                    ..Default::default()
                })
            });
            w.rt.set_viewport(size, 1.);
            w.frame(None);
            w.dialog_shell(&["confirm"]);
            for key in ["browse", "install", "nextPage", "add"] {
                w.compact_dialog_action(key);
            }
            let [x, y, width, height] = w.rt.presented("dialog").unwrap().0;
            for key in ["librarySearch", "install", "nextPage", "browseList"] {
                let [left, top, wide, tall] = w.rt.presented(key).unwrap().0;
                assert!(
                    left >= x
                        && top >= y
                        && left + wide <= x + width + 0.5
                        && top + tall <= y + height + 0.5
                        && tall > 10.,
                    "{key} {size:?} {language:?}: {:?}",
                    [left, top, wide, tall]
                );
            }
            assert!(
                w.rt.a11y_json()
                    .contains(language.translate("Configured directory"))
            );
        }
    }
    w.rt.update(|_, tx| tx.scroll_to_instant("browseList", 0., 300.));
    w.frame(None);
    w.frame(None);
    assert!(matches!(&w.rt.state.panels.host,Some(H::Libraries(m)) if m.scroll()>250.));
    w.click("projectLibraries");
    w.until(|s| !s.session.loading());
    w.click("browse");
    w.until(|s| !s.session.loading());
    w.frame(None);
    assert!(matches!(&w.rt.state.panels.host,Some(H::Libraries(m)) if m.scroll()>250.));
    w.click("nextPage");
    w.frame(None);
    assert!(
        matches!(&w.rt.state.panels.host, Some(H::Libraries(m)) if m.visible().len()==3 && m.first()==WINDOW && m.scroll()==0.)
    );
    for key in [
        "browseKindCircuit",
        "browseGroup-Circuit-ConfiguredDirectory",
    ] {
        assert!(w.rt.presented(key).is_some(), "{key}");
    }
    w.replace("librarySearch", "模块 kit00");
    w.frame(None);
    assert!(
        matches!(&w.rt.state.panels.host, Some(H::Libraries(m)) if m.first()==0 && m.match_count()==1)
    );
    w.click("clearLibrarySearch");
    assert!(matches!(&w.rt.state.panels.host, Some(H::Libraries(m)) if m.query().is_empty()));
    w.click("dismiss");
    w.close();
}

#[test]
fn library_and_bundle_dialogs_keep_canvas_focus_and_native_picker_continuations() {
    use slew_app::dialogs::bundle::Bundle;
    let temp = Temp::new();
    let root = temp.0.canonicalize().unwrap();
    let mut source = Project::default();
    source.main_circuit_mut().name = "Reusable".into();
    source.main_circuit_mut().circuit.agent_ids.circuit = Some(901);
    let path = root.join("Parts.lrs");
    let decoy = root.join("Alternate.lrs");
    fs::write(&decoy, slew_file::serialize_native(&source).unwrap()).unwrap();
    fs::write(root.join("broken.lrs"), "invalid").unwrap();
    fs::write(&path, slew_file::serialize_native(&source).unwrap()).unwrap();
    let mut w = TestWindow::with_state(State::new(None, None));
    w.until(|s| !s.session.loading());
    w.rt.state.m.settings.files.file_dialog = FileDialogMode::System;
    request(&mut w, F::AddLibraryDirectory, Folder);
    answer(&mut w, Some(root.clone()));
    w.act(A::Dialog(D::ProjectOptions));
    w.click("manageLibraries");
    w.until(|s| !s.session.loading());
    w.dialog_shell(&["confirm"]);
    w.compact_dialog_action("checkUpdates");
    let [dlg_x, _, dlg_w, _] = w.rt.presented("dialog").unwrap().0;
    let [check_x, check_y, check_w, _] = w.rt.presented("checkUpdates").unwrap().0;
    let [close_x, close_y, close_w, _] = w.rt.presented("dismiss").unwrap().0;
    let [tab_x, tab_y, _, _] = w.rt.presented("projectLibraries").unwrap().0;
    assert!(check_x > tab_x && check_y >= tab_y);
    assert!(((check_x + check_w) - (dlg_x + dlg_w - 20.)).abs() < 4.);
    assert!(close_x > tab_x && close_y < tab_y);
    assert!(((close_x + close_w) - (dlg_x + dlg_w - 20.)).abs() < 4.);
    w.click("browse");
    w.until(|s| !s.session.loading());
    w.dialog_shell(&["confirm"]);
    w.compact_dialog_action("install");
    let text = w.rt.a11y_json();
    for value in [
        "Reusable",
        "Browse libraries",
        "Configured directory",
        "Invalid library",
    ] {
        assert!(text.contains(value), "{value}");
    }
    let [x, y, width, _] = w.rt.presented("librarySearch").unwrap().0;
    assert!(x + width < close_x && y < tab_y);
    w.key(
        Key::Text("f".into()),
        Mods {
            ctrl: true,
            cmd: true,
            ..Mods::NONE
        },
    );
    assert!(w.rt.state.edit == Some(Edit::Panel(Input::LibraryQuery)));
    w.key(Key::Text("PARTS Reusable".into()), Mods::NONE);
    w.key(Key::Enter, Mods::NONE);
    assert!(w.rt.state.m.project().circuit_libraries.is_empty());
    assert!(!w.rt.state.session.loading());
    assert!(w.rt.a11y_json().contains("Clear search"));
    w.key(Key::Tab, Mods::NONE);
    w.rt.update(|_, tx| assert_eq!(tx.focused(), Some("projectLibraries")));
    w.key(
        Key::Tab,
        Mods {
            shift: true,
            ..Mods::NONE
        },
    );
    assert!(w.rt.state.edit == Some(Edit::Panel(Input::LibraryQuery)));
    w.click("install");
    w.frame(None);
    assert_eq!(w.rt.file_dialog().unwrap().0, Open);
    answer(&mut w, None);
    assert!(
        matches!(&w.rt.state.panels.host,Some(H::Libraries(m)) if m.query()=="PARTS Reusable" && m.list_key()==Some("browseList") && m.match_count()==1)
    );
    w.compact_dialog_action("add");
    w.click("add");
    w.click("confirm");
    assert!(matches!(&w.rt.state.panels.host,Some(H::Libraries(m)) if m.query()=="PARTS Reusable"));
    w.until(|s| !s.session.loading());
    w.dialog_shell(&["confirm"]);
    assert!(
        matches!(&w.rt.state.panels.host,Some(H::Libraries(m)) if m.query()=="PARTS Reusable" && m.notice.as_ref().unwrap().contains("Applied 1 library change."))
    );
    assert_eq!(w.rt.state.m.project().circuit_libraries[0].id, "parts");
    w.replace("librarySearch", "unmatched 你好");
    assert!(w.rt.a11y_json().contains("No matching libraries."));
    assert!(w.rt.presented("add").is_none());
    w.compact_dialog_action("clearMatches");
    w.click("clearMatches");
    assert!(w.rt.presented("add").is_some());
    w.replace("librarySearch", "PARTS");
    w.click("projectLibraries");
    w.until(|s| !s.session.loading());
    assert!(
        matches!(&w.rt.state.panels.host,Some(H::Libraries(m)) if m.query()=="PARTS" && m.match_count()==1)
    );
    let original = w.rt.state.m.project().clone();
    let bytes = fs::read(&path).unwrap();
    source.main_circuit_mut().name = "Version two".into();
    fs::write(&path, slew_file::serialize_native(&source).unwrap()).unwrap();
    w.click("checkUpdates");
    w.until(|s| !s.session.loading());
    for escape in [false, true] {
        w.click("preview");
        w.until(|s| !s.session.loading());
        w.dialog_shell(&["back", "applyUpdate"]);
        w.key(Key::Tab, Mods::NONE);
        w.key(Key::Tab, Mods::NONE);
        w.rt.update(|_, tx| assert_eq!(tx.focused(), Some("applyUpdate")));
        w.key(Key::Enter, Mods::NONE);
        w.dialog_shell(&["back", "applyUpdate"]);
        if escape {
            w.key(Key::Escape, Mods::NONE);
        } else {
            w.click("back");
        }
        w.until(|s| !s.session.loading());
        w.dialog_shell(&["confirm"]);
        assert_eq!(w.rt.state.m.project(), &original);
    }
    fs::write(&path, bytes).unwrap();
    w.key(
        Key::Command('f'),
        Mods {
            ctrl: true,
            cmd: true,
            ..Mods::NONE
        },
    );
    w.rt.ime(Ime::Preedit("测".into(), None, vec![]));
    w.key(Key::Escape, Mods::NONE);
    assert!(matches!(&w.rt.state.panels.host,Some(H::Libraries(m)) if m.query()=="PARTS"));
    w.rt.ime(Ime::Disabled);
    w.key(Key::Escape, Mods::NONE);
    assert!(w.rt.state.panels.host.is_none());
    w.frame(None);
    let id =
        w.rt.state
            .m
            .project()
            .circuits
            .iter()
            .find(|c| c.is_read_only())
            .unwrap()
            .id;
    w.click("circuits");
    assert!(w.rt.presented("librariesHeading").is_some());
    assert!(w.rt.presented("pluginsHeading").is_none());
    w.click("components");
    assert!(w.rt.presented("pluginsHeading").is_some());
    assert!(w.rt.presented("librariesHeading").is_none());
    w.key(
        Key::Command('f'),
        Mods {
            cmd: true,
            ctrl: true,
            ..Mods::NONE
        },
    );
    assert!(w.rt.state.edit == Some(Edit::Catalogue));
    w.key(Key::Text("Reusable".into()), Mods::NONE);
    assert!(w.rt.presented(&format!("circuit{id}")).is_some());
    w.key(Key::Down, Mods::NONE);
    w.key(Key::Enter, Mods::NONE);
    assert_eq!(w.rt.state.m.active_circuit(), id);
    let [_, top, _, height] = w.rt.presented("libraryBanner").unwrap().0;
    assert!(height > 0. && w.rt.presented("canvas").unwrap().0[1] >= top + height - 1.);
    w.click("detachLocal");
    assert!(w.rt.presented("libraryBanner").is_none());
    w.act(A::Command(C::Undo));
    assert!(w.rt.presented("libraryBanner").is_some());
    // Restoring a detached source schedules resolution. Let the file worker
    // publish that revision before asking it to start the bundle workflow.
    w.until(|s| !s.session.loading());
    w.act(A::File(F::ExportBundle));
    w.dialog_shell(&["exportBundle"]);
    assert!(
        w.rt.elements()
            .iter()
            .any(|n| n.key.as_deref() == Some("exportBundle") && n.disabled)
    );
    w.key(
        Key::Tab,
        Mods {
            shift: true,
            ..Mods::NONE
        },
    );
    w.rt.update(|_, tx| assert_eq!(tx.focused(), Some("includeSources")));
    w.key(Key::Tab, Mods::NONE);
    w.rt.update(|_, tx| assert_eq!(tx.focused(), Some("dismiss")));
    w.click("includeSources");
    w.click("chooseDestination");
    assert_eq!(w.rt.file_dialog().unwrap().0, Save);
    let target = root.join("parts.lrsb");
    answer(&mut w, Some(target.clone()));
    w.click("exportBundle");
    w.until(|s| !s.session.loading());
    assert!(target.is_file());
    w.click("dismiss");
    request(&mut w, F::ImportBundle, Open);
    answer(&mut w, Some(target));
    w.until(|s| !s.session.loading());
    assert!(
        matches!(&w.rt.state.panels.host,Some(H::Bundle(Bundle::Import{summary,..})) if summary.circuit_libraries.len()==1)
    );
    w.dialog_shell(&["importBundle"]);
    assert!(
        w.rt.elements()
            .iter()
            .any(|n| n.key.as_deref() == Some("importBundle") && n.disabled)
    );
    w.click("global");
    w.click("chooseDestination");
    assert_eq!(w.rt.file_dialog().unwrap().0, Folder);
    answer(&mut w, None);
    assert!(matches!(
        &w.rt.state.panels.host,
        Some(H::Bundle(Bundle::Import { global: true, .. }))
    ));
    w.click("local");
    w.click("chooseDestination");
    answer(&mut w, Some(root.clone()));
    w.click("importBundle");
    w.dialog_shell(&["openImported"]);
    w.click("openImported");
    w.click("discard");
    w.until(|s| !s.session.loading());
    assert_eq!(w.rt.state.doc.path, Some(root.join("Untitled.lrs")));
    assert!(
        w.rt.state
            .m
            .project()
            .circuits
            .iter()
            .any(|c| c.is_read_only())
    );
    w.close();
}

#[test]
fn project_removal_guards_keyboard_and_restores_native_and_wasm_libraries() {
    use slew_editor::{Density, UiScale};
    let temp = Temp::new();
    let root = temp.0.canonicalize().unwrap();
    let mut source = Project::default();
    source.main_circuit_mut().name = "Reusable".into();
    source.main_circuit_mut().circuit.agent_ids.circuit = Some(901);
    let file = root.join("Parts.lrs");
    let bytes = slew_file::serialize_native(&source).unwrap();
    fs::write(&file, &bytes).unwrap();
    let plugin = root.join("tools.wasm");
    let wasm = slew_plugin_fixtures::keyboard();
    fs::write(&plugin, wasm).unwrap();
    let mut w = TestWindow::with_state(State::new(None, None));
    w.until(|s| !s.session.loading());
    w.rt.state.m.settings.files.file_dialog = FileDialogMode::System;
    request(&mut w, F::LoadPlugin, Open);
    answer(&mut w, Some(plugin.clone()));
    w.until(|s| !s.session.loading());
    assert_eq!(w.rt.state.m.libraries.len(), 1);
    w.rt.state
        .m
        .host
        .libraries
        .directories
        .push(root.to_string_lossy().into_owned());
    w.act(A::File(F::ManageLibraries));
    w.until(|s| !s.session.loading());
    w.click("browse");
    w.until(|s| !s.session.loading());
    w.replace("librarySearch", "Parts.lrs");
    w.click("add");
    w.click("confirm");
    w.until(|s| !s.session.loading());
    w.click("projectLibraries");
    w.until(|s| !s.session.loading());
    let before = w.rt.state.m.project().clone();
    let target = before.named("Parts::Reusable").unwrap().id;
    for escape in [false, true] {
        w.compact_dialog_action("removeLibrary");
        w.click("removeLibrary");
        w.frame(None);
        w.dialog_shell(&["discardChanges", "confirm"]);
        assert!(w.rt.a11y_json().contains("Pending removal"));
        w.compact_dialog_action("undoChange");
        if escape {
            w.key(Key::Escape, Mods::NONE);
            w.frame(None);
            w.dialog_shell(&["cancel", "discardClose"]);
            w.click("cancel");
            w.click("discardChanges");
        } else {
            w.click("dismiss");
            w.frame(None);
            w.dialog_shell(&["cancel", "discardClose"]);
            w.rt.update(|_, tx| assert_eq!(tx.focused(), Some("cancel")));
            w.key(Key::Tab, Mods::NONE);
            w.rt.update(|_, tx| assert_eq!(tx.focused(), Some("discardClose")));
            w.key(Key::Enter, Mods::NONE);
            w.dialog_shell(&["cancel", "discardClose"]);
            w.key(Key::Escape, Mods::NONE);
            w.click("undoChange");
        }
        w.until(|s| !s.session.loading());
        assert!(matches!(&w.rt.state.panels.host, Some(H::Libraries(m))
            if m.list_key()==Some("projectList") && m.query()=="Parts.lrs" && m.match_count()==1 && m.pending_count()==0));
        assert_eq!(w.rt.state.m.project(), &before);
    }
    w.click("removeLibrary");
    w.click("confirm");
    w.until(|s| !s.session.loading());
    assert!(w.rt.a11y_json().contains("Applied 1 library change."));
    assert!(w.rt.state.m.project().circuit_libraries.is_empty());
    assert_eq!(w.rt.state.m.libraries.len(), 1);
    w.click("dismiss");
    w.act(A::Command(C::Undo));
    w.until(|s| !s.session.loading());
    assert_eq!(w.rt.state.m.project(), &before);
    w.act(A::File(F::ManageLibraries));
    w.until(|s| !s.session.loading());
    w.replace("librarySearch", "tools.wasm");
    w.click("removeLibrary");
    w.dialog_shell(&["discardChanges", "confirm"]);
    w.click("confirm");
    w.until(|s| !s.session.loading());
    assert!(w.rt.state.m.libraries.is_empty());
    assert!(w.rt.state.m.project().plugin_sources.is_empty());
    w.click("dismiss");
    w.act(A::Command(C::Undo));
    w.until(|s| !s.session.loading());
    assert_eq!(w.rt.state.m.project(), &before);
    assert_eq!(w.rt.state.m.libraries.len(), 1);

    w.act(A::Tool(Tool::Place(Kind::Subcircuit(target))));
    w.rt.update(|s, _| {
        s.m.editor.place(Point::new(120, 100));
        s.sync(Trigger::Workspace);
    });
    let placed = w.rt.state.m.project().clone();
    w.act(A::File(F::ManageLibraries));
    w.until(|s| !s.session.loading());
    w.replace("librarySearch", "Parts");
    w.click("removeLibrary");
    w.frame(None);
    assert!(!w.rt.a11y_json().contains("Instances in use 1"));
    w.click("confirm");
    w.until(|s| !s.session.loading());
    assert!(w.rt.a11y_json().contains("Instances in use 1"));
    assert_eq!(w.rt.state.m.project(), &placed);
    for language in Language::ALL {
        for (size, scale, density, theme) in [
            (
                (720., 480.),
                UiScale::P150,
                Density::Comfortable,
                ThemeMode::Dark,
            ),
            (
                (1280., 800.),
                UiScale::P100,
                Density::Comfortable,
                ThemeMode::Light,
            ),
            (
                (1600., 1000.),
                UiScale::P80,
                Density::Compact,
                ThemeMode::Dark,
            ),
        ] {
            w.rt.update(|s, _| {
                s.m.apply_settings(slew_editor::Settings {
                    language,
                    ui_scale: scale,
                    density,
                    theme,
                    reduce_motion: true,
                    ..Default::default()
                })
            });
            w.rt.set_viewport(size, 1.);
            w.frame(None);
            w.dialog_shell(&["discardChanges", "confirm"]);
            w.compact_dialog_action("undoChange");
            w.compact_dialog_action("relink");
            assert!(w.rt.a11y_json().contains(language.translate("Confirm")));
            assert!(
                w.rt.a11y_json()
                    .contains(language.translate("Discard changes"))
            );
        }
    }
    w.rt.update(|s, _| s.m.apply_settings(Default::default()));
    w.frame(None);
    w.click("detach");
    w.click("confirm");
    w.until(|s| !s.session.loading());
    assert_eq!(w.rt.state.m.project().main_circuit(), placed.main_circuit());
    assert!(
        !w.rt
            .state
            .m
            .project()
            .circuit(target)
            .unwrap()
            .is_read_only()
    );
    w.click("dismiss");
    w.act(A::Command(C::Undo));
    w.until(|s| !s.session.loading());
    assert_eq!(w.rt.state.m.project(), &placed);
    assert_eq!(fs::read(file).unwrap(), bytes);
    assert_eq!(fs::read(plugin).unwrap(), wasm);
    w.close();
}

#[cfg(unix)]
#[test]
fn managed_store_deletion_guards_both_tabs_and_permanent_confirmation() {
    use slew_app::dialogs::libraries::{Page, Status};
    use slew_editor::{Density, UiScale};
    // Isolate the executable's real bundled search tier from every other
    // test. No shared package directories or user profiles are modified.
    let exe = std::env::current_exe().unwrap();
    if exe.file_name().unwrap() != "slew-store-test" {
        let dir = exe
            .parent()
            .unwrap()
            .join(format!("store-test-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let private = Temp(dir);
        let binary = private.path("slew-store-test");
        fs::hard_link(exe, &binary).unwrap();
        let test = std::thread::current().name().unwrap().to_owned();
        let result = std::process::Command::new(binary)
            .args(["--exact", &test, "--nocapture"])
            .output()
            .unwrap();
        assert!(
            result.status.success() && String::from_utf8_lossy(&result.stdout).contains("1 passed"),
            "{}\n{}",
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        );
        return;
    }
    let bundled = exe.parent().unwrap().join("libraries");
    fs::create_dir(&bundled).unwrap();
    let mut source = Project::default();
    source.main_circuit_mut().name = "Reusable".into();
    source.main_circuit_mut().circuit.agent_ids.circuit = Some(901);
    let bytes = slew_file::serialize_native(&source).unwrap();
    fs::write(bundled.join("bundled.lrs"), &bytes).unwrap();
    for language in Language::ALL {
        let temp = Temp::new();
        let root = temp.0.canonicalize().unwrap();
        let store = root.join("libraries");
        let configured = root.join("configured");
        let project = root.join("project");
        fs::create_dir_all(store.join("nested")).unwrap();
        fs::create_dir(&configured).unwrap();
        fs::create_dir(&project).unwrap();
        let document = project.join("open.lrs");
        let parts = store.join("Parts.lrs");
        let module = store.join("tools.wasm");
        for file in [
            configured.join("configured.lrs"),
            project.join("neighbor.lrs"),
            store.join("nested/nested.lrs"),
            document.clone(),
            parts.clone(),
        ] {
            fs::write(file, &bytes).unwrap();
        }
        let wasm = slew_plugin_fixtures::keyboard();
        fs::write(&module, wasm).unwrap();
        for dir in [&project, &configured, &bundled] {
            fs::write(dir.join("invalid.wasm"), b"invalid").unwrap();
        }

        let mut m = slew_app::WorkspaceState::default();
        let prefs = slew_app::Preferences::at(Some(root.join("preferences.json")), &mut m);
        m.apply_settings(slew_editor::Settings {
            language,
            reduce_motion: true,
            ..Default::default()
        });
        m.host
            .libraries
            .directories
            .push(configured.display().to_string());
        let host = crate::window::Host::new(prefs.initial_window(&m), &[], false);
        let mut w =
            TestWindow::with_state(State::start(Some(document.clone()), None, m, prefs, host));
        w.until(|s| !s.session.loading());
        w.act(A::File(F::ManageLibraries));
        w.until(|s| !s.session.loading());
        w.click("browse");
        w.until(|s| !s.session.loading());
        let nodes = w.rt.elements();
        let headers = nodes
            .iter()
            .filter_map(|n| n.key.as_deref())
            .filter(|key| key.starts_with("browseKind") || key.starts_with("browseGroup-"))
            .collect::<Vec<_>>();
        assert_eq!(
            headers,
            [
                "browseKindCircuit",
                "browseGroup-Circuit-Project",
                "browseGroup-Circuit-UserStore",
                "browseGroup-Circuit-ConfiguredDirectory",
                "browseGroup-Circuit-Bundled",
                "browseKindPlugin",
                "browseGroup-Plugin-Project",
                "browseGroup-Plugin-UserStore",
                "browseGroup-Plugin-ConfiguredDirectory",
                "browseGroup-Plugin-Bundled",
            ]
        );
        for heading in ["Circuit libraries", "Wasm plugins"] {
            assert!(w.rt.a11y_json().contains(language.translate(heading)));
        }
        for (query, origin) in [
            ("configured.lrs", "Configured directory"),
            ("neighbor.lrs", "Project"),
            ("open.lrs", "Project"),
            ("bundled.lrs", "Bundled"),
            ("nested.lrs", "User store"),
        ] {
            w.replace("librarySearch", query);
            assert!(
                matches!(&w.rt.state.panels.host, Some(H::Libraries(m)) if m.match_count()==1),
                "{query}"
            );
            assert!(w.rt.a11y_json().contains(language.translate(origin)));
            assert!(w.rt.presented("deleteFromStore").is_none(), "{query}");
        }
        w.replace("librarySearch", "tools.wasm");
        assert!(w.rt.presented("browseKindCircuit").is_none());
        assert!(w.rt.presented("browseGroup-Plugin-Project").is_none());
        assert!(w.rt.presented("browseGroup-Plugin-UserStore").is_some());
        w.compact_dialog_action("add");
        w.compact_dialog_action("deleteFromStore");
        w.click("add");
        w.click("confirm");
        w.until(|s| !s.session.loading());
        w.click("deleteFromStore");
        w.dialog_shell(&["discardChanges", "confirm"]);
        assert!(w.rt.presented("libraryError").is_none());
        w.click("confirm");
        w.until(|s| !s.session.loading());
        assert!(w.rt.presented("libraryError").is_some());
        assert!(w.rt.a11y_json().contains(module.to_str().unwrap()));
        w.until(|s| !s.shell.library_focus);
        w.reveal("browseList", "undoChange");
        w.click("undoChange");
        assert!(matches!(&w.rt.state.panels.host, Some(H::Libraries(m)) if m.pending_count()==0));
        w.until(|s| !s.shell.library_focus);
        w.replace("librarySearch", "Parts.lrs");
        assert!(
            matches!(&w.rt.state.panels.host, Some(H::Libraries(m)) if m.query()=="Parts.lrs" && m.match_count()==1)
        );
        w.reveal("browseList", "add");
        w.click("add");
        assert!(matches!(&w.rt.state.panels.host, Some(H::Libraries(m)) if m.pending_count()==1));
        w.click("confirm");
        w.until(|s| !s.session.loading());
        let before = w.rt.state.m.project().clone();
        if let Some(H::Libraries(m)) = &w.rt.state.panels.host {
            assert_eq!(m.error, None);
            assert_eq!(m.pending_count(), 0);
        }
        assert_eq!(before.circuit_libraries.len(), 1);
        assert_eq!(before.plugin_sources.len(), 1);
        for how in ["cancel", "escape", "dismiss", "confirmDelete"] {
            w.compact_dialog_action("deleteFromStore");
            w.click("deleteFromStore");
            w.click("confirm");
            w.until(|s| !s.session.loading());
            w.dialog_shell(&["cancel", "confirmDelete"]);
            w.rt.update(|_, tx| assert_eq!(tx.focused(), Some("cancel")));
            assert!(w.rt.presented("offlineWarning").is_some());
            assert!(w.rt.presented("permanent").is_some());
            assert!(w.rt.a11y_json().contains(parts.to_str().unwrap()));
            assert!(
                w.rt.a11y_json()
                    .contains(language.translate("Apply changes"))
            );
            w.key(Key::Tab, Mods::NONE);
            w.rt.update(|_, tx| assert_eq!(tx.focused(), Some("confirmDelete")));
            w.key(Key::Enter, Mods::NONE);
            w.dialog_shell(&["cancel", "confirmDelete"]);
            assert!(parts.exists());
            if how == "confirmDelete" {
                w.rt.update(|s, _| {
                    s.m.apply_settings(slew_editor::Settings {
                        language,
                        ui_scale: UiScale::P150,
                        density: Density::Comfortable,
                        reduce_motion: true,
                        ..Default::default()
                    })
                });
                w.rt.set_viewport((720., 480.), 1.);
                w.frame(None);
                w.dialog_shell(&["cancel", "confirmDelete"]);
            }
            if how == "escape" {
                w.key(Key::Escape, Mods::NONE);
            } else {
                w.click(how);
            }
            // Completing the scan schedules focus restoration for the next
            // Rune poll, after the replacement list has registered its rows.
            w.until(|s| !s.session.loading() && !s.shell.library_focus);
            assert!(matches!(&w.rt.state.panels.host, Some(H::Libraries(m))
                if m.list_key()==Some("browseList") && m.query()=="Parts.lrs"
                && m.match_count()==usize::from(how!="confirmDelete")));
            assert_eq!(parts.exists(), how != "confirmDelete");
            assert_eq!(w.rt.state.m.project(), &before);
            if how != "confirmDelete" {
                w.rt.update(|s, tx| {
                    assert_eq!(
                        tx.focused(),
                        Some("undoChange"),
                        "{language:?} {how} {:?}",
                        s.panels.ring.target()
                    )
                });
                w.click("undoChange");
            }
        }
        w.click("projectLibraries");
        w.until(|s| !s.session.loading());
        assert!(matches!(&w.rt.state.panels.host, Some(H::Libraries(m))
            if matches!(&m.page, Page::Project(rows) if rows.iter().any(|r| r.status == Status::Offline))
            && m.query()=="Parts.lrs"));
        assert_eq!(fs::read(&module).unwrap(), wasm);
        assert_eq!(fs::read(&document).unwrap(), bytes);
        w.click("dismiss");
        w.close();
    }
}

#[test]
fn repository_fetch_search_and_install_keep_the_manager_open() {
    use slew_app::{
        dialogs::libraries::{Page, RepositoryStatus},
        test_support::repository::Server,
    };
    use slew_editor::UiScale;
    let module = slew_plugin_fixtures::keyboard();
    for language in Language::ALL {
        let root = Temp::new();
        let mut m = slew_app::WorkspaceState::default();
        let prefs = slew_app::Preferences::at(Some(root.path("preferences.json")), &mut m);
        m.settings.language = language;
        m.settings.reduce_motion = true;
        m.host
            .libraries
            .repositories
            .push("maker/modules@v2".into());
        let host = crate::window::Host::new(prefs.initial_window(&m), &[], false);
        let mut w = TestWindow::with_state(State::start(None, None, m, prefs, host));
        let server = Server::new(module);
        w.until(|s| !s.session.loading());
        w.rt.state.session.allow_loopback_repositories();
        w.act(A::File(F::ManageLibraries));
        w.until(|s| !s.session.loading());
        w.click("repositories");
        w.until(|s| !s.session.loading());
        w.dialog_shell(&["confirm"]);
        for (i, reference) in ["Zebraine/slew-plugins", "maker/modules@v2"]
            .iter()
            .enumerate()
        {
            w.compact_dialog_action(&format!("toggleRepository{i}"));
            let expand = language.translate("Expand {}").replace("{}", reference);
            assert!(w.rt.a11y_json().contains(&expand), "{expand}");
        }
        assert!(w.rt.presented("download").is_none());
        assert!(w.rt.presented("refreshRepository0").is_none());
        let url = server.url("slew-plugins.json");
        w.replace("repositoryRef", &url);
        assert!(matches!(&w.rt.state.panels.host, Some(H::Libraries(m)) if m.reference() == url));
        assert!(w.rt.state.edit == Some(Edit::Panel(Input::RepositoryRef)));
        assert_eq!(server.requests(), 0);
        server.pause(true);
        w.key(Key::Enter, Mods::NONE);
        w.until(|s| !s.session.loading() || server.requests() == 1);
        assert_eq!(server.requests(), 1);
        w.compact_dialog_action("cancelRepository");
        assert!(
            w.rt.a11y_json()
                .contains(language.translate("Fetching manifest…"))
        );
        w.reveal("repositoryList", "cancelRepository");
        w.click("cancelRepository");
        assert!(!w.rt.state.session.loading());
        server.pause(false);
        w.until(|s| !s.shell.library_focus);
        w.click("toggleRepository2");
        assert!(w.rt.presented("refreshRepository2").is_none());
        w.click("toggleRepository2");
        w.until(|s| !s.session.loading() && !s.shell.library_focus);
        assert_eq!(server.requests(), 2);
        assert!(matches!(&w.rt.state.panels.host,Some(H::Libraries(m)) if m.total()==3));
        assert!(
            w.rt.a11y_json()
                .contains(&language.translate("Collapse {}").replace("{}", &url))
        );
        assert!(w.rt.elements().iter().any(|node| {
            node.key.as_deref() == Some("download") && node.path.contains("/repositoryCard2/")
        }));
        w.click("toggleRepository2");
        assert!(w.rt.presented("download").is_none());
        w.click("toggleRepository2");
        assert!(!w.rt.state.session.loading());
        assert!(w.rt.presented("download").is_some());
        assert_eq!(server.requests(), 2);
        w.click("refreshRepository2");
        w.until(|s| !s.session.loading() && !s.shell.library_focus);
        assert_eq!(server.requests(), 3);
        w.key(
            Key::Command('f'),
            Mods {
                cmd: true,
                ctrl: true,
                ..Mods::NONE
            },
        );
        assert!(w.rt.state.edit == Some(Edit::Panel(Input::LibraryQuery)));
        w.key(Key::Text("future".into()), Mods::NONE);
        let text = w.rt.a11y_json();
        for term in [language.translate("Incompatible"), "ABI 6", "999.0.0"] {
            assert!(text.contains(term), "{term}");
        }
        assert!(w.rt.presented("download").is_none());
        w.replace("librarySearch", "交互输入 org.slew.input");
        let name = if language == Language::English {
            "Interactive Input"
        } else {
            "交互输入"
        };
        assert!(w.rt.a11y_json().contains(name));
        for (viewport, scale) in [
            ((1280., 800.), UiScale::P100),
            ((1600., 1000.), UiScale::P80),
            ((720., 480.), UiScale::P150),
        ] {
            w.rt.update(|s, _| {
                let mut settings = s.m.settings.clone();
                settings.ui_scale = scale;
                s.m.apply_settings(settings)
            });
            w.rt.set_viewport(viewport, 1.);
            w.frame(None);
            w.dialog_shell(&["confirm"]);
            for key in [
                "repositories",
                "fetch",
                "download",
                "stageProject",
                "toggleRepository0",
                "toggleRepository1",
                "toggleRepository2",
                "refreshRepository2",
            ] {
                w.compact_dialog_action(key);
            }
            let [x, y, width, height] = w.rt.presented("dialog").unwrap().0;
            for key in ["librarySearch", "repositoryRef", "fetch", "repositoryList"] {
                let [left, top, wide, tall] = w.rt.presented(key).unwrap().0;
                assert!(
                    left >= x
                        && top >= y
                        && left + wide <= x + width + 0.5
                        && top + tall <= y + height + 0.5
                        && tall > 10.,
                    "{key} {viewport:?} {language:?} {:?}",
                    [left, top, wide, tall]
                );
            }
            w.reveal("repositoryList", "download");
            w.visible_in("repositoryList", "download");
        }
        assert_eq!(server.requests(), 3);
        let before = w.rt.state.m.project().clone();
        server.pause(true);
        w.click("download");
        assert_eq!(server.requests(), 3);
        w.dialog_shell(&["discardChanges", "confirm"]);
        w.click("confirm");
        w.until(|s| !s.session.loading() || server.requests() == 4);
        assert_eq!(server.requests(), 4);
        assert!(
            w.rt.a11y_json()
                .contains(language.translate("Downloading…"))
        );
        server.pause(false);
        w.until(|s| !s.session.loading());
        w.dialog_shell(&["confirm"]);
        assert!(matches!(&w.rt.state.panels.host,Some(H::Libraries(m))
            if matches!(&m.page,Page::Repositories) && m.repositories[2].rows[1].status==RepositoryStatus::Installed
            && m.notice.as_deref()==Some(language.translate("Applied 1 library change."))));
        assert!(w.rt.presented("download").is_none());
        assert!(w.rt.a11y_json().contains(language.translate("Installed")));
        assert_eq!(w.rt.state.m.project(), &before);
        assert!(!w.rt.state.m.editor.can_undo());
        assert_eq!(fs::read(root.path("libraries/input.wasm")).unwrap(), module);
        w.click("browse");
        w.until(|s| !s.session.loading());
        w.reveal("browseList", "add");
        w.click("add");
        w.click("confirm");
        w.until(|s| !s.session.loading());
        assert_eq!(
            w.rt.state.m.project().plugin_sources[0].plugin,
            "org.slew.input"
        );
        assert!(w.rt.state.m.editor.can_undo());
        assert_eq!(server.requests(), 4);
        w.click("dismiss");
        w.close();
    }
}

#[test]
fn switch_a_local_plugin_instance_to_verified_repository_bytes_and_undo() {
    use slew_app::test_support::repository::Server;
    use slew_core::plugin::PluginSource;
    let remote = slew_plugin_fixtures::keyboard();
    let server = Server::new(remote);
    let mut local = remote.to_vec();
    local.extend_from_slice(&[0, 2, 1, b'x']);
    for language in Language::ALL {
        let temp = Temp::new();
        let path = temp.path("plugins/input/input.wasm");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, &local).unwrap();
        let installed = temp.path("libraries/input.wasm");
        let document = temp.path("using.lrs");
        let mut project = Project::default();
        let plugin = slew_plugin::Plugin::load(&local).unwrap();
        let component = plugin.manifest().components().remove(0);
        project.plugin_sources.push(PluginSource {
            plugin: component.plugin.clone(),
            version: component.version.clone(),
            path: "plugins/input/input.wasm".into(),
            fallback: String::new(),
        });
        let c = &mut project.main_circuit_mut().circuit;
        c.agent_ids.circuit = Some(42);
        let id = c.add_component(Component::from_plugin(component, Point::new(100, 100)));
        c.agent_ids.items.insert(id, 43);
        fs::write(&document, slew_file::serialize_native(&project).unwrap()).unwrap();
        let mut m = slew_app::WorkspaceState::default();
        let prefs = slew_app::Preferences::at(Some(temp.path("preferences.json")), &mut m);
        m.settings.language = language;
        m.settings.reduce_motion = true;
        let host = crate::window::Host::new(prefs.initial_window(&m), &[], false);
        let mut w = TestWindow::with_state(State::start(Some(document), None, m, prefs, host));
        w.until(|s| !s.session.loading());
        w.rt.state.session.allow_loopback_repositories();
        let before = w.rt.state.m.project().clone();
        assert_eq!(before.plugin_sources[0].path, path.to_str().unwrap());
        w.act(A::File(F::ManageLibraries));
        w.until(|s| !s.session.loading());
        w.compact_dialog_action("relink");
        w.click("removeLibrary");
        assert!(
            w.rt.a11y_json()
                .contains(language.translate("Pending removal"))
        );
        w.click("repositories");
        w.until(|s| !s.session.loading());
        w.replace("repositoryRef", &server.url("slew-plugins.json"));
        w.click("fetch");
        w.until(|s| !s.session.loading());
        w.replace("librarySearch", "org.slew.input");
        w.reveal("repositoryList", "stageProject");
        w.click("stageProject");
        w.dialog_shell(&["discardChanges", "confirm"]);
        assert!(
            w.rt.a11y_json()
                .contains(language.translate("Pending switch"))
        );
        assert!(!installed.exists());
        assert_eq!(w.rt.state.m.project(), &before);
        w.click("confirm");
        w.until(|s| !s.session.loading());
        assert_eq!(
            w.rt.state.m.project().plugin_sources[0].path,
            installed.to_str().unwrap()
        );
        assert_eq!(w.rt.state.m.project().circuits, before.circuits);
        assert_eq!(fs::read(&installed).unwrap(), remote);
        w.click("dismiss");
        w.act(A::Command(C::Undo));
        w.until(|s| !s.session.loading());
        assert_eq!(w.rt.state.m.project(), &before);
        assert_eq!(fs::read(&path).unwrap(), local);
        assert!(installed.exists());
        w.close();
    }
}

#[test]
fn picker_fallback_works_in_both_directions_without_looping() {
    use slew_app::dialogs::{Mode, Picker, picker::Op};
    let temp = Temp::new();
    let missing = temp.path("does-not-exist");

    // 1. Built-in initial open failure falls back to System, and picking succeeds.
    let mut w = TestWindow::with_state(State::new(None, None));
    w.use_builtin_picker();
    w.rt.update(|s, _| {
        s.present_host(H::Picker(Picker::new(Mode::Open, missing.clone(), "")));
    });
    w.until(|s| s.native_dialog_active());
    let (kind, options) = w.rt.file_dialog().unwrap();
    assert_eq!(kind, Open);
    assert!(options.directory.is_none());
    answer(&mut w, Some(example(0)));
    assert!(w.rt.state.panels.host.is_none());

    // 2. Built-in initial open failure -> System fallback -> System also fails:
    // stop cleanly on the built-in picker with the error, without re-queuing System.
    w.rt.update(|s, _| {
        s.present_host(H::Picker(Picker::new(Mode::Open, missing.clone(), "")));
    });
    w.until(|s| s.native_dialog_active());
    w.rt.refuse_file_dialog("No session portal");
    w.frame(None);
    assert!(!w.rt.state.native_dialog_active());
    assert!(w.rt.file_dialog().is_none());
    let picker = w.rt.state.panels.picker().unwrap();
    assert!(!picker.pending && picker.error.is_some());
    assert!(w.rt.presented("filename").is_some());
    w.click("cancel");

    // 3. System failure -> Built-in fallback -> Built-in also fails:
    // stop cleanly on the built-in picker with the error, without bouncing back to System.
    w.rt.state.m.settings.files.file_dialog = FileDialogMode::System;
    w.rt.update(|s, _| {
        s.present_host(H::Picker(Picker::new(Mode::Open, missing.clone(), "")));
    });
    w.until(|s| s.native_dialog_active());
    w.rt.refuse_file_dialog("No session portal");
    w.until(|s| {
        s.panels
            .picker()
            .is_some_and(|p| !p.pending && p.error.is_some())
    });
    w.frame(None);
    assert!(!w.rt.state.native_dialog_active());
    assert!(w.rt.file_dialog().is_none());
    assert!(w.rt.presented("filename").is_some());
    w.click("cancel");

    // 4. An already open Built-in picker stays in Built-in when visiting an invalid path.
    w.use_builtin_picker();
    w.act(A::File(F::Open));
    w.picker_ready();
    w.act(A::Panel(slew_app::dialogs::Event::Picker(Op::Visit(
        missing,
    ))));
    w.until(|s| {
        s.panels
            .picker()
            .is_some_and(|p| !p.pending && p.error.is_some())
    });
    w.frame(None);
    assert!(!w.rt.state.native_dialog_active());
    assert!(w.rt.file_dialog().is_none());
    w.click("cancel");
    w.close();
}
