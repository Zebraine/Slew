//! A second interpreter for the Stable expression program. Each bit of a u64
//! represents an independent vector. Only scalar operations and observers
//! transpose back to ordinary signals.
use super::*;
use crate::CompiledTemplate;
use slew_core::{Arithmetic, Extension, Id, Kind, PinPull, Project};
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
pub struct CombinationalError {
    pub path: Vec<Id>,
    pub component: Option<Id>,
    pub(crate) message: String,
}
impl From<String> for CombinationalError {
    fn from(message: String) -> Self {
        Self {
            message,
            path: vec![],
            component: None,
        }
    }
}
impl From<crate::stable::Error> for CombinationalError {
    fn from(e: crate::stable::Error) -> Self {
        use crate::stable::Failure;
        let component = match e.reason {
            Failure::Topology { component, .. }
            | Failure::Plugin { component, .. }
            | Failure::HierarchyRequiresProject(component) => Some(component),
            _ => None,
        };
        Self {
            message: e.to_string(),
            path: e.path,
            component,
        }
    }
}

impl fmt::Display for CombinationalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for CombinationalError {}

// Multiple output pins can observe one high-fan-in bus. Resolve it once
// instead of duplicating the entire source list for every observer.
enum Observation {
    Net(Read),
    Alias(usize),
}

/// Pin order within each direction is ascending component ID.
pub struct CombinationalModel {
    program: Arc<Program>,
    inputs: Vec<Pin>,
    outputs: Vec<Pin>,
    probe_outputs: bool,
    input_slots: Vec<usize>,
    reads: Vec<Observation>,
    initial: Vec<Packed>,
}

impl CombinationalModel {
    pub fn compile(project: &Project, circuit: Id) -> Result<Self, CombinationalError> {
        let template =
            CompiledTemplate::new(Arc::new(project.clone()), circuit, &Default::default())?;
        Self::from_template(&template)
    }

    /// Reuse the caller's validated compilation without instantiating a runtime.
    pub fn from_template(template: &CompiledTemplate) -> Result<Self, CombinationalError> {
        Self::build(template, false)
    }

    /// For document inspection, observe probes with a resolved width if
    /// the circuit has no output pins. Pin-based models never include probes.
    pub fn with_probe_fallback(template: &CompiledTemplate) -> Result<Self, CombinationalError> {
        Self::build(template, true)
    }

    pub fn uses_probes(&self) -> bool {
        self.probe_outputs
    }

    fn build(template: &CompiledTemplate, fallback: bool) -> Result<Self, CombinationalError> {
        let (circuit, network, compiled) = template.combinational_parts()?;
        let program = compiled.0;
        let mut slots = program.outputs.clone();
        slots.extend(program.inputs.iter().copied());
        let mut initial = program.initial.clone();
        let (mut outputs, mut inputs): (Vec<_>, Vec<_>) = circuit
            .components
            .iter()
            .filter(|c| c.kind == Kind::Pin)
            .partition(|c| c.output);
        let probe_outputs = fallback && outputs.is_empty();
        let width = |id| network.nets[network.ports[&(id, 0)]].width;
        if probe_outputs {
            outputs.extend(
                circuit
                    .components
                    .iter()
                    .filter(|c| c.kind == Kind::Probe && width(c.id) > 0),
            );
        }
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
        let mut observed = BTreeMap::new();
        let reads = outputs
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let net = network.ports[&(c.id, 0)];
                if let Some(&previous) = observed.get(&net) {
                    return Observation::Alias(previous);
                }
                observed.insert(net, i);
                Observation::Net(Read::compile(
                    &Input::resolved(network, (c.id, 0)),
                    &slots,
                    &known,
                    &initial,
                ))
            })
            .collect();
        let pin = |c: &slew_core::Component| Pin {
            id: c.id,
            label: c.label.clone(),
            bits: width(c.id),
        };
        Ok(Self {
            program,
            inputs: inputs.into_iter().map(pin).collect(),
            outputs: outputs.into_iter().map(pin).collect(),
            probe_outputs,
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
            + self
                .reads
                .iter()
                .map(|read| match read {
                    Observation::Net(read) => {
                        size_of::<Observation>() + read.gather_size() * size_of::<BitRead>()
                    }
                    Observation::Alias(_) => size_of::<Observation>(),
                })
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
        let reads = self
            .reads
            .iter()
            .map(|r| match r {
                Observation::Net(read) => read.gather_size(),
                Observation::Alias(_) => 0,
            })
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
                let gathered = i.inputs.iter().map(|(_, r)| r.gather_size()).sum::<usize>();
                bits.saturating_mul(scale).saturating_add(gathered)
            })
            .fold(
                io.saturating_mul(count).saturating_add(reads),
                usize::saturating_add,
            )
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
    fn gather_size(&self) -> usize {
        // Keep the conservative work and memory budgets of the original
        // gather (one resolved bit and its single source per position).
        if let Self::ResolvedSlice(_, _, width, _) = self {
            return usize::from(*width) * 2;
        }
        let Self::Gather(bits) = self else {
            return 0;
        };
        bits.len()
            + bits
                .iter()
                .map(|bit| match bit {
                    BitRead::Resolved(sources, _) => sources.len(),
                    _ => 0,
                })
                .sum::<usize>()
    }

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
            Self::ResolvedSlice(s, start, w, pull) => {
                let drive = &slots[*s][usize::from(*start)..usize::from(*start + *w)];
                let pull = Plane::splat(*pull);
                for (p, &bit) in out.iter_mut().zip(drive) {
                    *p = Plane::choose(bit.unk, pull, bit);
                }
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
        for (index, read) in self.model.reads.iter().enumerate() {
            let (previous, current) = self.outputs.split_at_mut(index);
            match read {
                Observation::Net(read) => read.load(&self.slots, &mut current[0]),
                Observation::Alias(i) => current[0].copy_from_slice(&previous[*i]),
            }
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
    equivalence_mismatches(a, b, inputs, count, input_map, output_map, 1).pop()
}

/// Decode only differing lanes, in vector order, up to the caller's remaining budget.
pub fn equivalence_mismatches(
    a: &mut CombinationalEvaluator<'_>,
    b: &mut CombinationalEvaluator<'_>,
    inputs: &[&[Value]],
    count: usize,
    input_map: &[usize],
    output_map: &[usize],
    limit: usize,
) -> Vec<Mismatch> {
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
    std::iter::from_fn(|| {
        if mask == 0 {
            return None;
        }
        let lane = mask.trailing_zeros() as usize;
        mask &= mask - 1;
        Some(lane)
    })
    .take(limit)
    .map(|lane| Mismatch {
        lane,
        outputs_a: unpack(&a.outputs, lane),
        outputs_b: unpack(&b.outputs, lane),
    })
    .collect()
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
            Self::Slice(lsb, width) => {
                let (input, output) = p.split_at_mut(1);
                let start = usize::from(*lsb);
                output[0].copy_from_slice(&input[0][start..start + usize::from(*width)]);
            }
            Self::Reduction(op) => p[1][0] = logic::reduction(*op, &p[0]),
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
