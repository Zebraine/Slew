use super::{Client, command, tool_error};
use serde_json::{Value, json};
use std::path::Path;

const MEASURE: &str = "component_geometry";

#[test]
fn frame_only_edits_preserve_individually_identified_collinear_segments() {
    use slew_core::{Point, Project};
    let mut doc = Project::default();
    let circuit = &mut doc.main_circuit_mut().circuit;
    circuit.add_wire(Point::ZERO, Point::new(40, 0));
    circuit.add_wire(Point::new(40, 0), Point::new(80, 0));
    let path = std::env::temp_dir().join(format!("split-{:016x}.lrs", getrandom::u64().unwrap()));
    std::fs::write(&path, super::memory_project::native(doc)).unwrap();
    let mut cli = Client::start(&["serve"]);
    let session = cli.data("project_open", json!({"path":path}))["session_id"].clone();
    let wires = |cli: &mut Client| {
        cli.data("project_snapshot", json!({"session":session}))["circuits"][0]["wires"].clone()
    };
    let original = wires(&mut cli);
    assert_eq!(original.as_array().unwrap().len(), 2);
    let result = cli.data(
        "project_patch",
        json!({"session":session,"ops":[
            {"op":"add_component","kind":"Frame","circuit":1,"position":[0,0]}
        ]}),
    );
    assert_eq!(wires(&mut cli), original);
    let id = &result["changes"][0]["id"];
    for op in [
        json!({"op":"update_component","id":id,"properties":{"label":"Data"}}),
        json!({"op":"move_component","id":id,"position":[-20,-40]}),
        json!({"op":"remove_component","id":id}),
    ] {
        cli.data("project_patch", json!({"session":session,"ops":[op]}));
        assert_eq!(wires(&mut cli), original);
    }
    cli.finish();
    std::fs::remove_file(path).unwrap();
}

#[test]
fn frame_catalog_geometry_and_world_bounds_agree_with_the_shell() {
    let mut cli = Client::start(&["serve"]);
    let catalog = cli.data("component_catalog", json!({"kind":"Frame"}));
    assert_eq!(command(&["inspect", "catalog", "--kind", "Frame"]), catalog);
    let entry = &catalog["kinds"][0];
    assert_eq!(entry["name"], "Frame");
    assert_eq!(entry["category"], "Base");
    assert_eq!(entry["rotatable"], false);
    assert_eq!(entry["ports"], json!([]));
    let fields = &entry["properties"];
    assert_eq!(fields.as_object().unwrap().len(), 6);
    assert_eq!(fields["label"]["type"], "string");
    assert_eq!(fields["color"]["type"], json!(["array", "string"]));
    assert_eq!(fields["font"]["properties"]["size"]["maximum"], 255);
    let compact = cli.data("component_catalog", json!({"kind":"Frame","compact":true}));
    for (name, min, max, default) in [
        ("width", 20, 10000, 200),
        ("height", 20, 10000, 140),
        ("fill_alpha", 0, 255, 41),
    ] {
        assert_eq!(fields[name]["type"], "integer");
        assert_eq!(fields[name]["minimum"], min);
        assert_eq!(fields[name]["maximum"], max);
        assert_eq!(compact["kinds"][0]["properties"][name]["default"], default);
    }
    let props = json!({"width":253,"height":117,"label":"Stage","color":"#1758cb7F"});
    let geometry = cli.data(MEASURE, json!({"kind":"Frame","properties":props}));
    assert_eq!(
        geometry,
        command(&[
            "inspect",
            "geometry",
            "--kind",
            "Frame",
            "--props",
            &props.to_string()
        ])
    );
    assert_eq!(geometry["bounds"], json!([[0, 0], [253, 117]]));
    assert_eq!(geometry["ports"], json!([]));
    assert_eq!(geometry["annotation"], true);
    assert_eq!(geometry["opaque"], false);
    let path = std::env::temp_dir().join(format!("frame-{:016x}.lrs", getrandom::u64().unwrap()));
    let session = cli.data("project_create", json!({"path":path}))["session_id"].clone();
    let patch = cli.data(
        "project_patch",
        json!({"session":session,"ops":[
            {"op":"add_component","circuit":1,"kind":"Frame","position":[-40,70],"properties":props}
        ]}),
    );
    let snapshot = cli.data("project_snapshot", json!({"session":session}));
    let part = &snapshot["circuits"][0]["components"][0];
    assert_placed(&geometry, &patch["changes"][0], part);
    assert_eq!(part["bounds"], json!([[-40, 70], [213, 187]]));
    cli.data("project_save", json!({"session":session}));
    cli.finish();
    let file = command(&["inspect", "file", path.to_str().unwrap()]);
    std::fs::remove_file(path).unwrap();
    let raw = &file["circuits"][0]["components"][0];
    assert_eq!(raw["kind"], "frame");
    assert_eq!(raw["agent_id"], part["agent_id"]);
    assert_eq!(raw["position"], json!({"x":-40,"y":70}));
    let stored = &raw["properties"];
    for key in ["width", "height", "fill_alpha"] {
        assert_eq!(stored["frame"][key], part[key]);
    }
    assert_eq!(stored["label"], part["label"]);
    assert_eq!(stored["font"], part["font"]);
    assert_eq!(stored["color"], json!([23, 88, 203]));
    assert_eq!(stored["color_alpha"], 127);
}

