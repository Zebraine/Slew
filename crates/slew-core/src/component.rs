//! Persistent component attributes and defaults. No instance runtime state.
mod bounds;
pub use bounds::LabelEstimate;
mod connections;
mod names;
mod ports;
pub use ports::PortRole;

use crate::{
    ArithmeticOptions, ArtworkFont, BusControl, Extension, Facing, GateOptions, Id, Interface, Io,
    Kind, LatchEnable, Memory, ParityOptions, PinOptions, Pla, Plexer, Plexing, Point, Radix,
    Sequential, Splitter, TerminalOptions, TransistorOptions,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub enum HorizontalAlign {
    #[default]
    Left,
    Center,
    Right,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub enum VerticalAlign {
    #[default]
    Top,
    Center,
    Baseline,
    Bottom,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FrameOptions {
    pub width: i32,
    pub height: i32,
    pub fill_alpha: u8,
}

impl Default for FrameOptions {
    fn default() -> Self {
        Self {
            width: 200,
            height: 140,
            fill_alpha: 41,
        }
    }
}

impl FrameOptions {
    pub const MIN: i32 = 20;
    pub const MAX: i32 = 10_000;
    pub const LIMIT: i32 = 1_000_000;

    pub fn clamp_position(self, at: Point) -> Point {
        let clamp = |start: i32, length: i32| {
            start.clamp(
                -Self::LIMIT,
                Self::LIMIT - length.clamp(Self::MIN, Self::MAX),
            )
        };
        Point::new(clamp(at.x, self.width), clamp(at.y, self.height))
    }

    pub fn valid_at(self, at: Point) -> bool {
        let valid = |start, length| {
            (Self::MIN..=Self::MAX).contains(&length)
                && (-Self::LIMIT..=Self::LIMIT - length).contains(&start)
        };
        valid(at.x, self.width) && valid(at.y, self.height)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Component {
    pub plugin: Option<slew_plugin_api::Component>,
    /// Derived interface; rebuilt from the project definition, never independently serialized.
    pub interface: Interface,
    /// Inert .circ library descriptor, never a runtime dependency.
    pub id: Id,
    /// Gate output / single terminal, or text anchor. Imported positions stay exact.
    pub position: Point,
    pub kind: Kind,
    pub facing: Facing,
    pub bits: u8,
    pub output: bool,
    pub pin: PinOptions,
    pub label: String,
    pub font: ArtworkFont,
    pub color: [u8; 3],
    pub color_alpha: u8,
    pub gate_options: GateOptions,
    pub frame: FrameOptions,
    pub bit_slice: crate::BitSliceOptions,
    pub reduction: crate::ReductionOptions,
    pub reset_pulse: crate::ResetPulseOptions,
    pub led_bar: crate::LedBarOptions,
    pub breakpoint: crate::BreakpointOptions,
    pub callout: crate::CalloutOptions,
    pub text_horizontal: HorizontalAlign,
    pub text_vertical: VerticalAlign,
    pub constant: u32,
    pub radix: Radix,
    pub label_facing: Facing,
    pub label_center: bool,
    pub splitter: Splitter,
    pub input_bits: u8,
    pub extension: Extension,
    pub sequential: Sequential,
    pub plexing: Plexing,
    pub arithmetic: ArithmeticOptions,
    pub memory: Memory,
    pub pla: Pla,
    pub io: Io,
    pub terminal: TerminalOptions,
    pub bus: BusControl,
    pub transistor: TransistorOptions,
    pub parity: ParityOptions,
    pub latch_enable: LatchEnable,
}
impl Component {
    pub fn new(kind: Kind, position: Point) -> Self {
        Self {
            plugin: None,
            interface: Interface::default(),
            id: 0,
            position,
            kind,
            facing: match kind {
                Kind::Power => Facing::North,
                Kind::Ground | Kind::PullResistor => Facing::South,
                Kind::Led | Kind::LedBar | Kind::Breakpoint | Kind::RgbLed => Facing::West,
                _ => Facing::East,
            },
            bits: match kind {
                Kind::Splitter | Kind::HexDisplay | Kind::Joystick => 4,
                Kind::BitExtender => 16,
                Kind::Keyboard | Kind::Tty => 7,
                Kind::BitSlice
                | Kind::ReductionGate
                | Kind::LedBar
                | Kind::Slider
                | Kind::Register
                | Kind::Counter
                | Kind::ShiftRegister
                | Kind::Random
                | Kind::Rom
                | Kind::Ram
                | Kind::Arithmetic(_)
                | Kind::Plexer(Plexer::BitSelector) => 8,
                _ => 1,
            },
            output: false,
            pin: PinOptions::default(),
            label: if kind == Kind::Tunnel {
                "tunnel".into()
            } else if kind == Kind::Text {
                "Text".into()
            } else {
                String::new()
            },
            font: ArtworkFont {
                size: if matches!(
                    kind,
                    Kind::Joystick | Kind::PlaRom | Kind::Frame | Kind::Callout
                ) {
                    12
                } else {
                    14
                },
                ..Default::default()
            },
            color: if matches!(kind, Kind::Frame | Kind::Callout) {
                [23, 88, 203]
            } else if matches!(kind, Kind::Tunnel | Kind::Joystick | Kind::PlaRom) {
                [0, 0, 0]
            } else {
                [51, 65, 85]
            },
            color_alpha: 255,
            gate_options: GateOptions::default(),
            frame: FrameOptions::default(),
            bit_slice: crate::BitSliceOptions::default(),
            reduction: crate::ReductionOptions::default(),
            reset_pulse: crate::ResetPulseOptions::default(),
            led_bar: crate::LedBarOptions::default(),
            breakpoint: crate::BreakpointOptions::default(),
            callout: crate::CalloutOptions::default(),
            text_horizontal: HorizontalAlign::Left,
            text_vertical: VerticalAlign::Top,
            constant: 1,
            radix: Radix::Binary,
            label_facing: if kind == Kind::Clock {
                Facing::West
            } else {
                Facing::North
            },
            label_center: false,
            splitter: Splitter::default(),
            input_bits: if kind == Kind::BitSlice { 32 } else { 8 },
            extension: Extension::Zero,
            sequential: Sequential::default(),
            arithmetic: ArithmeticOptions::default(),
            memory: Memory::default(),
            pla: Pla::default(),
            io: Io::for_kind(kind),
            terminal: TerminalOptions::default(),
            bus: BusControl::default(),
            transistor: TransistorOptions::default(),
            parity: ParityOptions::default(),
            latch_enable: LatchEnable::default(),
            plexing: Plexing {
                select_bits: if kind == Kind::Plexer(Plexer::PriorityEncoder) {
                    3
                } else {
                    1
                },
                ..Plexing::default()
            },
        }
    }
}

#[cfg(test)]
mod tests;
