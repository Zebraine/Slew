use super::support::Temp;
use crate::workspace::WorkspaceExt;
use crate::{
    files::Files,
    storage::{self, SaveMode, Storage},
};
use slew_core::{Circuit, Component, Gate, Kind, Point, Project};
use slew_file::Document;
use std::fs;
fn circuit() -> Project {
    let mut c = Circuit::default();
    c.add_component(Component::new(Kind::Gate(Gate::And), Point::new(200, 100)));
    let mut p = Project::single("main", c);
    slew_file::native::IdentityAssignments::default()
        .complete(&mut p)
        .unwrap();
    p
}

#[test]
fn backup_rotates_exactly_one_generation_of_disk_bytes() {
    let dir = Temp::new();
    let path = dir.path("layout.lrs");
    let backup = dir.path("layout.lrs.bak");
    let mut disk = Storage::new();
    let mut project = circuit();
    disk.save_native_fixture(&project, &path);
    assert!(!backup.exists());
    let original = fs::read(&path).unwrap();
    project.circuits[0].name = "first".into();
    disk.save(&project, &path, SaveMode::Current, true).unwrap();
    assert_eq!(fs::read(&backup).unwrap(), original);
    let first = fs::read(&path).unwrap();
    project.circuits[0].name = "second".into();
    disk.save(&project, &path, SaveMode::Current, true).unwrap();
    assert_eq!(fs::read(&backup).unwrap(), first);
    assert_eq!(
        slew_file::parse_native(&fs::read(&path).unwrap()).unwrap(),
        project
    );
    assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 3);
    fs::write(&path, b"external edit").unwrap();
    assert!(disk.save(&project, &path, SaveMode::Current, true).is_err());
    assert_eq!(fs::read(&backup).unwrap(), first);
    assert_eq!(fs::read(&path).unwrap(), b"external edit");
}