#[test]
fn builtin_geometry_uses_the_placement_catalog_and_dynamic_layouts() {
    let mut cli = Client::start(&["serve", "--jobs", "4"]);
    let catalog = cli.data("component_catalog", json!({}));
    assert_eq!(
        tool_error(&cli.tool("project_catalog", json!({})))["code"],
        "invalid_arguments"
    );
    assert!(catalog["kinds"].is_array());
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
        json!({"kind":"AND Gate","properties":{"inputs":5,"size":"Wide","facing":"south"}}),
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
    assert_eq!(wide["facing"], "south");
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
    let modules = super::catalog_modules();
    let root = modules.path("input");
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
    let base = super::catalog_modules();
    let input = base.path("input/input.wasm");
    let mut cli = Client::start(&["serve", "--jobs", "4"]);
    let course = cli.data(
        MEASURE,
        json!({"wasm":base.path("course/course.wasm"),"tool":"register-file","facing":"north"}),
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
    let snapshot = cli.data("project_snapshot", json!({"session":session}));
    let definition = &snapshot["circuits"][1];
    assert_eq!(definition["interface_bounds"], json!([[-30, -15], [0, 15]]));
    assert_eq!(definition["interface_size"], default["size"]);
    assert_eq!(definition["custom_appearance"], false);
    assert_eq!(
        definition["appearance"],
        json!({
            "kind":"default", "local_bounds":default["bounds"], "drawing_bounds":[[0,0],[30,30]],
            "anchor":[30,15], "editable_anchor":[100,100],"editable_bounds":[[70,85],[100,115]], "facing":"east", "shape_count":0,
            "ports":[
                {"pin":1,"agent_id":definition["components"][0]["agent_id"],"label":"A","bits":1,"output":false,"offset":[-30,0],"drawing":[0,15],"editable_drawing":[70,100],"requires_replacement":true,"geometric_side":"west"},
                {"pin":2,"agent_id":definition["components"][1]["agent_id"],"label":"Q","bits":1,"output":true,"offset":[0,0],"drawing":[30,15],"editable_drawing":[100,100],"requires_replacement":true,"geometric_side":"east"}
            ]
        })
    );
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
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/counter.lrs");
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
    assert_eq!(result["facing"], "west");
}

#[test]
fn snapshot_keeps_rotated_artwork_coordinates_and_the_circuit_label() {
    use slew_core::{Appearance, Component, Facing, Geometry, Kind, Paint, Point, Project};
    let mut project = Project::default();
    let circuit = &mut project.main_circuit_mut().circuit;
    circuit.label.text = "Bus".into();
    circuit.label.up = Facing::North;
    circuit.label.color = [7, 8, 9];
    circuit.label.font.italic = true;
    let mut input = Component::new(Kind::Pin, Point::ZERO);
    input.label = "D".into();
    input.bits = 8;
    let pin = circuit.add_component(input);
    let mut art = Appearance {
        anchor: Point::new(60, 80),
        facing: Facing::South,
        ports: [(pin, Point::new(20, 90))].into(),
        shapes: vec![],
    };
    art.add(
        Geometry::Ellipse {
            a: Point::new(20, 60),
            b: Point::new(120, 120),
        },
        Paint::default(),
    )
    .unwrap();
    circuit.appearance = Some(art);
    let path = std::env::temp_dir().join(format!("symbol-{:016x}.lrs", getrandom::u64().unwrap()));
    std::fs::write(&path, super::memory_project::native(project)).unwrap();
    let mut cli = Client::start(&["serve"]);
    let opened = cli.data("project_open", json!({"path":path}));
    let snapshot = cli.data("project_snapshot", json!({"session":opened["session_id"]}));
    cli.finish();
    std::fs::remove_file(path).unwrap();
    let definition = &snapshot["circuits"][0];
    assert_eq!(
        definition["label"],
        json!({
            "text":"Bus", "up":"north", "color":[7,8,9],
            "font":{"family":"Dialog","size":12,"bold":false,"italic":true}
        })
    );
    assert_eq!(
        definition["interface_bounds"],
        json!([[-20, -60], [40, 40]])
    );
    assert_eq!(definition["interface_size"], json!([60, 100]));
    assert_eq!(
        definition["appearance"],
        json!({
            "kind":"custom", "local_bounds":definition["interface_bounds"],"drawing_bounds":[[20,60],[120,120]],
            "editable_bounds":[[20,60],[120,120]],"editable_anchor":[60,80],
            "anchor":[60,80], "facing":"south", "shape_count":1,
            "ports":[{"pin":pin,"agent_id":definition["components"][0]["agent_id"],"label":"D","bits":8,"output":false,"offset":[10,40],"drawing":[20,90],"editable_drawing":[20,90],"requires_replacement":false,"geometric_side":"west"}]
        })
    );
}

#[test]
fn protocol2_directions_are_lowercase_in_catalog_snapshot_proposals_and_changes() {
    let mut cli = Client::start(&["serve"]);
    let catalog = cli.data("component_catalog", json!({}));
    let directions = json!(["east", "south", "west", "north"]);
    for kind in catalog["kinds"].as_array().unwrap() {
        for key in ["facing", "label_facing"] {
            if let Some(rule) = kind["properties"].get(key) {
                let mut expected = directions.clone();
                if kind["name"] == "Button" && key == "label_facing" {
                    expected.as_array_mut().unwrap().push("center".into());
                }
                assert_eq!(rule["enum"], expected, "{} {key}", kind["name"]);
            }
        }
    }
    let id = cli.data("project_create", json!({"path":"directions.lrs"}))["session_id"].clone();
    for op in [
        json!({"op":"set_circuit_label","circuit":1,"up":"North"}),
        json!({"op":"add_component","circuit":1,"kind":"Pin","position":[0,0],"properties":{"facing":"East"}}),
        json!({"op":"add_component","circuit":1,"kind":"Probe","position":[0,0],"properties":{"label_facing":"West"}}),
        json!({"op":"set_appearance","circuit":1,"ports":[{"pin":{"id":1},"side":"South"}]}),
    ] {
        assert_eq!(
            cli.tool("project_patch", json!({"session":id,"ops":[op]}))["ok"],
            false
        );
    }
    let ops = json!([
        {"op":"set_circuit_label","circuit":1,"up":"north","text":"North"},
        {"op":"add_component","circuit":1,"kind":"Pin","position":[0,0],"properties":{"facing":"south","label":"South","label_facing":"east"}},
        {"op":"add_component","circuit":1,"kind":"Probe","position":[200,0],"properties":{"facing":"west","label_facing":"north"}},
        {"op":"set_appearance","circuit":1,"ports":[{"pin":{"id":1},"side":"south","offset":20}]}
    ]);
    let result = cli.data("project_patch", json!({"session":id,"ops":ops}));
    assert_eq!(result["revision"], 1);
    assert_eq!(result["changes"][1]["facing"], "south");
    let sheet = cli.data("project_snapshot", json!({"session":id}))["circuits"][0].clone();
    assert_eq!(sheet["label"]["up"], "north");
    assert_eq!(sheet["label"]["text"], "North");
    assert_eq!(sheet["components"][0]["label"], "South");
    assert_eq!(sheet["components"][0]["label_facing"], "east");
    assert_eq!(sheet["components"][1]["label_facing"], "north");
    assert_eq!(sheet["appearance"]["facing"], "east");
    assert_eq!(sheet["appearance"]["ports"][0]["geometric_side"], "south");
    assert!(!sheet.to_string().contains("facing_key"));
    let plan = cli.data(
        "project_plan",
        json!({"session":id,"op":{"op":"layout_circuit","circuit":1}}),
    );
    let placements = plan["proposal"]["placements"].as_array().unwrap();
    assert_eq!(placements.len(), 2);
    for placement in placements {
        for field in ["facing", "previous_facing"] {
            assert!(directions.as_array().unwrap().contains(&placement[field]));
        }
    }
    cli.finish();
}

#[test]
fn w4_hand_drawn_box_and_text_keep_every_shape_and_binding_across_native_reopen() {
    use slew_core::{
        Appearance, ArtworkFont, Component, Facing, Geometry, Kind, Paint, Point, Project,
        TextAnchor,
    };
    let mut project = Project::default();
    let circuit = &mut project.main_circuit_mut().circuit;
    let a = circuit.add_component(Component::new(Kind::Pin, Point::ZERO));
    let b = circuit.add_component(Component::new(Kind::Pin, Point::new(0, 100)));
    let mut art = Appearance {
        anchor: Point::new(30, 50),
        facing: Facing::North,
        ports: [(a, Point::new(0, 20)), (b, Point::new(140, 40))].into(),
        shapes: vec![],
    };
    let start = Point::new(30, 20);
    let end = Point::new(70, 40);
    for (index, geometry) in [
        Geometry::Rect {
            a: Point::ZERO,
            b: Point::new(140, 80),
            radius: 0,
        },
        Geometry::Text {
            at: Point::new(70, 45),
            text: "Fake".into(),
            font: ArtworkFont {
                bold: true,
                italic: true,
                ..Default::default()
            },
            anchor: TextAnchor::Middle,
        },
        Geometry::Ellipse { a: start, b: end },
        Geometry::Poly {
            points: vec![start, end, Point::new(100, 30)],
            closed: true,
        },
        Geometry::Curve {
            a: start,
            b: end,
            control: Point::new(50, 70),
        },
        Geometry::Rect {
            a: start,
            b: end,
            radius: 5,
        },
    ]
    .into_iter()
    .enumerate()
    {
        art.add(
            geometry,
            Paint {
                stroke: Some([6, 7, 8]),
                fill: (index % 2 == 0).then_some([12, 22, 32]),
                width: index as u8 + 1,
            },
        )
        .unwrap();
    }
    let shapes: Vec<_> = art
        .shapes
        .iter()
        .map(|s| json!({"id":s.id,"geometry":s.geometry,"paint":s.paint}))
        .collect();
    circuit.appearance = Some(art.clone());
    let dir = std::env::temp_dir().join(format!("symbol-{:016x}", getrandom::u64().unwrap()));
    std::fs::create_dir(&dir).unwrap();
    let path = dir.join("custom.lrs");
    std::fs::write(&path, super::memory_project::native(project)).unwrap();
    let mut cli = Client::start(&["serve"]);
    let opened = cli.data("project_open", json!({"path":path}));
    let session = &opened["session_id"];
    let inspect = |cli: &mut Client, session: &Value| {
        cli.data(
            "project_snapshot",
            json!({"session":session,"fields":["artwork","interface_ports"]}),
        )["circuits"][0]
            .clone()
    };
    let before = inspect(&mut cli, session);
    let symbol = &before["appearance"];
    for key in [
        "title",
        "width",
        "height",
        "stroke",
        "fill",
        "pin_labels",
        "recipe",
    ] {
        assert!(symbol.get(key).is_none(), "{key}");
    }
    assert_eq!(symbol["artwork"], json!(shapes));
    let patch=cli.data("project_patch",json!({"session":session,"inspect":["diff"],"ops":[
        {"op":"update_appearance","circuit":1,"bindings":[{"pin":{"agent_id":symbol["ports"][0]["agent_id"]},"position":[-10,20]}]}
    ]}));
    let after = inspect(&mut cli, session);
    let updated = &after["appearance"];
    assert_eq!(updated["artwork"], symbol["artwork"]);
    assert_eq!(updated["ports"][1], symbol["ports"][1]);
    assert_eq!(updated["ports"][0]["drawing"], json!([-10, 20]));
    assert_eq!(updated["ports"][0]["offset"], json!([30, -40]));
    let delta = patch["diff"]["fields"]
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["field"] == "artwork")
        .unwrap();
    assert_eq!(delta["after"]["shapes"], updated["artwork"]);
    cli.data("project_save", json!({"session":session}));
    let reopened = cli.data("project_open", json!({"path":path}));
    assert_eq!(inspect(&mut cli, &reopened["session_id"]), after);
    cli.finish();
    let bytes = std::fs::read(&path).unwrap();
    std::fs::remove_dir_all(dir).unwrap();
    let restored = slew_file::parse_native(&bytes).unwrap();
    art.ports.insert(a, Point::new(-10, 20));
    assert_eq!(
        restored.main_circuit().circuit.appearance.as_ref(),
        Some(&art)
    );
    assert_eq!(slew_file::serialize_native(&restored).unwrap(), bytes);
}

