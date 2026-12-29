use super::*;
use slew_plugin_api::{
    Action, Property, PropertyKind, Tool,
    interaction::{Interaction, Key, Keyboard},
};
fn manifest() -> Manifest {
    Manifest {
        abi: 5,
        id: "policy.test".into(),
        version: "1".into(),
        name: "Policy".into(),
        tools: vec![Tool {
            id: "tool".into(),
            name: "Tool".into(),
            bounds: [[0, 0], [20, 20]],
            ports: vec![],
            graphics: vec![],
            actions: vec![Action {
                id: "input".into(),
                label: "Input".into(),
                argument: Some("Event".into()),
            }],
            properties: ["display", "mode"]
                .into_iter()
                .map(|id| Property {
                    id: id.into(),
                    label: id.into(),
                    default: "false".into(),
                    kind: PropertyKind::Boolean,
                })
                .collect(),
        }],
    }
}
fn module(extension: &str, bytes: &[u8]) -> Vec<u8> {
    let encoded = |b: &[u8]| b.iter().map(|b| format!("\\{b:02x}")).collect::<String>();
    let manifest = serde_json::to_vec(&Response::Manifest(manifest())).unwrap();
    let packed = ((manifest.len() as u64) << 32) | 4096;
    wat::parse_str(format!(
        r#"(module (memory (export "memory") 1)
        (data (i32.const 4096) "{}") (data (i32.const 8192) "{}")
        (func (export "slew_abi5") (result i32) i32.const 5)
        (func (export "slew_buffer") (param i32) (result i32) i32.const 0)
        (func (export "slew_call") (param i32) (result i64) i64.const {packed}) {extension})"#,
        encoded(&manifest),
        encoded(bytes)
    ))
    .unwrap()
}
#[test]
fn versioned_keyboard_metadata_is_optional_bounded_and_validated() {
    let value = Interaction {
        keyboards: vec![Keyboard {
            tool: "tool".into(),
            action: "input".into(),
            keys: vec![Key::A, Key::ArrowUp],
            text: false,
        }],
    };
    value.validate(&manifest()).unwrap();
    let mut text = value.clone();
    text.keyboards[0].keys.clear();
    assert!(text.validate(&manifest()).is_err());
    text.keyboards[0].text = true;
    text.validate(&manifest()).unwrap();
    let bytes = serde_json::to_vec(&value).unwrap();
    let packed = ((bytes.len() as u64) << 32) | 8192;
    let ext = format!(
        r#"(func (export "slew_interaction_version") (result i32) i32.const 1)
        (func (export "slew_interaction") (result i64) i64.const {packed})"#
    );
    let plugin = Plugin::load(&module(&ext, &bytes)).unwrap();
    assert_eq!(plugin.library().interaction, value);
    for absent in [
        String::new(),
        ext.replace("i32.const 1)", "i32.const 99)")
            .replace(&format!("i64.const {packed}"), "unreachable"),
    ] {
        assert!(
            Plugin::load(&module(&absent, &bytes))
                .unwrap()
                .library()
                .interaction
                .keyboards
                .is_empty()
        );
    }
    for broken in [
        ext.replace("slew_interaction\"", "missing\""),
        ext.replace(
            "(result i32) i32.const 1",
            "(param i32) (result i32) i32.const 1",
        ),
        ext.replace(&format!("i64.const {packed}"), "unreachable"),
        ext.replace(
            &format!("i64.const {packed}"),
            "(loop $spin br $spin) i64.const 0",
        ),
        ext.replace(
            &format!("i64.const {packed}"),
            &format!("i64.const {}", ((MAX_MESSAGE as u64 + 1) << 32) | 8192),
        ),
        ext.replace(
            &format!("i64.const {packed}"),
            &format!("i64.const {}", ((bytes.len() as u64) << 32) | 65530),
        ),
    ] {
        assert!(Plugin::load(&module(&broken, &bytes)).is_err());
    }
    assert!(Plugin::load(&module(&ext, &vec![b'?'; bytes.len()])).is_err());
    for case in 0..5 {
        let mut bad = value.clone();
        match case {
            0 => bad.keyboards[0].tool = "missing".into(),
            1 => bad.keyboards[0].action = "missing".into(),
            2 => bad.keyboards[0].keys.clear(),
            3 => bad.keyboards[0].keys.push(Key::A),
            _ => bad.keyboards.push(bad.keyboards[0].clone()),
        }
        assert!(bad.validate(&manifest()).is_err());
    }
    let mut m = manifest();
    m.tools[0].actions[0].argument = None;
    assert!(value.validate(&m).is_err());
}

