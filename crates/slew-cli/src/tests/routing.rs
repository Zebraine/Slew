use super::{Request, Service, Temp, json};
use serde_json::Value;
use std::{fs, path::Path};

mod authoring;
mod batch;
mod checkpoints;
mod clearance;
mod diagnostics;
mod extraction;
mod guided;
mod metrics;
mod render;
mod scope;
mod selective;
mod strict;
mod subcircuits;
mod symbols;
mod synthesis;

struct Board {
    service: Service,
    session: Value,
    dir: Temp,
}

impl Board {
    fn new() -> Self {
        Self::with_limit(None)
    }

    fn with_limit(limit: Option<usize>) -> Self {
        let dir = Temp::new();
        let mut service = Service::with_root(&dir.0).unwrap();
        if let Some(mib) = limit {
            service = service.with_memory_limit_mib(mib).unwrap();
        }
        let created = service
            .call(
                Request::from_arguments(
                    "project_create",
                    json!({"path":"board.lrs","id_seed":"routing"}),
                )
                .unwrap(),
            )
            .unwrap();
        Self {
            service,
            session: created["session_id"].clone(),
            dir,
        }
    }

    fn call(&mut self, tool: &str, mut args: Value) -> crate::Result<Value> {
        args["session"] = self.session.clone();
        self.service.call(Request::from_arguments(tool, args)?)
    }

    fn patch(&mut self, ops: Value, dry_run: bool) -> crate::Result<Value> {
        self.call("project_patch", json!({"ops":ops,"dry_run":dry_run}))
    }

    fn snapshot(&mut self) -> Value {
        self.call("project_snapshot", json!({})).unwrap()
    }
}

#[test]
fn rejects_invalid_endpoints_and_rolls_back_the_entire_batch() {
    let mut board = Board::new();
    let before = board.snapshot();
    let pin = json!({"alias":"a","port":"io"});
    let mut ops = vec![
        json!({"op":"add_component","circuit":1,"kind":"Pin","position":[0,0],"alias":"a","properties":{"label":"Data"}}),
        json!({"op":"add_component","circuit":1,"kind":"Pin","position":[100,0],"alias":"b","properties":{"label":"Data","bits":8}}),
        json!({"op":"add_component","circuit":1,"kind":"Text","position":[200,200],"alias":"text"}),
        json!({"op":"add_component","circuit":1,"kind":"LED","position":[100,100],"alias":"led"}),
        json!({"op":"connect_ports","circuit":1,"from":pin,"to":{"alias":"led","port":"in"}}),
    ];
    let mut invalid = vec![
        (
            json!({"op":"connect_net","circuit":1,"endpoints":[pin]}),
            "invalid_edit",
        ),
        (
            json!({"op":"connect_net","circuit":1,"endpoints":vec![pin.clone();65]}),
            "invalid_edit",
        ),
        (
            json!({"op":"connect_ports","from":pin,"to":pin}),
            "invalid_arguments",
        ),
        (
            json!({"op":"connect_ports","circuit":1,"from":pin,"to":pin,"typo":true}),
            "invalid_arguments",
        ),
        (
            json!({"op":"connect_ports","circuit":1,"from":pin,"to":pin,"name":"bad"}),
            "invalid_edit",
        ),
        (
            json!({"op":"connect_ports","circuit":1,"from":pin,"to":pin,"policy":{"tunnel_policy":"explicit"},"name":"x".repeat(65)}),
            "invalid_edit",
        ),
        (
            json!({"op":"connect_ports","circuit":1,"from":pin,"to":pin,"policy":{"tunnel_policy":"explicit"},"name":""}),
            "invalid_edit",
        ),
    ];
    for (to, code) in [
        (json!({"alias":"b","port":0}), "width_mismatch"),
        (json!({"label":"Data","port":0}), "ambiguous_target"),
        (json!({"label":"data","port":0}), "invalid_edit"),
        (json!({"alias":"a","port":"bad"}), "invalid_edit"),
        (json!({"alias":"text","port":0}), "invalid_edit"),
        (json!({"alias":"a","port":1}), "invalid_edit"),
        (json!({"alias":"a","id":1,"port":0}), "invalid_arguments"),
        (
            json!({"alias":"a","port":0,"typo":true}),
            "invalid_arguments",
        ),
        (json!({"alias":"a","port":-1}), "invalid_arguments"),
        (json!({"port":0}), "invalid_arguments"),
    ] {
        invalid.push((
            json!({"op":"connect_ports","circuit":1,"from":pin,"to":to}),
            code,
        ));
    }
    for (bad, code) in invalid {
        ops.push(bad.clone());
        let err = board.patch(json!(ops), false).unwrap_err();
        assert_eq!(err.details["op_index"], 5, "{bad} {err:?}");
        assert_eq!(err.code, code, "{bad} {err:?}");
        if code == "width_mismatch" {
            assert_eq!(err.details["widths"], json!([1, 8]));
        }
        if bad["to"]["port"] == "bad" {
            assert_eq!(err.details["available_ports"], json!(["io"]));
        }
        assert_eq!(before, board.snapshot());
        ops.pop();
    }
}

