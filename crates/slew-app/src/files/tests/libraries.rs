use super::*;
use crate::workspace::{Action, LayoutTab};
use slew_core::{CircuitVisibility, Component, Kind, Point, Project};
use std::fs;

fn blocks(path: &Path) -> Project {
    let mut upstream = Project::default();
    let helper = upstream.add("hidden".into()).unwrap();
    let child = upstream.circuit_mut(helper).unwrap();
    child.visibility = CircuitVisibility::Private;
    child.circuit.agent_ids.circuit = Some(100);
    let instance = upstream.instance(helper, Point::ZERO).unwrap();
    let d = upstream.main_circuit_mut();
    d.name = "Public block".into();
    d.circuit.agent_ids.circuit = Some(200);
    let id = d.circuit.add_component(instance);
    d.circuit.agent_ids.items.insert(id, 201);
    let pin = d
        .circuit
        .add_component(Component::new(Kind::Pin, Point::new(100, 100)));
    d.circuit.agent_ids.items.insert(pin, 202);
    fs::write(path, slew_file::serialize_native(&upstream).unwrap()).unwrap();
    upstream
}

impl Harness {
    fn file(&mut self, action: FileAction) {
        self.files.request(action, &mut self.ws, &mut self.sim);
    }
}

#[test]
fn explorer_visibility_and_read_only_source_navigation_preserve_history() {
    let mut h = Harness::default();
    let local = h.ws.active_circuit();
    h.ws.apply_action(Action::Visibility(local, CircuitVisibility::Private));
    assert!(h.files.present(&h.ws).dirty);
    assert_eq!(
        h.ws.project().main_circuit().visibility,
        CircuitVisibility::Private
    );
    h.ws.editor.undo();
    assert!(!h.files.present(&h.ws).dirty);
    let source = h.config_dir.path("Blocks.lrs");
    blocks(&source);
    let lib = slew_file::libraries::inspect_circuit_library(&source).unwrap();
    let id =
        h.ws.editor
            .import_circuit_library(lib.source, &lib.project, &[])
            .unwrap()[0];
    assert_eq!(h.ws.project().circuits.len(), 3);
    let catalogue = h.ws.explorer(LayoutTab::Circuits, "");
    assert_eq!(catalogue.local.len(), 1);
    assert_eq!(catalogue.libraries[0].circuits.len(), 1);
    assert_eq!(catalogue.libraries[0].circuits[0].id, id);
    assert!(
        h.ws.explorer(LayoutTab::Components, "hidden")
            .libraries
            .is_empty()
    );
    assert!(
        !h.ws
            .explorer(LayoutTab::Components, "pin")
            .builtins
            .is_empty()
    );
    assert_eq!(
        h.ws.explorer(LayoutTab::Components, "blocks")
            .libraries
            .len(),
        1
    );
    h.ws.apply_action(Action::Open(id, false));
    assert_eq!(h.ws.library_banner().unwrap().library_name, "Blocks");
    let before = h.ws.project().clone();
    let revision = h.ws.document_revision();
    h.ws.editor.select_all();
    h.ws.apply_action(Action::Delete);
    assert_eq!(
        h.ws.editor.project_error.take().as_deref(),
        Some(slew_editor::libraries::READ_ONLY)
    );
    h.ws.apply_action(Action::Visibility(id, CircuitVisibility::Private));
    assert!(h.ws.editor.project_error.take().is_some());
    assert_eq!(h.ws.document_revision(), revision);
    assert_eq!(h.ws.project(), &before);
    h.ws.apply_action(Action::Detach(id));
    assert!(h.ws.library_banner().is_none());
    h.ws.editor.undo();
    assert!(h.ws.editor.is_read_only());
    assert_eq!(h.ws.project(), &before);
    h.file(FileAction::OpenLibrarySource);
    assert!(h.ws.library_banner().unwrap().source_available);
    assert!(matches!(h.files.dialog, Some(Dialog::Unsaved(_))));
    h.respond(Response::Cancel);
    fs::remove_file(source).unwrap();
    h.file(FileAction::OpenLibrarySource);
    assert!(!h.ws.library_banner().unwrap().source_available);
    assert!(matches!(h.files.dialog, Some(Dialog::Message { .. })));
    assert_eq!(h.ws.project(), &before);
}

use crate::dialogs::libraries::{Manager, Op, Page, Status};

impl Harness {
    fn library_op(&mut self, op: Op) {
        self.respond(Response::Library(op));
    }
    fn manager(&self) -> &Manager {
        match self.files.dialog.as_ref() {
            Some(Dialog::Libraries(m)) => m,
            Some(Dialog::Message { body, .. }) => panic!("{body}"),
            _ => panic!("expected library manager"),
        }
    }
    fn add_library(&mut self, path: &Path) {
        self.file(FileAction::ManageLibraries);
        self.library_op(Op::Browse);
        let Page::Browse(rows) = &self.manager().page else {
            panic!()
        };
        let i = rows.iter().position(|r| r.path == path).unwrap();
        assert_eq!(rows[i].error, None);
        self.library_op(Op::Add(i));
        assert!(!self.files.busy());
    }
    fn library_status(&self) -> Status {
        let Page::Project(rows) = &self.manager().page else {
            panic!()
        };
        rows[0].status
    }
}