#[cfg(unix)]
#[test]
fn new_backup_inherits_private_mode_and_never_follows_sidecar_links() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let dir = Temp::new();
    let path = dir.path("private.lrs");
    let backup = dir.path("private.lrs.bak");
    let mut disk = Storage::new();
    let project = circuit();
    disk.save_native_fixture(&project, &path);
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    disk.save(&project, &path, SaveMode::Current, true).unwrap();
    assert_eq!(
        fs::metadata(&backup).unwrap().permissions().mode() & 0o777,
        0o600
    );
    fs::remove_file(&backup).unwrap();
    symlink(&path, &backup).unwrap();
    assert!(
        disk.save(&Project::default(), &path, SaveMode::Current, true)
            .is_err()
    );
    assert!(backup.is_symlink());
    assert_eq!(
        fs::read(&path).unwrap(),
        slew_file::serialize_native(&project).unwrap()
    );
}
#[test]
fn disk_roundtrip_updates_baseline_only_after_success() {
    let dir = Temp::new();
    let path = dir.path("test.lrs");
    let mut storage = Storage::new();
    let mut circuit = circuit();
    assert!(storage.dirty(&circuit));
    storage.save_native_fixture(&circuit, &path);
    assert!(!storage.dirty(&circuit));
    circuit.main_circuit_mut().circuit.components[0].label = "saved again".into();
    storage
        .save(&circuit, &path, SaveMode::Current, false)
        .unwrap();
    let mut loaded = Storage::new();
    assert!(!dir.path("test.lrs.bak").exists());
    let result = loaded.load(&path).unwrap();
    assert_eq!(result, circuit);
    let baseline = fs::read(&path).unwrap();
    circuit.main_circuit_mut().circuit.components[0].label = "pending".into();
    assert!(
        storage
            .save(
                &circuit,
                &dir.path("absent/failed.lrs"),
                SaveMode::Current,
                false
            )
            .is_err()
    );
    assert!(storage.dirty(&circuit));
    assert_eq!(storage.path.as_ref(), Some(&path));
    assert_eq!(fs::read(&path).unwrap(), baseline);
    fs::write(dir.path("invalid.lrs"), "broken project").unwrap();
    assert!(storage.load(&dir.path("invalid.lrs")).is_err());
    assert_eq!(storage.path.as_ref(), Some(&path));
    assert!(storage.dirty(&circuit));
    assert_eq!(
        fs::read_dir(&dir.0).unwrap().count(),
        3,
        "No temporary files remain"
    );
}
#[test]
fn external_changes_and_unconfirmed_overwrites_preserve_both_documents() {
    let dir = Temp::new();
    let path = dir.path("one.lrs");
    let other = dir.path("two.lrs");
    let mut storage = Storage::new();
    let circuit = circuit();
    storage.save_native_fixture(&circuit, &path);
    fs::write(&path, "external edit").unwrap();
    assert!(
        storage
            .save(&circuit, &path, SaveMode::Current, false)
            .is_err()
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), "external edit");
    fs::write(&other, "existing file").unwrap();
    assert!(
        storage
            .save(&circuit, &other, SaveMode::Current, false)
            .is_err()
    );
    assert_eq!(fs::read_to_string(&other).unwrap(), "existing file");
    let confirmed = storage::read(&other).unwrap();
    fs::write(&other, "changed again").unwrap();
    assert!(
        storage
            .save(
                &circuit,
                &other,
                SaveMode::Selected(Some(&confirmed)),
                false
            )
            .is_err()
    );
    let confirmed = storage::read(&other).unwrap();
    storage
        .save(
            &circuit,
            &other,
            SaveMode::Selected(Some(&confirmed)),
            false,
        )
        .unwrap();
    assert_eq!(storage.path.as_ref(), Some(&other));
    assert!(slew_file::parse_native(&fs::read(&other).unwrap()).is_ok());
}
#[test]
fn native_wires_retain_gate_connectivity_and_simulation() {
    let mut c = Circuit::default();
    for y in [150, 230] {
        let mut pin = Component::new(Kind::Pin, Point::new(200, y));
        pin.pin.three_state = false;
        c.add_component(pin);
    }
    let mut gate = Component::new(Kind::Gate(Gate::And), Point::new(340, 190));
    gate.gate_options.size = slew_core::GateSize::Narrow;
    c.add_component(gate);
    let mut output = Component::new(Kind::Pin, Point::new(440, 190));
    output.output = true;
    c.add_component(output);
    for (y, end) in [(150, 180), (230, 200)] {
        c.add_wire(Point::new(200, y), Point::new(270, y)).unwrap();
        c.add_wire(Point::new(270, y), Point::new(270, end))
            .unwrap();
        c.add_wire(Point::new(270, end), Point::new(310, end))
            .unwrap();
    }
    c.add_wire(Point::new(340, 190), Point::new(440, 190))
        .unwrap();
    let bytes = crate::test_support::native_bytes(&Document::single("main", c));
    let imported = slew_file::parse_native(&bytes).unwrap();
    let c = &imported.main_circuit().circuit;
    let mut sim = slew_sim::Simulator::default();
    sim.synchronize(c);
    sim.settle().unwrap();
    for (a, b, expected) in [(0, 0, 0), (1, 0, 0), (0, 1, 0), (1, 1, 1)] {
        sim.set_input(c.components[0].id, a);
        sim.set_input(c.components[1].id, b);
        sim.settle().unwrap();
        assert_eq!(
            sim.port_value(c.components[3].id, 0).unwrap().number(),
            Some(expected)
        );
    }
    assert_eq!(slew_file::serialize_native(&imported).unwrap(), bytes);
}
#[test]
fn replacing_document_resets_simulation_and_unsaved_actions_wait() {
    let dir = Temp::new();
    let path = dir.path("new.lrs");
    let mut c = Circuit::default();
    c.add_component(Component::new(Kind::Pin, Point::ZERO));
    fs::write(
        &path,
        crate::test_support::native_bytes(&Document::single("main", c.clone())),
    )
    .unwrap();
    let mut files = Files::default();
    let mut ws = crate::workspace::Workspace::default();
    let mut sim = slew_sim::ProjectSimulator::default();
    sim.synchronize(&Project::single("main", c.clone()), 1);
    sim.set_input(c.components[0].id, 1);
    files.load(&path, &mut ws, &mut sim);
    sim.synchronize(ws.project(), ws.simulation_root());
    sim.settle().unwrap();
    assert_eq!(
        sim.input(ws.circuit().components[0].id).unwrap().number(),
        Some(0)
    );
    ws.replace_project(circuit());
    let before = ws.circuit().clone();
    files.request(slew_editor::FileAction::New, &mut ws, &mut sim);
    assert!(files.busy());
    assert_eq!(ws.circuit(), &before);
    assert!(!files.allow_close);
}

