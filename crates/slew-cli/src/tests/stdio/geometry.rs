use super::{Client, command, tool_error};
use serde_json::{Value, json};
use std::path::Path;

const MEASURE: &str = "component_geometry";

#[test]
fn builtin_geometry_uses_the_placement_catalog_and_dynamic_layouts() {
    let mut cli = Client::start(&["serve", "--jobs", "4"]);
    let catalog = cli.data("component_catalog", json!({}));
    assert_eq!(catalog, cli.data("project_catalog", json!({})));
    assert_eq!(
        cli.data(MEASURE, json!({"kind":"DipSwitch"}))["kind"],
        "Dip Switch"
    );
    for (bits, width) in [(1, 32), (8, 40)] {
        let pin = cli.data(MEASURE, json!({"kind":"Pin","properties":{"bits":bits}}));
        assert_eq!(pin["bounds"], json!([[-width, -16], [0, 16]]));
        assert_eq!(pin.get("label_bounds"), Some(&Value::Null));
        assert_eq!(pin["visual_bounds"], pin["bounds"]);
        assert_eq!(pin["visual_size"], pin["size"]);
        assert_eq!(pin["size"], json!([width, 32]));
        assert_eq!(pin["anchor_offset"], json!([width, 16]));
        assert_eq!(
            pin["ports"],
            json!([{"index":0,"name":"io","offset":[0,0],
            "role":"output","side":"east","bits":bits}])
        );
    }
    let pin = cli.data(
        MEASURE,
        json!({"kind":"Pin","properties":{"label":"Q","label_facing":"east"}}),
    );
    assert_eq!(pin["label_bounds"], json!([[8, -10], [32, 10]]));
    assert_eq!(pin["visual_bounds"], json!([[-32, -16], [32, 16]]));
    assert_eq!(pin["visual_size"], json!([64, 32]));
    let narrow = cli.data(
        MEASURE,
        json!({"kind":"and gate","properties":{"inputs":2,"size":"Narrow"}}),
    );
    assert_eq!(narrow["size"], json!([30, 30]));
    assert_eq!(narrow["ports"][2]["offset"], json!([-30, 10]));
    let wide = cli.data(
        MEASURE,
        json!({"kind":"AND Gate","properties":{"inputs":5,"size":"Wide","facing":"South"}}),
    );
    assert_eq!(
        wide,
        command(&[
            "inspect",
            "geometry",
            "--kind",
            "AND Gate",
            "--props",
            r#"{"inputs":5,"size":"Wide"}"#,
            "--facing",
            "south"
        ])
    );
    assert_eq!(wide["bounds"], json!([[-35, -70], [35, 0]]));
    assert_eq!(wide["facing"], "South");
    assert_eq!(wide["ports"][5]["offset"], json!([20, -70]));
    assert_eq!(wide["ports"][5]["side"], "north");
    let mux = cli.data(
        MEASURE,
        json!({"kind":"Multiplexer","properties":{"select_bits":2}}),
    );
    assert_eq!(mux["size"], json!([40, 60]));
    assert_eq!(mux["ports"].as_array().unwrap().len(), 6);
    assert_eq!(
        mux["ports"][1],
        json!({"index":1,"name":"sel","offset":[-20,20],
        "role":"input","side":"south","bits":2})
    );
    let tunnel = cli.data(
        MEASURE,
        json!({"kind":"Tunnel","properties":{"label":"abcdefghij"}}),
    );
    assert_eq!(tunnel["size"], json!([109, 32]));
    assert_eq!(tunnel["ports"][0]["role"], "bidirectional");
    assert!(cli.data(MEASURE, json!({"kind":"Probe"}))["ports"][0]["bits"].is_null());
    cli.finish();
}

