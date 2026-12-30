use super::{Behavior, Fixture};
use slew_plugin_api::{
    ABI_VERSION, Action, Manifest, Port, Property, PropertyKind, Shape, Tool,
    catalog_meta::{AccessMode, ActionMeta, ActionValidator, RegisterMeta, ToolMeta},
    interaction::{Key, Keyboard},
    presentation::MemoryImport,
};
use std::sync::LazyLock;

fn device(id: &str, name: &str, tool: Tool, behavior: Behavior) -> Fixture {
    let mut guest = Fixture::new(Manifest {
        abi: ABI_VERSION,
        id: id.into(),
        version: "1.0.0".into(),
        name: name.into(),
        tools: vec![tool],
    });
    guest.behavior = behavior;
    guest
}

fn port(id: &str, at: [i32; 2], width: u8, output: bool) -> Port {
    Port {
        id: id.into(),
        label: id.into(),
        at,
        width,
        output,
    }
}

fn action(id: &str, argument: Option<&str>) -> Action {
    Action {
        id: id.into(),
        label: id.into(),
        argument: argument.map(Into::into),
    }
}

fn choice(id: &str, values: &[&str]) -> Property {
    Property {
        id: id.into(),
        label: id.into(),
        default: values[0].into(),
        kind: PropertyKind::Choice {
            values: values.iter().map(|v| (*v).into()).collect(),
        },
    }
}

/// Preserve the tested port geometry, action schema and localized search terms.
/// These synthetic identities are for isolated test directories only.
pub fn keyboard() -> &'static [u8] {
    static MODULE: LazyLock<Vec<u8>> = LazyLock::new(|| {
        let tool = Tool {
            id: "keyboard".into(),
            name: "Key controller".into(),
            bounds: [[0, -20], [200, 100]],
            ports: vec![
                port("clock", [0, 0], 1, false),
                port("read", [0, 20], 1, false),
                port("clear", [0, 40], 1, false),
                port("held", [200, 0], 8, true),
                port("valid", [200, 20], 1, true),
                port("code", [200, 40], 8, true),
                port("down", [200, 60], 1, true),
                port("overflow", [200, 80], 1, true),
                port("count", [200, 100], 7, true),
            ],
            graphics: vec![Shape::Rect {
                min: [0, -20],
                max: [200, 100],
                fill: [220, 230, 255, 255],
                stroke: [0, 0, 0, 255],
            }],
            properties: vec![
                Property {
                    id: "capacity".into(),
                    label: "Capacity".into(),
                    default: "16".into(),
                    kind: PropertyKind::Integer { min: 1, max: 64 },
                },
                choice("trigger", &["rising", "falling"]),
                choice("key0", &["ArrowUp", "W"]),
            ],
            actions: vec![action("key", Some("Key event"))],
        };
        let mut guest = device(
            "org.slew.input",
            "Interactive Input",
            tool,
            Behavior::Keyboard,
        );
        guest.presentation.translations.insert(
            "zh-CN".into(),
            [
                ("Key controller".into(), "按键控制器".into()),
                ("Interactive Input".into(), "交互输入".into()),
            ]
            .into(),
        );
        guest.interaction.keyboards.push(Keyboard {
            tool: "keyboard".into(),
            action: "key".into(),
            keys: Key::ALL.to_vec(),
            text: false,
        });
        guest.wasm()
    });
    &MODULE
}

fn constraint(id: &str, validator: ActionValidator) -> ActionMeta {
    ActionMeta {
        action_id: id.into(),
        description: id.into(),
        validator: Some(validator),
        example: None,
    }
}

/// Two addressed reads, explicit register bytes and a checked write action.
pub fn registers() -> &'static [u8] {
    static MODULE: LazyLock<Vec<u8>> = LazyLock::new(|| {
        let tool = Tool {
            id: "register-file".into(),
            name: "Register file".into(),
            bounds: [[-160, -90], [0, 90]],
            ports: vec![
                port("a", [0, -50], 32, true),
                port("b", [0, 50], 32, true),
                port("data", [-160, 0], 32, false),
                port("write", [-160, 20], 5, false),
                port("enable", [-160, 40], 1, false),
                port("clock", [-160, 60], 1, false),
                port("read_a", [-160, -50], 5, false),
                port("read_b", [-160, -30], 5, false),
            ],
            graphics: vec![],
            properties: vec![choice("trigger", &["rising", "falling", "high", "low"])],
            actions: vec![action("write", Some("Index and hexadecimal word"))],
        };
        let mut guest = device(
            "org.slew.course",
            "Test registers",
            tool,
            Behavior::Registers,
        );
        guest.presentation.imports.push(MemoryImport {
            tool: "register-file".into(),
            action: "write".into(),
            label: "Import words".into(),
            address_bits: 5,
            data_bits: 32,
            argument_prefix: "1 ".into(),
        });
        guest.catalog.tools.push(ToolMeta {
            tool_id: "register-file".into(),
            summary: "Register array".into(),
            actions: vec![constraint(
                "write",
                ActionValidator::NonEmpty { max_bytes: 1024 },
            )],
            ..Default::default()
        });
        guest.wasm()
    });
    &MODULE
}

/// One-byte text latch with a documented read register and an unrelated tool
/// for multi-tool dependency checks.
pub fn text_io() -> &'static [u8] {
    static MODULE: LazyLock<Vec<u8>> = LazyLock::new(|| {
        let tool = Tool {
            id: "ext_keyboard".into(),
            name: "Test console".into(),
            bounds: [[0, 0], [160, 120]],
            ports: vec![
                port("en", [0, 70], 1, false),
                port("addr", [0, 90], 1, false),
                port("rdata", [160, 70], 32, true),
                port("avail", [160, 90], 1, true),
            ],
            properties: vec![],
            graphics: vec![],
            actions: vec![
                action("input", Some("Text event")),
                action("keys_hex", Some("Bytes")),
                action("clear", None),
            ],
        };
        let mut guest = device("org.slew.lumen-io", "Test I/O", tool, Behavior::Text);
        guest.manifest.tools.push(Tool {
            id: "ext_buzzer".into(),
            name: "Test buzzer".into(),
            bounds: [[0, 0], [80, 80]],
            ports: vec![],
            properties: vec![],
            graphics: vec![],
            actions: vec![],
        });
        guest.interaction.keyboards.push(Keyboard {
            tool: "ext_keyboard".into(),
            action: "input".into(),
            keys: vec![],
            text: true,
        });
        guest.catalog.tools.push(ToolMeta {
            tool_id: "ext_keyboard".into(),
            summary: "Text input".into(),
            registers: vec![RegisterMeta {
                offset: "0".into(),
                name: "Data".into(),
                access: AccessMode::Read,
                description: "Read current byte".into(),
                side_effects: Some("Read to pop".into()),
                example: None,
            }],
            actions: vec![constraint(
                "keys_hex",
                ActionValidator::HexBytes {
                    max_bytes: 255,
                    allow_whitespace: true,
                },
            )],
            ..Default::default()
        });
        guest.wasm()
    });
    &MODULE
}
