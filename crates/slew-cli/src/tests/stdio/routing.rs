use super::Client;
use serde_json::{Value, json};
use std::fs;

#[test]
fn trunk_patch_previews_all_three_shapes_and_rolls_back_late_batch_errors() {
    let mut client = Client::start(&["serve"]);
    let created = client.data(
        "project_create",
        json!({"path":format!("trunk-{}.lrs",getrandom::u64().unwrap())}),
    );
    let session = &created["session_id"];
    let snapshot = json!({"session":session});
    let before = client.data("project_snapshot", snapshot.clone());
    let mut ops = Vec::new();
    for (alias, x, y, output) in [
        ("a", 0, 0, false),
        ("b", 200, 80, true),
        ("c", 0, 200, false),
        ("d", 200, 280, true),
        ("e", 200, 360, true),
        ("f", 0, 480, false),
        ("g", 100, 640, true),
        ("h", 200, 640, true),
    ] {
        ops.push(json!({"op":"add_component","circuit":1,"kind":"Pin","alias":alias,
            "position":[x,y],"properties":{"output":output,"facing":if output {"west"} else {"east"}}}));
    }
    let port = |alias| json!({"alias":alias,"port":"io"});
    ops.push(
        json!({"op":"connect_ports","circuit":1,"from":port("a"),"to":port("b"),
        "trunk":[[80,0],[80,80]],"route_mode":"direct","corner":"vh"}),
    );
    ops.push(
        json!({"op":"connect_net","circuit":1,"endpoints":[port("c"),port("d"),port("e")],
        "trunk":{"x":100}}),
    );
    ops.push(json!({"op":"route_nets","circuit":1,"nets":[
        {"endpoints":[port("f"),port("g"),port("h")],"trunk":{"y":560},"route_mode":"direct"}]}));
    for (bad, code, conflict) in [
        (json!([[0, 280], [100, "y"]]), "invalid_edit", Value::Null),
        (
            json!([[0, 280], [100, 280]]),
            "route_blocked",
            json!([100, 280]),
        ),
    ] {
        let mut failed = ops.clone();
        failed[10]["nets"][0]["trunk"] = bad;
        let err = super::tool_error(&client.tool(
            "project_patch",
            json!({"session":session,"ops":failed,"dry_run":false}),
        ));
        assert_eq!(err["code"], code, "{err}");
        assert_eq!(err["details"]["op_index"], 10);
        assert_eq!(err["details"]["net_index"], 0);
        assert_eq!(err["details"]["waypoint_index"], 1);
        assert_eq!(err["details"]["conflict_point"], conflict);
        assert_eq!(client.data("project_snapshot", snapshot.clone()), before);
    }
    let patch = |dry| json!({"session":session,"ops":ops,"dry_run":dry});
    let preview = client.data("project_patch", patch(true));
    assert_eq!(client.data("project_snapshot", snapshot.clone()), before);
    let result = client.data("project_patch", patch(false));
    assert_eq!(result["changes"], preview["changes"]);
    let changes = &result["changes"];
    for i in [8, 9] {
        assert_eq!(changes[i]["trunk"], ops[i]["trunk"]);
        assert_eq!(changes[i]["mode"], "wire");
    }
    assert_eq!(changes[8]["wires"].as_array().unwrap().len(), 3);
    assert_eq!(changes[9]["wires"].as_array().unwrap().len(), 5);
    assert_eq!(changes[10]["nets"][0]["wires_added"], 4);
    assert_eq!(changes[10]["wires"].as_array().unwrap().len(), 5);
    assert_eq!(changes[10]["summary"]["total_crossings"], 0);
    assert_eq!(client.data("project_check", snapshot)["ok"], true);
    client.finish();
}

