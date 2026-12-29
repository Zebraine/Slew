use super::*;

pub(super) struct Consumer {
    instruction: usize,
    bits: u32,
}

pub(super) fn consumers(instructions: &[Instruction], initial: &[Packed]) -> Vec<Box<[Consumer]>> {
    let mut consumers: Vec<Vec<Consumer>> = (0..initial.len()).map(|_| vec![]).collect();
    for (instruction, node) in instructions.iter().enumerate() {
        let mut reads = BTreeMap::<usize, u32>::new();
        for (_, read) in &node.inputs {
            match read {
                Read::Constant(_) => {}
                Read::Direct(slot) => {
                    reads.insert(*slot, u32::MAX);
                }
                Read::Slice(slot, start, width) | Read::ResolvedSlice(slot, start, width, _) => {
                    *reads.entry(*slot).or_default() |= crate::packed::mask(*width) << start;
                }
                Read::Gather(bits) => {
                    for bit in bits {
                        bit.dependencies(&mut reads);
                    }
                }
            }
        }
        for (slot, bits) in reads {
            let full = u32::MAX >> (32 - initial[slot].width);
            consumers[slot].push(Consumer {
                instruction,
                bits: if bits & full == full { u32::MAX } else { bits },
            });
        }
    }
    consumers.into_iter().map(Vec::into_boxed_slice).collect()
}

/// Work performed by the last successful call, excluding compile-time folding.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EvaluationStats {
    pub instructions: usize,
    /// First evaluation (or recovery after an error) reports every output.
    pub changed_outputs: usize,
}

struct Queue {
    words: Vec<u64>,
    cursor: usize,
    end: usize,
}
impl Queue {
    fn new(len: usize) -> Self {
        Self {
            words: vec![0; len.div_ceil(64)],
            cursor: usize::MAX,
            end: 0,
        }
    }
    fn clear(&mut self) {
        // Only a failed boundary read can leave unconsumed work.
        if self.cursor < self.end {
            self.words[self.cursor..self.end].fill(0);
        }
        self.cursor = usize::MAX;
        self.end = 0;
    }
    fn changed(&mut self, consumers: &[Consumer], old: Packed, new: Packed) {
        let changed = old.difference(new);
        for consumer in consumers {
            if consumer.bits & changed != 0 {
                let word = consumer.instruction / 64;
                self.words[word] |= 1 << (consumer.instruction % 64);
                self.cursor = self.cursor.min(word);
                self.end = self.end.max(word + 1);
            }
        }
    }
    fn pop(&mut self) -> Option<usize> {
        while self.cursor < self.end {
            let word = &mut self.words[self.cursor];
            if *word != 0 {
                let bit = word.trailing_zeros();
                *word &= *word - 1;
                return Some(self.cursor * 64 + bit as usize);
            }
            self.cursor += 1;
        }
        None
    }
}

/// Per-instance working values. Evaluators share code but never mutable signals.
pub struct Evaluator {
    program: Arc<Program>,
    values: Vec<Packed>,
    scratch: Scratch,
    queue: Queue,
    changed: Vec<usize>,
    all_changed: bool,
    valid: bool,
    stats: EvaluationStats,
}
impl Evaluator {
    pub(super) fn new(program: Arc<Program>) -> Self {
        Self {
            values: program.initial.clone(),
            scratch: Scratch::new(program.max_ports),
            queue: Queue::new(program.instructions.len()),
            changed: Vec::with_capacity(program.outputs.len()),
            all_changed: false,
            valid: false,
            stats: EvaluationStats::default(),
            program,
        }
    }

    /// Read one coherent boundary snapshot and evaluate every instruction in
    /// topological order, including X/E bits. Physically undriven inputs are X.
    /// Missing or incorrectly sized drives invalidate all result queries.
    pub fn evaluate(
        &mut self,
        mut read: impl FnMut(Port) -> Option<Value>,
    ) -> Result<(), EvaluationError> {
        self.run(|_, port, _| read(port), true, None, |_| {})
            .map(|_| ())
    }

    /// Validate every boundary drive, then evaluate only affected instructions.
    /// Unchanged outputs stop propagation, including unused bits of gathered buses.
    /// Returns true on a changed boundary value or a full refresh; outputs may still
    /// be unchanged. First calls and recovery after errors evaluate all instructions.
    pub fn evaluate_cached(
        &mut self,
        mut read: impl FnMut(Port) -> Option<Value>,
    ) -> Result<bool, EvaluationError> {
        self.run(|_, port, _| read(port), false, None, |_| {})
    }

