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
    w.rt.state.m.settings.files.file_dialog = FileDialogMode::System;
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
    w.click("capture");
    w.frame(None);
    assert!(w.rt.state.native_dialog_active());
    assert_eq!(w.rt.file_dialog().unwrap().1.filters[0].1, ["png"]);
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
fn library_and_bundle_dialogs_keep_canvas_focus_and_native_picker_continuations() {
    use slew_app::dialogs::bundle::Bundle;
    let temp = Temp::new();
    let root = temp.0.canonicalize().unwrap();
    let mut source = Project::default();
    source.main_circuit_mut().name = "Reusable".into();
    source.main_circuit_mut().circuit.agent_ids.circuit = Some(901);
    let path = root.join("Parts.lrs");
    fs::write(&path, slew_file::serialize_native(&source).unwrap()).unwrap();
    let mut w = TestWindow::with_state(State::new(None, None));
    w.until(|s| !s.session.loading());
    w.rt.state.m.settings.files.file_dialog = FileDialogMode::System;
    request(&mut w, F::AddLibraryDirectory, Folder);
    answer(&mut w, Some(root.clone()));
    w.act(A::Dialog(D::ProjectOptions));
    w.click("manageLibraries");
    w.until(|s| !s.session.loading());
    w.dialog_shell(&[]);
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
    w.dialog_shell(&[]);
    w.compact_dialog_action("install");
    assert!(w.rt.a11y_json().contains("Reusable"));
    w.click("add");
    w.until(|s| !s.session.loading());
    w.dialog_shell(&[]);
    w.click("projectLibraries");
    w.until(|s| !s.session.loading());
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
        w.dialog_shell(&[]);
        assert_eq!(w.rt.state.m.project(), &original);
    }
    fs::write(&path, bytes).unwrap();
    w.click("dismiss");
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
