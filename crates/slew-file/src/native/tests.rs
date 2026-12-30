use super::*;
mod primitives;

fn snapshot_project() -> Project {
    use slew_core::{Component, Kind};
    let mut p = Project::default();
    p.circuit_libraries.push(CircuitLibrarySource {
        id: "alu".into(),
        name: "Arithmetic".into(),
        path: "../lib/alu.lrs".into(),
        fallback: "/opt/lib/alu.lrs".into(),
        content_sha256: "bc".repeat(32),
    });
    let child = p.add("helper".into()).unwrap();
    let d = p.circuit_mut(child).unwrap();
    d.visibility = CircuitVisibility::Private;
    let c = &mut d.circuit;
    c.agent_ids.circuit = Some(1);
    let removed = c.add_component(Component::new(Kind::Led, Point::ZERO));
    c.remove(&BTreeSet::from([removed]));
    let a = c.add_component(Component::new(Kind::Pin, Point::ZERO));
    let b = c.add_component(Component::new(Kind::Pin, Point::new(0, 20)));
    let led = c.add_component(Component::new(Kind::Led, Point::new(60, 20)));
    c.agent_ids.items.extend([(a, 12), (b, 11), (led, 13)]);
    d.circuit.appearance = Some(d.editable_appearance());
    d.library_origin = Some(CircuitOrigin {
        library_id: "alu".into(),
        source_circuit_agent_id: Tag::Circuit.encode(20),
        interface_hash: String::new(),
        pin_map: BTreeMap::from([
            (a, Tag::Component.encode(21)),
            (b, Tag::Component.encode(22)),
        ]),
        transitive: true,
    });
    d.library_origin.as_mut().unwrap().interface_hash = d.interface_fingerprint();
    let instance = p.instance(child, Point::new(100, 0)).unwrap();
    let main = &mut p.main_circuit_mut().circuit;
    main.agent_ids.circuit = Some(2);
    let id = main.add_component(instance);
    main.agent_ids.items.insert(id, 14);
    p
}

#[test]
fn native_v2_remaps_pins_and_preserves_source_identities_and_custom_ports() {
    let p = snapshot_project();
    let bytes = serialize_native(&p).unwrap();
    assert_eq!(&bytes[..6], b"LRS\0\0\x02");
    let dto = cbor::document(&bytes).unwrap();
    assert_eq!(dto.version, 2);
    let origin = dto.circuits[0]
        .library_origin
        .as_ref()
        .unwrap()
        .as_ref()
        .unwrap();
    assert_eq!(
        origin.pin_map,
        BTreeMap::from([
            (Tag::Component.encode(12), Tag::Component.encode(21)),
            (Tag::Component.encode(11), Tag::Component.encode(22)),
        ])
    );
    let reopened = parse_native(&bytes).unwrap();
    assert_ne!(p.main, reopened.main);
    assert_eq!(reopened.circuit_libraries, p.circuit_libraries);
    assert!(!reopened.main_circuit().is_read_only());
    let d = reopened.named("helper").unwrap();
    assert!(d.is_read_only() && d.is_transitive() && !d.is_exported());
    assert_eq!(d.visibility, CircuitVisibility::Private);
    let o = d.library_origin.as_ref().unwrap();
    let old = p.named("helper").unwrap().library_origin.as_ref().unwrap();
    assert_ne!(old.pin_map, o.pin_map);
    assert_eq!(o.interface_hash, d.interface_fingerprint());
    assert_eq!(o.interface_hash, old.interface_hash);
    assert_eq!(o.pin_map[&1], Tag::Component.encode(21));
    assert_eq!(o.pin_map[&2], Tag::Component.encode(22));
    assert_eq!(serialize_native(&reopened).unwrap(), bytes);
    assert!(
        crate::ProjectFormat::Circ
            .export(&p)
            .unwrap_err()
            .0
            .contains("library")
    );
}