#[test]
fn w7_geometry_measures_multiline_ink_and_rejects_bad_label_modes() {
    let mut peer = Client::start(&["serve", "--jobs", "2"]);
    let props = json!({"text":"WWWW\n多行","halign":"right","valign":"bottom"});
    let geometry = command(&[
        "inspect",
        "geometry",
        "--kind",
        "Text",
        "--labels",
        "measured",
        "--props",
        &props.to_string(),
    ]);
    assert_eq!(geometry["label_source"], "renderer_measured");
    assert!(geometry["label_bounds"].is_array());
    assert_eq!(
        geometry,
        peer.data(
            MEASURE,
            json!({"kind":"Text","properties":props,"labels":"measured"})
        )
    );
    let estimated = peer.data(MEASURE, json!({"kind":"Text","properties":props}));
    assert_eq!(estimated["label_source"], "core_estimate");
    assert_eq!(estimated["bounds"], geometry["bounds"]);
    assert!(estimated["label_bounds"].is_null());
    for value in [Value::Null, json!("exact"), json!(false)] {
        assert_eq!(
            tool_error(&peer.tool(MEASURE, json!({"kind":"Text","labels":value})))["code"],
            "invalid_arguments"
        );
    }
    peer.finish();
}

#[test]
fn compact_catalog_filters_kinds_and_describes_actual_port_variants() {
    let mut cli = Client::start(&["serve"]);
    let query = |kind: &str| json!({"kind":kind,"compact":true});
    let ram = cli.data("component_catalog", query("rAm"));
    assert_eq!(
        ram,
        command(&["inspect", "catalog", "--kind", "RAM", "--compact"])
    );
    assert_eq!(ram["kinds"].as_array().unwrap().len(), 1);
    let kind = &ram["kinds"][0];
    assert_eq!(kind["name"], "RAM");
    assert!(kind["behavior"].as_str().unwrap().contains("simple=false"));
    let props = &kind["properties"];
    assert_eq!(props["simple"]["default"], true);
    assert_eq!(props["select_high"]["default"], false);
    assert_eq!(props["interface"]["default"], "shared_sync");
    assert_eq!(
        props["interface"]["enum"],
        json!(["shared_sync", "shared_async", "separate"])
    );
    assert_eq!(
        kind["ports"],
        cli.data(MEASURE, json!({"kind":"RAM"}))["ports"]
    );
    for case in kind["conditional_ports"].as_array().unwrap() {
        let measured = cli.data(MEASURE, json!({"kind":"RAM","properties":case["when"]}));
        let names: Vec<_> = measured["ports"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| &p["name"])
            .collect();
        assert_eq!(case["ports"], json!(names));
        if case["when"]["interface"] == "separate" {
            assert_eq!(
                case["ports"],
                if case["when"]["simple"] == true {
                    json!(["data", "addr", "in", "clk"])
                } else {
                    json!(["data", "addr", "in", "sel", "clk", "str", "clr"])
                }
            );
        }
    }
    let compact = cli.data("component_catalog", json!({"compact":true}));
    for entry in compact["kinds"].as_array().unwrap() {
        for (key, schema) in entry["properties"].as_object().unwrap() {
            assert!(!matches!(key.as_str(), "font" | "color" | "label"));
            assert!(schema.get("default").is_some(), "{} {key}", entry["name"]);
        }
    }
    let alias = cli.data("component_catalog", query("shiftregister"));
    assert_eq!(alias["kinds"][0]["name"], "Shift Register");
    assert_eq!(
        tool_error(&cli.tool("component_catalog", query("missing")))["code"],
        "invalid_argument"
    );
    let output = std::process::Command::new(super::BIN)
        .args(["inspect", "catalog", "--kind", "missing"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert_eq!(
        tool_error(&serde_json::from_slice(&output.stdout).unwrap())["code"],
        "invalid_argument"
    );
}

#[test]
fn splitter_orientation_variants_preserve_bit_identity_and_measure_legend() {
    let mut cli = Client::start(&["serve"]);
    for (fanout, bits) in [(3, 7), (8, 32)] {
        let mapping = (0..bits)
            .map(|i| (i != 1).then_some(i % fanout))
            .collect::<Vec<_>>();
        let props = json!({"input_bits":bits,"fanout":fanout,"mapping":mapping});
        let variants=cli.data("geometry_variants",json!({"kind":"Splitter","properties":props,"labels":"measured","peers":[{"port":0,"target":[-50,0]},{"port":1,"target":[100,0]}]}));
        let list = variants["variants"].as_array().unwrap();
        assert_eq!(list.len(), 16);
        for facing in ["east", "west", "north", "south"] {
            for appearance in ["left", "right", "center", "legacy"] {
                let g = list
                    .iter()
                    .find(|v| v["facing"] == facing && v["appearance"] == appearance)
                    .unwrap();
                assert_eq!(g["mapping"], json!(mapping));
                assert_eq!(
                    g["captions"].as_array().unwrap().len(),
                    if matches!(facing, "north" | "south") {
                        2 * fanout
                    } else {
                        fanout
                    }
                );
                assert!(g["peer_distance"].is_number() && g["ordering_inversions"].is_number());
                for (i, port) in g["ports"].as_array().unwrap().iter().enumerate().skip(1) {
                    let source = (0..bits)
                        .filter(|&b| mapping[b] == Some(i - 1))
                        .collect::<Vec<_>>();
                    assert_eq!(port["source_bits"], json!(source));
                    assert_eq!(port["bits"], source.len());
                    assert_eq!(port["side"], facing);
                }
                for caption in g["captions"].as_array().unwrap() {
                    assert!(caption["ink_bounds"].is_array());
                }
            }
        }
    }
    let session = cli.data("project_create", json!({"path":"split.lrs"}))["session_id"].clone();
    let patch = |op: Value| json!({"session":session,"ops":[op]});
    cli.data("project_patch",patch(json!({"op":"add_component","circuit":1,"kind":"Splitter","position":[100,100],"properties":{"input_bits":7,"fanout":3,"bit_order":"descending"}})));
    for props in [
        json!({"appearance":"right","facing":"north"}),
        json!({"appearance":"legacy","facing":"west"}),
    ] {
        cli.data(
            "project_patch",
            patch(json!({"op":"update_component","id":1,"properties":props})),
        );
        let snap = cli.data("project_snapshot", json!({"session":session}));
        let c = &snap["circuits"][0]["components"][0];
        assert_eq!(c["mapping"], json!([2, 2, 1, 1, 0, 0, 0]));
        assert_eq!(c["bit_order"], "descending");
        assert_eq!(c["appearance"], props["appearance"]);
    }
    assert_eq!(
        tool_error(&cli.tool(
            MEASURE,
            json!({"kind":"Splitter","properties":{"bit_order":"ascending","mapping":[0,1,2,3]}})
        ))["code"],
        "invalid_property"
    );
    let pin = cli.data(
        "geometry_variants",
        json!({"kind":"Pin","locks":["facing"]}),
    );
    assert_eq!(
        pin["variants"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|v| v["label_opposite_escape"] == true)
            .count(),
        1
    );
    let mux = cli.data("geometry_variants", json!({"kind":"Multiplexer"}));
    let list = mux["variants"].as_array().unwrap();
    assert!(list.iter().any(|v| v["top_right"] == true));
    for g in list {
        for (i, port) in g["ports"].as_array().unwrap().iter().enumerate() {
            assert_eq!(port["name"], list[0]["ports"][i]["name"]);
            assert_eq!(port["bits"], list[0]["ports"][i]["bits"]);
        }
    }
    cli.finish();
}
