use super::{Temp, open};
use crate::{Request, Result, Service, digest};
use serde_json::{Value, json};
use std::{fs, path::PathBuf};

static SOURCE: std::sync::LazyLock<Vec<u8>> = std::sync::LazyLock::new(|| {
    use slew_core::{Component, Kind, Point, Project};
    let mut p = Project::single("top", Default::default());
    let c = &mut p.main_circuit_mut().circuit;
    c.add_component(Component::new(Kind::Pin, Point::new(10, 10)));
    c.add_component(Component::new(Kind::Probe, Point::new(70, 10)));
    c.add_wire(Point::new(10, 10), Point::new(70, 10)).unwrap();
    super::native_bytes(p)
});

struct Fixture {
    _temp: Temp,
    path: PathBuf,
    cli: Service,
    id: String,
}
impl Fixture {
    fn new(bytes: &[u8]) -> Self {
        let temp = Temp::new();
        let path = temp.0.join("project.lrs");
        fs::write(&path, bytes).unwrap();
        let mut cli = Service::default();
        let id = open(&mut cli, &path);
        Self {
            _temp: temp,
            path,
            cli,
            id,
        }
    }
    fn call(&mut self, name: &str, mut args: Value) -> Result<Value> {
        args["session"] = self.id.clone().into();
        self.cli.call(Request::from_arguments(name, args)?)
    }
    fn snapshot(&mut self) -> Value {
        self.call("project_snapshot", json!({})).unwrap()
    }
    fn patch(&mut self, ops: Value, dry: bool) -> Result<Value> {
        self.call("project_patch", json!({"ops":ops,"dry_run":dry}))
    }
    fn backup(&self) -> PathBuf {
        self.path.with_extension("lrs.bak")
    }
}

