//! A second interpreter for the Stable expression program. Each bit of a u64
//! represents an independent vector. Only scalar operations and observers
//! transpose back to ordinary signals.
use super::*;
use crate::CompiledTemplate;
use logisim_core::{Arithmetic, Extension, Id, Kind, PinPull, Project};
#[path = "bitslice/arithmetic.rs"]
mod arithmetic;
#[path = "bitslice/logic.rs"]
mod logic;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pin {
    pub id: Id,
    pub label: String,
    pub bits: u8,
}

#[derive(Debug)]
pub struct CombinationalError(String);
impl fmt::Display for CombinationalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for CombinationalError {}

/// Pin order within each direction is ascending component ID.
pub struct CombinationalModel {
    program: Arc<Program>,
    inputs: Vec<Pin>,
    outputs: Vec<Pin>,
    input_slots: Vec<usize>,
    reads: Vec<Read>,
    initial: Vec<Packed>,
}

impl CombinationalModel {
    pub fn compile(project: &Project, circuit: Id) -> Result<Self, CombinationalError> {
        let template =
            CompiledTemplate::new(Arc::new(project.clone()), circuit, &Default::default())
                .map_err(CombinationalError)?;
        Self::from_template(&template)
    }

    /// Reuse the caller's validated compilation without instantiating a runtime.
    pub fn from_template(template: &CompiledTemplate) -> Result<Self, CombinationalError> {
        let (circuit, network, compiled) =
            template.combinational_parts().map_err(CombinationalError)?;
        let program = compiled.0;
        let mut slots = program.outputs.clone();
        slots.extend(program.inputs.iter().copied());
        let mut initial = program.initial.clone();
        let (mut outputs, mut inputs): (Vec<_>, Vec<_>) = circuit
            .components
            .iter()
            .filter(|c| c.kind == Kind::Pin)
            .partition(|c| c.output);
        inputs.sort_by_key(|c| c.id);
        outputs.sort_by_key(|c| c.id);
        // Inputs that only drive pins (or nothing) need no expression slot in
        // Stable. Allocate them here so direct wires still get a real driver.
        let input_slots = inputs
            .iter()
            .map(|c| {
                *slots.entry((c.id, 0)).or_insert_with(|| {
                    initial.push(Packed::filled(c.bits, Bit::Unknown));
                    initial.len() - 1
                })
            })
            .collect();
        let known = vec![false; initial.len()];
        let reads = outputs
            .iter()
            .map(|c| {
                Read::compile(
                    &Input::resolved(network, (c.id, 0)),
                    &slots,
                    &known,
                    &initial,
                )
            })
            .collect();
        let pin = |c: &logisim_core::Component| Pin {
            id: c.id,
            label: c.label.clone(),
            bits: c.bits,
        };
        Ok(Self {
            program,
            inputs: inputs.into_iter().map(pin).collect(),
            outputs: outputs.into_iter().map(pin).collect(),
            input_slots,
            reads,
            initial,
        })
    }

    pub fn inputs(&self) -> &[Pin] {
        &self.inputs
    }
    pub fn outputs(&self) -> &[Pin] {
        &self.outputs
    }

    /// Private storage for a batch evaluator, excluding shared template slots.
    pub fn evaluator_bytes(&self) -> usize {
        let widths = self
            .initial
            .iter()
            .map(|p| usize::from(p.width))
            .chain(self.outputs.iter().map(|p| usize::from(p.bits)));
        widths
            .map(|w| size_of::<Vec<Plane>>() + w * size_of::<Plane>())
            .sum::<usize>()
            + self.program.max_ports
                * (size_of::<Vec<Plane>>()
                    + 32 * size_of::<Plane>()
                    + size_of::<Packed>()
                    + size_of::<Option<Value>>())
    }

    /// Estimate plane operations, charging scalar fallbacks once per lane.
    pub fn batch_work(&self, count: usize) -> usize {
        let io = self
            .inputs
            .iter()
            .chain(&self.outputs)
            .map(|p| usize::from(p.bits))
            .sum::<usize>();
        self.program
            .instructions
            .iter()
            .map(|i| {
                let bits = i.widths.iter().map(|&w| usize::from(w)).sum::<usize>();
                let scale = match &i.operation {
                    Operation::Pla(p) => count * usize::from(p.dimensions().1),
                    op if op.scalar() => count,
                    _ => 1,
                };
                bits.saturating_mul(scale)
            })
            .fold(io.saturating_mul(count), usize::saturating_add)
    }

