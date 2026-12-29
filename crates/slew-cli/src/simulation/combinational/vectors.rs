use super::*;

pub(super) struct Inputs<'a> {
    pins: &'a [Pin],
    keys: Vec<String>,
    lookup: BTreeMap<String, usize>,
    fixed: Vec<Option<Signal>>,
    free: Vec<usize>,
    pub total_bits: usize,
    pub free_bits: usize,
}

impl<'a> Inputs<'a> {
    pub fn new(pins: &'a [Pin], fixed: Option<Vector>) -> Result<Self> {
        let keys = keys(pins);
        let mut lookup = BTreeMap::new();
        for (index, p) in pins.iter().enumerate() {
            lookup.insert(p.id.to_string(), index);
            lookup.insert(keys[index].clone(), index);
        }
        let mut values = vec![None; pins.len()];
        if let Some(map) = fixed {
            assign(pins, &lookup, &mut values, &map)?;
        }
        let free: Vec<_> = (0..pins.len()).filter(|&i| values[i].is_none()).collect();
        let total_bits = pins.iter().map(|p| usize::from(p.bits)).sum();
        let free_bits = free.iter().map(|&i| usize::from(pins[i].bits)).sum();
        Ok(Self {
            pins,
            keys,
            lookup,
            fixed: values,
            free,
            total_bits,
            free_bits,
        })
    }

    pub fn columns(&self) -> Vec<Vec<Signal>> {
        self.pins
            .iter()
            .enumerate()
            .map(|(i, p)| vec![self.fixed[i].unwrap_or_else(|| Signal::known(p.bits, 0)); LANES])
            .collect()
    }

    pub fn row(&self, columns: &[Vec<Signal>], lane: usize) -> Value {
        self.keys
            .iter()
            .cloned()
            .zip(columns.iter().map(|c| {
                let v = c[lane];
                v.number().map_or_else(|| v.binary().into(), Value::from)
            }))
            .collect()
    }

    // Reuse one scratch assignment even when every pin is fixed. Clear only
    // free entries, so validation work scales with the supplied vector data.
    fn explicit(&self, values: &mut [Option<Signal>], map: &Vector, index: usize) -> Result<()> {
        for &i in &self.free {
            values[i] = None;
        }
        assign(self.pins, &self.lookup, values, map)
            .and_then(|()| {
                if let Some(&i) = self.free.iter().find(|&&i| values[i].is_none()) {
                    return Err(Error::invalid(format!("Missing input {}.", self.keys[i])));
                }
                Ok(())
            })
            .map_err(|mut e| {
                e.details["vector"] = index.into();
                e
            })
    }

    // First free pin occupies the least significant bits of the row index.
    pub fn binary(&self, columns: &mut [Vec<Signal>], lane: usize, mut index: usize) {
        for &i in &self.free {
            let bits = self.pins[i].bits;
            columns[i][lane] = Signal::known(bits, index as u32);
            index >>= bits;
        }
    }
}

fn assign(
    pins: &[Pin],
    lookup: &BTreeMap<String, usize>,
    values: &mut [Option<Signal>],
    map: &Vector,
) -> Result<()> {
    for (key, v) in map {
        let &i = lookup.get(key).ok_or_else(|| {
            Error::invalid(format!(
                "Unknown or ambiguous input {key}. Use an input pin ID or unique label."
            ))
        })?;
        if values[i].is_some() {
            return Err(Error::invalid(format!(
                "Input {key} is fixed or was specified twice."
            )));
        }
        values[i] = Some(condition::operand(v, pins[i].bits)?);
    }
    Ok(())
}

pub(super) struct Sweep<'a> {
    inputs: &'a Inputs<'a>,
    strategy: Strategy,
    four_state_corners: bool,
    binary: usize,
    corners: usize,
    samples: usize,
    seed: u64,
    vectors: &'a [Vector],
    scratch: Vec<Option<Signal>>,
}