#[test]
fn guided_patch_previews_exact_wires_and_reports_batch_conflicts() {
    let mut client = Client::start(&["serve"]);
    let created = client.data(
        "project_create",
        json!({"path":format!("guide-{}.lrs", getrandom::u64().unwrap())}),
    );
    let session = &created["session_id"];
    let mut ops = json!([
        {"op":"add_component","circuit":1,"kind":"Pin","alias":"a","position":[0,0]},
        {"op":"add_component","circuit":1,"kind":"Pin","alias":"b","position":[200,80],"properties":{"output":true,"facing":"west"}},
        {"op":"add_component","circuit":1,"kind":"Pin","alias":"c","position":[0,200]},
        {"op":"add_component","circuit":1,"kind":"Pin","alias":"d","position":[200,280],"properties":{"output":true,"facing":"west"}},
        {"op":"connect_ports","circuit":1,"from":{"alias":"a","port":0},"to":{"alias":"b","port":0},
         "waypoints":[{"x":40},{"y":30},[150,60]],"route_mode":"direct","corner":"hv"},
        {"op":"route_nets","circuit":1,"nets":[{"endpoints":[{"alias":"c","port":0},{"alias":"d","port":0}],
         "waypoints":[{"y":230},{"x":90},[40,0]],"route_mode":"guided","corner":"vh"}]}
    ]);
    let snapshot = json!({"session":session});
    let before = client.data("project_snapshot", snapshot.clone());
    let error = super::tool_error(&client.tool(
        "project_patch",
        json!({"session":session,"ops":ops,"dry_run":false}),
    ));
    assert_eq!(error["code"], "route_blocked");
    assert_eq!(error["details"]["op_index"], 5);
    assert_eq!(error["details"]["net_index"], 0);
    assert_eq!(error["details"]["waypoint_index"], 2);
    assert_eq!(error["details"]["conflict_point"], json!([40, 0]));
    ops[5]["nets"][0]["waypoints"][2] = json!([150, 260]);
    let patch = |dry| json!({"session":session,"ops":ops,"dry_run":dry});
    let preview = client.data("project_patch", patch(true));
    assert_eq!(client.data("project_snapshot", snapshot.clone()), before);
    let result = client.data("project_patch", patch(false));
    assert_eq!(preview["changes"], result["changes"]);
    let wires = result["changes"][4]["wires"].as_array().unwrap();
    let points = [
        [0, 0],
        [40, 0],
        [40, 30],
        [150, 30],
        [150, 60],
        [200, 60],
        [200, 80],
    ];
    assert_eq!(wires.len(), points.len() - 1);
    for (wire, edge) in wires.iter().zip(points.windows(2)) {
        assert_eq!(wire["from"], json!(edge[0]));
        assert_eq!(wire["to"], json!(edge[1]));
    }
    assert_eq!(result["changes"][5]["summary"]["routed_wire"], 1);
    assert_eq!(client.data("project_check", snapshot)["ok"], true);
    client.finish();
}

fn full_adder() -> Vec<Value> {
    let mut ops = Vec::new();
    for (label, x, y, output) in [
        ("A", 0, 0, false),
        ("B", 0, 80, false),
        ("Cin", 0, 200, false),
        ("Sum", 520, 40, true),
        ("Cout", 620, 180, true),
    ] {
        ops.push(json!({"op":"add_component","circuit":1,"kind":"Pin","alias":label,"position":[x,y],
            "properties":{"label":label,"output":output,"facing":if output {"west"} else {"east"}}}));
    }
    for (alias, kind, x, y) in [
        ("p", "XOR Gate", 160, 20),
        ("g", "AND Gate", 160, 120),
        ("sum", "XOR Gate", 340, 40),
        ("h", "AND Gate", 340, 160),
        ("carry", "OR Gate", 500, 180),
    ] {
        ops.push(json!({"op":"add_component","circuit":1,"kind":kind,"alias":alias,"position":[x,y],"properties":{"inputs":2}}));
    }
    for (a, port, b, c, input) in [
        ("A", "io", "p", "g", "in0"),
        ("B", "io", "p", "g", "in1"),
        ("p", "out", "sum", "h", "in0"),
        ("Cin", "IO", "sum", "h", "in1"),
    ] {
        ops.push(json!({"op":"connect_net","circuit":1,"endpoints":[
            {"alias":a,"port":port},{"alias":b,"port":input},{"alias":c,"port":input}]}));
    }
    for (a, b, port) in [
        ("g", "carry", "in0"),
        ("h", "carry", "in1"),
        ("sum", "Sum", "io"),
        ("carry", "Cout", "io"),
    ] {
        ops.push(json!({"op":"connect_ports","circuit":1,"from":{"alias":a,"port":0},"to":{"alias":b,"port":port}}));
    }
    ops
}