    pub fn evaluator(&self) -> CombinationalEvaluator<'_> {
        CombinationalEvaluator {
            model: self,
            slots: self
                .initial
                .iter()
                .map(|v| (0..v.width).map(|i| Plane::splat(v.bit(i))).collect())
                .collect(),
            ports: (0..self.program.max_ports)
                .map(|_| Vec::with_capacity(32))
                .collect(),
            outputs: self
                .outputs
                .iter()
                .map(|p| vec![Plane::X; usize::from(p.bits)])
                .collect(),
            scratch: Scratch::new(self.program.max_ports),
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct Plane {
    val: u64,
    unk: u64,
    err: u64,
}
impl Plane {
    const ZERO: Self = Self {
        val: 0,
        unk: 0,
        err: 0,
    };
    const ONE: Self = Self {
        val: !0,
        ..Self::ZERO
    };
    const X: Self = Self {
        unk: !0,
        ..Self::ZERO
    };
    const E: Self = Self {
        err: !0,
        ..Self::ZERO
    };
    fn splat(b: Bit) -> Self {
        match b {
            Bit::Zero => Self::ZERO,
            Bit::One => Self::ONE,
            Bit::Unknown => Self::X,
            Bit::Error => Self::E,
        }
    }
    fn uncertain(self) -> u64 {
        self.unk | self.err
    }
    fn zero(self) -> u64 {
        !(self.val | self.uncertain())
    }
    fn choose(mask: u64, yes: Self, no: Self) -> Self {
        Self {
            val: yes.val & mask | no.val & !mask,
            unk: yes.unk & mask | no.unk & !mask,
            err: yes.err & mask | no.err & !mask,
        }
    }
    fn logic(val: u64, err: u64) -> Self {
        Self {
            val: val & !err,
            unk: 0,
            err,
        }
    }
    fn invert(self) -> Self {
        Self::logic(!self.val, self.uncertain())
    }
    fn bit(self, lane: usize) -> Bit {
        let m = 1 << lane;
        if self.val & m != 0 {
            Bit::One
        } else if self.unk & m != 0 {
            Bit::Unknown
        } else if self.err & m != 0 {
            Bit::Error
        } else {
            Bit::Zero
        }
    }
    fn merge(self, other: Self) -> Self {
        let conflict = self.zero() & other.val | self.val & other.zero();
        let err = self.err | other.err | conflict;
        Self {
            val: (self.val | other.val) & !err,
            unk: self.unk & other.unk,
            err,
        }
    }
}
type Word = Vec<Plane>;

impl BitRead {
    fn plane(&self, slots: &[Word]) -> Plane {
        match self {
            Self::Constant(b) => Plane::splat(*b),
            Self::Slot(s, b) => slots[*s][usize::from(*b)],
            Self::Resolved(sources, pull) => {
                let drive = sources
                    .iter()
                    .fold(Plane::X, |d, s| d.merge(s.plane(slots)));
                Plane::choose(drive.unk, Plane::splat(*pull), drive)
            }
        }
    }
}
impl Read {
    fn load(&self, slots: &[Word], out: &mut [Plane]) {
        match self {
            Self::Constant(v) => {
                for (i, p) in out.iter_mut().enumerate() {
                    *p = Plane::splat(v.bit(i as u8));
                }
            }
            Self::Direct(s) => out.copy_from_slice(&slots[*s]),
            Self::Slice(s, start, w) => {
                out.copy_from_slice(&slots[*s][usize::from(*start)..usize::from(*start + *w)])
            }
            Self::Gather(bits) => {
                for (p, b) in out.iter_mut().zip(bits) {
                    *p = b.plane(slots);
                }
            }
        }
    }
}

pub struct CombinationalEvaluator<'a> {
    model: &'a CombinationalModel,
    slots: Vec<Word>,
    ports: Vec<Word>,
    outputs: Vec<Word>,
    scratch: Scratch,
}

fn unpack(words: &[Word], lane: usize) -> Vec<Value> {
    words
        .iter()
        .map(|word| Value::from_bits(word.iter().map(|b| b.bit(lane))))
        .collect()
}

impl CombinationalEvaluator<'_> {
    /// One column per input pin, each containing at least count values of
    /// the pin's width. Returns one output row per vector, in pin order.
    /// Panics for invalid dimensions or more than 64 vectors.
    pub fn eval_batch(&mut self, inputs: &[&[Value]], count: usize) -> Vec<Vec<Value>> {
        self.pack(inputs, count);
        self.run(count);
        (0..count).map(|lane| unpack(&self.outputs, lane)).collect()
    }

    fn pack(&mut self, inputs: &[&[Value]], count: usize) {
        assert!(count <= 64);
        assert_eq!(inputs.len(), self.model.inputs.len());
        for (&slot, column) in self.model.input_slots.iter().zip(inputs) {
            let word = &mut self.slots[slot];
            word.fill(Plane::ZERO);
            for (lane, v) in column[..count].iter().enumerate() {
                assert_eq!(usize::from(v.width()), word.len());
                let m = 1 << lane;
                for (i, p) in word.iter_mut().enumerate() {
                    match v.bit(i as u8) {
                        Bit::One => p.val |= m,
                        Bit::Unknown => p.unk |= m,
                        Bit::Error => p.err |= m,
                        Bit::Zero => {}
                    }
                }
            }
        }
    }