#[test]
fn geometry_rejects_ambiguous_or_invalid_requests_and_confines_modules() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins/input");
    let mut cli = Client::start(&["--root", root.to_str().unwrap(), "serve"]);
    for args in [
        json!({}),
        json!({"kind":"Pin","extra":1}),
        json!({"kind":"Pin","wasm":"input.wasm","tool":"keyboard"}),
        json!({"kind":"Pin","session":"missing"}),
        json!({"circuit":1}),
        json!({"session":"s","circuit":1,"properties":{}}),
        json!({"wasm":"input.wasm"}),
        json!({"tool":"keyboard"}),
        json!({"kind":"Pin","facing":null}),
        json!({"kind":"Pin","facing":"north","properties":{"facing":"south"}}),
        json!({"wasm":"input.wasm","tool":"keyboard","properties":{"capacity":4}}),
    ] {
        assert_eq!(
            tool_error(&cli.tool(MEASURE, args.clone()))["code"],
            "invalid_arguments",
            "{args}"
        );
    }
    for (args, code) in [
        (
            json!({"wasm":"../course/course.wasm","tool":"register-file"}),
            "path_outside_root",
        ),
        (
            json!({"kind":"Pin","properties":{"bits":33}}),
            "invalid_property",
        ),
        (
            json!({"wasm":"input.wasm","tool":"keyboard","properties":{"capacity":"999"}}),
            "invalid_property",
        ),
        (
            json!({"wasm":"input.wasm","tool":"missing"}),
            "plugin_unavailable",
        ),
        (json!({"session":"missing","circuit":1}), "unknown_session"),
    ] {
        assert_eq!(tool_error(&cli.tool(MEASURE, args))["code"], code);
    }
    cli.finish();
}

fn assert_placed(geometry: &Value, change: &Value, component: &Value) {
    let world = |p: &Value| {
        json!([0,1].map(|i: usize| component["position"][i].as_i64().unwrap()+p[i].as_i64().unwrap()))
    };
    for key in ["bounds", "label_bounds", "visual_bounds"] {
        let bounds = geometry
            .get(key)
            .unwrap()
            .as_array()
            .map(|corners| [world(&corners[0]), world(&corners[1])]);
        assert_eq!(change.get(key), Some(&json!(bounds)));
        assert_eq!(component.get(key), change.get(key));
    }
    let mut ports = geometry["ports"].clone();
    for port in ports.as_array_mut().unwrap() {
        let offset = port.as_object_mut().unwrap().remove("offset").unwrap();
        port["position"] = world(&offset);
    }
    assert_eq!(change["ports"], ports);
    assert_eq!(component["ports"], ports);
}

#[test]
fn rotated_plugin_and_builtin_measurements_match_preview_placement_and_netlist() {
    let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins");
    let input = base.join("input/input.wasm").canonicalize().unwrap();
    let mut cli = Client::start(&["serve", "--jobs", "4"]);
    let course = cli.data(
        MEASURE,
        json!({"wasm":base.join("course/course.wasm"),"tool":"register-file","facing":"north"}),
    );
    assert_eq!(course["size"], json!([180, 160]));
    assert_eq!(
        course["ports"][0],
        json!({"index":0,"name":"a","offset":[-50,0],
        "role":"output","side":"north","bits":32})
    );
    let keys = cli.data(
        MEASURE,
        json!({"wasm":input,"tool":"keyboard","facing":"west","properties":{"capacity":"8"}}),
    );
    assert_eq!(
        keys,
        command(&[
            "inspect",
            "geometry",
            "--wasm",
            input.to_str().unwrap(),
            "--tool",
            "keyboard",
            "--props",
            r#"{"capacity":"8"}"#,
            "--facing",
            "west"
        ])
    );
    assert_eq!(
        keys["plugin"],
        json!({"id":"org.slew.input","version":"1.0.0","tool":"keyboard","name":"Key controller"})
    );
    assert_eq!(keys["kind"], "Plugin component");
    assert_eq!(keys["anchor_offset"], json!([200, 100]));
    assert_eq!(keys["ports"][0]["side"], "east");
    assert_eq!(keys["ports"][3]["side"], "west");
    let gate = cli.data(
        MEASURE,
        json!({"kind":"AND Gate","facing":"north","properties":{"label":"Logic"}}),
    );
    assert!(gate["label_bounds"].is_array());
    let session = cli.data("project_create", json!({"path":"geometry.lrs"}))["session_id"].clone();
    let snapshot = json!({"session":session});
    let before = cli.data("project_snapshot", snapshot.clone());
    let patch = |dry| {
        json!({"session":session,"dry_run":dry,"ops":[
            {"op":"add_component","circuit":1,"kind":"AND Gate","position":[40,90],"properties":{"facing":"north","label":"Logic"}},
            {"op":"add_plugin","circuit":1,"tool":"keyboard","position":[500,100],"properties":{"capacity":"8"},
             "facing":"west","source":{"plugin":"org.slew.input","version":"1.0.0","path":input}}
        ]})
    };
    let dry = cli.data("project_patch", patch(true));
    assert_eq!(cli.data("project_snapshot", snapshot.clone()), before);
    let applied = cli.data("project_patch", patch(false));
    assert_eq!(dry["changes"], applied["changes"]);
    let after = cli.data("project_snapshot", snapshot.clone());
    let components = &after["circuits"][0]["components"];
    assert_placed(&gate, &applied["changes"][0], &components[0]);
    assert_placed(&keys, &applied["changes"][1], &components[1]);
    let netlist = cli.data("project_netlist", snapshot);
    let nets = netlist["circuits"][0]["nets"].as_array().unwrap();
    let input = nets
        .iter()
        .flat_map(|n| n["endpoints"].as_array().unwrap())
        .find(|p| p["kind"] == "AND Gate" && p["port_index"] == 1)
        .unwrap();
    assert_eq!(input["port_name"], "In1");
    assert_eq!(input["routing_port"], "in0");
    assert_eq!(input["side"], "south");
    assert_eq!(input["role"], "input");
    cli.finish();
}

