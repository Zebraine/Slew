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

fn wired(up: &Project) -> (Editor, Id) {
    let mut editor = Editor::<()>::default();
    let id = editor.import_circuit_library(source(), up, &[]).unwrap()[0];
    let mut p = editor.session.project.clone();
    let other = p.add("other".into()).unwrap();
    for (owner, facing) in [
        (p.main, slew_core::Facing::East),
        (other, slew_core::Facing::North),
    ] {
        let mut instance = p.instance(id, Point::new(300, 200)).unwrap();
        instance.facing = facing;
        let points = instance.ports();
        let parent = &mut p.circuit_mut(owner).unwrap().circuit;
        parent.add_component(instance);
        for point in points {
            let end = point + facing.transform(Point::new(-40, 0));
            parent.add_wire(point, end).unwrap();
            parent.add_component(Component::new(Kind::Constant, end));
        }
    }
    (Editor::new(p, Default::default()), id)
}

#[test]
fn pull_keeps_pin_identity_and_unchanged_parent_wires() {
    let mut up = upstream();
    let (mut editor, id) = wired(&up);
    let old = editor.session.project.clone();
    assert_eq!(
        editor
            .preview_library_update("blocks", &up, &source().content_sha256)
            .unwrap()
            .status,
        LibraryStatus::Synced
    );
    up.circuits[1].circuit.components[0].kind = Kind::Gate(Gate::Or);
    let sha = "b".repeat(64);
    let preview = editor.preview_library_update("blocks", &up, &sha).unwrap();
    assert_eq!(preview.status, LibraryStatus::UpdateAvailable);
    assert!(preview.interface_compatible);
    let change = preview.circuits.iter().find(|c| c.circuit == id).unwrap();
    assert_eq!(change.parent_contacts.len(), 6);
    assert!(
        change
            .parent_contacts
            .iter()
            .all(|c| !c.disconnects && !c.width_mismatch && c.old_world == c.new_world)
    );
    assert_eq!(editor.session.project, old);
    editor
        .apply_library_update("blocks", &up, &sha, false)
        .unwrap();
    let p = &editor.session.project;
    assert_eq!(p.circuit_libraries[0].content_sha256, sha);
    assert_eq!(
        p.named("Blocks::leaf").unwrap().circuit.components[0].kind,
        Kind::Gate(Gate::Or)
    );
    assert_eq!(p.circuit(id), old.circuit(id));
    assert_eq!(p.main_circuit(), old.main_circuit());
    assert_eq!(
        editor
            .preview_library_update("blocks", &up, &sha)
            .unwrap()
            .status,
        LibraryStatus::Synced
    );
    editor.undo();
    assert_eq!(editor.session.project, old);
    assert!(!editor.can_undo());
}

#[test]
fn breaking_pull_matches_reordered_pins_and_projects_both_parent_orientations() {
    let mut up = upstream();
    let (mut editor, id) = wired(&up);
    let old = editor.session.project.clone();
    let main = &mut up.main_circuit_mut().circuit;
    let gone = main.components[1].id;
    let moved = main.components[3].id;
    main.components[2].bits = 8;
    main.components[2].output = true;
    main.components[2].label = "renamed".into();
    main.remove(&BTreeSet::from([gone]));
    main.components.swap(1, 2);
    let added = main.add_component(Component::new(Kind::Pin, Point::new(0, 100)));
    main.agent_ids.items.insert(added, 333);
    let shape = main.appearance.as_mut().unwrap();
    shape.ports.remove(&gone);
    shape.ports.get_mut(&moved).unwrap().x += 40;
    shape.ports.insert(added, Point::new(200, 200));
    let sha = "c".repeat(64);
    let preview = editor.preview_library_update("blocks", &up, &sha).unwrap();
    let change = preview.circuits.iter().find(|c| c.circuit == id).unwrap();
    assert!(!change.interface_compatible);
    assert_eq!(
        change.removed_pins[0].source_pin_agent_id,
        Tag::Component.encode(12)
    );
    assert_eq!(
        change.added_pins[0].source_pin_agent_id,
        Tag::Component.encode(333)
    );
    assert_eq!(change.changed_pins.len(), 2);
    assert_eq!(change.changed_pins[0].new.bits, 8);
    assert!(change.changed_pins[0].new.output);
    assert_eq!(change.parent_contacts.len(), 8);
    for contact in &change.parent_contacts {
        let parent = old.circuit(contact.parent_circuit).unwrap();
        let instance = parent.circuit.component(contact.instance).unwrap();
        match Tag::Component.decode(&contact.source_pin_agent_id).unwrap() {
            12 => {
                assert!(contact.disconnects);
                assert_eq!(contact.old_world, Some(instance.ports()[0]));
                assert_eq!(contact.new_world, None);
            }
            13 => {
                assert!(contact.width_mismatch && !contact.disconnects);
                assert_eq!(contact.old_world, contact.new_world);
            }
            14 => {
                assert!(contact.disconnects);
                assert_eq!(contact.old_world, Some(instance.ports()[2]));
                assert_eq!(
                    contact.new_world,
                    Some(instance.ports()[2] + instance.facing.transform(Point::new(40, 0)))
                );
            }
            333 => {
                assert_eq!(contact.old_world, None);
                assert!(!contact.disconnects);
            }
            _ => unreachable!(),
        }
    }
    assert_eq!(
        editor.apply_library_update("blocks", &up, &sha, false),
        Err(LibraryUpdateError::Breaking(preview))
    );
    assert_eq!(editor.session.project, old);
    assert!(!editor.can_undo());
    editor
        .apply_library_update("blocks", &up, &sha, true)
        .unwrap();
    let p = &editor.session.project;
    let d = p.circuit(id).unwrap();
    assert_eq!(
        d.interface_fingerprint(),
        up.main_circuit().interface_fingerprint()
    );
    assert_eq!(
        d.library_origin.as_ref().unwrap().interface_hash,
        d.interface_fingerprint()
    );
    for parent in p.circuits.iter().filter(|d| !d.is_read_only()) {
        assert_eq!(
            parent.circuit.wires,
            old.circuit(parent.id).unwrap().circuit.wires
        );
        assert_eq!(parent.circuit.components[0].interface, d.interface());
    }
    editor.undo();
    assert_eq!(editor.session.project, old);
    assert!(!editor.can_undo());
}

