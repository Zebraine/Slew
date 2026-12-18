//! Read-only document verification. Both tools hold cache and memory leases
//! for their private batch state and never open or advance a live simulator.
use super::{Bit, Category, Compilation, MemoryLease, Session, Signal, condition, value};
use crate::{Error, Result, Service};
use logisim_sim::combinational::{CombinationalModel, Pin, check_equivalence};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::PathBuf, sync::Arc, time::Instant};
mod vectors;
use vectors::{Inputs, Sweep};

pub(crate) const MAX_ROWS: usize = 4096;
pub(crate) const DEFAULT_LIMIT: usize = 1024;
pub(crate) const MAX_SAMPLES: usize = 262_144;
pub(crate) const DEFAULT_SAMPLES: usize = 16_384;
const MAX_WORK: usize = 512_000_000;
const LANES: usize = 64;
type Vector = BTreeMap<String, Value>;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TruthTable {
    pub(crate) session: String,
    #[serde(default, deserialize_with = "crate::supplied")]
    circuit: Option<Value>,
    #[serde(default, deserialize_with = "crate::supplied")]
    fixed_inputs: Option<Vector>,
    #[serde(default, deserialize_with = "crate::supplied")]
    vectors: Option<Vec<Vector>>,
    #[serde(default, deserialize_with = "crate::supplied")]
    limit: Option<usize>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Equivalence {
    pub(crate) session: String,
    #[serde(default, deserialize_with = "crate::supplied")]
    circuit_a: Option<Value>,
    #[serde(default, deserialize_with = "crate::supplied")]
    circuit_b: Option<Value>,
    #[serde(default, deserialize_with = "crate::supplied")]
    other_path: Option<PathBuf>,
    #[serde(default, deserialize_with = "crate::supplied")]
    fixed_inputs: Option<Vector>,
    #[serde(default, deserialize_with = "crate::supplied")]
    samples: Option<usize>,
    #[serde(default, deserialize_with = "crate::supplied")]
    seed: Option<u64>,
    #[serde(default, deserialize_with = "crate::supplied")]
    four_state_corners: Option<bool>,
}

struct Design {
    info: Value,
    model: CombinationalModel,
    _compilation: Arc<Compilation>,
    _lease: MemoryLease,
}

impl Design {
    fn compile(service: &Service, doc: &Session, selector: Option<&Value>) -> Result<Self> {
        if doc.partial {
            return Err(Error::new(
                "partial_project",
                "Cannot verify an import that reported omissions.",
            ));
        }
        let root = selector
            .map(|s| doc.circuit_id(s))
            .transpose()?
            .unwrap_or(doc.project.main);
        let definition = doc.project.circuit(root).expect("resolved circuit");
        let compilation =
            service
                .cache
                .compile(&doc.project, root, &Default::default(), &doc.source)?;
        let template = compilation
            .template
            .as_ref()
            .map_err(|e| Error::new("not_combinational", e))?;
        let model = CombinationalModel::with_probe_fallback(template)
            .map_err(|e| Error::new("not_combinational", e))?;
        let lease = service
            .cache
            .memory
            .try_reserve(model.evaluator_bytes(), Category::Batch)?;
        Ok(Self {
            info: json!({"id":root,"name":definition.name}),
            model,
            _compilation: compilation,
            _lease: lease,
        })
    }

    fn admit(&self, service: &Service, count: usize, other: Option<&Self>) -> Result<MemoryLease> {
        let work = |model: &CombinationalModel| model.batch_work(count.min(LANES));
        let per_batch = work(&self.model).saturating_add(other.map_or(0, |b| work(&b.model)));
        if per_batch.saturating_mul(count.div_ceil(LANES)) > MAX_WORK {
            return Err(Error::new(
                "resource_limit",
                "Evaluation exceeds the work budget. Reduce the vectors, samples or free inputs.",
            ));
        }
        // The table materializes all rows. Equivalence only materializes a
        // single pair of output maps for the first failure.
        let inputs = self.model.inputs();
        let row_bytes = inputs
            .iter()
            .chain(self.model.outputs())
            .chain(other.into_iter().flat_map(|b| b.model.outputs()))
            .map(|pin| 512 + pin.label.len())
            .sum::<usize>()
            + 256;
        let rows = if other.is_some() { 1 } else { count };
        let bytes = rows
            .saturating_mul(row_bytes)
            .saturating_add(inputs.len() * (LANES * size_of::<Signal>() + 256))
            .saturating_add(LANES * self.model.outputs().len() * size_of::<Signal>());
        service.cache.memory.try_reserve(bytes, Category::Batch)
    }
}

fn pin_list(pins: &[Pin]) -> Value {
    pins.iter()
        .map(|p| json!({"id":p.id,"label":p.label,"bits":p.bits}))
        .collect()
}

// A label must identify one pin unambiguously. Decimal IDs are always
// addressable, including when a label happens to be another pin's ID.
fn keys(pins: &[Pin]) -> Vec<String> {
    let mut labels = BTreeMap::new();
    for p in pins {
        *labels.entry(&p.label).or_insert(0) += 1;
    }
    pins.iter()
        .map(|p| {
            if p.label.is_empty()
                || labels[&p.label] > 1
                || p.label
                    .parse::<u64>()
                    .is_ok_and(|id| pins.binary_search_by_key(&id, |q| q.id).is_ok())
            {
                p.id.to_string()
            } else {
                p.label.clone()
            }
        })
        .collect()
}

fn output_map(keys: &[String], outputs: &[Signal]) -> Value {
    keys.iter()
        .cloned()
        .zip(outputs.iter().copied().map(value))
        .collect()
}

fn match_pins(a: &[Pin], b: &[Pin], direction: &str) -> Result<Vec<usize>> {
    let mismatch = |reason: &str| {
        let mut error = Error::new(
            "interface_mismatch",
            format!("Mismatched {direction} pins: {reason}."),
        );
        error.details = json!({"direction":direction,"pins_a":pin_list(a),"pins_b":pin_list(b)});
        error
    };
    if a.len() != b.len() {
        return Err(mismatch("different counts"));
    }
    let by_order = a.iter().chain(b).any(|p| p.label.is_empty());
    let mut labels = BTreeMap::new();
    if !by_order {
        for (index, p) in b.iter().enumerate() {
            if labels.insert(&p.label, index).is_some() {
                return Err(mismatch("duplicate labels"));
            }
        }
    }
    a.iter()
        .enumerate()
        .map(|(i, p)| {
            let j = if by_order {
                i
            } else {
                labels
                    .remove(&p.label)
                    .ok_or_else(|| mismatch("different or duplicate labels"))?
            };
            if b[j].bits != p.bits {
                return Err(mismatch("different widths"));
            }
            Ok(j)
        })
        .collect()
}

impl TruthTable {
    pub(crate) fn execute(self, service: &Service, doc: &Session) -> Result<Value> {
        let limit = self.limit.unwrap_or(DEFAULT_LIMIT);
        if !(1..=MAX_ROWS).contains(&limit)
            || self
                .vectors
                .as_ref()
                .is_some_and(|v| !(1..=MAX_ROWS).contains(&v.len()))
        {
            return Err(Error::invalid(
                "limit and explicit vector count must be in 1..=4096.",
            ));
        }
        let a = Design::compile(service, doc, self.circuit.as_ref())?;
        let inputs = Inputs::new(a.model.inputs(), self.fixed_inputs)?;
        let count = if let Some(v) = &self.vectors {
            v.len()
        } else {
            if inputs.free_bits > 12 || 1usize << inputs.free_bits > limit {
                let mut err = Error::new(
                    "resource_limit",
                    format!(
                        "free_input_bits={} requires more rows than limit={limit}. Use fixed_inputs or explicit vectors.",
                        inputs.free_bits
                    ),
                );
                err.details = json!({"free_input_bits":inputs.free_bits,"limit":limit});
                return Err(err);
            }
            1usize << inputs.free_bits
        };
        let _lease = a.admit(service, count, None)?;
        let mut evaluator = a.model.evaluator();
        let output_keys = keys(a.model.outputs());
        let mut rows = Vec::with_capacity(count);
        let mut columns = inputs.columns();
        for start in (0..count).step_by(LANES) {
            let n = LANES.min(count - start);
            for lane in 0..n {
                let index = start + lane;
                if let Some(v) = &self.vectors {
                    inputs
                        .explicit(&mut columns, lane, &v[index])
                        .map_err(|mut e| {
                            e.details["vector"] = index.into();
                            e
                        })?;
                } else {
                    inputs.binary(&mut columns, lane, index);
                }
            }
            let refs: Vec<_> = columns.iter().map(Vec::as_slice).collect();
            for (lane, out) in evaluator.eval_batch(&refs, n).iter().enumerate() {
                rows.push(json!({"inputs":inputs.row(&columns,lane),"outputs":output_map(&output_keys,out)}));
            }
        }
        let mut result = json!({"session_id":self.session,"circuit":a.info,"engine":"bitslice64",
            "total_input_bits":inputs.total_bits,"free_input_bits":inputs.free_bits,"evaluated_vectors":count,
            "input_pins":pin_list(a.model.inputs()),"output_pins":pin_list(a.model.outputs())});
        if a.model.uses_probes() {
            result["output_probes"] = result["output_pins"].take();
            result["output_pins"] = json!([]);
        }
        result["rows"] = Value::Array(rows);
        Ok(result)
    }
}

impl Equivalence {
    pub(crate) fn execute(self, service: &Service, doc: &Session) -> Result<Value> {
        let start = Instant::now();
        let samples = self.samples.unwrap_or(DEFAULT_SAMPLES);
        if !(1..=MAX_SAMPLES).contains(&samples) {
            return Err(Error::invalid("samples must be in 1..=262144."));
        }
        if self.other_path.is_none() && self.circuit_b.is_none() {
            return Err(Error::invalid("Supply circuit_b or other_path."));
        }
        let other = self
            .other_path
            .map(|path| {
                let path = service.resolve_path(&path)?;
                if logisim_file::ProjectFormat::from_extension(&path).is_none() {
                    return Err(Error::invalid(
                        "other_path must name a .lrs or .circ project.",
                    ));
                }
                Session::open(&path, None, &service.cache)
            })
            .transpose()?;
        let mut a = Design::compile(service, doc, self.circuit_a.as_ref())?;
        let mut b = Design::compile(
            service,
            other.as_ref().unwrap_or(doc),
            self.circuit_b.as_ref(),
        )?;
        if let Some(doc) = &other {
            b.info["path"] = json!(doc.path);
        }
        let input_order = match_pins(a.model.inputs(), b.model.inputs(), "input")?;
        if a.model.uses_probes() != b.model.uses_probes()
            || a.model.outputs().is_empty() && b.model.outputs().is_empty()
        {
            return Err(Error::new(
                "interface_mismatch",
                "Both circuits need output pins, or both must have no output pins and at least one observable probe.",
            ));
        }
        if a.model.uses_probes() {
            a.info["output_probes"] = pin_list(a.model.outputs());
            b.info["output_probes"] = pin_list(b.model.outputs());
        }
        let output_order = match_pins(a.model.outputs(), b.model.outputs(), "output")?;
        let inputs = Inputs::new(a.model.inputs(), self.fixed_inputs)?;
        let mut sweep = Sweep::new(
            &inputs,
            samples,
            self.seed.unwrap_or(1),
            self.four_state_corners.unwrap_or(true),
        );
        let count = sweep.len();
        let _lease = a.admit(service, count, Some(&b))?;
        let (mut left, mut right) = (a.model.evaluator(), b.model.evaluator());
        let mut columns = inputs.columns();
        let mut result = json!({"session_id":self.session,"circuit_a":a.info,"circuit_b":b.info,
            "engine":"bitslice64","total_input_bits":inputs.total_bits,"free_input_bits":inputs.free_bits,
            "equivalent":true,"proof":sweep.proof(),"evaluated_vectors":count});
        for base in (0..count).step_by(LANES) {
            let n = LANES.min(count - base);
            for lane in 0..n {
                sweep.fill(&mut columns, lane, base + lane);
            }
            let refs: Vec<_> = columns.iter().map(Vec::as_slice).collect();
            if let Some(diff) =
                check_equivalence(&mut left, &mut right, &refs, n, &input_order, &output_order)
            {
                let keys_a = keys(a.model.outputs());
                let keys_b = keys(b.model.outputs());
                let differing: Vec<_> = output_order
                    .iter()
                    .enumerate()
                    .filter(|&(i, &j)| diff.outputs_a[i] != diff.outputs_b[j])
                    .map(|(i, _)| &keys_a[i])
                    .collect();
                result["equivalent"] = false.into();
                result["proof"] = "counterexample".into();
                result["evaluated_vectors"] = (base + diff.lane + 1).into();
                result["counterexample"] = json!({"inputs":inputs.row(&columns,diff.lane),
                    "outputs_a":output_map(&keys_a,&diff.outputs_a),"outputs_b":output_map(&keys_b,&diff.outputs_b),
                    "differing_outputs":differing});
                break;
            }
        }
        result["elapsed_ms"] = json!(start.elapsed().as_secs_f64() * 1000.);
        Ok(result)
    }
}
