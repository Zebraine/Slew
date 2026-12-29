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
