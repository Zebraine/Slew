use super::*;
use logisim_plugin_api::{
    Action, Property, PropertyKind, Tool,
    interaction::{Interaction, Key, Keyboard},
};
fn manifest() -> Manifest {
    Manifest {
        execution: Default::default(),
        abi: 4,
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
        (func (export "logisim_abi4_wasmtime") (result i32) i32.const 4)
        (func (export "logisim_buffer") (param i32) (result i32) i32.const 0)
        (func (export "logisim_call") (param i32) (result i64) i64.const {packed}) {extension})"#,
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
        r#"(func (export "logisim_interaction_version") (result i32) i32.const 1)
        (func (export "logisim_interaction") (result i64) i64.const {packed})"#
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
        ext.replace("logisim_interaction\"", "missing\""),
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
    use logisim_plugin_api::wall_clock::{WallClock, WallClockEvent};
    let bytes = br#"{"clocks":[{"tool":"tool","action":"input"}]}"#;
    let value: WallClock = serde_json::from_slice(bytes).unwrap();
    assert_eq!(
        WallClockEvent {
            unix_seconds: u64::MAX
        }
        .argument(),
        r#"{"unix_seconds":18446744073709551615}"#
    );
    let version = r#"(func (export "logisim_wall_clock_version") (result i32) i32.const 1)"#;
    let exports = format!(
        r#"{version} (func (export "logisim_wall_clock") (result i64) i64.const {})"#,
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
    use logisim_plugin_api::audio::{self, Command, CommandKind, Output};
    let version = r#"(func (export "logisim_audio_version") (result i32) i32.const 1)"#;
    let config = r#"(func (export "logisim_audio_config") (param i32) (result i32) i32.const 0)"#;
    let call = |packed: u64| {
        format!(
            r#"(func (export "logisim_audio_call") (param i32) (result i64) i64.const {packed})"#
        )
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