#[test]
fn geometry_reads_current_default_and_custom_subcircuit_interfaces() {
    let mut cli = Client::start(&["serve", "--jobs", "4"]);
    let session = cli.data("project_create", json!({"path":"symbol.lrs"}))["session_id"].clone();
    let patch = |ops: Value| json!({"session":session,"dry_run":false,"ops":ops});
    let added = cli.data("project_patch",patch(json!([
        {"op":"add_circuit","name":"Child","alias":"c"},
        {"op":"add_component","circuit_alias":"c","kind":"Pin","position":[0,0],"properties":{"label":"A"}},
        {"op":"add_component","circuit_alias":"c","kind":"Pin","position":[100,0],"properties":{"label":"Q","output":true,"facing":"west"}}
    ])));
    let child = &added["changes"][0];
    let default = cli.data(MEASURE, json!({"session":session,"circuit":child["id"]}));
    assert_eq!(default["kind"], "Subcircuit");
    assert_eq!(default["circuit_id"], child["id"]);
    assert_eq!(default["circuit_name"], "Child");
    assert_eq!(default["size"], json!([30, 30]));
    assert_eq!(default["ports"][0]["side"], "west");
    assert_eq!(default["ports"][0]["role"], "input");
    assert_eq!(default["ports"][1]["role"], "output");
    cli.data(
        "project_patch",
        patch(json!([
            {"op":"set_appearance","circuit":child["id"],"width":120,"height":60,"ports":[
                {"pin":{"label":"A"},"side":"north","offset":20},
                {"pin":{"label":"Q"},"side":"east","offset":30}]}
        ])),
    );
    let before = cli.data("project_snapshot", json!({"session":session}));
    let custom = cli.data(
        MEASURE,
        json!({"session":session,"circuit":child["agent_id"],"facing":"south"}),
    );
    assert_eq!(
        custom,
        cli.data(
            MEASURE,
            json!({"session":session,"circuit":"Child","facing":"south"})
        )
    );
    assert_eq!(
        cli.data("project_snapshot", json!({"session":session})),
        before
    );
    assert_eq!(custom["bounds"], json!([[-60, 0], [0, 120]]));
    assert_eq!(custom["ports"][0]["offset"], json!([0, 20]));
    assert_eq!(custom["ports"][0]["side"], "east");
    let placed = cli.data("project_patch",patch(json!([
        {"op":"add_component","circuit":1,"kind":"Subcircuit","circuit_id":child["id"],"position":[200,30],"properties":{"facing":"south"}}
    ])));
    let after = cli.data("project_snapshot", json!({"session":session}));
    assert_placed(
        &custom,
        &placed["changes"][0],
        &after["circuits"][0]["components"][0],
    );
    cli.finish();
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/cli/counter.lrs");
    let result = command(&[
        "inspect",
        "geometry",
        "--project",
        path.to_str().unwrap(),
        "--circuit",
        "Counter",
        "--facing",
        "west",
    ]);
    assert_eq!(result["circuit_name"], "Counter");
    assert_eq!(result["facing"], "West");
}
