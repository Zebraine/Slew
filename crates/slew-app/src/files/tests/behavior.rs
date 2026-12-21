use super::super::*;
use slew_core::{Circuit, Component, Kind, Point, Project};
use slew_sim::ProjectSimulator as Simulator;

#[test]
fn library_picker_is_additive_and_failure_or_cancel_keeps_document_baseline() {
    let temp = crate::tests::support::Temp::new();
    let current = temp.path("current.circ");
    let library = temp.path("File.circ");
    let source = slew_file::serialize(&Project::default()).unwrap();
    std::fs::write(&library, &source).unwrap();
    let mut files = Files::default();
    let mut workspace = Workspace::default();
    let mut sim = Simulator::default();
    files
        .storage
        .open_legacy_fixture(workspace.project(), &current);
    let bytes = std::fs::read(&current).unwrap();
    for cancel in [true, false] {
        files.request(FileAction::ImportLibrary, &mut workspace, &mut sim);
        let dialog = files.dialog.take().unwrap();
        assert!(matches!(&dialog, Dialog::Picker(p) if p.mode == Mode::Library));
        let response = if cancel {
            Response::Cancel
        } else {
            Response::Pick(temp.path("missing.circ"))
        };
        files.respond(dialog, response, &mut workspace, &mut sim);
        assert!(!files.storage.dirty(workspace.project()));
        files.dialog = None;
    }
    files.request(FileAction::ImportLibrary, &mut workspace, &mut sim);
    let dialog = files.dialog.take().unwrap();
    files.respond(
        dialog,
        Response::Pick(library.clone()),
        &mut workspace,
        &mut sim,
    );
    assert!(!files.busy());
    assert!(files.storage.dirty(workspace.project()));
    assert_eq!(files.storage.path, Some(current.clone()));
    assert_eq!(workspace.project().circuits.len(), 2);
    assert_eq!(std::fs::read(&current).unwrap(), bytes);
    assert_eq!(std::fs::read_to_string(library).unwrap(), source);
}

#[test]
fn cancelling_save_before_new_preserves_document_and_clears_deferred_action() {
    let mut files = Files::default();
    let mut workspace = Workspace::default();
    let mut circuit = Circuit::default();
    circuit.add_component(Component::new(Kind::Pin, Point::new(100, 100)));
    let project = Project::single("unsaved", circuit);
    workspace.replace_project(project.clone());
    let mut sim = Simulator::default();
    files.request(FileAction::New, &mut workspace, &mut sim);
    let dialog = files.dialog.take().unwrap();
    assert!(matches!(dialog, Dialog::Unsaved(NextDocument::New)));
    files.respond(dialog, Response::Save, &mut workspace, &mut sim);
    let dialog = files.dialog.take().unwrap();
    assert!(matches!(dialog, Dialog::Picker(_)));
    assert!(matches!(files.after_save, Some(NextDocument::New)));
    files.respond(dialog, Response::Cancel, &mut workspace, &mut sim);
    assert!(!files.busy());
    assert!(files.after_save.is_none());
    assert_eq!(workspace.project(), &project);
    files.request(FileAction::New, &mut workspace, &mut sim);
    let dialog = files.dialog.take().unwrap();
    files.respond(dialog, Response::Discard, &mut workspace, &mut sim);
    assert_eq!(workspace.project(), &Project::default());
    assert!(!files.storage.dirty(workspace.project()));
}