    fn run(&mut self, count: usize) {
        for inst in &self.model.program.instructions {
            let ports = &mut self.ports[..inst.widths.len()];
            for (port, &width) in ports.iter_mut().zip(&inst.widths) {
                port.resize(usize::from(width), Plane::X);
            }
            for (index, read) in &inst.inputs {
                read.load(&self.slots, &mut ports[*index]);
            }
            inst.operation
                .execute_batch(ports, &mut self.scratch, count);
            for (port, slot) in ports.iter().zip(&inst.outputs) {
                if let Some(s) = slot {
                    debug_assert!(
                        port.iter()
                            .all(|p| (p.val & p.uncertain() | p.unk & p.err) == 0)
                    );
                    self.slots[*s].copy_from_slice(port);
                }
            }
        }
        for (read, out) in self.model.reads.iter().zip(&mut self.outputs) {
            read.load(&self.slots, out);
        }
    }
}

#[derive(Debug)]
pub struct Mismatch {
    pub lane: usize,
    pub outputs_a: Vec<Value>,
    pub outputs_b: Vec<Value>,
}

/// Compare one batch, returning the first differing lane. Both permutations
/// map indices in A to the corresponding indices in B. Inputs use A's order,
/// reported outputs use each model's native order.
pub fn check_equivalence(
    a: &mut CombinationalEvaluator<'_>,
    b: &mut CombinationalEvaluator<'_>,
    inputs: &[&[Value]],
    count: usize,
    input_map: &[usize],
    output_map: &[usize],
) -> Option<Mismatch> {
    a.pack(inputs, count);
    assert_eq!(input_map.len(), a.model.inputs.len());
    assert_eq!(output_map.len(), a.outputs.len());
    for (&s, &index) in a.model.input_slots.iter().zip(input_map) {
        b.slots[b.model.input_slots[index]].copy_from_slice(&a.slots[s]);
    }
    a.run(count);
    b.run(count);
    let mut mask = 0;
    for (word, &index) in a.outputs.iter().zip(output_map) {
        let other = &b.outputs[index];
        assert_eq!(word.len(), other.len());
        for (x, y) in word.iter().zip(other) {
            mask |= (x.val ^ y.val) | (x.unk ^ y.unk) | (x.err ^ y.err);
        }
    }
    mask &= u64::MAX.checked_shr((64 - count) as u32).unwrap_or(0);
    (mask != 0).then(|| {
        let lane = mask.trailing_zeros() as usize;
        Mismatch {
            lane,
            outputs_a: unpack(&a.outputs, lane),
            outputs_b: unpack(&b.outputs, lane),
        }
    })
}

impl Operation {
    fn scalar(&self) -> bool {
        matches!(
            self,
            Self::Rom(..) | Self::Pla(..) | Self::Controlled(..) | Self::Switch(..)
        ) || matches!(self, Self::Arithmetic(c) if matches!(c.kind,Arithmetic::Multiplier|Arithmetic::Divider|Arithmetic::BitAdder|Arithmetic::BitFinder))
    }

    fn execute_batch(&self, p: &mut [Word], scratch: &mut Scratch, count: usize) {
        match self {
            Self::Gate(c, present) => logic::gate(c, present, p),
            Self::Parity(c, present) => logic::parity(c, present, p),
            Self::Plexer(c) => logic::plexer(c, p),
            Self::Arithmetic(c) if !self.scalar() => arithmetic::evaluate(c, p),
            Self::Extend(_, kind) => {
                let high = match kind {
                    Extension::Zero => Plane::ZERO,
                    Extension::One => Plane::ONE,
                    Extension::Sign => *p[1].last().unwrap(),
                    Extension::Input => p[2][0],
                };
                for i in 0..p[0].len() {
                    p[0][i] = p[1].get(i).copied().unwrap_or(high);
                }
            }
            Self::Interface(pull) => {
                let drive = match pull {
                    PinPull::None => return,
                    PinPull::Up => Plane::ONE,
                    PinPull::Down => Plane::ZERO,
                };
                for bit in &mut p[0] {
                    *bit = Plane::choose(bit.uncertain(), drive, *bit);
                }
            }
            Self::Constant(v) => {
                for (i, b) in p[0].iter_mut().enumerate() {
                    *b = Plane::splat(v.bit(i as u8));
                }
            }
            _ => {
                // Scalar kernels read only input ports. Each emitted output
                // overwrites its own lane without affecting any other lane.
                for lane in 0..count {
                    scratch.ports.clear();
                    scratch.ports.extend(
                        p.iter()
                            .map(|word| Packed::gather(word.iter().map(|b| b.bit(lane)))),
                    );
                    self.execute(&scratch.ports, &mut scratch.optional, |index, value| {
                        for (i, bit) in p[index].iter_mut().enumerate() {
                            *bit = Plane::choose(1 << lane, Plane::splat(value.bit(i as u8)), *bit);
                        }
                    });
                }
            }
        }
    }
}
