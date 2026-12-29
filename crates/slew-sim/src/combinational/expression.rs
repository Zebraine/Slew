//! Dense, immutable expression plans. No event queue, clock or mutable circuit state.
#[path = "bitslice.rs"]
pub(super) mod bitslice;
mod incremental;
mod inline;
pub(crate) use inline::InlineFrame;
mod kernels;
mod operation;
use crate::packed::Packed;
pub use incremental::{EvaluationStats, Evaluator};
#[cfg(test)]
mod tests;

use super::{Analysis, Input, Port};
use crate::{Bit, Simulator, Value};
use operation::Operation;
use slew_core::Circuit;
use std::{collections::BTreeMap, fmt, sync::Arc};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CompileStats {
    pub regions: usize,
    pub nodes: usize,
    pub instructions: usize,
    pub folded_nodes: usize,
    pub boundary_ports: usize,
    pub output_ports: usize,
    pub value_slots: usize,
}

/// A snapshot of a circuit's pure acyclic regions, shared cheaply between instances.
/// Recompile after electrical edits (including attributes and ROM contents). This
/// plan only evaluates expressions. The scheduler owns state sampling.
#[derive(Clone)]
pub struct CompiledCircuit(Arc<Program>);

struct Program {
    analysis: Analysis,
    inputs: Vec<(Port, usize)>,
    outputs: BTreeMap<Port, usize>,
    initial: Vec<Packed>,
    instructions: Vec<Instruction>,
    consumers: Vec<Box<[incremental::Consumer]>>,
    output_ports: Vec<Option<Port>>,
    /// Real slots for hidden drives, including aliases of direct input reads.
    hidden: Vec<usize>,
    stats: CompileStats,
    max_ports: usize,
}

impl CompiledCircuit {
    pub(crate) fn buffer_bytes(&self) -> usize {
        let p = &self.0;
        size_of::<Program>()
            + size_of_val(p.inputs.as_slice())
            + p.outputs.len() * 2 * size_of::<(Port, usize)>()
            + size_of_val(p.initial.as_slice())
            + size_of_val(p.output_ports.as_slice())
            + size_of_val(p.hidden.as_slice())
            + size_of_val(p.consumers.as_slice())
            + p.consumers.iter().map(|c| size_of_val(&**c)).sum::<usize>()
            + p.instructions
                .iter()
                .map(|i| {
                    size_of::<Instruction>()
                        + i.widths.len()
                        + size_of_val(&*i.outputs)
                        + size_of_val(i.inputs.as_slice())
                        + i.inputs
                            .iter()
                            .map(|(_, r)| match r {
                                Read::Gather(bits) => size_of_val(&**bits),
                                _ => 0,
                            })
                            .sum::<usize>()
                })
                .sum::<usize>()
    }
}

struct Instruction {
    operation: Operation,
    widths: Box<[u8]>,
    inputs: Vec<(usize, Read)>,
    outputs: Box<[Option<usize>]>,
}

enum Read {
    Constant(Packed),
    Slice(usize, u8, u8),
    ResolvedSlice(usize, u8, u8, Bit),
    Direct(usize),
    Gather(Box<[BitRead]>),
}

enum BitRead {
    Constant(Bit),
    Slot(usize, u8),
    /// Resolution is one level deep: its sources are raw constant/slot drive bits.
    Resolved(Box<[BitRead]>, Bit),
}

impl BitRead {
    fn source(&self, values: &[Packed]) -> Bit {
        match self {
            Self::Constant(bit) => *bit,
            Self::Slot(slot, bit) => values[*slot].bit(*bit),
            Self::Resolved(..) => unreachable!("resolution reads only raw drives"),
        }
    }

    fn get(&self, values: &[Packed]) -> Bit {
        let Self::Resolved(sources, pull) = self else {
            return self.source(values);
        };
        let driven = sources
            .iter()
            .map(|s| s.source(values))
            .fold(Bit::Unknown, crate::network::merge);
        if driven == Bit::Unknown {
            *pull
        } else {
            driven
        }
    }

    fn dependencies(&self, reads: &mut BTreeMap<usize, u32>) {
        match self {
            Self::Constant(_) => {}
            Self::Slot(slot, bit) => *reads.entry(*slot).or_default() |= 1 << bit,
            Self::Resolved(sources, _) => {
                for source in sources {
                    source.dependencies(reads);
                }
            }
        }
    }
}

