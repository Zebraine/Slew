//! An autonomous odd-inversion loop has no Boolean fixed point. Starting
//! entirely at X would silently stabilize at E (NOT E = E). Trace only
//! single-source unary paths, preserving floating, conflicting and externally
//! driven inputs as well as storage loops with even polarity.
use super::*;
use slew_core::{Gate, ReductionOp};

type Signal = (usize, Port, u8);

#[derive(Default)]
pub(crate) struct UnaryPaths {
    edges: BTreeMap<Signal, (Signal, bool)>,
}

impl UnaryPaths {
    pub(crate) fn add_instance(&mut self, owner: usize, sim: &Simulator) {
        for c in &sim.circuit.components {
            let (input, output, bits, inverted) = match c.kind {
                Kind::Gate(gate) if gate.unary() => (
                    1,
                    0,
                    0..c.bits,
                    (gate == Gate::Not) ^ c.gate_logic().unwrap().input_negated(0),
                ),
                Kind::Switch if sim.input(c.id).and_then(Value::number) == Some(1) => {
                    (1, 0, 0..c.bits, false)
                }
                Kind::BitSlice => {
                    let start = c.bit_slice.lsb;
                    (0, 1, start..start.saturating_add(c.bits), false)
                }
                Kind::ReductionGate if c.bits == 1 => (
                    0,
                    1,
                    0..1,
                    matches!(
                        c.reduction.op,
                        ReductionOp::Nand | ReductionOp::Nor | ReductionOp::Xnor
                    ),
                ),
                _ => continue,
            };
            self.connect(
                (owner, (c.id, output)),
                sim,
                (owner, (c.id, input)),
                bits,
                inverted,
            );
        }
    }

    pub(crate) fn connect(
        &mut self,
        (dest, output): (usize, Port),
        source: &Simulator,
        (owner, input): (usize, Port),
        input_bits: std::ops::Range<u8>,
        inverted: bool,
    ) {
        let mut sources = source.network.port_sources(input).peekable();
        while let Some((bit, port, source_bit)) = sources.next() {
            if sources.next_if(|s| s.0 == bit).is_some() {
                while sources.next_if(|s| s.0 == bit).is_some() {}
                continue;
            }
            if input_bits.contains(&bit) {
                self.edges.insert(
                    (dest, output, bit - input_bits.start),
                    ((owner, port, source_bit), inverted),
                );
            }
        }
    }

    pub(crate) fn seed(mut self, mut emit: impl FnMut(usize, Port, u8)) {
        // Each bit has at most one predecessor. Walk it once, remembering
        // cumulative polarity at the first visit to each bit on this path.
        while let Some(&start) = self.edges.keys().next() {
            let mut path = BTreeMap::new();
            let (mut current, mut parity) = (start, false);
            while let Some((next, inverted)) = self.edges.remove(&current) {
                path.insert(current, (next, parity));
                parity ^= inverted;
                current = next;
            }
            if path
                .get(&current)
                .is_some_and(|&(_, prior)| prior != parity)
            {
                while let Some((next, _)) = path.remove(&current) {
                    let (owner, port, bit) = current;
                    emit(owner, port, bit);
                    current = next;
                }
            }
        }
    }
}

impl Simulator {
    pub(crate) fn needs_feedback_seed(&self) -> bool {
        self.initial_batch || matches!(&self.stable_plan, Some(Ok(plan)) if plan.switch_closed)
    }

    pub(crate) fn seed_pending(&mut self, port: Port, bit: u8) {
        let value = if let Some(dense) = &self.dense {
            dense.pending_value(self.network.driver_indices[&port])
        } else {
            self.pending.get(&port).copied()
        };
        // An expression can participate in a ring before its first drive exists.
        let value = value.or_else(|| {
            let width = self.circuit.component(port.0)?.port_width(port.1)?;
            self.initial_batch
                .then(|| Value::filled(width, Bit::Unknown))
        });
        if let Some(value) = value
            && matches!(value.bit(bit), Bit::Unknown | Bit::Error)
        {
            self.drive_port(
                port,
                Value::from_bits(
                    (0..value.width()).map(|i| if i == bit { Bit::Zero } else { value.bit(i) }),
                ),
            );
        }
    }

    pub(super) fn seed_feedback(&mut self) {
        let mut paths = UnaryPaths::default();
        paths.add_instance(0, self);
        paths.seed(|_, port, bit| self.seed_pending(port, bit));
    }
}