#[test]
fn each_v2_feature_selects_the_native_version_and_blocks_lossy_xml_save() {
    let mut p = Project::default();
    p.main_circuit_mut().circuit.agent_ids.circuit = Some(7);
    let original = serialize_native(&p).unwrap();
    for with_sources in [true, false] {
        if with_sources {
            p.circuit_libraries = snapshot_project().circuit_libraries;
        } else {
            p.main_circuit_mut().visibility = CircuitVisibility::Private;
        }
        let bytes = serialize_native(&p).unwrap();
        assert_eq!(&bytes[..6], b"LRS\0\0\x02");
        assert_eq!(parse_native(&bytes).unwrap(), p);
        assert!(crate::serialize(&p).is_err());
        assert!(crate::ProjectFormat::Circ.export(&p).is_err());
        p.main_circuit_mut().visibility = CircuitVisibility::Public;
        p.circuit_libraries.clear();
        assert_eq!(serialize_native(&p).unwrap(), original);
    }
}

#[test]
fn invalid_snapshot_references_never_open_or_save() {
    let p = snapshot_project();
    let valid = serialize_native(&p).unwrap();
    for change in [
        |o: &mut NativeOrigin| o.library_id = "unknown".into(),
        |o: &mut NativeOrigin| o.source_circuit_agent_id = Tag::Component.encode(4),
        |o: &mut NativeOrigin| o.interface_hash = "bad".into(),
        |o: &mut NativeOrigin| o.pin_map.clear(),
        |o: &mut NativeOrigin| *o.pin_map.values_mut().next().unwrap() = Tag::Wire.encode(3),
        |o: &mut NativeOrigin| {
            o.pin_map
                .values_mut()
                .for_each(|s| *s = Tag::Component.encode(3))
        },
        |o: &mut NativeOrigin| {
            let (_, source) = o.pin_map.pop_first().unwrap();
            o.pin_map.insert(Tag::Component.encode(13), source);
        },
    ] {
        let mut dto = cbor::document(&valid).unwrap();
        change(
            dto.circuits[0]
                .library_origin
                .as_mut()
                .unwrap()
                .as_mut()
                .unwrap(),
        );
        let mut bad = limits::Output::native(valid[..6].to_vec());
        cbor::encode(&mut bad, &dto).unwrap();
        assert!(parse_native(&bad.bytes).is_err());
    }
    let mut dto = cbor::document(&valid).unwrap();
    dto.main = dto.circuits[0].agent_id.clone();
    dto.circuits[0]
        .library_origin
        .as_mut()
        .unwrap()
        .as_mut()
        .unwrap()
        .transitive = false;
    let mut bad = limits::Output::native(valid[..6].to_vec());
    cbor::encode(&mut bad, &dto).unwrap();
    assert!(parse_native(&bad.bytes).unwrap_err().0.contains("main"));
    let mut p = p;
    p.main = p.named("helper").unwrap().id;
    assert!(serialize_native(&p).unwrap_err().0.contains("main"));
}

#[test]
fn required_ids_and_empty_document_envelope() {
    let mut p = Project::default();
    assert!(serialize_native(&p).is_err());
    p.main_circuit_mut().circuit.agent_ids.circuit = Some(42);
    let bytes = serialize_native(&p).unwrap();
    assert_eq!(p, parse_native(&bytes).unwrap());
    assert_eq!(
        bytes,
        serialize_native(&parse_native(&bytes).unwrap()).unwrap()
    );
}

