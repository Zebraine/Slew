//! The patch catalog maps public keys directly to persistent core attributes.
//! After typed decoding, the file codec validates the complete prospective component.
use super::edit::{choice, decode};
use super::schema::{Rule, U32, WIDTH};
use crate::Result;
use serde_json::{Value, json};
use slew_core::{
    Arithmetic, BitSearch, Component, ControlPosition, CounterOverflow, Extension, Facing,
    FlipFlop, FrameOptions, GateSize, HorizontalAlign, Kind, Latch, LatchEnable, MatrixInput,
    MemoryInterface, Plexer, Pull, Shift, TransistorType, Trigger, VerticalAlign,
};

pub(super) struct Field {
    pub name: &'static str,
    pub rule: Rule,
    pub read: fn(&Component) -> Value,
    pub write: fn(&mut Component, &Value) -> Result<()>,
}

// Using the same member for reading and writing keeps the snapshot and edit vocabulary paired.
macro_rules! field {
    ($id:ident, $key:literal, $rule:expr, $($member:ident).+) => {
        const $id: Field = Field {
            name: $key,
            rule: $rule,
            read: |c| json!(c.$($member).+),
            write: |c, value| {
                c.$($member).+ = decode($key, value)?;
                Ok(())
            },
        };
    };
}

macro_rules! enum_field {
    ($id:ident, $key:literal, $($member:ident).+, [$($variant:path => $name:literal),+]) => {
        const $id: Field = Field {
            name: $key,
            rule: Rule::Enum(|| vec![$($name),+]),
            read: |c| match c.$($member).+ { $($variant => $name.into()),+ },
            write: |c, value| {
                c.$($member).+ = choice($key, value, [$(($variant, $name)),+])?;
                Ok(())
            },
        };
    };
}

