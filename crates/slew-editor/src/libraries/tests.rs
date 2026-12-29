use super::*;
use crate::{appearance::AppearanceEditor, editor::Tool, project::CircuitCommand};
use slew_core::{
    Circuit, CircuitVisibility, Component, Gate, Point,
    plugin::{PluginSource, api},
};

fn source() -> CircuitLibrarySource {
    CircuitLibrarySource {
        id: "blocks".into(),
        name: "Blocks".into(),
        path: "blocks.lrs".into(),
        fallback: String::new(),
        content_sha256: "a".repeat(64),
    }
}

fn upstream() -> Project {
    let mut p = Project::default();
    let helper = p.add("leaf".into()).unwrap();
    let child = p.circuit_mut(helper).unwrap();
    child.visibility = CircuitVisibility::Private;
    child.circuit.agent_ids.circuit = Some(2);
    let gate = child
        .circuit
        .add_component(Component::new(Kind::Gate(Gate::And), Point::ZERO));
    child.circuit.agent_ids.items.insert(gate, 21);
    let tool = api::Tool {
        id: "logic".into(),
        name: "Logic".into(),
        bounds: [[-10, -10], [10, 10]],
        ports: vec![],
        graphics: vec![],
        properties: vec![],
        actions: vec![],
    };
    let plugin = api::Component {
        plugin: "blocks.logic".into(),
        version: "1".into(),
        tool,
        properties: Default::default(),
    };
    let plugin_id = child
        .circuit
        .add_component(Component::from_plugin(plugin, Point::new(80, 80)));
    child.circuit.agent_ids.items.insert(plugin_id, 22);
    p.plugin_sources.push(PluginSource {
        plugin: "blocks.logic".into(),
        version: "1".into(),
        path: "logic.wasm".into(),
        fallback: String::new(),
    });
    let instance = p.instance(helper, Point::ZERO).unwrap();
    let main = p.main_circuit_mut();
    main.circuit.agent_ids.circuit = Some(1);
    let id = main.circuit.add_component(instance);
    main.circuit.agent_ids.items.insert(id, 11);
    for i in 0..3 {
        let mut pin = Component::new(Kind::Pin, Point::new(100, 100 + i * 20));
        pin.label = format!("pin{i}");
        let id = main.circuit.add_component(pin);
        main.circuit.agent_ids.items.insert(id, 12 + i as u128);
    }
    let wire = main
        .circuit
        .add_wire(Point::new(100, 100), Point::new(180, 100))
        .unwrap();
    main.circuit.agent_ids.items.insert(wire, 15);
    main.circuit.appearance = Some(main.editable_appearance());
    p
}

#[test]
fn import_isolated_closure_and_detach_are_each_one_edit() {
    let up = upstream();
    let mut editor = Editor::<()>::default();
    let original = editor.session.project.clone();
    let ids = editor.import_circuit_library(source(), &up, &[]).unwrap();
    let imported = editor.session.project.clone();
    assert_eq!(ids.len(), 1);
    let d = imported.circuit(ids[0]).unwrap();
    assert_eq!(d.name, "Blocks::main");
    let leaf = imported.named("Blocks::leaf").unwrap();
    assert!(leaf.is_transitive() && !leaf.is_exported());
    assert_eq!(children(d).collect::<Vec<_>>(), [leaf.id]);
    assert_eq!(
        d.interface_fingerprint(),
        up.main_circuit().interface_fingerprint()
    );
    assert_eq!(d.library_origin.as_ref().unwrap().pin_map.len(), 3);
    let mut all = BTreeSet::new();
    for d in up.circuits.iter().chain(imported.circuits.iter().skip(1)) {
        assert!(all.insert(d.circuit.agent_ids.circuit.unwrap()));
        for id in d.circuit.ids() {
            assert!(all.insert(d.circuit.agent_ids.items[&id]));
        }
    }
    assert_eq!(imported.plugin_sources, up.plugin_sources);
    editor.undo();
    assert_eq!(editor.session.project, original);
    assert!(!editor.can_undo());
    editor.redo();
    editor.switch_circuit(ids[0]);
    editor.detach_library_circuit(ids[0]).unwrap();
    assert!(editor.session.project.circuit_libraries.is_empty());
    assert!(
        !editor
            .session
            .project
            .circuits
            .iter()
            .any(|d| d.is_read_only())
    );
    editor.undo();
    assert!(editor.is_read_only());
    assert_eq!(editor.session.project, imported);
    editor.redo();
    editor.select_all();
    editor.delete();
    assert!(editor.session.circuit.components.is_empty());
}