#[test]
fn tunnel_fallback_is_atomic_and_reconnecting_via_persistent_id_is_a_noop() {
    let mut board = Board::new();
    let before = board.snapshot();
    let mut ops = vec![
        json!({"op":"add_component","kind":"Pin","alias":"src","circuit":1,"position":[0,0],"properties":{"bits":8}}),
        json!({"op":"add_component","kind":"Probe","circuit":1,"position":[400,0],"properties":{"label":"Bus","facing":"west"}}),
        json!({"op":"add_component","kind":"Tunnel","circuit":1,"position":[0,200],"properties":{"label":"net_1"}}),
    ];
    for y in (-280..=280).step_by(70) {
        ops.push(json!({"op":"add_component","kind":"ROM","circuit":1,"position":[300,y]}));
    }
    ops.push(json!({"op":"connect_ports","circuit":1,"from":{"alias":"src","port":0},"to":{"label":"Bus","port":"in"}}));
    let err = board.patch(json!(ops), false).unwrap_err();
    assert_eq!(err.code, "route_blocked", "{err:?}");
    assert_eq!(err.details["op_index"], ops.len() - 1);
    assert_eq!(board.snapshot(), before);
    ops.last_mut().unwrap()["policy"] = json!({"tunnel_policy":"blocked"});
    let dry = board.patch(json!(ops), true).unwrap();
    assert_eq!(board.snapshot(), before);
    let result = board.patch(json!(ops), false).unwrap();
    assert_eq!(dry["changes"], result["changes"]);
    let change = &result["changes"][ops.len() - 1];
    assert_eq!(change["mode"], "tunnel");
    assert_eq!(change["wires"].as_array().unwrap().len(), 2);
    assert_eq!(change["tunnels"].as_array().unwrap().len(), 2);
    for t in change["tunnels"].as_array().unwrap() {
        assert_eq!(t["label"], "net_2");
        assert_eq!(t["bits"], 8);
        assert!(t["agent_id"].as_str().unwrap().starts_with("c-"));
        assert!(t["id"].is_number() && t["position"].is_array());
    }
    let again = board
        .patch(
            json!([{"op":"connect_net","circuit":1,"style":"tunnel","policy":{"tunnel_policy":"explicit"},"endpoints":[
        {"agent_id":result["changes"][0]["agent_id"],"port":0},
        {"id":result["changes"][1]["id"],"port":"IN"}]}]),
            false,
        )
        .unwrap();
    assert_eq!(again["changed"], false);
    assert_eq!(again["changes"][0]["mode"], "already_connected");
    assert_eq!(again["changes"][0]["wires"], json!([]));
    assert_eq!(again["changes"][0]["tunnels"], json!([]));
}