field!(BITS, "bits", WIDTH, bits);
field!(SLICE_INPUT, "input_bits", WIDTH, input_bits);
field!(LSB, "lsb", Rule::Integer(0, 31), bit_slice.lsb);
field!(
    REDUCE,
    "op",
    Rule::Enum(|| vec!["and", "or", "nand", "nor", "xor", "xnor"]),
    reduction.op
);
field!(TICKS, "ticks", Rule::Integer(1, 65_535), reset_pulse.ticks);
field!(
    PULSE_HIGH,
    "active_high",
    Rule::Boolean,
    reset_pulse.active_high
);
field!(BAR_BITS, "bits", Rule::Integer(2, 32), bits);
field!(
    BAR_ORDER,
    "bit_order",
    Rule::Enum(|| vec!["msb_first", "lsb_first"]),
    led_bar.bit_order
);
field!(DIGITS, "digits", Rule::Integer(1, 8), io.hex_digits);
field!(SHOW_DP, "show_dp", Rule::Boolean, io.hex_show_dp);
field!(
    BREAK_MODE,
    "mode",
    Rule::Enum(|| vec!["trigger", "assert_equal"]),
    breakpoint.mode
);
field!(
    BREAK_HIGH,
    "active_high",
    Rule::Boolean,
    breakpoint.active_high
);
field!(ENABLED, "enabled", Rule::Boolean, breakpoint.enabled);
field!(MESSAGE, "message", Rule::Label, breakpoint.message);
const DELTA: Rule = Rule::Integer(-(FrameOptions::MAX as i64), FrameOptions::MAX as i64);
field!(DX, "dx", DELTA, callout.dx);
field!(DY, "dy", DELTA, callout.dy);
field!(
    ELBOW,
    "elbow",
    Rule::Enum(|| vec!["straight", "hv", "vh"]),
    callout.elbow
);
field!(
    ARROW,
    "arrow",
    Rule::Enum(|| vec!["end", "both", "none"]),
    callout.arrow
);
field!(
    ADDRESS_BITS,
    "address_bits",
    Rule::Integer(2, 24),
    memory.address_bits
);
field!(
    MEMORY_SELECT,
    "select_high",
    Rule::Boolean,
    memory.select_high
);
field!(PLA_SELECT, "select_high", Rule::Boolean, pla.select_high);
field!(SIMPLE, "simple", Rule::Boolean, memory.simple);
enum_field!(INTERFACE,"interface", memory.interface, [MemoryInterface::SharedSync => "shared_sync", MemoryInterface::SharedAsync => "shared_async", MemoryInterface::Separate => "separate"]);
field!(VALUE, "value", U32, constant);
field!(
    HIGH,
    "high_ticks",
    Rule::Integer(1, 65_535),
    sequential.high_ticks
);
field!(
    LOW,
    "low_ticks",
    Rule::Integer(1, 65_535),
    sequential.low_ticks
);
field!(
    SLIDER_REVERSE,
    "slider_reverse",
    Rule::Boolean,
    io.slider_reverse
);
field!(SLIDER_VALUE, "slider_value", U32, io.slider_value);
field!(JOYSTICK_BITS, "bits", Rule::Integer(2, 5), bits);
field!(CHAR_BITS, "bits", Rule::IntegerEnum(&[7, 16]), bits);
field!(
    BUFFER_LEN,
    "buffer_len",
    Rule::Integer(1, 256),
    terminal.buffer_len
);
field!(TERM_ROWS, "rows", Rule::Integer(1, 48), terminal.rows);
field!(
    TERM_COLUMNS,
    "columns",
    Rule::Integer(1, 120),
    terminal.columns
);
field!(TEXT, "text", Rule::Label, label);
const FRAME_SIDE: Rule = Rule::Integer(FrameOptions::MIN as i64, FrameOptions::MAX as i64);
field!(FRAME_WIDTH, "width", FRAME_SIDE, frame.width);
field!(FRAME_HEIGHT, "height", FRAME_SIDE, frame.height);
field!(
    FILL_ALPHA,
    "fill_alpha",
    Rule::Integer(0, 255),
    frame.fill_alpha
);
field!(IN_WIDTH, "in_width", WIDTH, input_bits);
field!(OUT_WIDTH, "out_width", WIDTH, bits);
field!(SIGNED, "signed", Rule::Boolean, arithmetic.signed);
field!(
    SELECT_BITS,
    "select_bits",
    Rule::Integer(1, 5),
    plexing.select_bits
);
field!(ENABLE, "enable", Rule::Boolean, plexing.enable);
field!(TOP_RIGHT, "top_right", Rule::Boolean, plexing.top_right);
field!(
    DISABLED_ZERO,
    "disabled_zero",
    Rule::Boolean,
    plexing.disabled_zero
);
field!(
    THREE_STATE,
    "three_state",
    Rule::Boolean,
    plexing.three_state
);
field!(BIT_INPUTS, "bit_inputs", WIDTH, arithmetic.bit_inputs);
field!(
    NO_INPUT_ZERO,
    "no_input_zero",
    Rule::Boolean,
    plexing.no_input_zero
);
field!(GROUP_BITS, "group_bits", WIDTH, plexing.group_bits);
field!(
    DISPLAY_MULTIBIT,
    "multibit",
    Rule::Boolean,
    plexing.multibit
);
field!(
    CONTROL_LEFT,
    "control_left",
    Rule::Boolean,
    bus.control_left
);
field!(
    NEGATE_CONTROL,
    "negate_control",
    Rule::Boolean,
    bus.negate_control
);
field!(
    GATE_BOTTOM_RIGHT,
    "gate_bottom_right",
    Rule::Boolean,
    transistor.gate_bottom_right
);
enum_field!(SEARCH, "search", arithmetic.search, [BitSearch::LowestOne => "lowest_one",
    BitSearch::HighestOne => "highest_one", BitSearch::LowestZero => "lowest_zero",
    BitSearch::HighestZero => "highest_zero"]);
enum_field!(CONTROLLED_SIZE, "size", bus.size, [GateSize::Narrow => "narrow",
    GateSize::Medium => "medium", GateSize::Wide => "wide"]);
enum_field!(TRANSISTOR_TYPE, "transistor_type", transistor.transistor_type,
    [TransistorType::P => "p", TransistorType::N => "n"]);
field!(SWITCH_COUNT, "switch_count", WIDTH, io.switch_count);
field!(ON, "on_color", Rule::Rgba { opaque: false }, io.on_color);
field!(OFF, "off_color", Rule::Rgba { opaque: false }, io.off_color);
field!(
    BACKGROUND,
    "background",
    Rule::Rgba { opaque: false },
    io.background
);
field!(ACTIVE_HIGH, "active_high", Rule::Boolean, io.active_high);
field!(MULTIBIT, "multibit", Rule::Boolean, io.rgb_multibit);
field!(ROWS, "matrix_rows", WIDTH, io.matrix_rows);
field!(COLUMNS, "matrix_columns", WIDTH, io.matrix_columns);
field!(
    CIRCULAR,
    "matrix_circular",
    Rule::Boolean,
    io.matrix_circular
);
field!(
    PERSISTENCE,
    "matrix_persistence",
    Rule::Integer(0, i32::MAX as i64),
    io.matrix_persistence
);