impl<'a> Sweep<'a> {
    pub fn new(
        inputs: &'a Inputs<'a>,
        strategy: Strategy,
        vectors: Option<&'a [Vector]>,
        samples: Option<usize>,
        seed: Option<u64>,
        four_state_corners: bool,
    ) -> Result<Self> {
        if strategy != Strategy::Sampled && (samples.is_some() || seed.is_some()) {
            return Err(Error::invalid(
                "samples and seed require the sampled strategy.",
            ));
        }
        if (strategy == Strategy::Vectors) != vectors.is_some()
            || vectors.is_some_and(|v| v.is_empty() || four_state_corners)
        {
            return Err(Error::invalid(
                "Supply nonempty vectors only with the vectors strategy and no generated corners.",
            ));
        }
        let samples = if strategy == Strategy::Sampled {
            let count = samples.unwrap_or(DEFAULT_SAMPLES);
            if !(1..=MAX_EVALUATED).contains(&count) {
                return Err(Error::invalid("samples must be in 1..=262144."));
            }
            count
        } else {
            0
        };
        let n = inputs.free.len();
        let corners = if !four_state_corners || n == 0 {
            0
        } else if n == 1 {
            2
        } else {
            2 + 2 * n
        };
        let binary = match strategy {
            // Saturate only for admission. Wide plans retain the exact count on the wire.
            Strategy::Binary => 1usize
                .checked_shl(inputs.free_bits as u32)
                .unwrap_or(usize::MAX),
            Strategy::Sampled if n == 0 => 1,
            // Zero, ones, both alternating masks, sign bits, walking one
            // and zero, then each individual pin at -1 with the rest zero.
            Strategy::Sampled => 5 + 2 * inputs.free_bits + n,
            Strategy::Vectors => 0,
        };
        let vectors = vectors.unwrap_or_default();
        let mut scratch = inputs.fixed.clone();
        // Validate even the suffix after a potential early counterexample.
        // Re-decode for execution rather than retaining a second vector matrix.
        for (index, map) in vectors.iter().enumerate() {
            inputs.explicit(&mut scratch, map, index)?;
        }
        Ok(Self {
            inputs,
            strategy,
            four_state_corners,
            binary,
            corners,
            samples,
            seed: seed.unwrap_or(1),
            vectors,
            scratch,
        })
    }

    pub fn len(&self) -> usize {
        self.binary
            .saturating_add(self.corners + self.samples + self.vectors.len())
    }

    pub fn counts(&self, n: usize) -> Value {
        let binary = n.min(self.binary);
        let corners = (n - binary).min(self.corners);
        let samples = (n - binary - corners).min(self.samples);
        let explicit_vectors = n - binary - corners - samples;
        json!({ "binary": binary, "corners": corners, "samples": samples, "explicit_vectors": explicit_vectors })
    }

    pub fn plan(
        &self,
        a: &CombinationalModel,
        b: Option<&CombinationalModel>,
        max_evaluated: usize,
        row_limit: Option<usize>,
        plan_only: bool,
    ) -> Result<Value> {
        if !(1..=MAX_EVALUATED).contains(&max_evaluated) {
            return Err(Error::invalid("max_evaluated must be in 1..=262144."));
        }
        let count = self.len();
        let work = |model: &CombinationalModel| model.batch_work(count.min(LANES));
        let per_batch = work(a).saturating_add(b.map_or(0, work));
        let work_estimate = per_batch.saturating_mul(count.div_ceil(LANES));
        let within_work_budget = work_estimate <= MAX_WORK;
        let within_rows = row_limit.is_none_or(|limit| count <= limit);
        let within_budget = count <= max_evaluated && within_rows && within_work_budget;
        let mut planned_vectors = self.counts(count);
        let mut planned_total = json!(count);
        if self.strategy == Strategy::Binary && self.inputs.free_bits >= usize::BITS as usize {
            planned_vectors["binary"] = wide_count(self.inputs.free_bits, 0);
            planned_total = wide_count(self.inputs.free_bits, self.corners);
            planned_vectors["corners"] = self.corners.into();
        }
        let mut report = json!({
            "engine":"bitslice64", "plan_only":plan_only, "strategy":self.strategy,
            "four_state_corners":self.four_state_corners,
            "free_input_bits":self.inputs.free_bits, "total_input_bits":self.inputs.total_bits,
            "max_evaluated":max_evaluated, "evaluated_vectors":0,
            "planned_total":planned_total, "planned_vectors":planned_vectors,
            "within_budget":within_budget, "work_estimate":work_estimate,
            "within_work_budget":within_work_budget,
        });
        if self.strategy == Strategy::Sampled {
            report["seed"] = self.seed.into();
        }
        if !plan_only && !within_budget {
            let message = if count > max_evaluated {
                "Planned vectors exceed max_evaluated."
            } else if !within_rows {
                "Returning all rows would exceed max_rows."
            } else {
                "Evaluation exceeds the work budget. Reduce the vectors, samples or free inputs."
            };
            if let Some(limit) = row_limit {
                report["max_rows"] = limit.into();
            }
            let mut error = Error::new("resource_limit", message);
            error.details = report;
            return Err(error);
        }
        Ok(report)
    }