#[test]
fn all_ten_operations_preview_commit_save_and_reopen() {
    let mut f = Fixture::new(&SOURCE);
    let first = f.snapshot();
    f.call("simulation_open", json!({})).unwrap();
    let probe = first["circuits"][0]["components"][1]["id"].clone();
    let wire = first["circuits"][0]["wires"][0]["id"].clone();
    let ops = json!([
        {"op":"move_component","id":1,"position":[20,10]},
        {"op":"update_component","id":1,"properties":{"bits":4,"output":true,"three_state":true,"pull":"down","label_facing":"west","label":"A & B","color":[1,2,3,255],"font":{"size":22,"italic":true}}},
        {"op":"add_circuit","name":"unit"},{"op":"rename_circuit","id":2,"name":"alu"},{"op":"set_main_circuit","id":2},
        {"op":"add_component","circuit":2,"kind":"Tunnel","position":[100,50],"properties":{"bits":8,"label":"BUS"}},
        {"op":"add_raw_wire","circuit":2,"from":[100,50],"to":[150,50]},
        {"op":"add_circuit","name":"unused"},{"op":"remove_circuit","id":3}]);
    let dry = f.patch(ops.clone(), true).unwrap();
    assert_eq!(first, f.snapshot());
    assert!(f.call("simulation_state", json!({})).is_ok());
    let apply = f.patch(ops, false).unwrap();
    assert_eq!(dry["changes"], apply["changes"]);
    assert_eq!(
        f.call("simulation_state", json!({})).unwrap_err().code,
        "simulation_not_open"
    );
    let second = f.snapshot();
    assert_eq!(second["main"], 2);
    let p = &second["circuits"][0]["components"][0];
    assert_eq!(p["position"], json!([20, 10]));
    assert_eq!(p["label"], "A & B");
    assert_eq!(p["font"]["size"], 22);
    assert_eq!(second["circuits"][0]["components"][1]["id"], probe);
    assert_eq!(second["circuits"][0]["wires"][0]["id"], wire);
    let w = &apply["changes"][6]["id"];
    assert_eq!(second["circuits"][1]["wires"][0]["id"], *w);
    assert_eq!(
        second["circuits"][1]["components"][0]["id"],
        apply["changes"][5]["id"]
    );
    f.patch(json!([{"op":"remove_component","circuit":1,"id":probe},{"op":"remove_wire","circuit":2,"id":w}]),false).unwrap();
    assert_eq!(fs::read(&f.path).unwrap(), *SOURCE);
    assert!(!f.backup().exists());
    let old = first["source_sha256"].clone();
    let saved = f
        .call(
            "project_save",
            json!({"guard":{"source_sha256":old},"backup":true}),
        )
        .unwrap();
    let bytes = fs::read(&f.path).unwrap();
    assert_eq!(fs::read(f.backup()).unwrap(), *SOURCE);
    assert_eq!(saved["source_sha256"], digest::sha256(&bytes));
    assert_ne!(saved["source_sha256"], old);
    assert_eq!(f.snapshot()["circuits"][0]["components"][0]["id"], 1);
    f.patch(
        json!([{"op":"rename_circuit","id":2,"name":"new main"}]),
        false,
    )
    .unwrap();
    f.call("project_save", json!({})).unwrap();
    assert_eq!(fs::read(f.backup()).unwrap(), bytes);
    f.id = open(&mut f.cli, &f.path);
    let reopened = f.snapshot();
    assert_eq!(reopened["partial"], false);
    assert_eq!(reopened["circuits"][1]["name"], "new main");
    assert_eq!(reopened["circuits"][0]["components"][0]["label"], "A & B");
    assert_eq!(reopened["circuits"][0]["components"][0]["pull"], "down");
    assert!(
        reopened["circuits"][1]["wires"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn failure_of_each_operation_rolls_back_allocations_and_simulation() {
    let mut f = Fixture::new(&SOURCE);
    let before = f.snapshot();
    f.call("simulation_open", json!({})).unwrap();
    for (op, code) in [
        (
            json!({"op":"add_component","circuit":1,"kind":"Plugin component","position":[0,0]}),
            "unsupported_component",
        ),
        (
            json!({"op":"move_component","id":1,"position":[1000001,0]}),
            "invalid_edit",
        ),
        (
            json!({"op":"update_component","id":1,"properties":{"font":{"fontname":"X"}}}),
            "invalid_property",
        ),
        (json!({"op":"remove_component","id":99}), "invalid_edit"),
        (
            json!({"op":"add_wire","circuit":1,"from":[0,0],"to":[10,10]}),
            "invalid_edit",
        ),
        (
            json!({"op":"add_wire","circuit":1,"from":[0,0],"to":[0,0]}),
            "invalid_edit",
        ),
        (json!({"op":"remove_wire","id":1}), "invalid_edit"),
        (json!({"op":"add_circuit","name":"top"}), "invalid_edit"),
        (
            json!({"op":"rename_circuit","id":1,"name":""}),
            "invalid_edit",
        ),
        (json!({"op":"remove_circuit","id":88}), "invalid_edit"),
        (json!({"op":"set_main_circuit","id":99}), "invalid_edit"),
        (
            json!({"op":"update_component","id":1,"properties":{"label":"x".repeat(65537)}}),
            "invalid_property",
        ),
        (
            json!({"op":"move_component","id":1,"position":["bad",5]}),
            "invalid_arguments",
        ),
    ] {
        let error = f
            .patch(json!([{"op":"add_circuit","name":"provisional"},op]), false)
            .unwrap_err();
        assert_eq!(error.code, code, "{op}");
        assert_eq!(error.details["op_index"], 1, "{op}");
        assert_eq!(f.snapshot(), before);
    }
    assert!(f.call("simulation_state", json!({})).is_ok());
    assert_eq!(
        f.patch(json!([{"op":"add_circuit","name":"next"}]), false)
            .unwrap()["changes"][0]["id"],
        2
    );
}

#[test]
fn stale_source_and_failed_backup_protect_bytes_and_session() {
    let mut f = Fixture::new(&SOURCE);
    let old = f.snapshot()["source_sha256"].clone();
    let ops = json!([{"op":"add_circuit","name":"local"}]);
    let wrong = "0".repeat(64);
    assert_eq!(
        f.call(
            "project_patch",
            json!({"ops":ops,"dry_run":false,"guard":{"source_sha256":wrong}})
        )
        .unwrap_err()
        .code,
        "conflict"
    );
    f.patch(ops, false).unwrap();
    let edited = f.snapshot();
    assert_eq!(
        f.call("project_save", json!({"guard":{"source_sha256":wrong}}))
            .unwrap_err()
            .code,
        "conflict"
    );
    fs::write(&f.path, "external change").unwrap();
    assert_eq!(
        f.call("project_save", json!({"guard":{"source_sha256":old}}))
            .unwrap_err()
            .code,
        "conflict"
    );
    assert_eq!(fs::read(&f.path).unwrap(), b"external change");
    assert!(!f.backup().exists());
    fs::write(&f.path, &*SOURCE).unwrap();
    fs::create_dir(f.backup()).unwrap();
    assert_eq!(
        f.call("project_save", json!({})).unwrap_err().code,
        "backup_failed"
    );
    assert_eq!(fs::read(&f.path).unwrap(), *SOURCE);
    assert_eq!(f.snapshot(), edited);
    f.call("project_save", json!({"backup":false})).unwrap();
    assert!(f.backup().is_dir());
}

#[test]
fn referenced_circuits_and_custom_port_bindings_survive_failed_transactions() {
    use slew_core::{Component, Kind, Point, Project};
    let mut project = Project::single("top", Default::default());
    let child = project.add("child".into()).unwrap();
    let d = project.circuit_mut(child).unwrap();
    for x in [10, 50] {
        d.circuit
            .add_component(Component::new(Kind::Pin, Point::new(x, 10)));
    }
    d.circuit.appearance = Some(d.editable_appearance());
    let instance = project.instance(child, Point::new(100, 100)).unwrap();
    project.main_circuit_mut().circuit.add_component(instance);
    let bytes = super::native_bytes(project);
    let mut f = Fixture::new(&bytes);
    let before = f.snapshot();
    assert_eq!(before["partial"], false);
    for (op, code) in [
        (json!({"op":"remove_circuit","id":2}), "invalid_edit"),
        (
            json!({"op":"update_component","circuit":1,"id":1,"properties":{"interface_ports":[]}}),
            "invalid_property",
        ),
    ] {
        let result = f.patch(
            json!([{"op":"rename_circuit","id":1,"name":"top2"},op]),
            false,
        );
        let error = result.unwrap_err();
        assert_eq!(error.code, code, "{op}");
        assert_eq!(error.details["attribution"], "exact");
        assert_eq!(error.details["op_index"], 1);
        assert_eq!(f.snapshot(), before);
    }
    assert_eq!(fs::read(&f.path).unwrap(), bytes);
    let mut single = Fixture::new(&SOURCE);
    assert_eq!(
        single
            .patch(json!([{"op":"remove_circuit","id":1}]), false)
            .unwrap_err()
            .code,
        "invalid_edit"
    );
}

#[cfg(unix)]
#[test]
fn replacement_symlinks_are_preserved_on_save_conflict() {
    use std::os::unix::fs::symlink;
    let mut f = Fixture::new(&SOURCE);
    let other = f.path.with_extension("other");
    fs::rename(&f.path, &other).unwrap();
    symlink(&other, &f.path).unwrap();
    assert_eq!(
        f.call("project_save", json!({})).unwrap_err().code,
        "conflict"
    );
    assert_eq!(fs::read_link(&f.path).unwrap(), other);
    assert_eq!(fs::read(&other).unwrap(), *SOURCE);
    assert!(!f.backup().exists());
    // A dangling directory entry is an existing destination for atomic creation.
    let missing = f.path.with_extension("missing");
    symlink(&missing, f.backup()).unwrap();
    let result = slew_preferences::storage::replace_checked(&f.backup(), b"new", None, None);
    assert!(matches!(
        result,
        Err(slew_preferences::storage::WriteError::Conflict)
    ));
    assert_eq!(fs::read_link(f.backup()).unwrap(), missing);
}

#[test]
fn ambiguous_ids_require_an_owner_and_offline_plugin_instances_can_move_or_be_removed() {
    let mut fixture = slew_file::parse_native(&SOURCE).unwrap();
    fixture.add("other".into()).unwrap();
    let guest = slew_plugin::Plugin::load(slew_plugin_fixtures::registers()).unwrap();
    let plugin = slew_core::Component::from_plugin(
        guest.manifest().components().remove(0),
        slew_core::Point::ZERO,
    );
    let c = &mut fixture.circuits[0].circuit;
    c.agent_ids.items.remove(&c.wires[0].id);
    c.wires.clear();
    fixture.circuits[1].circuit.add_component(plugin);
    let mut f = Fixture::new(&super::native_bytes(fixture));
    let orig = f.snapshot();
    for (op, code) in [
        (json!({"op":"remove_component","id":1}), "ambiguous_id"),
        (
            json!({"op":"update_component","circuit":2,"id":1,"properties":{"label":"new"}}),
            "unsupported_component",
        ),
    ] {
        assert_eq!(f.patch(json!([op]), false).unwrap_err().code, code);
    }
    assert_eq!(f.snapshot(), orig);
    f.patch(json!([{"op":"remove_component","circuit":1,"id":1}]), false)
        .unwrap();
    assert_eq!(
        f.snapshot()["circuits"][1]["components"],
        orig["circuits"][1]["components"]
    );
    f.patch(
        json!([{"op":"move_component","circuit":2,"id":1,"position":[20,20]}]),
        false,
    )
    .unwrap();
    assert_eq!(
        f.snapshot()["circuits"][1]["components"][0]["position"],
        json!([20, 20])
    );
    f.patch(json!([{"op":"remove_component","circuit":2,"id":1}]), false)
        .unwrap();
    assert_eq!(f.snapshot()["circuits"][1]["components"], json!([]));
}

#[test]
fn supported_families_round_trip_and_reject_attributes_the_codec_cannot_persist() {
    let mut f = Fixture::new(&SOURCE);
    let settings = [
        (
            "XOR Gate",
            json!({"inputs":4,"size":"Wide","negation_mask":9,"xor_odd":true,"bits":8}),
        ),
        (
            "Even Parity",
            json!({"inputs":32,"size":"Medium","negation_mask":2147483648u32,"output":"floating/1"}),
        ),
        ("Probe", json!({"radix":"hex","label_facing":"west"})),
        ("Tunnel", json!({"bits":32,"label":"data"})),
        (
            "Splitter",
            json!({"fanout":3,"input_bits":4,"mapping":[2,null,1,0]}),
        ),
        ("NOT Gate", json!({"size":"Wide"})),
    ];
    let ops:Vec<_>=settings.iter().enumerate().map(|(i,(kind,properties))|json!({"op":"add_component","kind":kind,"circuit":1,"position":[100*i,100],"properties":properties})).collect();
    f.patch(json!(ops), false).unwrap();
    f.call("project_save", json!({"backup":false})).unwrap();
    f.id = open(&mut f.cli, &f.path);
    let snap = f.snapshot();
    assert_eq!(snap["partial"], false);
    for (i, (_, properties)) in settings.iter().enumerate() {
        let c = &snap["circuits"][0]["components"][i + 2];
        for (key, v) in properties.as_object().unwrap() {
            assert_eq!(&c[key], v, "{key}");
        }
    }
    for (kind, properties) in [
        ("Buffer", json!({"size":"Wide"})),
        ("NOT Gate", json!({"size":"Medium"})),
        ("AND Gate", json!({"inputs":9})),
        ("XOR Gate", json!({"inputs":3,"negation_mask":8})),
        ("Odd Parity", json!({"output":"bad"})),
        ("Splitter", json!({"fanout":2,"mapping":[2,1,0,1]})),
        ("Probe", json!({"bits":8})),
        ("Tunnel", json!({"color":[0,0,0,255]})),
    ] {
        let err=f.patch(json!([{"op":"add_component","kind":kind,"circuit":1,"position":[0,0],"properties":properties}]),false).unwrap_err();
        assert_eq!(err.code, "invalid_property", "{kind}");
        assert_eq!(err.details["op_index"], 0);
    }
}

#[test]
fn wire_normalization_returns_surviving_ids_and_preserves_other_geometry() {
    let mut f = Fixture::new(&SOURCE);
    let before = f.snapshot();
    let result = f
        .patch(
            json!([
                {"op":"add_component","circuit":1,"kind":"Probe","position":[40,80]},
                {"op":"add_raw_wire","circuit":1,"from":[10,80],"to":[90,80]}
            ]),
            false,
        )
        .unwrap();
    let added = result["changes"][1]["wire_ids"].as_array().unwrap();
    assert_eq!(added.len(), 2);
    assert!(added.contains(&result["changes"][1]["id"]));
    let after = f.snapshot();
    let wires = after["circuits"][0]["wires"].as_array().unwrap();
    assert!(wires.contains(&before["circuits"][0]["wires"][0]));
    for id in added {
        assert!(wires.iter().any(|w| w["id"] == *id));
    }
}

#[test]
fn concurrent_sessions_cannot_overwrite_a_new_source_or_its_backup() {
    use std::{sync::Barrier, thread};
    let f = Fixture::new(&SOURCE);
    let barrier = Barrier::new(2);
    thread::scope(|scope| {
        let writers=["left","right"].map(|name| {
            let (path,barrier)=(&f.path,&barrier);
            scope.spawn(move||{
                let mut cli=Service::default();let session=open(&mut cli,path);
                let req=Request::from_arguments("project_patch", json!({"session":session,"dry_run":false,"ops":[{"op":"add_circuit","name":name}]})).unwrap();
                cli.call(req).unwrap();barrier.wait();
                cli.call(Request::ProjectSave{session,guard:Default::default(),backup:true})
            })
        });
        let results = writers.map(|w| w.join().unwrap());
        assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
        assert_eq!(
            results.into_iter().find_map(Result::err).unwrap().code,
            "conflict"
        );
    });
    assert_eq!(fs::read(f.backup()).unwrap(), *SOURCE);
    assert_eq!(
        slew_file::parse_native(&fs::read(&f.path).unwrap())
            .unwrap()
            .circuits
            .len(),
        2
    );
}

mod agent_ids;
mod builtins;
mod catalog;
mod instances;
mod io;
mod memory;
mod pla;
mod plugins;
mod references;
mod sequential;

#[test]
fn native_read_only_library_rejects_patch_batches_but_allows_local_edits() {
    let mut f = Fixture::new(&SOURCE);
    let mut up = slew_core::Project::default();
    up.main_circuit_mut().circuit.agent_ids.circuit = Some(100);
    let mut editor = slew_editor::Editor::<()>::default();
    let source = slew_core::CircuitLibrarySource {
        id: "lib".into(),
        name: "Lib".into(),
        path: "lib.lrs".into(),
        fallback: String::new(),
        content_sha256: "1".repeat(64),
    };
    editor.import_circuit_library(source, &up, &[]).unwrap();
    let mut p = editor.session.project;
    p.main_circuit_mut().circuit.agent_ids.circuit = Some(2);
    fs::write(&f.path, slew_file::serialize_native(&p).unwrap()).unwrap();
    f.id = open(&mut f.cli, &f.path);
    let before = f.snapshot();
    let sheets = before["circuits"].as_array().unwrap();
    let imported = sheets.iter().find(|d| d["name"] == "Lib::main").unwrap();
    let local = sheets.iter().find(|d| d["name"] == "main").unwrap();
    let edit = json!({"op":"add_wire","circuit":local["id"],"from":[0,0],"to":[20,0]});
    for op in [
        json!({"op":"add_wire","circuit":imported["id"],"from":[0,0],"to":[40,0]}),
        json!({"op":"rename_circuit","agent_id":imported["agent_id"],"name":"edit"}),
        json!({"op":"remove_circuit","id":imported["id"]}),
    ] {
        let err = f.patch(json!([edit, op]), false).unwrap_err();
        assert!(err.message.contains("read-only"), "{err:?}");
        assert_eq!(f.snapshot(), before);
    }
    f.patch(json!([edit]), false).unwrap();
}