#[test]
fn pull_adds_and_prunes_transitive_children_and_detects_upstream_removal() {
    let mut up = upstream();
    let (mut editor, id) = wired(&up);
    let previous = editor.session.project.clone();
    let replacement = up.add("new helper".into()).unwrap();
    let d = up.circuit_mut(replacement).unwrap();
    d.circuit.agent_ids.circuit = Some(7);
    d.visibility = CircuitVisibility::Private;
    up.main_circuit_mut().circuit.components[0].kind = Kind::Subcircuit(replacement);
    up.refresh_interfaces(false);
    editor
        .apply_library_update("blocks", &up, &"e".repeat(64), false)
        .unwrap();
    let p = &editor.session.project;
    assert!(p.named("Blocks::leaf").is_none());
    assert!(p.named("Blocks::new helper").unwrap().is_transitive());
    editor.undo();
    assert_eq!(editor.session.project, previous);
    up.main_circuit_mut().circuit.agent_ids.circuit = Some(100);
    let preview = editor
        .preview_library_update("blocks", &up, &"b".repeat(64))
        .unwrap();
    let removed = preview.circuits.iter().find(|c| c.circuit == id).unwrap();
    assert!(removed.removed_upstream && removed.retained_as_local && !removed.interface_compatible);
    editor
        .apply_library_update("blocks", &up, &"b".repeat(64), true)
        .unwrap();
    assert!(!editor.session.project.circuit(id).unwrap().is_read_only());
    assert!(editor.session.project.circuit_libraries.is_empty());
    editor.session.project.validate().unwrap();
}

#[test]
fn import_and_pull_reject_invalid_pin_ids_and_item_limits_before_commit() {
    let mut up = upstream();
    let (mut editor, _) = wired(&up);
    let before = editor.session.project.clone();
    let pin = up.main_circuit().circuit.components[1].id;
    up.main_circuit_mut().circuit.agent_ids.items.remove(&pin);
    assert!(
        editor
            .apply_library_update("blocks", &up, &"1".repeat(64), true)
            .is_err()
    );
    let mut up = upstream();
    for i in 0..MAX_CIRCUIT_ITEMS {
        up.main_circuit_mut()
            .circuit
            .add_component(Component::new(Kind::Led, Point::new(0, i as i32 * 10)));
    }
    assert!(
        editor
            .apply_library_update("blocks", &up, &"1".repeat(64), true)
            .is_err()
    );
    assert_eq!(editor.session.project, before);
    assert!(!editor.can_undo());
}

