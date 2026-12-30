use super::super::Node;
use crate::{Bit, Value, arithmetic, bus, gates, memory, parity, pla, plexers};
use slew_core::{
    ArithmeticLogic, Component, ControlledLogic, Extension, GateLogic, Kind, MemoryContents,
    MemoryLogic, ParityLogic, PlexerLogic,
};

/// Snapshots reuse the engine's observed pure kernels, including their attributes.
/// Logic families keep only electrical configuration; ROM images share immutable
/// contents with the document until an edit. No stateful kernel enters
/// this plan; in particular the output-holding display decoder is not a plexer here.
pub(super) enum Operation {
    Gate(GateLogic, Box<[bool]>),
    Parity(ParityLogic, Box<[bool]>),
    Arithmetic(ArithmeticLogic),
    Plexer(PlexerLogic),
    Rom(MemoryLogic, MemoryContents),
    Pla(Box<slew_core::Pla>),
    Constant(Value),
    Interface(slew_core::PinPull),
    Controlled(ControlledLogic),
    Switch(u8, Option<slew_core::TransistorType>),
    Extend(u8, Extension),
    Slice(u8, u8),
    Reduction(slew_core::ReductionOp),
}

impl Operation {
    pub(super) fn new(c: &Component, node: &Node) -> Self {
        match c.kind {
            Kind::Gate(gate) => Self::Gate(
                c.gate_logic().expect("matched component kind"),
                node.inputs
                    .iter()
                    .map(|i| gate.unary() || i.connected)
                    .collect(),
            ),
            Kind::Parity(_) => Self::Parity(
                c.parity_logic().expect("matched component kind"),
                node.inputs.iter().map(|i| i.connected).collect(),
            ),
            Kind::Arithmetic(_) => {
                Self::Arithmetic(c.arithmetic_logic().expect("matched component kind"))
            }
            Kind::Plexer(kind) if kind != slew_core::Plexer::DisplayDecoder => {
                Self::Plexer(c.plexer_logic().expect("matched component kind"))
            }
            Kind::Rom => Self::Rom(
                c.memory_logic().expect("ROM configuration"),
                c.memory.contents.clone(),
            ),
            Kind::PlaRom => Self::Pla(Box::new(c.pla.clone())),
            Kind::Constant => Self::Constant(Value::known(c.bits, c.constant)),
            Kind::Power => Self::Constant(Value::filled(c.bits, Bit::One)),
            Kind::Ground => Self::Constant(Value::known(c.bits, 0)),
            Kind::Transistor | Kind::TransmissionGate => Self::Switch(
                c.bits,
                (c.kind == Kind::Transistor).then_some(c.transistor.transistor_type),
            ),
            Kind::ControlledBuffer | Kind::ControlledInverter => {
                Self::Controlled(c.controlled_logic().expect("matched component kind"))
            }
            Kind::BitSlice => Self::Slice(c.bit_slice.lsb, c.bits),
            Kind::ReductionGate => Self::Reduction(c.reduction.op),
            Kind::BitExtender => Self::Extend(c.bits.clamp(1, 32), c.extension),
            _ => unreachable!("analysis admits only supported pure operations"),
        }
    }

    pub(super) fn evaluate(
        &self,
        ports: &[Value],
        optional: &mut Vec<Option<Value>>,
        mut emit: impl FnMut(usize, Value),
    ) {
        if let Self::Gate(_, present) | Self::Parity(_, present) = self {
            optional.clear();
            optional.extend(
                present
                    .iter()
                    .zip(&ports[1..])
                    .map(|(&p, &v)| p.then_some(v)),
            );
        }
        let output = match self {
            Self::Gate(config, _) => gates::evaluate(config, optional),
            Self::Parity(config, _) => parity::evaluate(config, optional),
            Self::Arithmetic(config) => {
                for (index, value) in arithmetic::evaluate(config, ports) {
                    emit(index, value);
                }
                return;
            }
            Self::Plexer(config) => {
                for (index, value) in plexers::evaluate(config, ports) {
                    emit(index, value);
                }
                return;
            }
            Self::Rom(config, contents) => memory::rom(config, contents, ports),
            Self::Pla(p) => pla::evaluate(p, ports[1], ports[2].bit(0)),
            Self::Constant(value) => *value,
            Self::Interface(pull) => crate::pins::apply_pull(*pull, ports[0]),
            Self::Switch(bits, kind) => crate::transistors::evaluate_switch(
                *bits,
                *kind,
                ports[1],
                ports[2].bit(0),
                ports.get(3).map_or(Bit::Unknown, |p| p.bit(0)),
            ),
            Self::Controlled(c) => bus::evaluate(c, ports[1], ports[2].bit(0)),
            Self::Slice(lsb, width) => {
                return emit(1, super::Packed::from(ports[0]).slice(*lsb, *width).into());
            }
            Self::Reduction(op) => {
                return emit(1, super::Packed::from(ports[0]).reduce(*op).into());
            }
            Self::Extend(width, extension) => {
                let input = ports[1];
                let extra = match extension {
                    Extension::Zero => Bit::Zero,
                    Extension::One => Bit::One,
                    Extension::Sign => input.bit(input.width() - 1),
                    Extension::Input => ports[2].bit(0),
                };
                Value::from_bits((0..*width).map(|i| {
                    if i < input.width() {
                        input.bit(i)
                    } else {
                        extra
                    }
                }))
            }
        };
        emit(0, output);
    }
}