#[test]
fn wall_clock_negotiation_requires_unique_argument_actions() {
    use slew_plugin_api::wall_clock::{WallClock, WallClockEvent};
    let bytes = br#"{"clocks":[{"tool":"tool","action":"input"}]}"#;
    let value: WallClock = serde_json::from_slice(bytes).unwrap();
    assert_eq!(
        WallClockEvent {
            unix_seconds: u64::MAX
        }
        .argument(),
        r#"{"unix_seconds":18446744073709551615}"#
    );
    let version = r#"(func (export "slew_wall_clock_version") (result i32) i32.const 1)"#;
    let exports = format!(
        r#"{version} (func (export "slew_wall_clock") (result i64) i64.const {})"#,
        ((bytes.len() as u64) << 32) | 8192
    );
    let plugin = Plugin::load(&module(&exports, bytes)).unwrap();
    assert_eq!(plugin.wall_clock(), &value);
    let mut registry = Registry::default();
    registry.insert(plugin).unwrap();
    let mut c = manifest().components().remove(0);
    assert_eq!(registry.wall_clock_binding(&c), Some(&value.clocks[0]));
    c.tool.actions.clear();
    assert!(registry.wall_clock_binding(&c).is_none());
    for absent in ["", &version.replace("const 1", "const 2")] {
        assert!(
            Plugin::load(&module(absent, bytes))
                .unwrap()
                .wall_clock()
                .clocks
                .is_empty()
        );
    }
    assert!(Plugin::load(&module(version, bytes)).is_err());
    assert!(Plugin::load(&module(&exports, b"{}")).is_err());
    let mut m = manifest();
    m.tools[0].actions[0].argument = None;
    assert!(value.validate(&m).is_err());
    for case in 0..3 {
        let mut bad = value.clone();
        match case {
            0 => bad.clocks[0].tool = "missing".into(),
            1 => bad.clocks[0].action = "missing".into(),
            _ => bad.clocks.push(bad.clocks[0].clone()),
        }
        assert!(bad.validate(&manifest()).is_err());
    }
}

