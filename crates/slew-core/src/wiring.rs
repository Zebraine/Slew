//! Wiring attributes and terminal geometry, independent of simulation.
use crate::{Component, Kind, Point};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub enum Radix {
    #[default]
    Binary,
    Octal,
    Signed,
    Unsigned,
    Hex,
}
impl Radix {
    pub const ALL: [Self; 5] = [
        Self::Binary,
        Self::Octal,
        Self::Signed,
        Self::Unsigned,
        Self::Hex,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Self::Binary => "Binary",
            Self::Octal => "Octal",
            Self::Signed => "Signed decimal",
            Self::Unsigned => "Unsigned decimal",
            Self::Hex => "Hexadecimal",
        }
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub enum Extension {
    #[default]
    Zero,
    One,
    Sign,
    Input,
}
impl Extension {
    pub const ALL: [Self; 4] = [Self::Zero, Self::One, Self::Sign, Self::Input];
    pub fn name(self) -> &'static str {
        match self {
            Self::Zero => "Zero",
            Self::One => "One",
            Self::Sign => "Sign",
            Self::Input => "Input",
        }
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub enum SplitAppearance {
    #[default]
    Left,
    Right,
    Center,
    Legacy,
}
impl SplitAppearance {
    pub const ALL: [Self; 4] = [Self::Left, Self::Right, Self::Center, Self::Legacy];
    pub fn name(self) -> &'static str {
        match self {
            Self::Left => "Left-handed",
            Self::Right => "Right-handed",
            Self::Center => "Centered",
            Self::Legacy => "Legacy",
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub struct Splitter {
    pub fanout: u8,
    pub appearance: SplitAppearance,
    pub descending: bool,
    /// Combined bus bit -> branch index; None disconnects that bit.
    pub mapping: [Option<u8>; 32],
}
impl Default for Splitter {
    fn default() -> Self {
        let mut s = Self {
            fanout: 4,
            appearance: SplitAppearance::Left,
            descending: false,
            mapping: [None; 32],
        };
        s.distribute(4, false);
        s
    }
}
impl Splitter {
    pub fn distribute(&mut self, bits: u8, descending: bool) {
        let bits = bits.clamp(1, 32);
        self.fanout = self.fanout.clamp(1, 32);
        self.mapping.fill(None);
        self.descending = descending;
        let mut bit: u8 = 0;
        for branch in 0..self.fanout {
            let count = bits / self.fanout + u8::from(branch < bits % self.fanout);
            for _ in 0..count {
                self.mapping[usize::from(bit)] = Some(branch);
                bit += 1;
            }
        }
        if descending {
            self.mapping[..usize::from(bits)].reverse();
        }
    }
    pub fn branch_bits(&self, bits: u8, branch: u8) -> Vec<u8> {
        (0..bits.clamp(1, 32))
            .filter(|i| self.mapping[usize::from(*i)] == Some(branch))
            .collect()
    }
    pub fn ports(&self) -> Vec<Point> {
        let n = i32::from(self.fanout.clamp(1, 32));
        std::iter::once(Point::ZERO)
            .chain((0..n).map(|i| {
                Point::new(
                    20,
                    10 * match self.appearance {
                        SplitAppearance::Left => i - n,
                        SplitAppearance::Right => i + 1,
                        SplitAppearance::Center | SplitAppearance::Legacy => i - n / 2,
                    },
                )
            }))
            .collect()
    }
}
impl Component {
    /// None denotes a probe or pull resistor whose width is inferred; Some(0) is an empty splitter branch.
    pub fn port_width(&self, index: usize) -> Option<u8> {
        if self.kind == Kind::Plugin {
            return self.plugin.as_ref()?.tool.ports.get(index).map(|p| p.width);
        }
        if matches!(self.kind, Kind::Subcircuit(_)) {
            return self.interface.ports.get(index).map(|p| p.bits);
        }
        match self.kind {
            Kind::Parity(_) => {
                (index <= usize::from(self.input_count())).then_some(self.bits.clamp(1, 32))
            }
            Kind::Keyboard | Kind::Tty => {
                (index < self.io_ports().len()).then_some(if index == 0 { self.bits } else { 1 })
            }
            Kind::Joystick => (index < 2).then_some(self.bits.clamp(2, 5)),
            Kind::Button | Kind::DipSwitch | Kind::Led | Kind::SevenSegment => Some(1),
            Kind::HexDisplay => {
                let digits = self.io.hex_digits.clamp(1, 8);
                match index {
                    0 => Some(4 * digits),
                    1 if self.io.hex_show_dp => Some(digits),
                    _ => None,
                }
            }
            Kind::BitSlice => [self.input_bits, self.bits]
                .get(index)
                .map(|&v| v.clamp(1, 32)),
            Kind::ReductionGate => [self.bits.clamp(1, 32), 1].get(index).copied(),
            Kind::ResetPulse => (index == 0).then_some(1),
            Kind::LedBar => (index == 0).then_some(self.bits.clamp(2, 32)),
            Kind::Breakpoint if self.breakpoint.mode == crate::BreakpointMode::AssertEqual => {
                (index < 3).then_some(if index == 2 {
                    1
                } else {
                    self.bits.clamp(1, 32)
                })
            }
            Kind::Breakpoint => (index == 0).then_some(1),
            Kind::Callout => None,
            Kind::RgbLed => (index < 3).then_some(if self.io.rgb_multibit { 8 } else { 1 }),
            Kind::DotMatrix => {
                (index < self.io_ports().len()).then_some(match self.io.matrix_input {
                    crate::MatrixInput::Columns => self.io.matrix_rows.clamp(1, 32),
                    crate::MatrixInput::Rows => self.io.matrix_columns.clamp(1, 32),
                    crate::MatrixInput::Select => {
                        if index == 0 {
                            self.io.matrix_columns.clamp(1, 32)
                        } else {
                            self.io.matrix_rows.clamp(1, 32)
                        }
                    }
                })
            }
            Kind::Plexer(_) => self
                .plexer_logic()
                .and_then(|logic| logic.port(index))
                .map(|p| p.bits),
            Kind::Arithmetic(kind) => Some(if index == 0 {
                self.arithmetic_output_bits()
            } else if kind == crate::Arithmetic::BitAdder {
                self.bits.clamp(1, 32)
            } else if (kind == crate::Arithmetic::BitFinder && index == 2)
                || (index >= 3
                    && !matches!(
                        kind,
                        crate::Arithmetic::Multiplier | crate::Arithmetic::Divider
                    ))
            {
                1
            } else if index == 2 && kind == crate::Arithmetic::Shifter {
                self.shift_amount_bits()
            } else {
                self.bits.clamp(1, 32)
            }),
            Kind::Latch(_) => (index < self.latch_terminals().len()).then_some(1),
            Kind::Clock | Kind::FlipFlop(_) => Some(1),
            Kind::PlaRom => match index {
                0 => Some(self.pla.dimensions().2),
                1 => Some(self.pla.dimensions().0),
                2 => Some(1),
                _ => None,
            },
            Kind::Rom | Kind::Ram => self.memory_logic()?.port(index).map(|p| p.bits),
            Kind::Random => (index < 4).then_some(if index == 0 {
                self.bits.clamp(1, 32)
            } else {
                1
            }),
            Kind::ShiftRegister if index == 3 => Some(2),
            Kind::Register | Kind::Counter | Kind::ShiftRegister if index >= 2 => Some(1),
            Kind::Transistor | Kind::TransmissionGate => (index < self.transistor_ports().len())
                .then_some(if index < 2 { self.bits.clamp(1, 32) } else { 1 }),
            Kind::Probe | Kind::PullResistor => None,
            Kind::ControlledBuffer | Kind::ControlledInverter => {
                (index < 3).then_some(if index == 2 {
                    1
                } else {
                    self.bits.clamp(1, 32)
                })
            }
            Kind::Splitter if index > 0 => Some(
                self.splitter
                    .branch_bits(self.bits, (index - 1) as u8)
                    .len() as u8,
            ),
            Kind::BitExtender if index == 1 => Some(self.input_bits.clamp(1, 32)),
            Kind::BitExtender if index == 2 => Some(1),
            _ => Some(self.bits.clamp(1, 32)),
        }
    }
    pub fn drives_output(&self) -> bool {
        matches!(
            self.kind,
            Kind::Gate(_)
                | Kind::Parity(_)
                | Kind::ControlledBuffer
                | Kind::ControlledInverter
                | Kind::Transistor
                | Kind::TransmissionGate
                | Kind::Button
                | Kind::Switch
                | Kind::DipSwitch
                | Kind::Slider
                | Kind::Joystick
                | Kind::Constant
                | Kind::Power
                | Kind::Ground
                | Kind::BitExtender
                | Kind::BitSlice
                | Kind::ReductionGate
                | Kind::ResetPulse
                | Kind::Clock
                | Kind::FlipFlop(_)
                | Kind::Latch(_)
                | Kind::Register
                | Kind::Counter
                | Kind::ShiftRegister
                | Kind::Random
                | Kind::Rom
                | Kind::PlaRom
                | Kind::Ram
        ) || (self.kind == Kind::Pin && !self.output)
    }
}

#[cfg(test)]
mod tests;