#[test]
fn persistent_targets_survive_reordering_and_reject_bad_references() {
    let mut p = Project::default();
    let sub = p.add("child".into()).unwrap();
    let pin = p
        .circuit_mut(sub)
        .unwrap()
        .circuit
        .add_component(slew_core::Component::new(slew_core::Kind::Pin, Point::ZERO));
    let a = p.circuit(sub).unwrap().editable_appearance();
    let c = &mut p.circuit_mut(sub).unwrap().circuit;
    c.appearance = Some(a);
    c.agent_ids.circuit = Some(1);
    c.agent_ids.items.insert(pin, 2);
    let instance = p.instance(sub, Point::new(200, 100)).unwrap();
    let c = &mut p.main_circuit_mut().circuit;
    c.agent_ids.circuit = Some(3);
    let id = c.add_component(instance);
    c.agent_ids.items.insert(id, 4);
    let bytes = serialize_native(&p).unwrap();
    let reopened = parse_native(&bytes).unwrap();
    assert_ne!(p.main, reopened.main);
    assert_eq!(
        reopened
            .circuits
            .iter()
            .map(|c| c.name.as_str())
            .collect::<Vec<_>>(),
        ["main", "child"]
    );
    assert_eq!(bytes, serialize_native(&reopened).unwrap());
    let value = serde_json::to_value(Native::encode(&p).unwrap()).unwrap();
    for (pointer, bad) in [
        ("/version", "7"),
        ("/format", "other"),
        ("/main", "123"),
        (
            "/circuits/0/appearance/ports/0/pin",
            "c-00000000000000000000000000000004",
        ),
        (
            "/circuits/1/components/0/agent_id",
            "c-00000000000000000000000000000002",
        ),
        (
            "/circuits/1/components/0/kind/subcircuit",
            "k-00000000000000000000000000000009",
        ),
    ] {
        let mut v = value.clone();
        *v.pointer_mut(pointer).unwrap() = serde_json::json!(bad);
        assert!(
            parse_legacy_json(&serde_json::to_vec(&v).unwrap()).is_err(),
            "{pointer}"
        );
    }
}

#[test]
fn legacy_course_identity_survives_native_conversion_and_explicit_xml_export() {
    use crate::ProjectFormat::Circ;
    let xml = br##"<project source="logisim-rs-plugin-v1" version="1.0">
        <lib name="course-wasm" desc="logisim-rs#plugin-v1">
            <a name="sources" val='[{"plugin":"org.logisim-rs.course","version":"1.0.0","path":"course.wasm","fallback":""}]'/>
        </lib>
        <main name="top"/><circuit name="top">
            <comp lib="course-wasm" name="probe" loc="(100,100)">
                <a name="definition" val='{"plugin":"org.logisim-rs.course","version":"1.0.0",
                    "tool":{"id":"probe","name":"Probe","bounds":[[-20,-20],[20,20]],
                    "ports":[{"id":"in","label":"Data","at":[-20,0],"width":32,"output":false}],
                    "graphics":[],"properties":[],"actions":[]},"properties":{}}'/>
            </comp>
        </circuit>
    </project>"##;
    let mut import = Circ.parse(xml).unwrap();
    assert!(!import.partial && import.warnings.is_empty());
    IdentityAssignments::default()
        .complete(&mut import.document)
        .unwrap();
    let bytes = serialize_native(&import.document).unwrap();
    let native = parse_native(&bytes).unwrap();
    assert_eq!(serialize_native(&native).unwrap(), bytes);
    let exported = Circ.export(&native).unwrap();
    let reopened = Circ.parse(&exported).unwrap();
    assert!(!reopened.partial && reopened.warnings.is_empty());
    assert_eq!(serialize_native(&reopened.document).unwrap(), bytes);
    let [source] = reopened.document.plugin_sources.as_slice() else {
        panic!("expected one legacy source")
    };
    let part = &reopened.document.main_circuit().circuit.components[0];
    assert_eq!(part.plugin.as_ref().unwrap().plugin, source.plugin);
    assert_eq!(source.plugin, "org.logisim-rs.course");
    assert_eq!(source.version, "1.0.0");
    assert_eq!(source.path, "course.wasm");
    assert!(source.fallback.is_empty());
}