enum_field!(PULL, "pull", bus.pull, [Pull::Zero => "0", Pull::One => "1", Pull::Error => "X"]);
enum_field!(EXTENSION, "type", extension, [Extension::Zero => "zero", Extension::One => "one",
    Extension::Sign => "sign", Extension::Input => "input"]);
enum_field!(SHIFT, "shift", arithmetic.shift, [Shift::LogicalLeft => "logical_left",
    Shift::LogicalRight => "logical_right", Shift::ArithmeticRight => "arithmetic_right",
    Shift::RotateLeft => "rotate_left", Shift::RotateRight => "rotate_right"]);
enum_field!(MATRIX_INPUT, "matrix_input", io.matrix_input, [MatrixInput::Columns => "column",
    MatrixInput::Rows => "row", MatrixInput::Select => "select"]);
enum_field!(HALIGN, "halign", text_horizontal, [HorizontalAlign::Left => "left",
    HorizontalAlign::Center => "center", HorizontalAlign::Right => "right"]);
enum_field!(VALIGN, "valign", text_vertical, [VerticalAlign::Top => "top",
    VerticalAlign::Center => "center", VerticalAlign::Baseline => "base", VerticalAlign::Bottom => "bottom"]);

const LABEL_FACING: Field = Field {
    name: "label_facing",
    rule: super::properties::DIRECTION,
    read: |c| {
        if c.label_center {
            "center".into()
        } else {
            json!(c.label_facing)
        }
    },
    write: |c, value| {
        c.label_center = c.kind == Kind::Button && value == "center";
        c.label_facing = if c.label_center {
            Facing::North
        } else {
            super::edit::facing("label_facing", value)?
        };
        Ok(())
    },
};

field!(
    NEGATE_CONTROLS,
    "negate_controls",
    Rule::Boolean,
    sequential.negate_controls
);
field!(
    NEW_LAYOUT,
    "new_layout",
    Rule::Boolean,
    sequential.new_layout
);
field!(
    SELECT_HIGH,
    "select_high",
    Rule::Boolean,
    sequential.select_high
);
field!(COUNTER_MAX, "counter_max", U32, sequential.counter_max);
field!(
    COUNTER_OLD,
    "counter_old",
    Rule::Boolean,
    sequential.counter_old
);
field!(
    RANDOM_SEED,
    "random_seed",
    Rule::Integer(i32::MIN as i64, i32::MAX as i64),
    sequential.random_seed
);

enum_field!(TRIGGER, "trigger", sequential.trigger, [Trigger::Rising => "rising",
    Trigger::Falling => "falling", Trigger::High => "high", Trigger::Low => "low"]);
enum_field!(LATCH_TRIGGER, "trigger", latch_enable, [LatchEnable::High => "high",
    LatchEnable::Low => "low", LatchEnable::None => "latch"]);
enum_field!(CONTROLS, "controls", sequential.controls, [ControlPosition::AboveBelow => "above_below",
    ControlPosition::BelowAbove => "below_above", ControlPosition::Legacy => "legacy"]);
enum_field!(OVERFLOW, "counter_overflow", sequential.counter_overflow,
    [CounterOverflow::Wrap => "wrap", CounterOverflow::Stay => "stay",
     CounterOverflow::Continue => "continue", CounterOverflow::Load => "load"]);

// Use the same typed readers and writers with the narrower codec vocabulary for each kind.
const EDGE_CODES: [(Trigger, &str); 2] =
    [(Trigger::Rising, "rising"), (Trigger::Falling, "falling")];
