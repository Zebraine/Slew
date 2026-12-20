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