    pub fn fill(&mut self, columns: &mut [Vec<Signal>], lane: usize, row: usize) -> Result<()> {
        if self.strategy == Strategy::Vectors {
            self.inputs
                .explicit(&mut self.scratch, &self.vectors[row], row)?;
            for &i in &self.inputs.free {
                columns[i][lane] = self.scratch[i].expect("validated free input");
            }
            return Ok(());
        }
        if self.strategy == Strategy::Binary && row < self.binary {
            self.inputs.binary(columns, lane, row);
            return Ok(());
        }
        let mut offset = 0;
        for (j, &i) in self.inputs.free.iter().enumerate() {
            let width = self.inputs.pins[i].bits;
            columns[i][lane] = if row < self.binary {
                let n = self.inputs.free_bits;
                let word = match row {
                    0 => 0,
                    1 => u32::MAX,
                    // Continue the alternating pattern across pin boundaries.
                    2 | 3 => {
                        if (row + offset).is_multiple_of(2) {
                            0x5555_5555
                        } else {
                            0xaaaa_aaaa
                        }
                    }
                    4 => 1 << (width - 1),
                    r if r < 5 + 2 * n => {
                        let bit = (r - 5) % n;
                        let mask = if (offset..offset + usize::from(width)).contains(&bit) {
                            1 << (bit - offset)
                        } else {
                            0
                        };
                        if r < 5 + n { mask } else { !mask }
                    }
                    _ => {
                        if row - 5 - 2 * n == j {
                            u32::MAX
                        } else {
                            0
                        }
                    }
                };
                Signal::known(width, word)
            } else if row < self.binary + self.corners {
                let k = row - self.binary;
                let state = if k >= 2 && (k - 2) / 2 != j {
                    Bit::Zero
                } else if k.is_multiple_of(2) {
                    Bit::Unknown
                } else {
                    Bit::Error
                };
                Signal::filled(width, state)
            } else {
                Signal::known(width, splitmix64(&mut self.seed) as u32)
            };
            offset += usize::from(width);
        }
        Ok(())
    }
}

// JSON numbers in serde_json::Value stop at u64. Hex keeps 2^bits plus
// the small corner count exact and takes linear time even for very wide buses.
fn wide_count(bits: usize, corners: usize) -> Value {
    if bits < 64 {
        return json!((1u64 << bits) + corners as u64);
    }
    let high = 1 << (bits % 4);
    let digits = bits / 4;
    format!("0x{high:x}{corners:0digits$x}").into()
}

fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sampled_sequence_preserves_fixed_pins_and_crosses_word_boundaries() {
        let pins = [
            Pin {
                id: 1,
                label: "A".into(),
                bits: 32,
            },
            Pin {
                id: 2,
                label: "B".into(),
                bits: 3,
            },
            Pin {
                id: 3,
                label: String::new(),
                bits: 1,
            },
        ];
        let inputs = Inputs::new(&pins, Some(BTreeMap::from([("3".into(), json!("E"))]))).unwrap();
        let mut columns = inputs.columns();
        let mut sweep =
            Sweep::new(&inputs, Strategy::Sampled, None, Some(1), Some(1), true).unwrap();
        for (index, a, b) in [
            (4, 0x8000_0000, 4),
            (36, 0x8000_0000, 0),
            (37, 0, 1),
            (72, u32::MAX, 6),
            (75, u32::MAX, 0),
            (76, 0, 7),
            (83, 0x8902_5cc1, 7),
        ] {
            sweep.fill(&mut columns, 0, index).unwrap();
            assert_eq!(
                inputs.row(&columns, 0),
                json!({"A":a,"B":b,"3":"E"}),
                "{index}"
            );
        }
        sweep.fill(&mut columns, 0, 80).unwrap();
        assert_eq!(
            inputs.row(&columns, 0),
            json!({"A":"E".repeat(32),"B":0,"3":"E"})
        );
    }
}