#[test]
fn audio_negotiation_enforces_configuration_ranges_and_progress() {
    use slew_plugin_api::audio::{self, Command, CommandKind, Output};
    let version = r#"(func (export "slew_audio_version") (result i32) i32.const 1)"#;
    let config = r#"(func (export "slew_audio_config") (param i32) (result i32) i32.const 0)"#;
    let call = |packed: u64| {
        format!(r#"(func (export "slew_audio_call") (param i32) (result i64) i64.const {packed})"#)
    };
    let c = manifest().components().remove(0);
    let mut data = vec![];
    let command = Command {
        seq: 5,
        kind: CommandKind::Stop,
    };
    audio::write_output(
        &mut data,
        &Output::Events {
            latest_seq: 5,
            commands: vec![command],
        },
    )
    .unwrap();
    let packed = ((data.len() as u64) << 32) | 8192;
    let load = |exports: &str| Plugin::load(&module(exports, &data));
    assert!(load(version).is_err());
    assert!(load(&format!("{version}{config}")).is_err());
    let unknown = load(&version.replace("const 1", "const 9")).unwrap();
    assert!(
        unknown
            .instantiate(&c)
            .unwrap()
            .audio(&[], 0)
            .unwrap()
            .is_none()
    );
    let exports = format!("{version}{config}{}", call(packed));
    let mut vm = load(&exports).unwrap().instantiate(&c).unwrap();
    assert_eq!(vm.audio(&[], 0).unwrap(), Some((5, vec![command])));
    assert!(vm.audio(&[], 5).is_err());
    assert!(
        load(&exports.replace("const 0)", "const 1)"))
            .unwrap()
            .instantiate(&c)
            .is_err()
    );
    for invalid in [packed + 57343, u64::MAX] {
        let mut vm = load(&format!("{version}{config}{}", call(invalid)))
            .unwrap()
            .instantiate(&c)
            .unwrap();
        assert!(vm.audio(&[], 0).is_err());
    }
}

#[test]
fn optional_catalog_metadata_rejects_malformed_recognized_exports() {
    let version = r#"(func (export "slew_catalog_meta_version") (result i32) i32.const 1)"#;
    let load = |data: &str| {
        let packed = ((data.len() as u64) << 32) | 8192;
        let exports = format!(
            r#"{version} (func (export "slew_catalog_meta") (result i64) i64.const {packed})"#
        );
        Plugin::load(&module(&exports, data.as_bytes()))
    };
    for ext in ["", &version.replace("const 1", "const 2")] {
        assert!(
            Plugin::load(&module(ext, b""))
                .unwrap()
                .catalog_meta()
                .is_none()
        );
    }
    assert!(Plugin::load(&module(version, b"")).is_err());
    let data = r#"{"tools":[{"tool_id":"tool","summary":"Sample","registers":[],"actions":[{"action_id":"input","description":"Bytes","validator":{"type":"hex_bytes","max_bytes":2,"allow_whitespace":true}}]}]}"#;
    let mut registry = Registry::default();
    registry.insert(load(data).unwrap()).unwrap();
    let mut component = manifest().components().remove(0);
    let tool = registry.catalog_meta(&component).unwrap();
    assert_eq!(tool.summary, "Sample");
    let validator = tool.actions[0].validator.as_ref().unwrap();
    assert!(validator.validate_argument("01 ff").is_ok());
    for bad in ["zz", "0", " ", "010203"] {
        assert!(validator.validate_argument(bad).is_err());
    }
    component.tool.actions.clear();
    assert!(registry.catalog_meta(&component).is_none());
    for bad in [
        "null".to_string(),
        "{}".into(),
        data.replace("tool_id", "unknown"),
        data.replace("input", "missing"),
        data.replace("hex_bytes", "keyboard_input_event"), // stray fields on a unit variant
        data.replace("hex_bytes", "unknown"),
        data.replace(":2,", ":513,"),
        data.replace(":2,", ":0,"),
        data.replace("Sample", &"a".repeat(2049)),
    ] {
        assert!(load(&bad).is_err());
    }
}

#[test]
fn catalog_constraints_validate_choices_ranges_and_keyboard_events() {
    use slew_plugin_api::catalog_meta::{ActionMeta, ActionValidator::*, CatalogMeta, ToolMeta};
    let meta = |validator| CatalogMeta {
        tools: vec![ToolMeta {
            tool_id: "tool".into(),
            summary: "Test".into(),
            actions: vec![ActionMeta {
                action_id: "input".into(),
                description: "Input".into(),
                validator: Some(validator),
                example: None,
            }],
            ..Default::default()
        }],
    };
    for invalid in [
        Choice { values: vec![] },
        Choice {
            values: vec!["a".into(), "a".into()],
        },
        NonEmpty { max_bytes: 0 },
        IntegerRange { min: 1, max: 0 },
    ] {
        assert!(meta(invalid).validate(&manifest()).is_err());
    }
    let mut duplicate = meta(KeyboardInputEvent);
    duplicate.tools.push(duplicate.tools[0].clone());
    assert!(duplicate.validate(&manifest()).is_err());
    let mut tool = duplicate.tools.pop().unwrap();
    tool.actions.push(tool.actions[0].clone());
    assert!(
        CatalogMeta { tools: vec![tool] }
            .validate(&manifest())
            .is_err()
    );

    for (v, good, bad) in [
        (
            Choice {
                values: vec!["run".into()],
            },
            "run",
            "Run",
        ),
        (NonEmpty { max_bytes: 2 }, "é", "éa"),
        (IntegerRange { min: -1, max: 0 }, "-1", "1"),
        (KeyboardInputEvent, r#"{"type":"text","text":"A"}"#, "{}"),
        (
            HexBytes {
                max_bytes: 2,
                allow_whitespace: false,
            },
            "0102",
            "01 02",
        ),
    ] {
        assert!(meta(v.clone()).validate(&manifest()).is_ok());
        assert!(v.validate_argument(good).is_ok());
        assert!(v.validate_argument(bad).is_err());
    }
}