const TERMINAL_TRIGGER: Field = Field {
    name: "trigger",
    rule: EDGE_TRIGGER.rule,
    read: |c| {
        EDGE_CODES
            .iter()
            .find(|(edge, _)| *edge == c.terminal.trigger)
            .expect("validated terminal trigger")
            .1
            .into()
    },
    write: |c, v| {
        c.terminal.trigger = choice("trigger", v, EDGE_CODES)?;
        Ok(())
    },
};
const EDGE_TRIGGER: Field = Field {
    rule: Rule::Enum(|| EDGE_CODES.map(|(_, s)| s).to_vec()),
    ..TRIGGER
};
const LEVEL_TRIGGER: Field = Field {
    rule: Rule::Enum(|| vec!["high", "low"]),
    ..LATCH_TRIGGER
};
const INVERTER_SIZE: Field = Field {
    rule: Rule::Enum(|| vec!["narrow", "wide"]),
    ..CONTROLLED_SIZE
};
const BUTTON_LABEL_FACING: Field = Field {
    rule: Rule::Direction { center: true },
    ..LABEL_FACING
};
const FLIP_FLOP_FIELDS: &[Field] = &[EDGE_TRIGGER, CONTROLS, NEGATE_CONTROLS, NEW_LAYOUT];
const LATCH_FIELDS: &[Field] = &[LATCH_TRIGGER, CONTROLS, NEGATE_CONTROLS, NEW_LAYOUT];