#[test]
fn seeded_full_adder_routes_and_simulates_identically_with_one_or_four_workers() {
    let dir = std::env::temp_dir().join(format!("adder-{:016x}", getrandom::u64().unwrap()));
    fs::create_dir(&dir).unwrap();
    let build = |jobs: &str| {
        let mut client = Client::start(&["--root", dir.to_str().unwrap(), "serve", "--jobs", jobs]);
        let mut call = |tool: &str, args: Value| client.data(tool, args);
        let path = format!("{jobs}.lrs");
        let created = call(
            "project_create",
            json!({"path":path,"id_seed":"full-adder"}),
        );
        let id = &created["session_id"];
        let snapshot = json!({"session":id});
        let before = call("project_snapshot", snapshot.clone());
        let patch = |dry| json!({"session":id,"ops":full_adder(),"dry_run":dry});
        let preview = call("project_patch", patch(true));
        assert_eq!(before, call("project_snapshot", snapshot.clone()));
        let applied = call("project_patch", patch(false));
        assert_eq!(preview["changes"], applied["changes"]);
        let after = call("project_snapshot", snapshot.clone());
        let wires = after["circuits"][0]["wires"].as_array().unwrap();
        let mut reported = Vec::new();
        for change in &applied["changes"].as_array().unwrap()[10..] {
            assert_eq!(change["mode"], "wire");
            assert_eq!(change["tunnels"], json!([]));
            let segments = change["wires"].as_array().unwrap();
            assert!(!segments.is_empty());
            reported.extend(segments.iter().cloned());
        }
        reported.sort_by_key(|w| w["id"].as_u64());
        assert_eq!(&reported, wires);
        let check = call("project_check", snapshot.clone());
        assert_eq!(
            check["summary"],
            json!({"errors":0,"warnings":0}),
            "{check}"
        );
        let mut steps = Vec::new();
        for input in 0..8u32 {
            for (bit, label) in ["A", "B", "Cin"].iter().enumerate() {
                steps.push(json!({"set_input":{"target":label,"value":(input>>bit)&1}}));
            }
            for (bit, label) in ["Sum", "Cout"].iter().enumerate() {
                steps.push(json!({"assert":{"target":label,"op":"eq","value":(input.count_ones()>>bit)&1}}));
            }
        }
        let result = call("simulation_test", json!({"session":id,"steps":steps}));
        assert_eq!(result["passed"], true, "{result}");
        assert_eq!(result["assertions_passed"], 16);
        let table = call("simulation_truth_table", snapshot.clone());
        assert_eq!(table["evaluated_vectors"], 8);
        for (i, row) in table["rows"].as_array().unwrap().iter().enumerate() {
            assert_eq!(row["inputs"], json!({"A":i&1,"B":i>>1&1,"Cin":i>>2}));
            assert_eq!(row["outputs"]["Sum"]["number"], i.count_ones() & 1);
            assert_eq!(row["outputs"]["Cout"]["number"], i.count_ones() >> 1);
        }
        call("project_save", snapshot.clone());
        let flat = fs::read(dir.join(&path)).unwrap();
        let extract = |dry| {
            json!({"session":id,"dry_run":dry,"ops":[
                {"op":"extract_subcircuit","circuit":1,"name":"HalfAdder","alias":"ha","instance_alias":"stage",
                    "components":[{"id":applied["changes"][5]["id"]},{"agent_id":applied["changes"][6]["agent_id"]}],
                "appearance":{"width":100,"height":100,"title":"HA",
                    "ports":[{"pin":{"label":"A"},"side":"west","offset":20},{"pin":{"label":"B"},"position":[0,80]},
                             {"pin":{"label":"out_0"},"side":"east","offset":20},{"pin":{"label":"out_1"},"position":[100,80]}]}},
                {"op":"update_component","alias":"stage","properties":{"label":"first"}}
            ]})
        };
        let saved = call("project_snapshot", snapshot.clone());
        let preview = call("project_patch", extract(true));
        assert_eq!(saved, call("project_snapshot", snapshot.clone()));
        let extracted = call("project_patch", extract(false));
        assert_eq!(preview["changes"], extracted["changes"]);
        let change = &extracted["changes"][0];
        let circuits = call("project_snapshot", snapshot.clone())["circuits"].clone();
        assert_eq!(circuits[1]["custom_appearance"], true);
        assert_eq!(circuits[1]["agent_id"], change["new_circuit_agent_id"]);
        assert_eq!(circuits[1]["id"], change["new_circuit_id"]);
        assert_eq!(change["boundary_pins"].as_array().unwrap().len(), 4);
        assert_eq!(change["tunnels"], json!([]));
        let instance = circuits[0]["components"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == change["instance_id"])
            .unwrap();
        assert_eq!(instance["agent_id"], change["instance_agent_id"]);
        assert_eq!(instance["label"], "first");
        for def in circuits.as_array().unwrap() {
            let wires = change["wires"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|w| w["circuit"] == def["id"])
                .collect::<Vec<_>>();
            assert!(!wires.is_empty());
            for wire in wires {
                assert!(
                    def["wires"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|w| w["agent_id"] == wire["agent_id"]
                            && w["from"] == wire["from"]
                            && w["to"] == wire["to"])
                );
            }
        }
        let check = call("project_check", snapshot.clone());
        assert_eq!(
            check["summary"],
            json!({"errors":0,"warnings":0}),
            "{check}"
        );
        let result = call("simulation_test", json!({"session":id,"steps":steps}));
        assert_eq!(result["passed"], true, "{result}");
        assert_eq!(result["assertions_passed"], 16);
        let proof = call(
            "circuit_equivalence",
            json!({"session":id,"other_path":path,"four_state_corners":true}),
        );
        assert_eq!(proof["equivalent"], true, "{proof}");
        assert_eq!(proof["proof"], "exhaustive");
        assert_eq!(proof["evaluated_vectors"], 16);
        let half = call(
            "simulation_truth_table",
            json!({"session":id,"circuit":change["new_circuit_agent_id"]}),
        );
        assert_eq!(half["evaluated_vectors"], 4);
        assert_eq!(half["circuit"]["name"], "HalfAdder");
        call("project_save", snapshot);
        let reopened = call("project_open", json!({"path":path}));
        let result = call(
            "simulation_test",
            json!({"session":reopened["session_id"],"steps":steps}),
        );
        assert_eq!(result["assertions_passed"], 16, "{result}");
        client.finish();
        (
            applied["changes"].clone(),
            extracted["changes"].clone(),
            flat,
            fs::read(dir.join(path)).unwrap(),
        )
    };
    assert_eq!(build("1"), build("4"));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn project_metrics_locate_layout_defects_without_changing_electrical_checks() {
    let mut peer = Client::start(&["serve"]);
    let session = peer.data("project_create", json!({"path":"layout.lrs"}))["session_id"].clone();
    let args = json!({"session":session});
    peer.data(
        "project_patch",
        json!({"session":session,"dry_run":false,"ops":[
            {"op":"add_component","kind":"Pin","position":[50,0],"circuit":1},
            {"op":"add_component","kind":"Pin","position":[70,20],"circuit":1},
            {"op":"add_component","kind":"Pin","position":[0,10],"circuit":1},
            {"op":"add_raw_wire","from":[0,10],"to":[100,10],"circuit":1},
            {"op":"add_raw_wire","from":[80,-40],"to":[80,40],"circuit":1}
        ]}),
    );
    let before = peer.data("project_snapshot", args.clone());
    let report = peer.data("project_metrics", args.clone());
    let main = &report["circuits"][0];
    assert_eq!(
        main["layout"],
        json!({
            "overlapping_components":[{"a":1,"b":2,"bounds":[[38,4],[50,16]]}],
            "boundary_hugging_wires":[],
            "wire_body_collisions":[
                {"wire_id":4,"component_id":1,"from":[0,10],"to":[100,10]},
                {"wire_id":4,"component_id":2,"from":[0,10],"to":[100,10]}
            ],
            "dangling_wire_ends":[
                {"wire_id":4,"point":[100,10]},
                {"wire_id":5,"point":[80,-40]},
                {"wire_id":5,"point":[80,40]}
            ],
            "unconnected_ports":[
                {"component_id":1,"port_index":0,"port_name":"io","role":"output","side":"east","position":[50,0]},
                {"component_id":2,"port_index":0,"port_name":"io","role":"output","side":"east","position":[70,20]}
            ],
            "crossing_points":[{"point":[80,10],"wires":[4,5],"wire_ids":[4,5],
                "legs":[{"net_id":0,"wire_id":4},{"net_id":1,"wire_id":5}]}]
        })
    );
    assert_eq!(main["wire_crossings"], 1);
    for (key, value) in main["layout"].as_object().unwrap() {
        let total = if key == "crossing_points" {
            "wire_crossings"
        } else {
            key
        };
        assert_eq!(report["totals"][total], value.as_array().unwrap().len());
    }
    assert_eq!(peer.data("project_snapshot", args.clone()), before);
    let check = peer.data("project_check", args);
    assert_eq!(check["ok"], true);
    assert_eq!(check["diagnostics"], json!([]));
    peer.finish();
}

#[test]
fn routed_examples_have_no_overlaps_collisions_or_dangling_ends() {
    for name in ["counter.lrs", "adder.lrs"] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples")
            .join(name);
        let report = super::command(&["inspect", "metrics", path.to_str().unwrap()]);
        for key in [
            "overlapping_components",
            "wire_body_collisions",
            "dangling_wire_ends",
        ] {
            assert_eq!(report["totals"][key], 0, "{name}: {key}");
            assert_eq!(report["circuits"][0]["layout"][key], json!([]));
        }
    }
}