#[test]
fn remove_internal_closure_preserves_geometry_history_and_resets_removed_root() {
    let mut editor = Editor::<()>::default();
    let local = editor.session.project.main;
    editor
        .session
        .circuit
        .add_wire(Point::ZERO, Point::new(100, 0))
        .unwrap();
    editor.sync_project();
    let id = editor
        .import_circuit_library(source(), &upstream(), &[])
        .unwrap()[0];
    let before = editor.session.project.clone();
    let checkpoint = editor.session.checkpoint();
    let impact = inspect_remove_circuit_library(&before, "blocks").unwrap();
    assert_eq!(
        (impact.exports, impact.helpers, impact.usage.instances),
        (1, 1, 0)
    );
    assert!(before.uses_v2_features());
    editor.switch_circuit(id);
    editor.session.context.appearance_mode = true;
    editor.select_all();
    editor.copy();
    let selection = editor.session.selection.clone();
    assert!(!selection.is_empty());
    editor.remove_circuit_library("blocks").unwrap();
    let after = editor.session.project.clone();
    let removed = editor.session.checkpoint();
    assert_ne!(checkpoint, removed);
    assert!(!after.uses_v2_features());
    assert_eq!(after.circuits, [before.main_circuit().clone()]);
    assert_eq!(after.plugin_sources, before.plugin_sources);
    assert_eq!(editor.session.context.active, local);
    assert_eq!(editor.session.context.root, local);
    assert!(editor.session.context.path.is_empty());
    assert!(!editor.session.context.appearance_mode);
    assert!(editor.session.selection.is_empty());
    // The clipboard includes a reference to the removed private helper.
    assert!(!editor.can_paste());
    editor.paste();
    assert!(editor.project_error.take().is_some());
    assert_eq!(editor.session.checkpoint(), removed);
    editor.undo();
    assert_eq!(editor.session.project, before);
    assert_eq!(editor.session.checkpoint(), checkpoint);
    assert_eq!(editor.session.selection, selection);
    assert!(editor.session.context.appearance_mode);
    editor.switch_circuit(local);
    editor.set_tool(Tool::Place(Kind::Subcircuit(id)));
    editor.redo();
    assert_eq!(editor.tool, Tool::Select);
    assert_ne!(editor.template.kind, Kind::Subcircuit(id));
    assert_eq!(editor.session.project, after);
    assert_eq!(editor.session.checkpoint(), removed);

    editor.undo();
    let instance = before.circuit(id).unwrap().circuit.components[0].id;
    editor.enter_instance(instance);
    assert_eq!(editor.session.context.path, [instance]);
    editor.remove_circuit_library("blocks").unwrap();
    assert_eq!(editor.session.context.root, local);
    assert!(editor.session.context.path.is_empty());
}

#[test]
fn removal_scans_detached_private_unreachable_and_foreign_parents() {
    let mut editor = Editor::<()>::default();
    let up = upstream();
    let mut import = |name: &str| {
        editor
            .import_circuit_library(
                CircuitLibrarySource {
                    id: name.into(),
                    name: name.into(),
                    ..source()
                },
                &up,
                &[],
            )
            .unwrap()[0]
    };
    let target = import("target");
    let foreign = import("other");
    let detached = import("detached");
    editor.detach_library("detached").unwrap();
    let p = &mut editor.session.project;
    let private = p.add("private".into()).unwrap();
    p.circuit_mut(private).unwrap().visibility = CircuitVisibility::Private;
    let helper = p.named("target::leaf").unwrap().id;
    for (parent, to) in [
        (p.main, target),
        (private, helper),
        (foreign, target),
        (detached, target),
        (private, helper),
    ] {
        let instance = p.instance(to, Point::new(60, 60)).unwrap();
        p.circuit_mut(parent)
            .unwrap()
            .circuit
            .add_component(instance);
    }
    let impact = inspect_remove_circuit_library(p, "target").unwrap();
    assert_eq!(impact.usage.instances, 5);
    assert_eq!(impact.usage.parents.len(), 4);
    let last = impact.usage.parents.last().unwrap();
    assert_eq!((last.parent, last.name.as_str()), (private, "private"));
    assert_eq!(
        last.targets["target::leaf"],
        p.circuit(private)
            .unwrap()
            .circuit
            .ids()
            .into_iter()
            .collect::<Vec<_>>()
    );
    editor.session.reload();
    let mut editor = Editor::<()>::new(editor.session.project, Default::default());
    let before = editor.session.project.clone();
    assert!(editor.remove_circuit_library("target").is_err());
    assert!(editor.remove_circuit_library("absent").is_err());
    assert_eq!(editor.session.project, before);
    assert!(!editor.can_undo());
    editor.session.project.main = target;
    assert!(editor.remove_circuit_library("target").is_err());
    assert!(!editor.can_undo());
}

