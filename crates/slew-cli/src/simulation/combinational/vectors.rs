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

    pub fn explicit(&self, columns: &mut [Vec<Signal>], lane: usize, map: &Vector) -> Result<()> {
        let mut values = self.fixed.clone();
        assign(self.pins, &self.lookup, &mut values, map)?;
        for &i in &self.free {
            columns[i][lane] = values[i]
                .ok_or_else(|| Error::invalid(format!("Missing input {}.", self.keys[i])))?;
        }
        Ok(())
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
    binary: usize,
    corners: usize,
    samples: usize,
    seed: u64,
}

impl<'a> Sweep<'a> {
    pub fn new(inputs: &'a Inputs<'a>, samples: usize, seed: u64, four: bool) -> Self {
        let n = inputs.free.len();
        let corners = if !four || n == 0 {
            0
        } else if n == 1 {
            2
        } else {
            2 + 2 * n
        };
        let (binary, samples) = if inputs.free_bits <= 16 {
            (1 << inputs.free_bits, 0)
        } else {
            // Zero, ones, both alternating masks, sign bits, walking one
            // and zero, then each individual pin at -1 with the rest zero.
            (5 + 2 * inputs.free_bits + n, samples)
        };
        Self {
            inputs,
            binary,
            corners,
            samples,
            seed,
        }
    }
    pub fn len(&self) -> usize {
        self.binary + self.corners + self.samples
    }
    pub fn counts(&self, n: usize) -> Value {
        json!({"binary":n.min(self.binary),"corners":n.saturating_sub(self.binary).min(self.corners),
            "samples":n.saturating_sub(self.binary+self.corners).min(self.samples)})
    }
    pub fn proof(&self) -> &'static str {
        if self.samples == 0 {
            "exhaustive"
        } else {
            "sampled"
        }
    }

    pub fn fill(&mut self, columns: &mut [Vec<Signal>], lane: usize, row: usize) {
        if self.samples == 0 && row < self.binary {
            self.inputs.binary(columns, lane, row);
            return;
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
    }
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
        let mut sweep = Sweep::new(&inputs, 1, 1, true);
        for (index, a, b) in [
            (4, 0x8000_0000, 4),
            (36, 0x8000_0000, 0),
            (37, 0, 1),
            (72, u32::MAX, 6),
            (75, u32::MAX, 0),
            (76, 0, 7),
            (83, 0x8902_5cc1, 7),
        ] {
            sweep.fill(&mut columns, 0, index);
            assert_eq!(
                inputs.row(&columns, 0),
                json!({"A":a,"B":b,"3":"E"}),
                "{index}"
            );
        }
        sweep.fill(&mut columns, 0, 80);
        assert_eq!(
            inputs.row(&columns, 0),
            json!({"A":"E".repeat(32),"B":0,"3":"E"})
        );
    }
}