#[test]
fn recent_navigation_keeps_the_chosen_target_through_dirty_save_as() {
    let temp = crate::tests::support::Temp::new();
    let target = temp.path("target.circ");
    let copy = temp.path("copy.lrs");
    let project = Project::single("remembered", Circuit::default());
    std::fs::write(&target, slew_file::serialize(&project).unwrap()).unwrap();
    let mut ws = Workspace::default();
    let mut sim = Simulator::default();
    let mut files = Files::default();
    ws.recent = vec![target.to_str().unwrap().into()];
    ws.replace_project(Project::single("unsaved", Circuit::default()));
    for answer in [Response::Cancel, Response::Save] {
        files.request(FileAction::OpenRecent(0), &mut ws, &mut sim);
        let dialog = files.dialog.take().unwrap();
        assert!(matches!(dialog, Dialog::Unsaved(NextDocument::Recent(_))));
        files.respond(dialog, answer, &mut ws, &mut sim);
        assert_eq!(ws.circuit_name(), "unsaved");
    }
    let dialog = files.dialog.take().unwrap();
    files.respond(dialog, Response::Pick(copy.clone()), &mut ws, &mut sim);
    assert_eq!(ws.circuit_name(), "remembered");
    assert_eq!(
        ws.recent(),
        &[target.to_str().unwrap(), copy.to_str().unwrap()]
    );
    files.request(FileAction::ClearRecent, &mut ws, &mut sim);
    assert!(ws.recent().is_empty());
    assert!(!files.storage.dirty(ws.project()));
}

#[test]
fn startup_honors_cli_and_reopen_and_removes_only_the_failed_entry() {
    let temp = crate::tests::support::Temp::new();
    let good = temp.path("document.circ");
    let bad = temp.path("missing.circ");
    std::fs::write(
        &good,
        slew_file::serialize(&Project::single("opened", Circuit::default())).unwrap(),
    )
    .unwrap();
    let mut ws = Workspace::default();
    let mut sim = Simulator::default();
    let mut files = Files::default();
    ws.recent = vec![bad.to_str().unwrap().into(), good.to_str().unwrap().into()];
    files.startup(None, &mut ws, &mut sim);
    assert!(!files.busy() && files.storage.path.is_none());
    let mut values = ws.preferences();
    values.workspace.reopen_last = true;
    ws.apply_settings(values);
    files.startup(None, &mut ws, &mut sim);
    assert!(matches!(files.dialog, Some(Dialog::Message { .. })));
    assert!(files.storage.path.is_none());
    assert_eq!(ws.recent(), &[good.to_str().unwrap()]);
    files.dialog = None;
    files.startup(None, &mut ws, &mut sim);
    assert_eq!(ws.circuit_name(), "opened");
    ws.recent = vec![bad.to_str().unwrap().into()];
    files.startup(Some(good.clone()), &mut ws, &mut sim);
    assert_eq!(
        ws.recent(),
        &[good.to_str().unwrap(), bad.to_str().unwrap()]
    );
    ws.recent = vec![bad.to_str().unwrap().into(), good.to_str().unwrap().into()];
    files.request(FileAction::Save, &mut ws, &mut sim);
    assert_eq!(ws.recent()[0], bad.to_str().unwrap());
}

#[test]
fn main_circuit_edits_and_navigation_preserve_input_and_track_the_file_baseline() {
    use crate::dialogs::project_options::select;
    let mut h = super::Harness::default();
    let mut project = Project::default();
    let child = project.add("second".into()).unwrap();
    let original = project.main;
    let pin = project
        .main_circuit_mut()
        .circuit
        .add_component(Component::new(Kind::Pin, Point::ZERO));
    let path = h.config_dir.path("overview.circ");
    h.files.storage.open_legacy_fixture(&project, &path);
    h.ws.replace_project(project);
    select(&mut h.ws, child, false);
    assert_eq!(h.ws.active_circuit(), child);
    assert_eq!(h.ws.project().main, original);
    assert!(!h.files.present(&h.ws).dirty);
    select(&mut h.ws, original, false);
    h.sim.synchronize(h.ws.project(), original);
    crate::test_support::apply_project(
        &mut h.sim,
        &[],
        slew_editor::SimulationAction::SetInput { id: pin, value: 1 },
    );
    for (step, main) in [child, original, child].into_iter().enumerate() {
        match step {
            0 => select(&mut h.ws, child, true),
            1 => h.ws.editor.undo(),
            _ => h.ws.editor.redo(),
        }
        h.ws.editor.sync_after_frame();
        assert_eq!(h.ws.active_circuit(), original);
        assert_eq!(h.ws.project().main, main);
        assert_eq!(h.files.present(&h.ws).dirty, main != original);
        h.sim.synchronize(h.ws.project(), original);
        assert_eq!(h.sim.input(pin).unwrap().number(), Some(1));
    }
}