#[test]
fn browse_install_add_relink_and_detach_are_explicit() {
    let mut h = Harness::default();
    let source = h.config_dir.path("Blocks.lrs");
    let mut upstream = blocks(&source);
    h.file(FileAction::ManageLibraries);
    h.library_op(Op::Browse);
    let dir = h.ws.library_paths().user_dir.unwrap();
    let installed = dir.join("Blocks.lrs");
    for notice in [
        "Library installed",
        "Already installed",
        "A different library",
    ] {
        if notice == "A different library" {
            upstream.main_circuit_mut().name = "Changed".into();
            fs::write(&source, slew_file::serialize_native(&upstream).unwrap()).unwrap();
        }
        h.library_op(Op::Install);
        h.respond(Response::Pick(source.clone()));
        assert!(h.manager().notice.as_ref().unwrap().contains(notice));
        let Page::Browse(rows) = &h.manager().page else {
            panic!()
        };
        assert_eq!(rows[0].circuits, ["Public block"]);
    }
    assert!(!h.files.present(&h.ws).dirty);
    h.library_op(Op::Add(0));
    let imported = h.ws.project().clone();
    assert_eq!(imported.circuits.len(), 3);
    h.ws.editor.undo();
    assert!(!h.files.present(&h.ws).dirty);
    h.ws.editor.redo();
    let moved = h.config_dir.path("Moved.lrs");
    fs::rename(installed, &moved).unwrap();
    h.file(FileAction::ManageLibraries);
    assert_eq!(h.library_status(), Status::Offline);
    h.library_op(Op::Relink(0));
    h.respond(Response::Pick(moved));
    h.file(FileAction::ManageLibraries);
    assert_eq!(h.library_status(), Status::Synced);
    h.library_op(Op::Detach(0));
    assert!(h.ws.project().circuits.iter().all(|c| !c.is_read_only()));
    h.ws.editor.undo();
    assert!(h.ws.project().circuits[1].is_read_only());
    h.ws.editor.undo();
    assert_eq!(h.ws.project(), &imported);
    let plugin = dir.join("logic.wasm");
    fs::write(
        &plugin,
        crate::tests::support::plugins::fixture("test.logic", 1).1,
    )
    .unwrap();
    h.add_library(&plugin);
    assert_eq!(h.ws.project().plugin_sources.len(), 1);
    assert_eq!(
        h.ws.explorer(LayoutTab::Components, "plugin-only")
            .plugins
            .len(),
        1
    );
    h.ws.editor.undo();
    h.files.sync_sources(&mut h.ws, &mut h.sim);
    assert!(h.ws.libraries.is_empty());
    assert_eq!(h.ws.project(), &imported);
}

#[test]
fn updates_require_matching_review_for_both_compatible_and_breaking_changes() {
    let mut h = Harness::default();
    let dir = h.ws.library_paths().user_dir.unwrap();
    fs::create_dir(&dir).unwrap();
    let path = dir.join("Blocks.lrs");
    let mut upstream = blocks(&path);
    h.add_library(&path);
    let id = h.ws.explorer(LayoutTab::Circuits, "").libraries[0].circuits[0].id;
    h.ws.editor
        .set_tool(slew_editor::editor::Tool::Place(Kind::Subcircuit(id)));
    h.ws.editor.place(Point::new(200, 200));
    let before = h.ws.project().clone();
    for bits in [1, 8] {
        h.file(FileAction::ManageLibraries);
        let pin = &mut upstream.main_circuit_mut().circuit.components[1];
        pin.label = "Control".into();
        pin.bits = bits;
        let bytes = slew_file::serialize_native(&upstream).unwrap();
        fs::write(&path, &bytes).unwrap();
        h.library_op(Op::Check);
        assert_eq!(h.library_status(), Status::UpdateAvailable);
        h.library_op(Op::Preview(0));
        let Page::Preview { diff, .. } = &h.manager().page else {
            panic!()
        };
        assert_eq!(diff.interface_compatible, bits == 1);
        let c = diff.circuits.iter().find(|c| c.circuit == id).unwrap();
        assert_eq!(c.changed_pins.len(), usize::from(bits != 1));
        assert_eq!(c.parent_contacts.len(), 1);
        assert_eq!(c.parent_contacts[0].parent_circuit, before.main);
        assert_eq!(h.ws.project(), &before);
        h.library_op(Op::Apply);
        assert_eq!(
            h.ws.project().circuit_libraries[0].content_sha256,
            slew_file::libraries::sha256(&bytes)
        );
        h.ws.editor.undo();
        assert_eq!(h.ws.project(), &before);
    }
    h.file(FileAction::ManageLibraries);
    h.library_op(Op::Preview(0));
    blocks(&path);
    h.library_op(Op::Apply);
    assert!(matches!(h.files.dialog, Some(Dialog::Message { .. })));
    assert_eq!(h.ws.project(), &before);
}

#[test]
fn stale_manager_scan_cannot_replace_the_current_document() {
    let mut h = Harness::default();
    let (tx, rx) = std::sync::mpsc::channel();
    h.files
        .enable_loading(move || {
            let _ = tx.send(());
        })
        .unwrap();
    h.file(FileAction::ManageLibraries);
    rx.recv_timeout(crate::background::support::TIMEOUT)
        .unwrap();
    let id = h.ws.active_circuit();
    h.ws.apply_action(Action::Visibility(id, CircuitVisibility::Private));
    assert!(h.files.receive_load(&mut h.ws, &mut h.sim));
    assert!(!h.files.busy());
    h.files.shutdown_loading();
}
