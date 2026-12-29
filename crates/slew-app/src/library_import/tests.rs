use super::*;
use crate::tests::support::Temp;
use slew_core::{Component, Kind, Point};
use slew_sim::ProjectSimulator;
use std::fs;

fn library() -> Project {
    let mut p = Project::default();
    let leaf = p.add("leaf".into()).unwrap();
    let at = Point::new(100, 100);
    let mut pin = Component::new(Kind::Pin, at);
    pin.bits = 8;
    pin.output = true;
    let mut source = Component::new(Kind::Constant, at);
    source.bits = 8;
    source.constant = 42;
    let circuit = &mut p.circuit_mut(leaf).unwrap().circuit;
    circuit.add_component(source);
    circuit.add_component(pin.clone());
    p.refresh_interfaces(false);
    let instance = p.instance(leaf, at).unwrap();
    p.main_circuit_mut().circuit.add_component(instance);
    p.main_circuit_mut().circuit.add_component(pin);
    p.refresh_interfaces(false);
    p
}

#[test]
fn nested_library_simulates_and_saved_project_no_longer_needs_source() {
    let temp = Temp::new();
    let path = temp.path("Memory.circ");
    let source = slew_file::serialize(&library()).unwrap();
    fs::write(&path, &source).unwrap();
    let imported = load(&path, &Project::default()).unwrap();
    let mut project = imported.project;
    let at = Point::new(300, 200);
    let instance = project.instance(imported.circuits[0], at).unwrap();
    project.main_circuit_mut().circuit.add_component(instance);
    let mut output = Component::new(Kind::Pin, at);
    output.output = true;
    output.bits = 8;
    output.label = "result".into();
    project.main_circuit_mut().circuit.add_component(output);
    let xml = slew_file::serialize(&project).unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), source);
    fs::remove_file(path).unwrap();
    let parsed = slew_file::parse(&xml).unwrap();
    assert!(parsed.warnings.is_empty());
    let project = parsed.document;
    let pin = project
        .main_circuit()
        .circuit
        .components
        .iter()
        .find(|c| c.label == "result")
        .unwrap()
        .id;
    let mut sim = ProjectSimulator::default();
    sim.synchronize(&project, project.main);
    sim.settle().unwrap();
    assert_eq!(
        sim.view(&[]).unwrap().port_value(pin, 0).unwrap().number(),
        Some(42)
    );
    assert_eq!(sim.pending_count(), 0);
    assert!(!sim.limited());
}

#[test]
fn legacy_library_import_validates_native_destinations_without_losing_visibility() {
    let temp = Temp::new();
    let path = temp.path("Memory.circ");
    fs::write(&path, slew_file::serialize(&library()).unwrap()).unwrap();
    let mut destination = Project::default();
    destination.main_circuit_mut().visibility = slew_core::CircuitVisibility::Private;
    let mut imported = load(&path, &destination).unwrap();
    assert_eq!(imported.project.main_circuit(), destination.main_circuit());
    assert_eq!(imported.circuits.len(), 2);
    let bytes = crate::storage::Storage::new()
        .encode(slew_file::ProjectFormat::Lrs, &mut imported.project)
        .unwrap();
    let restored = slew_file::parse_native(&bytes).unwrap();
    assert!(!restored.main_circuit().is_exported());
    assert!(restored.circuits.iter().all(|d| !d.is_read_only()));
}

#[test]
fn omitted_components_and_nested_external_files_are_rejected_without_disk_changes() {
    let temp = Temp::new();
    let path = temp.path("unsupported.circ");
    let xml = slew_file::serialize(&library()).unwrap();
    for bad in [
        xml.replace("name=\"Constant\"", "name=\"Unknown Component\""),
        xml.replace("desc=\"#Wiring\"", "desc=\"file#missing.circ\""),
        "not XML".into(),
    ] {
        fs::write(&path, &bad).unwrap();
        let project = Project::default();
        assert!(load(&path, &project).is_err());
        assert_eq!(project, Project::default());
        assert_eq!(fs::read_to_string(&path).unwrap(), bad);
    }
}