impl Read {
    fn compile(
        input: &Input,
        slots: &BTreeMap<Port, usize>,
        known: &[bool],
        values: &[Packed],
    ) -> Self {
        // Match raw drives before allocating a source list per bit. Known
        // slots still go through constant folding, even with a pull.
        if let Some(first) = input.bits.first()
            && let [source] = first.sources.as_slice()
            && let slot = slots[&source.port]
            && !known[slot]
            && usize::from(source.bit) + input.bits.len() <= usize::from(values[slot].width)
            && input.bits.iter().enumerate().all(|(offset, bit)| {
                bit.pull == first.pull
                    && matches!(bit.sources.as_slice(), [s]
                        if s.bit == source.bit + offset as u8 && slots[&s.port] == slot)
            })
        {
            let width = input.bits.len() as u8;
            return if first.pull != Bit::Unknown {
                Self::ResolvedSlice(slot, source.bit, width, first.pull)
            } else if width == values[slot].width {
                Self::Direct(slot)
            } else {
                Self::Slice(slot, source.bit, width)
            };
        }
        let bits: Box<[_]> = input
            .bits
            .iter()
            .map(|bit| {
                let sources: Box<[_]> = bit
                    .sources
                    .iter()
                    .map(|source| {
                        let slot = slots[&source.port];
                        if known[slot] {
                            BitRead::Constant(values[slot].bit(source.bit))
                        } else {
                            BitRead::Slot(slot, source.bit)
                        }
                    })
                    .collect();
                if sources.len() == 1 && bit.pull == Bit::Unknown {
                    sources.into_vec().pop().unwrap()
                } else {
                    let constant = sources.iter().all(|s| matches!(s, BitRead::Constant(_)));
                    let read = BitRead::Resolved(sources, bit.pull);
                    if constant {
                        BitRead::Constant(read.get(values))
                    } else {
                        read
                    }
                }
            })
            .collect();
        if bits.iter().all(|b| matches!(b, BitRead::Constant(_))) {
            Self::Constant(Packed::gather(bits.iter().map(|b| b.get(values))))
        } else {
            Self::Gather(bits)
        }
    }

    fn get(&self, values: &[Packed]) -> Packed {
        match self {
            Self::Constant(value) => *value,
            Self::Direct(slot) => values[*slot],
            Self::Slice(slot, start, width) => values[*slot].slice(*start, *width),
            Self::ResolvedSlice(slot, start, width, pull) => {
                let mut value = values[*slot].slice(*start, *width);
                // Only released bits see the pull. Strong errors survive it.
                match pull {
                    Bit::One => value.val |= value.unk,
                    Bit::Error => value.err |= value.unk,
                    Bit::Zero => {}
                    Bit::Unknown => return value,
                }
                value.unk = 0;
                value
            }
            Self::Gather(bits) => Packed::gather(bits.iter().map(|b| b.get(values))),
        }
    }
}

struct Scratch {
    ports: Vec<Packed>,
    optional: Vec<Option<Value>>,
}

impl Scratch {
    fn new(capacity: usize) -> Self {
        Self {
            ports: Vec::with_capacity(capacity),
            optional: Vec::with_capacity(capacity),
        }
    }
}

impl Instruction {
    fn execute(
        &self,
        values: &mut [Packed],
        scratch: &mut Scratch,
        mut changed: impl FnMut(usize, Packed, Packed),
    ) {
        let mut emit = |values: &mut [Packed], index: usize, value| {
            let slot = self.outputs[index].expect("compiled output slot");
            if values[slot] != value {
                changed(slot, values[slot], value);
                values[slot] = value;
            }
        };
        if let Some(value) = self.direct(values) {
            return emit(values, 0, value);
        }
        scratch.ports.clear();
        scratch
            .ports
            .extend(self.widths.iter().map(|&w| Packed::filled(w, Bit::Unknown)));
        for (index, read) in &self.inputs {
            scratch.ports[*index] = read.get(values);
        }
        self.operation
            .execute(&scratch.ports, &mut scratch.optional, |index, value| {
                emit(values, index, value)
            });
    }
}

impl Simulator {
    /// Compile this instance's document, reusing its topology. Does not advance it.
    pub fn compile_combinational(&self) -> CompiledCircuit {
        CompiledCircuit::compile(&self.circuit, self.combinational_analysis())
    }
}

impl CompiledCircuit {
    pub fn new(circuit: &Circuit) -> Self {
        Self::compile(circuit, Analysis::new(circuit))
    }

    fn compile(circuit: &Circuit, analysis: Analysis) -> Self {
        let components: BTreeMap<_, _> = circuit.components.iter().map(|c| (c.id, c)).collect();
        let mut slots = BTreeMap::new();
        let mut initial = vec![];
        let mut slot_for = |port: Port| {
            *slots.entry(port).or_insert_with(|| {
                let slot = initial.len();
                let width = components[&port.0].port_width(port.1).expect("drive width");
                initial.push(Packed::filled(width, Bit::Unknown));
                slot
            })
        };
        let inputs: BTreeMap<_, _> = analysis
            .regions
            .iter()
            .flat_map(|r| &r.inputs)
            .map(|s| (s.port, slot_for(s.port)))
            .collect();
        let outputs: BTreeMap<_, _> = analysis
            .regions
            .iter()
            .flat_map(|r| &r.nodes)
            .flat_map(|n| &n.outputs)
            .map(|&p| (p, slot_for(p)))
            .collect();
        let mut compiler = Compiler::new(initial);
        for node in analysis.regions.iter().flat_map(|r| &r.nodes) {
            compiler.node(components[&node.component], node, &slots);
        }
        compiler.finish(analysis, inputs, outputs, vec![])
    }
}

