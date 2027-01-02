//! Persistent native identities across serial and parallel sessions.
use serde_json::Value;
use slew_core::AgentIdKind;
use std::{collections::HashSet, fs, path::Path};

pub(super) fn assert_equivalent_circuits(left: &Value, right: &Value) {
    let design = |mut circuits: Value| {
        let mut unique = HashSet::new();
        let mut take_id = |item: &mut Value, kind: AgentIdKind| {
            let id = item.as_object_mut().unwrap().remove("agent_id").unwrap();
            let raw = kind
                .decode(id.as_str().unwrap())
                .expect("canonical typed ID");
            assert!(unique.insert((kind, raw)), "duplicate {id}");
        };
        for circuit in circuits.as_array_mut().unwrap() {
            take_id(circuit, AgentIdKind::Circuit);
            for c in circuit["components"].as_array_mut().unwrap() {
                take_id(c, AgentIdKind::Component);
            }
            for w in circuit["wires"].as_array_mut().unwrap() {
                take_id(w, AgentIdKind::Wire);
            }
        }
        circuits
    };
    assert_eq!(design(left.clone()), design(right.clone()));
}

/// Independent sessions propose independent tags. Compare both servers' complete
/// change lists after checking and replacing only addition tags with their numeric references.
pub(super) fn assert_equivalent_changes(left: &Value, right: &Value) {
    let normalized = |mut changes: Value| {
        for c in changes.as_array_mut().unwrap() {
            let kind = match c["op"].as_str().unwrap() {
                "add_component" | "add_plugin" => AgentIdKind::Component,
                "add_wire" => AgentIdKind::Wire,
                "add_circuit" => AgentIdKind::Circuit,
                _ => continue,
            };
            kind.decode(c["agent_id"].as_str().unwrap()).unwrap();
            if kind == AgentIdKind::Wire {
                let tags = c["wire_agent_ids"].as_array().unwrap();
                let ids = c["wire_ids"].as_array().unwrap();
                assert_eq!(tags.len(), ids.len());
                assert!(
                    tags.iter()
                        .all(|tag| kind.decode(tag.as_str().unwrap()).is_some())
                );
                assert_eq!(tags.iter().collect::<HashSet<_>>().len(), ids.len());
                if !ids.is_empty() {
                    assert_eq!(tags[0], c["agent_id"]);
                    assert_eq!(ids[0], c["id"]);
                }
                c.as_object_mut().unwrap().remove("wire_agent_ids");
            }
            c.as_object_mut().unwrap().remove("agent_id");
        }
        changes
    };
    assert_eq!(normalized(left.clone()), normalized(right.clone()));
}

pub(super) fn disk_hash(path: &Path) -> Value {
    slew_cli::Service::default()
        .call(slew_cli::Request::ProjectOpen {
            path: path.to_owned(),
        })
        .unwrap()["source_sha256"]
        .clone()
}

pub(super) fn assert_equivalent_files(left: &Path, right: &Path) {
    let design = |path: &Path| {
        let bytes = fs::read(path).unwrap();
        let mut project = slew_file::parse_native(&bytes).unwrap();
        assert_eq!(slew_file::serialize_native(&project).unwrap(), bytes);
        for d in &mut project.circuits {
            d.circuit.agent_ids = Default::default();
        }
        project
    };
    assert_eq!(design(left), design(right));
}

#[test]
fn save_and_open_copy_share_persistent_ids_even_after_numeric_reassignment() {
    use super::Client;
    use serde_json::json;
    let tmp = std::env::temp_dir().join(format!("cli-persist-{:016x}", getrandom::u64().unwrap()));
    fs::create_dir(&tmp).unwrap();
    let small = tmp.join("small.lrs");
    let copy = tmp.join("copy.lrs");
    use slew_core::{Component, Kind, Point, Project};
    let mut project = Project::single("top", Default::default());
    let child = project.add("child".into()).unwrap();
    project
        .circuit_mut(child)
        .unwrap()
        .circuit
        .add_component(Component::new(Kind::Pin, Point::ZERO));
    let instance = project.instance(child, Point::new(90, 90)).unwrap();
    let c = &mut project.main_circuit_mut().circuit;
    c.add_component(Component::new(Kind::Probe, Point::new(200, 200)));
    c.add_component(Component::new(Kind::Pin, Point::new(10, 10)));
    c.add_component(instance);
    c.add_wire(Point::new(10, 10), Point::new(40, 10)).unwrap();
    let bytes = super::memory_project::native(project);
    fs::write(&small, &bytes).unwrap();
    let root = tmp.to_str().unwrap();
    let mut first = Client::start(&["--root", root, "serve"]);
    first.send(json!({"tool":"project_open","arguments":{"path":"small.lrs"}}));
    let opened = first.read()["data"].clone();
    let id = &opened["session_id"];
    let snapshot = |cli: &mut Client| {
        cli.send(json!({"tool":"project_snapshot","arguments":{"session":id}}));
        cli.read()["data"]["circuits"].clone()
    };
    // Leave a gap in the session IDs that the native reader compacts on reopen.
    let top = snapshot(&mut first)[0]["id"].clone();
    first.data("project_patch",json!({"session":id,"dry_run":false,"ops":[{"op":"remove_component","circuit":top,"id":1}]}));
    let before = snapshot(&mut first);
    assert_eq!(fs::read(&small).unwrap(), bytes);
    first.send(json!({"tool":"project_save","arguments":{"session":id,"guard":{"source_sha256":opened["source_sha256"]}}}));
    let saved = first.read()["data"].clone();
    assert_eq!(saved["saved"], true);
    assert_eq!(snapshot(&mut first), before);
    first.finish();
    assert_eq!(fs::read(small.with_extension("lrs.bak")).unwrap(), bytes);
    fs::copy(&small, &copy).unwrap();

    let mut parallel = Client::start(&["--root", root, "serve", "--jobs", "4"]);
    for file in ["small.lrs", "copy.lrs"] {
        let opened = parallel.tool("project_open", json!({"path":file}));
        let data = &opened["data"];
        let args = json!({"session":data["session_id"]});
        assert_eq!(data["source_sha256"], saved["source_sha256"]);
        let response = parallel.tool("project_snapshot", args.clone());
        assert_eq!(response["ok"], true);
        let after = &response["data"]["circuits"];
        for (a, b) in before
            .as_array()
            .unwrap()
            .iter()
            .zip(after.as_array().unwrap())
        {
            assert_eq!(a["agent_id"], b["agent_id"]);
            for group in ["components", "wires"] {
                let ids = |v: &Value| {
                    v[group]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|obj| obj["agent_id"].clone())
                        .collect::<Vec<_>>()
                };
                assert_eq!(ids(a), ids(b));
            }
        }
        assert_ne!(
            before[0]["components"][0]["id"],
            after[0]["components"][0]["id"]
        );
        let again = parallel.tool("project_save", args);
        assert_eq!(again["data"]["source_sha256"], saved["source_sha256"]);
    }
    parallel.finish();
    assert_eq!(fs::read(&copy).unwrap(), fs::read(&small).unwrap());
    assert_eq!(
        fs::read(copy.with_extension("lrs.bak")).unwrap(),
        fs::read(&small).unwrap()
    );
    fs::remove_dir_all(tmp).unwrap();
}