#[test]
fn project_metrics_match_between_inspect_and_serve_on_both_pipeline_projects() {
    let mut peer = Client::start(&["serve"]);
    for relative in ["pipeline-interrupt.lrs", "pipeline-interrupt-benchmark.lrs"] {
        let (components, nets, tunnels, crossings) = (127, 161, 190, 109);
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples")
            .join(relative)
            .canonicalize()
            .unwrap();
        let id = peer.data("project_open", json!({"path":path}))["session_id"].clone();
        let file = path.to_str().unwrap();
        let report = super::command(&["inspect", "metrics", file]);
        assert_eq!(report, peer.data("project_metrics", json!({"session":id})));
        for sheet in report["circuits"].as_array().unwrap() {
            assert_eq!(
                sheet["wire_crossings"],
                sheet["layout"]["crossing_points"].as_array().unwrap().len()
            );
        }
        let main = report["circuits"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["is_main"] == true)
            .unwrap();
        assert_eq!(main["non_tunnel_components"], components);
        assert_eq!(main["multi_endpoint_nets"], nets);
        assert_eq!(main["top_longest_nets"].as_array().unwrap().len(), 10);
        assert_eq!(main["tunnels"], tunnels);
        assert_eq!(main["wire_crossings"], crossings);
        let selected = super::command(&[
            "inspect",
            "metrics",
            file,
            "--circuit",
            main["name"].as_str().unwrap(),
        ]);
        assert_eq!(selected["circuits"], json!([main]));
        assert_eq!(selected["totals"]["circuits"], 1);
        assert_eq!(
            selected["totals"]["total_wire_length"],
            main["total_wire_length"]
        );
        assert_eq!(
            selected,
            peer.data(
                "project_metrics",
                json!({"session":id,"circuit":main["agent_id"]})
            )
        );
    }
    peer.finish();
}