#[test]
fn save_as_can_confirm_an_externally_modified_or_deleted_current_path() {
    let dir = Temp::new();
    let path = dir.path("document.lrs");
    let mut storage = Storage::new();
    let c = circuit();
    storage.save_native_fixture(&c, &path);
    fs::write(&path, "external change").unwrap();
    assert!(storage.save(&c, &path, SaveMode::Current, false).is_err());
    let confirmed = storage::read(&path).unwrap();
    storage
        .save(&c, &path, SaveMode::Selected(Some(&confirmed)), false)
        .unwrap();
    fs::remove_file(&path).unwrap();
    assert!(storage.save(&c, &path, SaveMode::Current, false).is_err());
    storage
        .save(&c, &path, SaveMode::Selected(None), false)
        .unwrap();
    assert!(!storage.dirty(&c));
}

#[test]
fn invalid_extensions_protect_the_target_and_leave_the_document_unbound() {
    let dir = Temp::new();
    let mut disk = Storage::new();
    let p = circuit();
    let bytes = slew_file::serialize_native(&p).unwrap();
    for name in ["blocked.circ", "other.txt", "no_extension"] {
        let path = dir.path(name);
        fs::write(&path, &bytes).unwrap();
        assert!(disk.load(&path).unwrap_err().contains(".lrs"));
        let err = disk
            .save(&p, &path, SaveMode::Selected(Some(&bytes)), true)
            .unwrap_err();
        assert!(err.contains(".lrs"));
        assert!(disk.path.is_none());
        assert_eq!(fs::read(&path).unwrap(), bytes);
        assert!(!dir.path(&format!("{name}.bak")).exists());
        assert!(!dir.path(&format!("{name}.lock")).exists());
    }
}

#[test]
fn native_library_hints_survive_repeated_save_as_and_direct_save() {
    let temp = Temp::new();
    let source = temp.path("source.lrs");
    let mut project = Project::default();
    project.main_circuit_mut().circuit.agent_ids.circuit = Some(10);
    fs::write(&source, slew_file::serialize_native(&project).unwrap()).unwrap();
    let mut lib = slew_file::libraries::inspect_circuit_library(&source)
        .unwrap()
        .source;
    lib.fallback.clear();
    project.circuit_libraries.push(lib);
    let original = temp.path("project.lrs");
    fs::write(&original, slew_file::serialize_native(&project).unwrap()).unwrap();
    let mut storage = Storage::new();
    let project = storage.load(&original).unwrap();
    for name in ["first", "second"] {
        let dir = temp.path(name);
        fs::create_dir(&dir).unwrap();
        let path = dir.join("project.lrs");
        storage
            .save(&project, &path, SaveMode::Selected(None), false)
            .unwrap();
        storage
            .save(&project, &path, SaveMode::Current, false)
            .unwrap();
        let disk = slew_file::parse_native(&fs::read(path).unwrap()).unwrap();
        assert_eq!(
            dir.join(&disk.circuit_libraries[0].path)
                .canonicalize()
                .unwrap(),
            source.canonicalize().unwrap()
        );
    }
}