#[test]
fn native_examples_round_trip_exactly_and_use_portable_dependencies() {
    let examples = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    for (base, count, prefix) in [
        (&examples, 17, ".."),
        (&examples.join("library"), 3, "../.."),
    ] {
        let mut seen = 0;
        for entry in std::fs::read_dir(base).unwrap() {
            let path = entry.unwrap().path();
            if !path.extension().is_some_and(|ext| ext == "lrs") {
                continue;
            }
            seen += 1;
            let bytes = std::fs::read(&path).unwrap();
            let version = match path.file_stem().unwrap().to_str().unwrap() {
                "adder" | "counter" | "register-file" => 1,
                "course-core" | "g16-core" => 2,
                "game" | "ping-pong" | "course-pipeline" => 3,
                "instruments"
                | "lumen_soc"
                | "single-cycle"
                | "instruction-coverage"
                | "single-interrupt"
                | "nested-interrupt"
                | "ideal-pipeline"
                | "bubble-pipeline"
                | "redirect-pipeline"
                | "dynamic-branch-prediction"
                | "pipeline-interrupt"
                | "pipeline-interrupt-benchmark" => 4,
                other => panic!("Unexpected example {other}"),
            };
            assert_eq!(&bytes[..6], &[b'L', b'R', b'S', 0, 0, version], "{path:?}");
            let project = parse_native(&bytes).unwrap();
            assert!(serialize_native(&project).unwrap() == bytes, "{path:?}");
            assert!(
                Native::encode(&project).unwrap() == cbor::document(&bytes).unwrap(),
                "{path:?}"
            );
            for source in &project.plugin_sources {
                let name = source.plugin.strip_prefix("org.slew.").unwrap();
                assert_eq!(source.path, format!("{prefix}/plugins/{name}/{name}.wasm"));
                assert!(
                    source.fallback.is_empty() && base.join(&source.path).is_file(),
                    "{path:?}"
                );
            }
            for library in &project.circuit_libraries {
                assert_eq!(library.path, format!("library/{}.lrs", library.id));
                assert!(
                    library.fallback.is_empty() && base.join(&library.path).is_file(),
                    "{path:?}"
                );
            }
        }
        assert_eq!(seen, count);
    }
}

#[test]
fn showcase_preserves_documents_and_ids_through_explicit_legacy_export() {
    use crate::ProjectFormat::{Circ, Lrs};
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    for (name, parts, wires) in [
        ("adder", 6, 10),
        ("counter", 10, 19),
        ("register-file", 15, 25),
    ] {
        let bytes = std::fs::read(dir.join(format!("{name}.lrs"))).unwrap();
        assert_eq!(&bytes[..6], b"LRS\0\0\x01");
        let native = Lrs.parse(&bytes).unwrap().document;
        assert!(!native.uses_v2_features());
        assert_eq!(Lrs.export(&native).unwrap(), bytes, "{name}");
        // Re-import the temporary XML and compare all fields, including persistent IDs.
        let exported = Circ.export(&native).unwrap();
        let reopened = Circ.parse(&exported).unwrap();
        assert!(!reopened.partial && reopened.warnings.is_empty(), "{name}");
        assert_eq!(Lrs.export(&reopened.document).unwrap(), bytes, "{name}");

        let circuit = &native.main_circuit().circuit;
        assert_eq!(native.circuits.len(), 1);
        assert_eq!(
            (circuit.components.len(), circuit.wires.len()),
            (parts, wires)
        );
        if name == "register-file" {
            let [source] = native.plugin_sources.as_slice() else {
                panic!("register-file requires exactly one course module")
            };
            assert_eq!(source.path, "../plugins/course/course.wasm");
            assert!(source.fallback.is_empty() && dir.join(&source.path).is_file());
        } else {
            assert!(native.plugin_sources.is_empty());
        }
    }
}

#[test]
fn legacy_export_reports_native_only_joystick_label() {
    let mut p = Project::default();
    let mut stick = slew_core::Component::new(slew_core::Kind::Joystick, Point::ZERO);
    stick.label = "Player".into();
    p.main_circuit_mut().circuit.add_component(stick);
    IdentityAssignments::default().complete(&mut p).unwrap();
    let restored = parse_native(&serialize_native(&p).unwrap()).unwrap();
    assert_eq!(
        restored.main_circuit().circuit.components[0].label,
        "Player"
    );
    // Native performance studies must work even when legacy export is lossy.
    #[cfg(feature = "codec-study")]
    {
        let report = study::report(&restored, 1).unwrap();
        assert!(report["cbor"]["checked_open"].is_object());
        assert!(report.get("circ").is_none());
    }
    assert!(
        crate::ProjectFormat::Circ
            .export(&restored)
            .unwrap_err()
            .0
            .contains("component c-")
    );
}