#[test]
fn w7_metrics_flags_continue_across_processes_and_validate_stdio() {
    use super::{command, tool_error};
    let mut peer = Client::start(&["serve", "--jobs", "2"]);
    let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/counter.lrs");
    let file = file.to_str().unwrap();
    let session = peer.data("project_open", json!({"path":file}))["session_id"].clone();
    let options = [
        "inspect",
        "metrics",
        file,
        "--nets",
        "top10",
        "--sort",
        "span",
        "--net-limit",
        "1",
        "--labels",
        "measured",
    ];
    let quality = command(&[
        "inspect",
        "metrics",
        file,
        "--quality",
        "--labels",
        "measured",
        "--text-scope",
        "static",
        "--sort",
        "detour_ratio",
    ]);
    assert_eq!(quality,peer.data("project_metrics",json!({"session":session,"quality":true,"labels":"measured","text_scope":"static","sort":"detour_ratio"})));
    let first = command(&options);
    let mut args =
        json!({"session":session,"nets":"top10","sort":"span","net_limit":1,"labels":"measured"});
    assert_eq!(first, peer.data("project_metrics", args.clone()));
    let sheet = &first["circuits"][0];
    let token = sheet["next_cursor"].as_str().unwrap();
    let mut next = options.to_vec();
    next.extend([
        "--circuit",
        sheet["name"].as_str().unwrap(),
        "--net-cursor",
        token,
    ]);
    let second = command(&next);
    args["net_cursor"] = token.into();
    assert_eq!(
        tool_error(&peer.tool("project_metrics", args.clone()))["code"],
        "invalid_arguments"
    );
    args["circuit"] = sheet["id"].clone();
    assert_eq!(second, peer.data("project_metrics", args));
    assert_eq!(
        second["circuits"][0]["nets"][0],
        sheet["top_longest_nets"][1]
    );
    for (key, invalid) in [
        ("labels", json!("exact")),
        ("sort", json!("length")),
        ("nets", json!("some")),
        ("net_limit", json!(0)),
        ("net_limit", json!(4097)),
        ("net_limit", json!(1.5)),
        ("net_limit", json!(true)),
        ("net_limit", json!("1")),
        ("net_cursor", json!(42)),
        ("net_cursor", json!("")),
        ("unexpected", json!(1)),
    ] {
        for value in [Value::Null, invalid] {
            let args = json!({"session":session,"circuit":sheet["id"],(key):value});
            assert_eq!(
                tool_error(&peer.tool("project_metrics", args.clone()))["code"],
                "invalid_arguments",
                "{args}"
            );
        }
    }
    peer.finish();
}
