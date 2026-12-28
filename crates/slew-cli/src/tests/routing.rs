use super::{Request, Service, Temp, json};
use serde_json::Value;
use std::{fs, path::Path};

mod batch;
mod diagnostics;
mod guided;
mod subcircuits;

struct Board {
    service: Service,
    session: Value,
    dir: Temp,
}

impl Board {
    fn new() -> Self {
        let dir = Temp::new();
        let mut service = Service::with_root(&dir.0).unwrap();
        let created = service
            .call(
                Request::from_json(json!({"tool":"project_create",
            "arguments":{"path":"board.lrs","id_seed":"routing"}}))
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
        self.service
            .call(Request::from_json(json!({"tool":tool,"arguments":args}))?)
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
            json!({"op":"connect_ports","circuit":1,"from":pin,"to":pin,"tunnel_name":"bad"}),
            "invalid_edit",
        ),
        (
            json!({"op":"connect_ports","circuit":1,"from":pin,"to":pin,"fallback":"tunnel","tunnel_name":"x".repeat(65)}),
            "invalid_edit",
        ),
        (
            json!({"op":"connect_ports","circuit":1,"from":pin,"to":pin,"fallback":"tunnel","tunnel_name":""}),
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
    ops.last_mut().unwrap()["fallback"] = json!("tunnel");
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
            json!([{"op":"connect_net","circuit":1,"style":"tunnel","endpoints":[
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
    let changes = board.patch(json!([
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
         "style":"tunnel","fallback":"tunnel","tunnel_name":"KeysBus"}
    ]),false).unwrap();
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
