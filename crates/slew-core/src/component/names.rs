//! Stable, locale-independent terminal names in electrical port order.
use crate::{
    Arithmetic, Component, FlipFlop, Kind, LatchRole, MatrixInput, MemoryRole, Plexer, PlexerRole,
};

impl Component {
    /// The name at the corresponding index of `ports()`, or None outside that range.
    pub fn port_name(&self, index: usize) -> Option<String> {
        let names: &[&str] = match self.kind {
            Kind::Plugin => return Some(self.plugin.as_ref()?.tool.ports.get(index)?.id.clone()),
            Kind::Subcircuit(_) => {
                let ports = &self.interface.ports;
                let p = ports.get(index)?;
                let label = p.label.trim();
                if !label.is_empty()
                    && !ports
                        .iter()
                        .any(|q| q.pin != p.pin && q.label.trim() == label)
                {
                    return Some(label.into());
                }
                // A user may have named another pin "pin_42". Preserve that label.
                let mut fallback = format!("pin_{}", p.pin);
                while ports.iter().any(|q| q.label.trim() == fallback) {
                    fallback.push('_');
                }
                return Some(fallback);
            }
            Kind::Gate(_) | Kind::Parity(_) => {
                return numbered(index, self.input_count(), "out", "in");
            }
            Kind::Splitter => {
                return numbered(
                    index,
                    self.splitter.fanout.clamp(1, 32),
                    "combined",
                    "split",
                );
            }
            Kind::Text | Kind::Frame | Kind::Callout => &[],
            Kind::BitSlice | Kind::ReductionGate => &["in", "out"],
            Kind::ResetPulse => &["out"],
            Kind::LedBar => &["in"],
            Kind::Breakpoint => match self.breakpoint.mode {
                crate::BreakpointMode::Trigger => &["trigger"],
                crate::BreakpointMode::AssertEqual => &["actual", "expected", "enable"],
            },
            Kind::Pin | Kind::Tunnel | Kind::PullResistor => &["io"],
            Kind::Constant
            | Kind::Power
            | Kind::Ground
            | Kind::Button
            | Kind::Slider
            | Kind::Clock => &["out"],
            Kind::Probe | Kind::Led => &["in"],
            Kind::Switch => &["out", "in"],
            Kind::BitExtender if self.extension == crate::Extension::Input => &["out", "in", "ext"],
            Kind::BitExtender => &["out", "in"],
            Kind::ControlledBuffer | Kind::ControlledInverter => &["out", "in", "en"],
            Kind::Transistor => &["out", "in", "gate"],
            Kind::TransmissionGate => &["out", "in", "p", "n"],
            Kind::PlaRom => &["out", "in", "sel"],
            Kind::Arithmetic(kind) => match kind {
                Arithmetic::Adder => &["out", "a", "b", "cin", "cout"],
                Arithmetic::Subtractor => &["out", "a", "b", "bin", "bout"],
                Arithmetic::Multiplier => &["out", "a", "b", "cin", "high"],
                Arithmetic::Divider => &["out", "a", "b", "upper", "rem"],
                Arithmetic::Comparator => &["eq", "a", "b", "gt", "lt"],
                Arithmetic::Shifter => &["out", "a", "shift"],
                Arithmetic::Negator => &["out", "a"],
                Arithmetic::BitFinder => &["out", "in", "found"],
                Arithmetic::BitAdder => {
                    return numbered(index, self.bit_adder_inputs(), "out", "in");
                }
            },
            Kind::Plexer(kind) => {
                use PlexerRole::*;
                return Some(
                    match self.plexer_logic()?.port(index)?.role {
                        Output(0)
                            if matches!(
                                kind,
                                Plexer::BitSelector | Plexer::Multiplexer | Plexer::PriorityEncoder
                            ) =>
                        {
                            "out"
                        }
                        Input(0) if matches!(kind, Plexer::BitSelector | Plexer::Demultiplexer) => {
                            "data"
                        }
                        Input(0) if kind == Plexer::DisplayDecoder && self.plexing.multibit => {
                            "data"
                        }
                        Input(n) => return Some(format!("in{n}")),
                        Output(n) => return Some(format!("out{n}")),
                        Select if kind == Plexer::BitSelector => "group",
                        Select => "sel",
                        Enable => "en",
                        Group => "valid",
                        EnableOut => "en_out",
                        LampTest => "lamp_test",
                        Blanking => "blank",
                        ZeroBlanking => "zero_blank",
                    }
                    .into(),
                );
            }
            Kind::Register => &["q", "d", "clk", "en", "sel", "pre", "clr"],
            Kind::Counter if self.sequential.counter_old => {
                &["q", "d", "clk", "load", "count", "carry", "pre", "clr"]
            }
            Kind::Counter => &[
                "q", "d", "clk", "load", "up_down", "carry", "pre", "clr", "en",
            ],
            Kind::ShiftRegister => &["parallel_out", "parallel_in", "clk", "mode", "clr"],
            Kind::Random => &["q", "en", "clk", "clr"],
            Kind::FlipFlop(kind) => match kind {
                FlipFlop::D => &["q", "q_n", "clk", "d", "pre", "clr"],
                FlipFlop::T => &["q", "q_n", "clk", "t", "pre", "clr"],
                FlipFlop::Jk => &["q", "q_n", "clk", "j", "k", "pre", "clr"],
                FlipFlop::Sr => &["q", "q_n", "clk", "s", "r", "pre", "clr"],
            },
            Kind::Latch(_) => {
                use LatchRole::*;
                return Some(
                    match self.latch_terminals().get(index)?.0 {
                        Q => "q",
                        NotQ => "q_n",
                        Enable => "en",
                        D => "d",
                        S => "s",
                        R => "r",
                        Preset => "pre",
                        Clear => "clr",
                    }
                    .into(),
                );
            }
            Kind::Rom | Kind::Ram => {
                use MemoryRole::*;
                return Some(
                    match self.memory_logic()?.port(index)?.role {
                        Data => "data",
                        Address => "addr",
                        Input => "in",
                        Select => "sel",
                        Clock => "clk",
                        Load => "ld",
                        Store => "str",
                        Clear => "clr",
                    }
                    .into(),
                );
            }
            Kind::Joystick => &["x", "y"],
            Kind::Keyboard => &["data", "available", "clk", "read", "clr"],
            Kind::Tty => &["data", "clk", "write", "clr"],
            Kind::SevenSegment => &["g", "f", "a", "b", "e", "d", "c", "dp"],
            Kind::HexDisplay if !self.io.hex_show_dp => &["value"],
            Kind::HexDisplay if self.io.hex_digits > 1 => &["value", "dp"],
            Kind::HexDisplay => &["in", "dp"],
            Kind::RgbLed => &["red", "green", "blue"],
            Kind::DipSwitch => return indexed(index, self.io.switch_count, "bit"),
            Kind::DotMatrix => match self.io.matrix_input {
                MatrixInput::Columns => return indexed(index, self.io.matrix_columns, "col"),
                MatrixInput::Rows => return indexed(index, self.io.matrix_rows, "row"),
                MatrixInput::Select => &["data", "sel"],
            },
        };
        names.get(index).map(|name| (*name).into())
    }
}

fn numbered(index: usize, count: u8, first: &str, prefix: &str) -> Option<String> {
    if index == 0 {
        Some(first.into())
    } else {
        (index <= usize::from(count)).then(|| format!("{prefix}{}", index - 1))
    }
}

fn indexed(index: usize, count: u8, prefix: &str) -> Option<String> {
    (index < usize::from(count.clamp(1, 32))).then(|| format!("{prefix}{index}"))
}