#[test]
fn native_snapshot_and_transitive_wasm_round_trip_and_simulate_offline_after_pull_and_detach() {
    use crate::{
        plugins::{PluginLoader, Resolution},
        tests::support::plugins::fixture,
    };
    use slew_file::{
        libraries::inspect_circuit_library, native::IdentityAssignments, parse_native,
        serialize_native,
    };
    let dir = Temp::new();
    let path = dir.path("Nested.lrs");
    let (mut tool, wasm) = fixture("test.snapshot", 1);
    fs::write(dir.path("missing.wasm"), wasm).unwrap();
    let mut up = library();
    let leaf = up.named("leaf").unwrap().id;
    up.circuit_mut(leaf).unwrap().visibility = slew_core::CircuitVisibility::Private;
    up.circuit_mut(leaf)
        .unwrap()
        .circuit
        .add_component(tool.main_circuit_mut().circuit.components.pop().unwrap());
    up.plugin_sources = tool.plugin_sources;
    IdentityAssignments::default().complete(&mut up).unwrap();
    let inspect = |up: &Project| {
        fs::write(&path, serialize_native(up).unwrap()).unwrap();
        let library = inspect_circuit_library(&path).unwrap();
        fs::remove_file(&path).unwrap();
        library
    };
    let original = inspect(&up);
    let mut editor = slew_editor::Editor::<()>::default();
    let id = editor
        .import_circuit_library(original.source, &original.project, &[])
        .unwrap()[0];
    let mut project = editor.session.project;
    let at = Point::new(300, 200);
    let instance = project.instance(id, at).unwrap();
    project.main_circuit_mut().circuit.add_component(instance);
    let mut pin = Component::new(Kind::Pin, at);
    pin.output = true;
    pin.bits = 8;
    pin.label = "result".into();
    project.main_circuit_mut().circuit.add_component(pin);
    IdentityAssignments::default()
        .complete(&mut project)
        .unwrap();
    let check = |p: &Project, value| {
        assert!(!path.exists());
        let bytes = serialize_native(p).unwrap();
        assert_eq!(&bytes[..6], b"LRS\0\0\x02");
        let disk = dir.path("consumer.lrs");
        fs::write(&disk, &bytes).unwrap();
        let reopened = parse_native(&fs::read(disk).unwrap()).unwrap();
        assert_eq!(serialize_native(&reopened).unwrap(), bytes);
        let resolution = Resolution::new(
            PluginLoader::default(),
            &reopened,
            dir.0.clone(),
            None,
            vec![],
        );
        assert!(!resolution.missing());
        let output = reopened
            .main_circuit()
            .circuit
            .components
            .iter()
            .find(|c| c.label == "result")
            .unwrap()
            .id;
        let mut sim = ProjectSimulator::default();
        sim.set_plugins(resolution.registry());
        sim.synchronize(&reopened, reopened.main);
        sim.settle().unwrap();
        assert_eq!(
            sim.view(&[])
                .unwrap()
                .port_value(output, 0)
                .unwrap()
                .number(),
            Some(value)
        );
        assert_eq!(sim.pending_count(), 0);
        reopened
    };
    let reopened = check(&project, 42);
    let mut editor = slew_editor::Editor::<()>::new(reopened, Default::default());
    up.circuit_mut(leaf).unwrap().circuit.components[0].constant = 43;
    let update = inspect(&up);
    let status = editor
        .apply_library_update(
            "nested",
            &update.project,
            &update.source.content_sha256,
            false,
        )
        .unwrap();
    assert!(status.interface_compatible);
    let updated = check(&editor.session.project, 43);
    let id = updated.named("Nested::main").unwrap().id;
    let mut editor = slew_editor::Editor::<()>::new(updated, Default::default());
    editor.detach_library_circuit(id).unwrap();
    let local = check(&editor.session.project, 43);
    assert!(local.circuit_libraries.is_empty());
    assert!(local.circuits.iter().all(|d| !d.is_read_only()));
}