#[test]
fn orphan_removal_preserves_source_order_and_surviving_appearance() {
    let mut project = Project::default();
    for id in ["first", "empty", "last"] {
        project.circuit_libraries.push(CircuitLibrarySource {
            id: id.into(),
            ..source()
        });
    }
    let mut editor = Editor::<()>::new(project.clone(), Default::default());
    editor.session.context.appearance_mode = true;
    editor.remove_circuit_library("empty").unwrap();
    assert!(editor.session.context.appearance_mode);
    assert_eq!(
        editor.session.project.circuit_libraries,
        [
            project.circuit_libraries[0].clone(),
            project.circuit_libraries[2].clone()
        ]
    );
    editor.undo();
    assert_eq!(editor.session.project, project);
    editor
        .session
        .project
        .circuit_libraries
        .push(project.circuit_libraries[1].clone());
    assert!(editor.remove_circuit_library("empty").is_err());
    assert!(!editor.can_undo());
}

#[test]
fn plugin_removal_blocks_inferred_and_snapshot_uses_and_guards_paste() {
    let mut editor = Editor::<()>::default();
    let up = upstream();
    editor.import_circuit_library(source(), &up, &[]).unwrap();
    let plugin = up.named("leaf").unwrap().circuit.components[1]
        .plugin
        .clone()
        .unwrap();
    editor.set_plugin_tool(plugin.clone());
    editor.place(Point::ZERO);
    let project = editor.session.project.clone();
    let impact = inspect_remove_plugin_source(&project, "blocks.logic", "1").unwrap();
    assert!(impact.explicit);
    assert_eq!(impact.usage.instances, 2);
    assert_eq!(impact.usage.parents[1].name, "Blocks::leaf");
    assert_eq!(impact.usage.parents[1].targets["Logic"].len(), 1);
    assert!(editor.remove_plugin_source("blocks.logic", "1").is_err());
    assert_eq!(editor.session.project, project);
    let mut inferred = project;
    inferred.plugin_sources.clear();
    let impact = inspect_remove_plugin_source(&inferred, "blocks.logic", "1").unwrap();
    assert!(!impact.explicit);
    assert_eq!(impact.usage.instances, 2);
    let mut inferred = Editor::<()>::new(inferred, Default::default());
    assert!(inferred.remove_plugin_source("blocks.logic", "1").is_err());
    assert!(!inferred.can_undo());

    editor.cut();
    editor.remove_circuit_library("blocks").unwrap();
    let mut sibling = up.plugin_sources[0].clone();
    sibling.version = "2".into();
    editor.session.project.plugin_sources.push(sibling.clone());
    let before = editor.session.project.clone();
    let saved = editor.session.checkpoint();
    assert!(editor.can_paste());
    editor.set_plugin_tool(plugin.clone());
    editor.remove_plugin_source("blocks.logic", "1").unwrap();
    let removed = editor.session.checkpoint();
    assert_ne!(saved, removed);
    assert_eq!(editor.tool, Tool::Select);
    assert!(editor.template.plugin.is_none());
    assert!(!editor.can_paste());
    editor.paste();
    assert!(editor.project_error.take().is_some());
    assert_eq!(editor.session.checkpoint(), removed);
    assert_eq!(editor.session.project.plugin_sources, [sibling.clone()]);
    editor.undo();
    assert_eq!(editor.session.checkpoint(), saved);
    assert_eq!(editor.session.project, before);
    assert!(editor.can_paste());
    editor.set_plugin_tool(plugin);
    editor.redo();
    assert_eq!(editor.tool, Tool::Select);
    assert_eq!(editor.session.project.plugin_sources, [sibling]);
    assert_eq!(editor.session.checkpoint(), removed);
}

#[test]
fn batch_switch_preserves_parent_and_rejects_missing_pin_before_single_commit() {
    let mut editor = Editor::<()>::default();
    let mut up = upstream();
    let id = editor.import_circuit_library(source(), &up, &[]).unwrap()[0];
    editor.set_tool(Tool::Place(Kind::Subcircuit(id)));
    editor.place(Point::new(120, 120));
    let before = editor.session.project.clone();
    let mut next = source();
    next.path = "store/blocks.lrs".into();
    let mut batch = LibraryBatch::new(before.clone());
    batch.bind(next.clone(), &up, false).unwrap();
    batch.plugin_sources()[0].path = "other.wasm".into();
    let pin = up.main_circuit().circuit.components[1].id;
    up.main_circuit_mut()
        .circuit
        .agent_ids
        .items
        .insert(pin, 9001);
    assert!(batch.bind(next.clone(), &up, false).is_err());
    assert_eq!(editor.session.project, before);
    editor.commit_libraries(batch.validate().unwrap());
    assert_eq!(editor.session.project.circuits, before.circuits);
    assert_eq!(editor.session.project.circuit_libraries, [next]);
    assert_eq!(editor.session.project.plugin_sources[0].path, "other.wasm");
    editor.undo();
    assert_eq!(editor.session.project, before);
}