#[test]
fn routes_a_plugin_and_its_parent_instance_by_semantic_port_name() {
    let mut board = Board::new();
    fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins/input/input.wasm"),
        board.dir.0.join("input.wasm"),
    )
    .unwrap();
    let changes = board.call("project_patch", json!({"inspect":["diff"], "ops":[
        {"op":"add_circuit","name":"Keys","alias":"keys"},
        {"op":"add_plugin","alias":"keyboard","circuit_alias":"keys","position":[0,0],"tool":"keyboard",
         "source":{"plugin":"org.slew.input","version":"1.0.0","path":"input.wasm","fallback":""}},
        {"op":"add_component","circuit_alias":"keys","kind":"Constant","alias":"low","position":[-120,0],"properties":{"value":0}},
        {"op":"connect_net","circuit_alias":"keys","endpoints":[{"alias":"low","port":"out"},
          {"alias":"keyboard","port":"clock"},{"alias":"keyboard","port":"read"},{"alias":"keyboard","port":"clear"}]},
        {"op":"add_component","circuit_alias":"keys","kind":"Pin","alias":"out","position":[320,0],
         "properties":{"output":true,"facing":"west","bits":8,"label":"HeldKeys"}},
        {"op":"connect_ports","circuit_alias":"keys","from":{"alias":"keyboard","port":"held"},"to":{"alias":"out","port":0}},
        {"op":"add_component","circuit":1,"kind":"subcircuit","alias":"unit","circuit_target_alias":"keys","position":[0,0]},
        {"op":"add_component","circuit":1,"kind":"Pin","alias":"display","position":[320,0],
         "properties":{"output":true,"facing":"west","bits":8,"label":"Result"}},
        {"op":"connect_ports","circuit":1,"from":{"alias":"unit","port":"HeldKeys"},"to":{"alias":"display","port":"io"},
         "style":"tunnel","policy":{"tunnel_policy":"explicit"},"name":"KeysBus"}
    ]})).unwrap();
    assert!(
        changes["diff"]["fields"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["field"] == "plugin_sources" && f["after"][0]["plugin"] == "org.slew.input")
    );
    assert_eq!(changes["changes"][8]["tunnels"][0]["label"], "KeysBus");
    let check = board.call("project_check", json!({})).unwrap();
    assert_eq!(check["diagnostics"], json!([]), "{check}");
    let result = board
        .call(
            "simulation_test",
            json!({"steps":[{"assert":{"target":"Result","op":"eq","value":0}}]}),
        )
        .unwrap();
    assert_eq!(result["passed"], true, "{result}");
}

#[test]
fn w1_intermediate_overflow_repaired_before_unrelated_final_constraint() {
    let mut b = Board::new();
    let wires: Vec<_> = (0..4095)
        .map(|i| json!({"op":"add_raw_wire","circuit":1,"from":[0,i*20],"to":[200,i*20]}))
        .collect();
    b.patch(json!(wires), false).unwrap();
    let before = b.snapshot();
    let pin =
        json!({"op":"add_component","kind":"Pin","alias":"cut","position":[100,0],"circuit":1});
    let overflow = b.patch(json!([pin]), true).unwrap_err();
    assert_eq!(overflow.details["phase"], "normalize");
    assert_eq!(overflow.details["actual"], 4097);
    assert_eq!(overflow.details["limit"], 4096);
    assert_eq!(overflow.details["op_indices"], json!([0]));
    assert_eq!(overflow.details["attribution"], "exact");
    assert_eq!(overflow.details["op_index"], 0);
    let ops = json!([pin,{"op":"remove_component","alias":"cut"},{"op":"add_circuit","name":"Elsewhere"},
        {"op":"add_component","circuit":2,"kind":"Pin","position":[0,100]},
        {"op":"add_component","circuit":2,"kind":"Pin","position":[200,100],"properties":{"output":true,"facing":"west"}},
        {"op":"connect_net","circuit":2,"endpoints":[{"id":1,"port":0},{"id":2,"port":0}],"hard_limits":{"max_crossings":0}},
        {"op":"add_wire","circuit":2,"from":[100,0],"to":[100,200]}]);
    let error = b.patch(ops, false).unwrap_err();
    assert_eq!(error.details["constraint_op_index"], 5);
    assert_eq!(error.details["op_indices"], json!([5, 6]));
    assert_eq!(error.details["attribution"], "joint");
    assert!(error.details.get("op_index").is_none());
    assert_eq!(b.snapshot(), before);
}

