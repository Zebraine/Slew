use logisim_plugin_api::*;
use std::sync::OnceLock;

pub const MINT: [u8; 4] = [102, 248, 196, 255];
pub const WHITE: [u8; 4] = [226, 238, 253, 255];
pub const MUTED: [u8; 4] = [157, 178, 207, 255];

pub fn text(x: i32, y: i32, size: u8, color: [u8; 4], text: impl Into<String>) -> Shape {
    Shape::Text {
        at: [x, y],
        text: text.into(),
        size,
        color,
    }
}

fn action(id: &str, label: &str, argument: Option<&str>) -> Action {
    Action {
        id: id.into(),
        label: label.into(),
        argument: argument.map(String::from),
    }
}

fn panel(id: &str, name: &str, [width, height]: [i32; 2], bus: &[(&str, u8)]) -> Tool {
    let edge = [55, 76, 106, 255];
    let mut graphics = vec![
        Shape::Rect {
            min: [0, 0],
            max: [width, height],
            fill: [14, 22, 37, 255],
            stroke: edge,
        },
        Shape::Rect {
            min: [1, 1],
            max: [width - 1, 20],
            fill: [25, 41, 62, 255],
            stroke: edge,
        },
        text(8, 2, 12, MINT, name),
    ];
    let mut ports = Vec::new();
    let outputs: &[(&str, u8)] = if id == "ext_keyboard" {
        &[("rdata", 32), ("avail", 1)]
    } else {
        &[("rdata", 32)]
    };
    let right_side = !matches!(id, "ansi_tty" | "pixel_array");
    let input_count = 2 + bus.len();
    for (i, &(key, bits)) in [("clk", 1), ("rst", 1)]
        .iter()
        .chain(bus)
        .chain(outputs)
        .enumerate()
    {
        let output = i >= input_count;
        let (x, y) = if output && right_side {
            (width, 30 + 20 * (i - input_count) as i32)
        } else {
            (0, 30 + 20 * i as i32)
        };
        let label = key.to_ascii_uppercase();
        graphics.push(text(
            if x == 0 { 6 } else { x - 38 },
            y - 6,
            9,
            if output { MINT } else { MUTED },
            &label,
        ));
        ports.push(Port {
            id: key.into(),
            label,
            width: bits,
            at: [x, y],
            output,
        });
    }
    Tool {
        id: id.into(),
        name: name.into(),
        bounds: [[0, 0], [width, height]],
        ports,
        graphics,
        properties: vec![],
        actions: vec![],
    }
}

pub fn manifest() -> &'static Manifest {
    static VALUE: OnceLock<Manifest> = OnceLock::new();
    VALUE.get_or_init(|| {
        let mut tty = panel(
            "ansi_tty",
            "ANSI TTY",
            [540, 280],
            &[("en", 1), ("we", 1), ("addr", 3), ("wdata", 32)],
        );
        tty.actions.push(action("clear", "Clear terminal", None));
        let mut pixel = panel(
            "pixel_array",
            "Pixel Array",
            [390, 270],
            &[
                ("ctrl_en", 1),
                ("vram_en", 1),
                ("we", 1),
                ("byte_en", 4),
                ("addr", 32),
                ("wdata", 32),
            ],
        );
        pixel.properties.push(Property {
            id: "scale".into(),
            label: "Scale".into(),
            default: "2x".into(),
            kind: PropertyKind::Choice {
                values: vec!["1x".into(), "2x".into()],
            },
        });
        let mut keys = panel(
            "ext_keyboard",
            "Ext Keyboard",
            [210, 120],
            &[("en", 1), ("addr", 1)],
        );
        keys.actions = vec![
            action("input", "Keyboard input", Some("Input event")),
            action("keys_hex", "Queue bytes", Some("Hex byte pairs")),
            action("clear", "Clear FIFO", None),
        ];
        let mut rtc = panel(
            "rtc_clock",
            "RTC Clock",
            [210, 120],
            &[("en", 1), ("sel_rtc", 1)],
        );
        rtc.properties.push(Property {
            id: "base_epoch".into(),
            label: "Base epoch (UTC)".into(),
            default: "1767225600".into(),
            kind: PropertyKind::Integer {
                min: 0,
                max: u32::MAX.into(),
            },
        });
        rtc.actions
            .push(action("set_epoch", "Set clock", Some("Unix seconds")));
        rtc.actions.push(action(
            "sync_wall_clock",
            "Sync wall clock",
            Some("Host UTC JSON"),
        ));
        let buzzer = panel(
            "ext_buzzer",
            "Ext Buzzer",
            [210, 150],
            &[("en", 1), ("we", 1), ("addr", 2), ("wdata", 32)],
        );
        Manifest {
            execution: Default::default(),
            abi: ABI_VERSION,
            id: "org.logisim-rs.lumen-io".into(),
            version: "1.0.0".into(),
            name: "Lumen I/O".into(),
            tools: vec![tty, pixel, keys, rtc, buzzer],
        }
    })
}

pub fn tool(id: &str) -> Result<&'static Tool, String> {
    manifest()
        .tools
        .iter()
        .find(|t| t.id == id)
        .ok_or_else(|| "Unknown Lumen I/O tool.".into())
}

pub fn contract(tool: &Tool) -> StableContract {
    let (inputs, state_count) = match tool.id.as_str() {
        "ansi_tty" | "ext_buzzer" => (vec![2, 3, 4], 6),
        "pixel_array" => (vec![2, 3, 4, 6], 8),
        "ext_keyboard" => (vec![2, 3], 4),
        "rtc_clock" => (vec![2, 3], 2),
        _ => unreachable!(),
    };
    let mut outputs = vec![OutputDependency {
        port: tool.ports.iter().position(|p| p.output).unwrap() as u8,
        inputs,
    }];
    if tool.id == "ext_keyboard" {
        outputs.push(OutputDependency {
            port: 5,
            inputs: vec![],
        });
    }
    StableContract {
        outputs,
        no_graphics: true,
        graphics_inputs: vec![],
        state_inputs: Some((0..state_count).collect()),
    }
}