#[test]
fn saved_ids_target_the_same_objects_through_preview_and_apply_after_reopen() {
    use super::Client;
    use serde_json::json;
    let dir = std::env::temp_dir().join(format!("cli-refs-{:016x}", getrandom::u64().unwrap()));
    fs::create_dir(&dir).unwrap();
    let path = dir.join("test.lrs");
    use slew_core::{Component, Kind, Point, Project};
    let mut p = Project::default();
    let c = &mut p.main_circuit_mut().circuit;
    c.add_component(Component::new(Kind::Probe, Point::new(100, 100)));
    c.add_component(Component::new(Kind::Pin, Point::ZERO));
    c.add_wire(Point::ZERO, Point::new(50, 0)).unwrap();
    fs::write(&path, super::memory_project::native(p)).unwrap();
    let root = dir.to_str().unwrap();
    let mut first = Client::start(&["--root", root, "serve"]);
    first.send(json!({"tool":"project_open","arguments":{"path":"test.lrs"}}));
    let opened = first.read();
    assert_eq!(opened["data"]["partial"], false, "{opened}");
    let first_id = opened["data"]["session_id"].clone();
    first.data(
        "project_patch",
        json!({"session":first_id,"dry_run":false,"ops":[{"op":"remove_component","id":1}]}),
    );
    first.send(json!({"tool":"project_snapshot","arguments":{"session":first_id}}));
    let initial = first.read()["data"]["circuits"][0].clone();
    let pin = &initial["components"][0];
    let wire = &initial["wires"][0];
    first.send(json!({"tool":"project_save","arguments":{"session":first_id}}));
    assert_eq!(first.read()["ok"], true);
    first.finish();

    let ops = json!([{"op":"remove_wire","agent_id":wire["agent_id"]},
        {"op":"move_component","agent_id":pin["agent_id"],"position":[100,50]},
        {"op":"update_component","agent_id":pin["agent_id"],"properties":{"label":"saved pin"}}]);
    let saved = fs::read(&path).unwrap();
    let mut cli = Client::start(&["--root", root, "serve"]);
    cli.send(json!({"tool":"project_open","arguments":{"path":"test.lrs"}}));
    let session = cli.read()["data"]["session_id"].clone();
    cli.send(
        json!({"tool":"project_patch","arguments":{"session":session,"ops":ops,"dry_run":true}}),
    );
    let preview = cli.read()["data"]["changes"].clone();
    assert_eq!(preview[1]["agent_id"], pin["agent_id"]);
    assert_ne!(preview[1]["id"], pin["id"]);
    cli.finish();

    let mut parallel = Client::start(&["--root", root, "serve", "--jobs", "4"]);
    let open = parallel.tool("project_open", json!({"path":"test.lrs"}));
    let session = &open["data"]["session_id"];
    let patch = parallel.tool(
        "project_patch",
        json!({"session":session,"ops":ops,"dry_run":false}),
    );
    assert_eq!(patch["ok"], true);
    assert_eq!(patch["data"]["changes"], preview);
    assert_eq!(fs::read(&path).unwrap(), saved);
    assert_eq!(
        parallel.tool("project_save", json!({"session":session}))["ok"],
        true
    );
    parallel.finish();
    assert_eq!(fs::read(path.with_extension("lrs.bak")).unwrap(), saved);
    let mut last = Client::start(&["--root", root, "serve"]);
    last.send(json!({"tool":"project_open","arguments":{"path":"test.lrs"}}));
    let session = last.read()["data"]["session_id"].clone();
    last.send(json!({"tool":"project_snapshot","arguments":{"session":session}}));
    let circuit = last.read()["data"]["circuits"][0].clone();
    assert_eq!(circuit["wires"], json!([]));
    assert_eq!(circuit["components"][0]["label"], "saved pin");
    assert_eq!(circuit["components"][0]["position"], json!([100, 50]));
    assert_eq!(circuit["components"][0]["agent_id"], pin["agent_id"]);
    last.finish();
    fs::remove_dir_all(dir).unwrap();
}