#[test]
fn w1_native_aggregate_and_inspection_keep_session_and_external_reads_atomic() {
    let mut b = Board::new();
    let path = b.dir.0.join("image.hex");
    fs::write(&path, format!("v2.0 raw\n{}", "1 2 ".repeat(32768))).unwrap();
    let mut ops = vec![];
    for i in 1..=4 {
        ops.push(json!({"op":"add_component","kind":"ROM","circuit":1,"position":[i*200,0],"properties":{"address_bits":16,"bits":8}}));
        ops.push(json!({"op":"write_rom","circuit":1,"address":0,"target":{"id":i},"mode":"replace","hex_path":"image.hex"}));
    }
    b.call("simulation_open", json!({})).unwrap();
    let cp = b.call("simulation_checkpoint", json!({})).unwrap();
    let state = b.call("simulation_state", json!({})).unwrap();
    let before = b.snapshot();
    let first = b.patch(json!([ops[0]]), true).unwrap();
    let reads = crate::io::READS.get();
    let e = b.patch(json!(ops), false).unwrap_err();
    assert_eq!(
        crate::io::READS.get() - reads,
        4,
        "read each external input exactly once"
    );
    assert_eq!(e.details["attribution"], "aggregate", "{e:?}");
    assert_eq!(e.details["field_path"], "native.nodes");
    assert_eq!(e.details["limit"], 1_000_000);
    assert!(e.details["actual"].as_u64().unwrap() > 1_000_000);
    assert!(e.details.get("op_index").is_none());
    assert_eq!(e.details["op_indices"], json!([0, 1, 2, 3, 4, 5, 6, 7]));
    fs::write(path, "invalid").unwrap();
    let changed = b.patch(json!(ops), false).unwrap_err();
    assert_eq!(changed.details["op_index"], 1);
    assert_eq!(changed.details["attribution"], "exact");
    let error = b
        .call("project_patch", json!({"ops":ops,"inspect":["bad"]}))
        .unwrap_err();
    assert_eq!(error.details["phase"], "inspection");
    assert_eq!(error.details["attribution"], "request");
    assert!(error.details.get("op_index").is_none());
    assert_eq!(before, b.snapshot());
    assert_eq!(state, b.call("simulation_state", json!({})).unwrap());
    b.call(
        "simulation_restore",
        json!({"checkpoint":cp["checkpoint_id"]}),
    )
    .unwrap();
    assert_eq!(first, b.patch(json!([ops[0]]), true).unwrap());
}

#[test]
fn w1_diff_projects_document_changes_even_when_placement_is_identical() {
    let mut b = Board::new();
    b.patch(
        json!([
            {"op":"add_component","kind":"ROM","position":[0,0],"circuit":1},
            {"op":"add_component","kind":"PLA ROM","position":[300,0],"circuit":1},
            {"op":"add_circuit","name":"Cell"},
            {"op":"add_component","kind":"Pin","position":[0,0],"circuit":2},
            {"op":"set_appearance","circuit":2,"width":100,"height":60,"title":"A"},
            {"op":"add_component","kind":"Subcircuit","circuit":1,"position":[600,0],"circuit_id":2}
        ]),
        false,
    )
    .unwrap();
    let preview=b.patch(json!([
        {"op":"write_rom","target":{"id":1},"circuit":1,"address":2,"mode":"overlay","words":[3,3]},
        {"op":"edit_pla","target":{"id":2},"circuit":1,"cells":[{"plane":"and","row":0,"column":0,"value":"inverted"}]},
        {"op":"set_circuit_label","circuit":2,"text":"cell"},
        {"op":"set_appearance","circuit":2,"width":100,"height":60,"title":"B","replace_artwork":true},
        {"op":"move_component","circuit":1,"id":3,"position":[700,0]},
        {"op":"update_component","circuit":1,"id":1,"properties":{"label":"image"}}
    ]),true).unwrap();
    let diff = &preview["diff"];
    assert_eq!(diff["coverage"]["complete"], true);
    for field in ["rom_range", "pla_cell", "label", "artwork", "property"] {
        assert!(
            diff["fields"]
                .as_array()
                .unwrap()
                .iter()
                .any(|d| d["field"] == field && d["before"] != d["after"]),
            "{field}: {diff}"
        );
    }
    assert_eq!(diff["circuits"][0]["parent_contacts"][0]["component"], 3);
    assert_eq!(preview["final"][1]["components"][0]["kind"], "Pin");
}

#[test]
fn w1_admission_preserves_state_and_deltas_report_partial_coverage() {
    let mut b = Board::with_limit(Some(1));
    b.call("simulation_open", json!({})).unwrap();
    let state = b.call("simulation_state", json!({})).unwrap();
    let cp = b.call("simulation_checkpoint", json!({})).unwrap();
    let before = b.snapshot();
    let path = b.dir.0.join("image.hex");
    fs::write(&path, format!("v2.0 raw\n{}", "1 2 ".repeat(32768))).unwrap();
    let ops = json!([
        {"op":"add_component","kind":"ROM","circuit":1,"position":[0,0],"properties":{"address_bits":16,"bits":8}},
        {"op":"write_rom","circuit":1,"address":0,"target":{"id":1},"mode":"replace","hex_path":"image.hex"}
    ]);
    let preview = b.patch(ops.clone(), true).unwrap();
    let coverage = &preview["diff"]["coverage"];
    assert_eq!(coverage["complete"], false);
    assert_eq!(coverage["returned"], 4096);
    assert!(coverage["total"].as_u64().unwrap() >= 65536);
    let e = b.patch(ops, false).unwrap_err();
    assert_eq!(e.code, "memory_limit");
    assert_eq!(e.details["attribution"], "request");
    assert_eq!(e.details["phase"], "admission");
    assert_eq!(e.details["limit"], 1024 * 1024);
    assert!(e.details["actual"].as_u64().unwrap() > 1024 * 1024);
    assert!(e.details.get("op_index").is_none());
    assert_eq!(before, b.snapshot());
    assert_eq!(state, b.call("simulation_state", json!({})).unwrap());
    b.call(
        "simulation_restore",
        json!({"checkpoint":cp["checkpoint_id"]}),
    )
    .unwrap();
    let decode = b
        .call("project_patch", json!({"ops":[],"unsupported":true}))
        .unwrap_err();
    assert_eq!(decode.details["attribution"], "request");
    assert_eq!(decode.details["phase"], "decode");
}