    /// Read in CompiledCircuit::input_ports order. Width validation and queue
    /// scheduling are shared with the public port-based evaluator.
    pub(crate) fn evaluate_bound(
        &mut self,
        dirty: Option<&[usize]>,
        changed: impl FnMut(usize),
        mut read: impl FnMut(usize, u8) -> Value,
    ) -> Result<bool, EvaluationError> {
        self.run(
            |index, _, width| Some(read(index, width)),
            false,
            dirty,
            changed,
        )
    }

    fn run(
        &mut self,
        mut read: impl FnMut(usize, Port, u8) -> Option<Value>,
        force: bool,
        dirty: Option<&[usize]>,
        mut changed: impl FnMut(usize),
    ) -> Result<bool, EvaluationError> {
        let full = force || !self.valid;
        let mut refreshed = full;
        self.all_changed = !self.valid;
        self.valid = false;
        self.stats = EvaluationStats::default();
        self.queue.clear();
        self.changed.clear();
        let dirty = dirty.filter(|_| !full);
        for i in 0..dirty.map_or(self.program.inputs.len(), <[usize]>::len) {
            let index = dirty.map_or(i, |items| items[i]);
            let (port, slot) = self.program.inputs[index];
            let expected = self.program.initial[slot].width;
            let value =
                read(index, port, expected).ok_or(EvaluationError::MissingInput { port })?;
            if value.width() != expected {
                return Err(EvaluationError::WidthMismatch {
                    port,
                    expected,
                    actual: value.width(),
                });
            }
            let value = Packed::from(value);
            let old = self.values[slot];
            if old != value {
                refreshed = true;
                if !full {
                    changed(slot);
                    self.queue
                        .changed(&self.program.consumers[slot], old, value);
                }
                self.values[slot] = value;
            }
        }
        if full {
            for instruction in &self.program.instructions {
                instruction.execute(&mut self.values, &mut self.scratch, |slot, _, _| {
                    if self.program.output_ports[slot].is_some() {
                        self.changed.push(slot);
                    }
                });
            }
            self.stats.instructions = self.program.instructions.len();
        } else {
            // Instruction indices are topological. Every predecessor executes
            // before its consumers, even when unequal paths reconverge. Membership
            // deduplicates fan-out, so each instruction executes at most once.
            while let Some(index) = self.queue.pop() {
                self.program.instructions[index].execute(
                    &mut self.values,
                    &mut self.scratch,
                    |slot, old, new| {
                        changed(slot);
                        if self.program.output_ports[slot].is_some() {
                            self.changed.push(slot);
                        }
                        self.queue.changed(&self.program.consumers[slot], old, new);
                    },
                );
                self.stats.instructions += 1;
            }
        }
        self.stats.changed_outputs = if self.all_changed {
            self.program.outputs.len()
        } else {
            self.changed.len()
        };
        self.valid = true;
        Ok(refreshed)
    }

    pub(crate) fn hidden_drive(&self, index: usize) -> Value {
        self.values[self.program.hidden[index]].into()
    }

    pub(crate) fn hidden_bit(&self, index: usize, bit: u8) -> Bit {
        self.values[self.program.hidden[index]].bit(bit)
    }

    pub(crate) fn changed_slots(&self) -> impl Iterator<Item = (usize, Value)> + '_ {
        self.changed
            .iter()
            .map(|&slot| (slot, self.values[slot].into()))
    }
    pub fn stats(&self) -> Option<EvaluationStats> {
        self.valid.then_some(self.stats)
    }

    /// Compiled drives, including internal nodes. Boundary ports are not outputs.
    pub fn value(&self, port: Port) -> Option<Value> {
        self.valid
            .then(|| {
                self.program
                    .outputs
                    .get(&port)
                    .map(|&s| self.values[s].into())
            })
            .flatten()
    }
    pub fn values(&self) -> impl Iterator<Item = (Port, Value)> + '_ {
        self.program
            .outputs
            .iter()
            .filter_map(|(&port, &slot)| self.valid.then_some((port, self.values[slot].into())))
    }

    /// Drives changed since the preceding successful call, in unspecified order.
    /// First evaluation and recovery after errors include folded and unknown drives.
    /// No results are exposed after a failed call.
    pub fn changed_values(&self) -> impl Iterator<Item = (Port, Value)> + '_ {
        self.values()
            .take(if self.all_changed { usize::MAX } else { 0 })
            .chain(
                self.changed
                    .iter()
                    .take(if self.valid && !self.all_changed {
                        usize::MAX
                    } else {
                        0
                    })
                    .map(|&slot| {
                        (
                            self.program.output_ports[slot].unwrap(),
                            self.values[slot].into(),
                        )
                    }),
            )
    }
}