#[test]
fn read_only_allows_inspection_and_preserves_history() {
    let mut editor = Editor::<()>::default();
    let id = editor
        .import_circuit_library(source(), &upstream(), &[])
        .unwrap()[0];
    editor.switch_circuit(id);
    let imported = editor.session.project.clone();
    editor.select_all();
    editor.copy();
    editor.delete();
    assert_eq!(editor.project_error.as_deref(), Some(READ_ONLY));
    editor.nudge(Point::new(20, 0));
    editor.rotate();
    editor.cut();
    editor.paste();
    editor.duplicate();
    editor.set_tool(Tool::Place(Kind::Led));
    editor.place(Point::ZERO);
    let mut part = editor.session.circuit.components[1].clone();
    part.bits = 7;
    editor.update_property(part);
    editor.update_circuit_label(slew_core::CircuitLabel {
        text: "edited".into(),
        ..Default::default()
    });
    let mut appearance = AppearanceEditor::current(&editor);
    appearance.anchor.x += 10;
    editor.update_appearance(appearance);
    AppearanceEditor::default().revert(&mut editor);
    editor.set_main_circuit(id);
    assert!(
        editor
            .edit_project(CircuitCommand::Rename, "renamed".into())
            .is_err()
    );
    assert!(
        editor
            .install_generated("new".into(), Circuit::default())
            .is_err()
    );
    editor.sync_after_frame();
    assert_eq!(editor.session.project, imported);
    assert_eq!(
        editor.session.circuit,
        imported.circuit(id).unwrap().circuit
    );
    editor.undo();
    assert_eq!(editor.session.project, Project::default());
}

#[test]
fn rejected_private_missing_and_over_budget_imports_do_not_mutate() {
    let mut editor = Editor::<()>::default();
    let up = upstream();
    for key in [Tag::Circuit.encode(2), Tag::Circuit.encode(99)] {
        assert!(
            editor
                .import_circuit_library(source(), &up, &[key])
                .is_err()
        );
        assert_eq!(editor.session.project, Project::default());
    }
    for i in 1..slew_core::MAX_CIRCUITS - 1 {
        editor.session.project.add(format!("d{i}")).unwrap();
    }
    let before = editor.session.project.clone();
    assert!(editor.import_circuit_library(source(), &up, &[]).is_err());
    assert_eq!(editor.session.project, before);
    assert!(!editor.can_undo());
}

#[test]
fn shared_helper_stays_owned_until_last_detach() {
    let mut up = upstream();
    let other = up.add("also".into()).unwrap();
    let child = up
        .instance(up.named("leaf").unwrap().id, Point::ZERO)
        .unwrap();
    let c = &mut up.circuit_mut(other).unwrap().circuit;
    c.agent_ids.circuit = Some(3);
    let item = c.add_component(child);
    c.agent_ids.items.insert(item, 31);
    let mut editor = Editor::<()>::default();
    let ids = editor.import_circuit_library(source(), &up, &[]).unwrap();
    editor.detach_library_circuit(ids[0]).unwrap();
    assert!(
        editor
            .session
            .project
            .named("Blocks::leaf")
            .unwrap()
            .is_transitive()
    );
    editor.detach_library_circuit(ids[1]).unwrap();
    assert!(editor.session.project.circuit_libraries.is_empty());
}