#[test]
fn dark_artwork_preference_preserves_saved_project_bytes_on_reopen() {
    use slew_core::{Geometry, Paint};
    let temp = crate::tests::support::Temp::new();
    let (mut project, wasm) = crate::tests::support::plugins::fixture("test.contrast", 1);
    let module = temp.path("ink.wasm");
    std::fs::write(&module, wasm).unwrap();
    let module = module.canonicalize().unwrap().to_str().unwrap().to_owned();
    project.plugin_sources[0].path = module.clone();
    project.plugin_sources[0].fallback = module;
    let child = project.add("Artwork".into()).unwrap();
    let def = project.circuit_mut(child).unwrap();
    let mut artwork = def.editable_appearance();
    artwork
        .add(
            Geometry::Poly {
                points: vec![Point::ZERO, Point::new(10, 30)],
                closed: false,
            },
            Paint::default(),
        )
        .unwrap();
    def.circuit.appearance = Some(artwork);
    let instance = project.instance(child, Point::new(220, 160)).unwrap();
    project.main_circuit_mut().circuit.add_component(instance);

    let path = temp.path("artwork.circ");
    let mut h = super::Harness::default();
    h.files
        .storage
        .save(
            &project,
            &path,
            SaveMode::Selected(ProjectFormat::Circ, None),
            false,
        )
        .unwrap();
    let original = std::fs::read(&path).unwrap();
    assert!(h.files.load(&path, &mut h.ws, &mut h.sim));
    let loaded = h.ws.project().clone();
    for enabled in [false, true] {
        h.ws.apply_settings(slew_editor::Settings {
            theme: slew_editor::ThemeMode::Dark,
            dark_artwork_contrast: enabled,
            ..h.ws.preferences()
        });
        assert!(!h.files.present(&h.ws).dirty);
        h.files.request(FileAction::Save, &mut h.ws, &mut h.sim);
        assert!(!h.files.busy());
        assert_eq!(std::fs::read(&path).unwrap(), original);
        assert!(h.files.load(&path, &mut h.ws, &mut h.sim));
        assert_eq!(h.ws.project(), &loaded);
    }
}

#[test]
fn memory_import_clears_trailing_words_and_rejects_a_closed_target() {
    let temp = crate::tests::support::Temp::new();
    let path = temp.path("contents.HEX");
    std::fs::write(&path, "v2.0 raw\n12 AB 3*cd").unwrap();
    let mut workspace = Workspace::default();
    let mut circuit = Circuit::default();
    let mut part = Component::new(Kind::Rom, Point::new(200, 100));
    part.memory.address_bits = 4;
    part.memory.contents.fill(0, 16, 0xaa);
    let rom = circuit.add_component(part);
    workspace.replace_circuit(circuit);
    let mut sim = Simulator::default();
    workspace.editor.memory_target = Some((false, rom));
    let target = workspace.editor.memory_import_target().unwrap();
    crate::memory_import::load(&path, &target, &mut workspace, &mut sim).unwrap();
    let contents = &workspace.circuit().component(rom).unwrap().memory.contents;
    assert_eq!(
        (contents.get(1), contents.get(4), contents.get(15)),
        (0xab, 0xcd, 0)
    );
    let source = temp.path("saved.circ");
    let mut storage = crate::storage::Storage::new();
    storage.open_legacy_fixture(workspace.project(), &source);
    let target = workspace.editor.memory_import_target().unwrap();
    workspace.editor.memory_target = None;
    std::fs::write(&path, "v2.0 raw\nFF").unwrap();
    assert!(crate::memory_import::load(&path, &target, &mut workspace, &mut sim).is_err());
    assert!(!storage.dirty(workspace.project()));
    let (loaded, warnings) = storage.load(&source).unwrap();
    assert!(warnings.is_empty());
    assert_eq!(
        &loaded.main_circuit().circuit.components,
        &workspace.circuit().components
    );
}