#[test]
fn w1_rerouted_wire_keeps_branches_before_normalization() {
    let mut b = Board::new();
    let preview = b
        .patch(
            json!([
                {"op":"add_raw_wire","circuit":1,"from":[0,0],"to":[300,0]},
                {"op":"add_component","circuit":1,"kind":"Pin","position":[100,0],"alias":"mid"},
                {"op":"move_component","alias":"mid","position":[100,100]}
            ]),
            true,
        )
        .unwrap();
    let id = &preview["identity"];
    assert_eq!(id["cuts"][0]["reason"], "terminal");
    assert_eq!(id["cuts"][0]["geometry_op_index"], 2);
    assert_eq!(id["cuts"][0]["position"], json!([100, 0]));
    assert!(
        id["lineage"]
            .as_array()
            .unwrap()
            .iter()
            .any(|edge| edge["kind"] == "split" && edge["from"] != edge["to"])
    );
    assert_eq!(
        preview["changes"][0]["wire_ids"].as_array().unwrap().len(),
        preview["final"][0]["wires"].as_array().unwrap().len()
    );
    assert!(preview["changes"][0]["wire_ids"].as_array().unwrap().len() > 1);
}

#[test]
fn w1_hierarchy_attribution_follows_the_instance_path() {
    let mut b = Board::new();
    let mut ops = vec![json!({"op":"add_component","kind":"Pin","circuit":1,"position":[0,0]})];
    for i in 1..=33 {
        ops.push(json!({"op":"add_circuit","name":format!("level{i}")}));
        ops.push(json!({"op":"add_component","kind":"Subcircuit","circuit":i,"circuit_id":i+1,"position":[100,0]}));
    }
    let e = b.patch(json!(ops), true).unwrap_err();
    assert_eq!(e.details["field_path"], "hierarchy.depth");
    assert_eq!(e.details["actual"], 33);
    assert_eq!(e.details["limit"], 32);
    assert_eq!(e.details["definition"], 1);
    assert_eq!(e.details["attribution"], "joint");
    assert_eq!(
        e.details["op_indices"],
        json!((2..=66).step_by(2).collect::<Vec<_>>())
    );
    assert!(e.details.get("op_index").is_none());
}

#[test]
fn w1_each_segment_tracks_only_its_own_cut_writers() {
    let mut b = Board::new();
    let result = b
        .patch(
            json!([
                {"op":"add_raw_wire","circuit":1,"from":[0,0],"to":[400,0]},
                {"op":"add_component","circuit":1,"kind":"Pin","position":[100,0]},
                {"op":"add_raw_wire","circuit":1,"from":[300,0],"to":[300,100]}
            ]),
            true,
        )
        .unwrap();
    let journal = &result["identity"];
    let first = &result["changes"][0];
    let inserted = journal["objects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["agent_id"] == first["agent_id"])
        .unwrap();
    assert_eq!(first["wire_ids"].as_array().unwrap().len(), 3);
    assert_eq!(inserted["geometry_op_index"], 1);
    assert_eq!(journal["cuts"][0]["reason"], "terminal");
    assert_eq!(journal["cuts"][1]["reason"], "perpendicular_endpoint");
    assert_eq!(journal["cuts"][1]["geometry_op_index"], 2);
    let e = b
        .service
        .call(
            Request::from_arguments("project_patch", json!({"session":"missing","ops":[]}))
                .unwrap(),
        )
        .unwrap_err();
    assert_eq!(e.details["attribution"], "request");
    assert_eq!(e.details["phase"], "precondition");
    assert!(e.details.get("op_index").is_none());
}