#[test]
fn v1_envelope_and_json_budgets_reject_unknown_semantics() {
    assert!(
        parse_legacy_json(br#"{"version":42,"v42_data":[]}"#)
            .unwrap_err()
            .0
            .contains("version 42")
    );
    assert!(
        parse_legacy_json(br#"{"format":"other"}"#)
            .unwrap_err()
            .0
            .contains("format")
    );
    let mut p = Project::default();
    IdentityAssignments::default().complete(&mut p).unwrap();
    let json = serde_json::to_string(&Native::encode(&p).unwrap()).unwrap();
    for extra in [
        r#""version":1"#,
        r#""runtime":null"#,
        r#""extra":{"x":7,"x":8}"#,
    ] {
        assert!(
            parse_legacy_json(json.replacen('{', &format!("{{{extra},"), 1).as_bytes()).is_err()
        );
    }
    let mut v: serde_json::Value = serde_json::from_str(&json).unwrap();
    for value in [serde_json::json!(-1), serde_json::json!(1)] {
        v["circuits"][0]["display_order"] = value;
        assert!(parse_legacy_json(&serde_json::to_vec(&v).unwrap()).is_err());
    }
    for (payload, expected) in [
        (
            format!(r#"{{"x":"{}"}}"#, "a".repeat(262145)),
            "string length",
        ),
        (
            format!(r#"{{"x":[{}0]}}"#, "0,".repeat(65536)),
            "array length",
        ),
        (
            format!(
                r#"{{"x":[{}]}}"#,
                vec![format!("[{}0]", "0,".repeat(999)); 1000].join(",")
            ),
            "node limit",
        ),
    ] {
        assert!(
            parse_legacy_json(payload.as_bytes())
                .unwrap_err()
                .0
                .contains(expected)
        );
    }
    assert!(parse_legacy_json(&vec![0; MAX_BYTES + 1]).is_err());
}

#[test]
fn builtin_families_and_programmed_memory_planes_roundtrip() {
    use slew_core::{
        Arithmetic, Component, FlipFlop, Gate, Kind::*, Latch, Parity, PlaInput, Plexer,
    };
    let mut kinds = vec![
        ControlledBuffer,
        ControlledInverter,
        PullResistor,
        Transistor,
        TransmissionGate,
        Pin,
        Tunnel,
        Text,
        Constant,
        Power,
        Ground,
        Probe,
        Splitter,
        BitExtender,
        Clock,
        Register,
        Counter,
        ShiftRegister,
        Random,
        Button,
        Switch,
        DipSwitch,
        Slider,
        Joystick,
        Keyboard,
        Tty,
        Led,
        SevenSegment,
        HexDisplay,
        RgbLed,
        DotMatrix,
        Rom,
        Ram,
        PlaRom,
    ];
    kinds.extend(Gate::ALL.map(slew_core::Kind::Gate));
    kinds.extend(Parity::ALL.map(slew_core::Kind::Parity));
    kinds.extend(Latch::ALL.map(slew_core::Kind::Latch));
    kinds.extend(FlipFlop::ALL.map(slew_core::Kind::FlipFlop));
    kinds.extend(Plexer::ALL.map(slew_core::Kind::Plexer));
    kinds.extend(Arithmetic::ALL.map(slew_core::Kind::Arithmetic));
    let mut p = Project::default();
    let c = &mut p.main_circuit_mut().circuit;
    for (i, kind) in kinds.into_iter().enumerate() {
        let mut v = Component::new(kind, Point::new(100 + i as i32 * 180, 100));
        if kind == Rom {
            v.memory.contents.fill(4, 128, 0x3a);
            v.memory.contents.fill(130, 132, 0xfc);
        }
        if kind == PlaRom {
            v.pla.set_input(0, 0, PlaInput::Inverted);
            v.pla.set_output(0, 1, true);
        }
        if kind == Pin {
            v.label = "输入 & clock".into();
            v.font.family = "Serif".into();
            v.font.italic = true;
            v.color = [16, 24, 36];
        }
        c.add_component(v);
    }
    IdentityAssignments::default().complete(&mut p).unwrap();
    let bytes = serialize_native(&p).unwrap();
    let loaded = parse_native(&bytes).unwrap();
    assert_eq!(p, loaded);
    let xml = crate::ProjectFormat::Circ.export(&loaded).unwrap();
    let imported = crate::ProjectFormat::Circ.parse(&xml).unwrap();
    assert!(!imported.partial);
    assert_eq!(serialize_native(&imported.document).unwrap(), bytes);
    let mut v = serde_json::to_value(Native::encode(&loaded).unwrap()).unwrap();
    let parts = v["circuits"][0]["components"].as_array_mut().unwrap();
    let rom = parts.iter().find(|p| p["kind"] == "rom").unwrap();
    assert_eq!(
        rom["memory"]["contents"],
        serde_json::json!([[4, 128, 58], [130, 132, 252]])
    );
    let ram = parts.iter_mut().find(|p| p["kind"] == "ram").unwrap();
    ram["memory"]["contents"] = serde_json::json!([[0, 1, 1]]);
    assert!(
        parse_legacy_json(&serde_json::to_vec(&v).unwrap())
            .unwrap_err()
            .0
            .contains("RAM contents")
    );
}

#[test]
fn binary_header_versions_keys_types_and_limits_are_checked_before_open() {
    let mut p = Project::default();
    p.main_circuit_mut().circuit.agent_ids.circuit = Some(9);
    let good = serialize_native(&p).unwrap();
    assert_eq!(&good[..6], b"LRS\0\0\x01");
    let header = &good[..6];
    let invalid = |payload: &[u8]| parse_native(&[header, payload].concat()).unwrap_err().0;
    for (payload, reason) in [
        (&[0xa1, 0, 0x7a, 0, 4, 0, 1][..], "string length"),
        (
            &[0xa1, 0, 0x9b, 255, 255, 255, 255, 255, 255, 255, 255],
            "container length",
        ),
        (&[0xa1, 0, 0xbf], "indefinite"),
        (&[0xa1, 0, 0xa2, 0x61, b'p', 1, 0x61, b'p', 2], "Duplicate"),
        (&[0xa2, 0, 1, 0x18, 0, 2], "Duplicate"),
        (&[0xa1, 0, 0xc1, 0], "type"),
        (&[0xa1, 0, 0xf7], "simple"),
        (&[0xa1, 0, 0x61], "Truncated"),
    ] {
        assert!(invalid(payload).contains(reason), "{reason}");
    }
    let mut huge = vec![0xa1, 0, 0x98, 32];
    for _ in 0..32 {
        huge.extend([0x99, 0x80, 0]);
        huge.resize(huge.len() + 32768, 0);
    }
    assert!(invalid(&huge).contains("node limit"));
    let mut nested = vec![0xa1, 0];
    nested.extend([0x81; 128]);
    nested.push(0);
    assert!(invalid(&nested).contains("depth"));
    assert!(parse_native(&[good.as_slice(), &[0]].concat()).is_err());
    assert!(parse_native(&vec![0; MAX_BYTES + 1]).is_err());
    assert!(parse_native(b"LRS\0\0").is_err());
    assert!(
        parse_native(b"LRS\0\0\x05")
            .unwrap_err()
            .0
            .contains("version 5")
    );
    // Allow deliberately ill-typed values in an otherwise valid envelope.
    use serde_json::json;
    let dto = Native::encode(&p).unwrap();
    let fields = BTreeMap::from([
        (0u8, json!(dto.format)),
        (1, json!(dto.version)),
        (2, json!(dto.main)),
        (3, json!(dto.circuits)),
        (4, json!(dto.plugin_sources)),
    ]);
    let open = |fields: &BTreeMap<u8, serde_json::Value>| {
        let mut output = limits::Output::native(header.to_vec());
        cbor::encode(&mut output, fields).unwrap();
        parse_native(&output.bytes)
    };
    assert_eq!(open(&fields).unwrap(), p);
    for (key, value) in [
        (0, json!("other")),
        (1, json!(2)),
        (2, json!(9)),
        (2, json!("missing main")),
        (5, json!(true)),
    ] {
        let mut bad = fields.clone();
        bad.insert(key, value);
        assert!(open(&bad).is_err(), "field {key}");
    }
    let json = serde_json::to_vec(&Native::encode(&p).unwrap()).unwrap();
    assert!(
        parse_native(&json)
            .unwrap_err()
            .0
            .contains("Legacy JSON native")
    );
    assert_eq!(
        serialize_native(&parse_legacy_json(&json).unwrap()).unwrap(),
        good
    );
    assert!(parse_legacy_json(&good).is_err());
    assert!(
        crate::ProjectFormat::Circ
            .parse(&good)
            .unwrap_err()
            .0
            .contains(".lrs")
    );
}

#[test]
fn frame_requires_v3_and_survives_with_or_without_libraries() {
    use slew_core::{Component, FrameOptions, Kind};
    for mut p in [Project::default(), snapshot_project()] {
        let mut frame = Component::new(Kind::Frame, Point::new(-10, 200));
        frame.label = "Data path 数据".into();
        frame.frame = FrameOptions {
            width: 310,
            height: 900,
            fill_alpha: 0,
        };
        frame.color = [99, 45, 180];
        frame.font.size = 27;
        frame.font.bold = true;
        frame.font.italic = true;
        let c = &mut p.main_circuit_mut().circuit;
        c.agent_ids.circuit.get_or_insert(1);
        let id = c.add_component(frame.clone());
        frame.id = id;
        c.agent_ids.items.insert(id, 100);
        let bytes = serialize_native(&p).unwrap();
        assert_eq!(&bytes[..6], b"LRS\0\0\x03");
        let parsed = parse_native(&bytes).unwrap();
        assert_eq!(
            parsed.main_circuit().circuit.components.last(),
            Some(&frame)
        );
        assert_eq!(serialize_native(&parsed).unwrap(), bytes);
        assert!(
            crate::ProjectFormat::Circ
                .export(&p)
                .unwrap_err()
                .0
                .contains("Frame")
        );
    }
}

#[test]
fn frame_kind_and_properties_are_checked_independently() {
    use slew_core::{Component, Kind};
    let mut p = Project::default();
    let c = &mut p.main_circuit_mut().circuit;
    c.agent_ids.circuit = Some(1);
    let id = c.add_component(Component::new(Kind::Frame, Point::ZERO));
    c.agent_ids.items.insert(id, 2);
    for version in 1..=3 {
        for invalid in ["kind_only", "properties_only", "width", "height", "both"] {
            let mut dto = Native::encode(&p).unwrap();
            dto.version = version;
            let d = &mut dto.circuits[0];
            if version == 1 {
                dto.circuit_libraries = None;
                d.visibility = None;
                d.library_origin = None;
            }
            let part = &mut d.components[0];
            let mut value = serde_json::to_value(&*part).unwrap();
            match invalid {
                "kind_only" => {
                    value["properties"].as_object_mut().unwrap().remove("frame");
                }
                "properties_only" => value["kind"] = "power".into(),
                "width" => value["properties"]["frame"]["width"] = 19.into(),
                "height" => value["properties"]["frame"]["height"] = 10001.into(),
                _ => {}
            }
            *part = serde_json::from_value(value).unwrap();
            let mut out = limits::Output::native(Vec::from(*MAGIC));
            out.bytes.extend_from_slice(&version.to_be_bytes());
            cbor::encode(&mut out, &dto).unwrap();
            assert_eq!(
                parse_native(&out.bytes).is_ok(),
                version == 3 && invalid == "both"
            );
        }
    }
}