// (Core kind, optional short name, component-specific fields). Core names are always accepted.
type Entry = (Kind, Option<&'static str>, &'static [Field]);
const CATALOG: &[Entry] = &[
    (Kind::Joystick, None, &[JOYSTICK_BITS]),
    (
        Kind::Keyboard,
        None,
        &[CHAR_BITS, TERMINAL_TRIGGER, BUFFER_LEN],
    ),
    (
        Kind::Tty,
        None,
        &[
            CHAR_BITS,
            TERMINAL_TRIGGER,
            TERM_ROWS,
            TERM_COLUMNS,
            ON,
            BACKGROUND,
        ],
    ),
    (Kind::Slider, None, &[BITS, SLIDER_REVERSE, SLIDER_VALUE]),
    (Kind::PlaRom, None, &[PLA_SELECT]),
    (Kind::Rom, None, &[BITS, ADDRESS_BITS, MEMORY_SELECT]),
    (
        Kind::Ram,
        None,
        &[BITS, ADDRESS_BITS, MEMORY_SELECT, INTERFACE, SIMPLE],
    ),
    (Kind::Constant, None, &[BITS, VALUE]),
    (Kind::Ground, None, &[BITS]),
    (Kind::Power, None, &[BITS]),
    (Kind::PullResistor, None, &[PULL]),
    (Kind::Button, None, &[ON, BUTTON_LABEL_FACING]),
    (Kind::Switch, None, &[BITS, ON, LABEL_FACING]),
    (
        Kind::DipSwitch,
        Some("DipSwitch"),
        &[SWITCH_COUNT, ON, LABEL_FACING],
    ),
    (Kind::Clock, None, &[HIGH, LOW, LABEL_FACING]),
    (Kind::Text, None, &[TEXT, HALIGN, VALIGN]),
    (Kind::BitSlice, Some("BitSlice"), &[SLICE_INPUT, BITS, LSB]),
    (Kind::ReductionGate, Some("ReductionGate"), &[BITS, REDUCE]),
    (
        Kind::ResetPulse,
        Some("ResetPulse"),
        &[TICKS, PULSE_HIGH, LABEL_FACING],
    ),
    (
        Kind::LedBar,
        Some("LedBar"),
        &[
            BAR_BITS,
            BAR_ORDER,
            ACTIVE_HIGH,
            ON,
            OFF,
            BACKGROUND,
            LABEL_FACING,
        ],
    ),
    (
        Kind::Breakpoint,
        None,
        &[BREAK_MODE, BITS, BREAK_HIGH, ENABLED, MESSAGE, LABEL_FACING],
    ),
    (Kind::Callout, None, &[DX, DY, ELBOW, ARROW]),
    (Kind::Frame, None, &[FRAME_WIDTH, FRAME_HEIGHT, FILL_ALPHA]),
    (Kind::BitExtender, None, &[IN_WIDTH, OUT_WIDTH, EXTENSION]),
    (Kind::Arithmetic(Arithmetic::Shifter), None, &[BITS, SHIFT]),
    (Kind::Arithmetic(Arithmetic::Adder), None, &[BITS]),
    (
        Kind::Arithmetic(Arithmetic::Comparator),
        None,
        &[BITS, SIGNED],
    ),
    (
        Kind::Plexer(Plexer::Multiplexer),
        None,
        &[BITS, SELECT_BITS, ENABLE, TOP_RIGHT, DISABLED_ZERO],
    ),
    (
        Kind::Plexer(Plexer::Demultiplexer),
        None,
        &[
            BITS,
            SELECT_BITS,
            ENABLE,
            TOP_RIGHT,
            DISABLED_ZERO,
            THREE_STATE,
        ],
    ),
    (
        Kind::Plexer(Plexer::Decoder),
        None,
        &[SELECT_BITS, ENABLE, TOP_RIGHT, DISABLED_ZERO, THREE_STATE],
    ),
    (Kind::Arithmetic(Arithmetic::Subtractor), None, &[BITS]),
    (Kind::Arithmetic(Arithmetic::Multiplier), None, &[BITS]),
    (Kind::Arithmetic(Arithmetic::Divider), None, &[BITS]),
    (Kind::Arithmetic(Arithmetic::Negator), None, &[BITS]),
    (
        Kind::Arithmetic(Arithmetic::BitAdder),
        Some("BitAdder"),
        &[BITS, BIT_INPUTS],
    ),
    (
        Kind::Arithmetic(Arithmetic::BitFinder),
        Some("BitFinder"),
        &[BITS, SEARCH],
    ),
    (
        Kind::Plexer(Plexer::PriorityEncoder),
        None,
        &[SELECT_BITS, DISABLED_ZERO, NO_INPUT_ZERO],
    ),
    (
        Kind::Plexer(Plexer::BitSelector),
        Some("BitSelector"),
        &[BITS, GROUP_BITS, TOP_RIGHT],
    ),
    (
        Kind::Plexer(Plexer::DisplayDecoder),
        Some("DisplayDecoder"),
        &[DISPLAY_MULTIBIT],
    ),
    (
        Kind::ControlledBuffer,
        None,
        &[BITS, CONTROL_LEFT, NEGATE_CONTROL],
    ),
    (
        Kind::ControlledInverter,
        None,
        &[BITS, CONTROL_LEFT, NEGATE_CONTROL, INVERTER_SIZE],
    ),
    (
        Kind::Transistor,
        None,
        &[BITS, GATE_BOTTOM_RIGHT, TRANSISTOR_TYPE],
    ),
    (Kind::TransmissionGate, None, &[BITS, GATE_BOTTOM_RIGHT]),
    (Kind::FlipFlop(FlipFlop::D), None, FLIP_FLOP_FIELDS),
    (Kind::FlipFlop(FlipFlop::T), None, FLIP_FLOP_FIELDS),
    (
        Kind::FlipFlop(FlipFlop::Jk),
        Some("JK Flip-Flop"),
        FLIP_FLOP_FIELDS,
    ),
    (
        Kind::FlipFlop(FlipFlop::Sr),
        Some("SR Flip-Flop"),
        FLIP_FLOP_FIELDS,
    ),
    (
        Kind::Latch(Latch::D),
        None,
        &[LEVEL_TRIGGER, CONTROLS, NEGATE_CONTROLS, NEW_LAYOUT],
    ),
    (Kind::Latch(Latch::Sr), Some("SR Latch"), LATCH_FIELDS),
    (Kind::Register, None, &[BITS, TRIGGER, SELECT_HIGH]),
    (
        Kind::Counter,
        None,
        &[BITS, EDGE_TRIGGER, COUNTER_MAX, OVERFLOW, COUNTER_OLD],
    ),
    (
        Kind::ShiftRegister,
        Some("ShiftRegister"),
        &[BITS, EDGE_TRIGGER],
    ),
    (
        Kind::Random,
        Some("Random"),
        &[BITS, EDGE_TRIGGER, RANDOM_SEED],
    ),
    (Kind::Led, None, &[ON, OFF, ACTIVE_HIGH, LABEL_FACING]),
    (
        Kind::SevenSegment,
        Some("SevenSegment"),
        &[ON, OFF, BACKGROUND, ACTIVE_HIGH],
    ),
    (
        Kind::HexDisplay,
        Some("HexDisplay"),
        &[DIGITS, SHOW_DP, ON, OFF, BACKGROUND],
    ),
    (Kind::RgbLed, Some("RGBLED"), &[MULTIBIT, LABEL_FACING]),
    (
        Kind::DotMatrix,
        Some("DotMatrix"),
        &[ON, OFF, ROWS, COLUMNS, MATRIX_INPUT, CIRCULAR, PERSISTENCE],
    ),
];

pub(super) fn names() -> impl Iterator<Item = (Kind, Option<&'static str>)> {
    CATALOG.iter().map(|(kind, alias, _)| (*kind, *alias))
}

pub(super) fn fields(kind: Kind) -> &'static [Field] {
    CATALOG.iter().find(|e| e.0 == kind).map_or(&[], |e| e.2)
}