struct Compiler {
    initial: Vec<Packed>,
    known: Vec<bool>,
    scratch: Scratch,
    instructions: Vec<Instruction>,
    stats: CompileStats,
}

impl Compiler {
    fn new(initial: Vec<Packed>) -> Self {
        Self {
            known: vec![false; initial.len()],
            initial,
            scratch: Scratch::new(0),
            instructions: vec![],
            stats: CompileStats::default(),
        }
    }

    fn node(
        &mut self,
        component: &slew_core::Component,
        node: &super::Node,
        slots: &BTreeMap<Port, usize>,
    ) {
        let instruction = Instruction {
            operation: Operation::new(component, node),
            widths: (0..component.ports().len())
                .map(|i| component.port_width(i).expect("pure operation port width"))
                .collect(),
            inputs: node
                .inputs
                .iter()
                .map(|input| {
                    (
                        input.port.1,
                        Read::compile(input, slots, &self.known, &self.initial),
                    )
                })
                .collect(),
            outputs: (0..component.ports().len())
                .map(|i| {
                    node.outputs
                        .contains(&(node.component, i))
                        .then(|| slots[&(node.component, i)])
                })
                .collect(),
        };

        self.stats.nodes += 1;
        if self.emit(instruction) {
            self.stats.folded_nodes += 1;
        }
    }

    fn emit(&mut self, instruction: Instruction) -> bool {
        if instruction
            .inputs
            .iter()
            .all(|(_, r)| matches!(r, Read::Constant(_)))
        {
            // Use exactly the same four-state kernel; no Boolean identities.
            instruction.execute(&mut self.initial, &mut self.scratch, |_, _, _| {});
            for slot in instruction.outputs.iter().flatten() {
                self.known[*slot] = true;
            }
            true
        } else {
            self.instructions.push(instruction);
            false
        }
    }

    fn finish(
        self,
        analysis: Analysis,
        inputs: BTreeMap<Port, usize>,
        outputs: BTreeMap<Port, usize>,
        hidden: Vec<usize>,
    ) -> CompiledCircuit {
        let Self {
            initial,
            instructions,
            mut stats,
            ..
        } = self;
        stats.regions = analysis.regions.len();
        stats.boundary_ports = inputs.len();
        stats.value_slots = initial.len();
        stats.output_ports = outputs.len();
        stats.instructions = instructions.len();
        let max_ports = instructions
            .iter()
            .map(|i| i.widths.len())
            .max()
            .unwrap_or(0);
        let consumers = incremental::consumers(&instructions, &initial);
        let mut output_ports = vec![None; initial.len()];
        for (&port, &slot) in &outputs {
            output_ports[slot] = Some(port);
        }
        CompiledCircuit(Arc::new(Program {
            analysis,
            inputs: inputs.into_iter().collect(),
            outputs,
            initial,
            instructions,
            consumers,
            output_ports,
            hidden,
            stats,
            max_ports,
        }))
    }
}

impl CompiledCircuit {
    pub(crate) fn hidden_slot(&self, index: usize) -> usize {
        self.0.hidden[index]
    }

    pub(crate) fn output_slots(&self) -> impl Iterator<Item = (Port, usize)> + '_ {
        self.0.outputs.iter().map(|(&port, &slot)| (port, slot))
    }
    pub fn analysis(&self) -> &Analysis {
        &self.0.analysis
    }

    pub fn stats(&self) -> CompileStats {
        self.0.stats
    }

    /// Boundary order used by the stable runtime's indexed input reader.
    pub(crate) fn input_ports(&self) -> impl Iterator<Item = Port> + '_ {
        self.0.inputs.iter().map(|&(port, _)| port)
    }

    pub fn evaluator(&self) -> Evaluator {
        Evaluator::new(Arc::clone(&self.0))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EvaluationError {
    MissingInput {
        port: Port,
    },
    WidthMismatch {
        port: Port,
        expected: u8,
        actual: u8,
    },
}

impl fmt::Display for EvaluationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingInput { port } => write!(f, "missing expression input {port:?}"),
            Self::WidthMismatch {
                port,
                expected,
                actual,
            } => {
                write!(
                    f,
                    "expression input {port:?}: expected {expected} bits, got {actual}"
                )
            }
        }
    }
}
impl std::error::Error for EvaluationError {}
