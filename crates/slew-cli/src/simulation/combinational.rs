//! Read-only document verification. Both tools hold cache and memory leases
//! for their private batch state and never open or advance a live simulator.
use super::{Bit, Category, Compilation, MemoryLease, Session, Signal, condition, value};
use crate::{Error, Result, Service};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use slew_sim::combinational::{CombinationalModel, Pin, equivalence_mismatches};
use std::{collections::BTreeMap, path::PathBuf, sync::Arc, time::Instant};
mod vectors;
use vectors::{Inputs, Sweep};

const MAX_ROWS: usize = 4096;
const MAX_EVALUATED: usize = 262_144;
const DEFAULT_SAMPLES: usize = 16_384;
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
    #[serde(default)]
    strategy: Strategy,
    #[serde(default)]
    four_state_corners: bool,
    #[serde(default, deserialize_with = "crate::supplied")]
    max_evaluated: Option<usize>,
    #[serde(default)]
    plan_only: bool,
    #[serde(default, deserialize_with = "crate::supplied")]
    vectors: Option<Vec<Vector>>,
    #[serde(default, deserialize_with = "crate::supplied")]
    max_rows: Option<usize>,
    #[serde(default)]
    rows: Rows,
    #[serde(default, deserialize_with = "crate::supplied")]
    issues: Option<Vec<String>>,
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
    #[serde(default)]
    strategy: Strategy,
    #[serde(default)]
    four_state_corners: bool,
    #[serde(default, deserialize_with = "crate::supplied")]
    max_evaluated: Option<usize>,
    #[serde(default)]
    plan_only: bool,
    #[serde(default, deserialize_with = "crate::supplied")]
    samples: Option<usize>,
    #[serde(default, deserialize_with = "crate::supplied")]
    seed: Option<u64>,
    #[serde(default, deserialize_with = "crate::supplied")]
    vectors: Option<Vec<Vector>>,
    #[serde(default, rename = "match")]
    matching: Matching,
    #[serde(default, deserialize_with = "crate::supplied")]
    pin_map: Option<Map>,
    #[serde(default, deserialize_with = "crate::supplied")]
    max_counterexamples: Option<usize>,
}

type Map = serde_json::Map<String, Value>;

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Rows {
    #[default]
    All,
    Abnormal,
}

#[derive(Debug, Default, Deserialize, Serialize, PartialEq, Eq, Clone, Copy)]
#[serde(rename_all = "snake_case")]
enum Strategy {
    #[default]
    Binary,
    Sampled,
    Vectors,
}

#[derive(Debug, Default, Deserialize, Serialize, PartialEq, Eq, Clone, Copy)]
#[serde(rename_all = "snake_case")]
enum Matching {
    #[default]
    Labels,
    Order,
    Explicit,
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
        let template = compilation.template.as_ref().map_err(|e| {
            let mut error = Error::new("not_combinational", e);
            error.details =
                json!({"circuit":root,"path":[],"component":null,"reason":"invalid_hierarchy"});
            error
        })?;
        let model = CombinationalModel::with_probe_fallback(template)
            .map_err(|e| {
                let mut error=Error::new("not_combinational",&e);
                let mut def=definition;
                for &id in &e.path {
                    if let Some(slew_core::Kind::Subcircuit(child))=def.circuit.component(id).map(|c|c.kind){
                        def=doc.project.circuit(child).expect("validated hierarchy");
                    }
                }
                let kind=e.component.and_then(|id|def.circuit.component(id)).map(|c|c.kind.name());
                error.details=json!({"root":root,"circuit":def.id,"path":e.path,"component":e.component,"kind":kind,"reason":e.to_string()});
                error
            })?;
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

    fn admit(&self, service: &Service, other: Option<&Self>, rows: usize) -> Result<MemoryLease> {
        // Reserve the bounded materialized output as well as evaluator scratch.
        let inputs = self.model.inputs();
        let row_bytes = inputs
            .iter()
            .chain(self.model.outputs())
            .chain(other.into_iter().flat_map(|b| b.model.outputs()))
            .map(|pin| 512 + pin.label.len())
            .sum::<usize>()
            + 256;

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

fn match_pins(
    a: &[Pin],
    b: &[Pin],
    direction: &str,
    mode: Matching,
    mapping: &mut Map,
) -> Result<Vec<usize>> {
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
    if mode == Matching::Explicit {
        let left = keys(a);
        let right = keys(b);
        let mut names = BTreeMap::new();
        for (i, key) in right.into_iter().enumerate() {
            names.insert(key, i);
            names.insert(b[i].id.to_string(), i);
        }
        let mut seen = std::collections::BTreeSet::new();
        return left
            .into_iter()
            .enumerate()
            .map(|(i, key)| {
                let dst = mapping
                    .remove(&key)
                    .or_else(|| mapping.remove(&a[i].id.to_string()))
                    .ok_or_else(|| mismatch("incomplete pin_map"))?;
                let name = match dst {
                    Value::String(s) => s,
                    Value::Number(n) if n.is_u64() => n.to_string(),
                    _ => return Err(mismatch("expected a label or ID")),
                };
                let &j = names
                    .get(&name)
                    .ok_or_else(|| mismatch("unknown mapped pin"))?;
                if !seen.insert(j) || b[j].bits != a[i].bits {
                    return Err(mismatch("duplicate target or width mismatch"));
                }
                Ok(j)
            })
            .collect();
    }
    if mode == Matching::Labels && a.iter().chain(b).any(|p| p.label.trim().is_empty()) {
        return Err(mismatch("blank label"));
    }
    let by_order = mode == Matching::Order;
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

impl Rows {
    fn matches(&self, out: &[Signal], issues: &[String]) -> bool {
        matches!(self, Self::All)
            || out.iter().any(|v| {
                issues
                    .iter()
                    .any(|k| v.contains(if k == "x" { Bit::Unknown } else { Bit::Error }))
            })
    }
}

impl TruthTable {
    pub(crate) fn execute(self, service: &Service, doc: &Session) -> Result<Value> {
        let issues = self.issues.unwrap_or_else(|| vec!["x".into(), "e".into()]);
        if issues.is_empty() || issues.iter().any(|s| !matches!(s.as_str(), "x" | "e")) {
            return Err(Error::invalid("Use x or e for truth table issues."));
        }
        let max_rows = self.max_rows.unwrap_or(1024);
        if !(1..=MAX_ROWS).contains(&max_rows) {
            return Err(Error::invalid("max_rows must be in 1..=4096."));
        }
        if self.strategy == Strategy::Sampled {
            return Err(Error::invalid("Truth tables require binary or vectors."));
        }
        let row_limit = matches!(self.rows, Rows::All).then_some(max_rows);
        let max_evaluated = self.max_evaluated.or(row_limit).unwrap_or(MAX_EVALUATED);
        let mut a = Design::compile(service, doc, self.circuit.as_ref())?;
        let inputs = Inputs::new(a.model.inputs(), self.fixed_inputs)?;
        let mut sweep = Sweep::new(
            &inputs,
            self.strategy,
            self.vectors.as_deref(),
            None,
            None,
            self.four_state_corners,
        )?;
        let mut result = sweep.plan(&a.model, None, max_evaluated, row_limit, self.plan_only)?;
        result["session_id"] = self.session.into();
        result["circuit"] = a.info.take();
        result["max_rows"] = max_rows.into();
        result["input_pins"] = pin_list(a.model.inputs());
        result["output_pins"] = pin_list(a.model.outputs());
        if a.model.uses_probes() {
            result["output_probes"] = result["output_pins"].take();
            result["output_pins"] = json!([]);
        }
        if self.plan_only {
            return Ok(result);
        }
        let count = sweep.len();
        let _lease = a.admit(service, None, count.min(max_rows))?;
        let mut evaluator = a.model.evaluator();
        let output_keys = keys(a.model.outputs());
        let mut rows = Vec::with_capacity(count.min(max_rows));
        let mut truncated = false;
        let mut columns = inputs.columns();
        for start in (0..count).step_by(LANES) {
            let n = LANES.min(count - start);
            for lane in 0..n {
                sweep.fill(&mut columns, lane, start + lane)?;
            }
            let refs: Vec<_> = columns.iter().map(Vec::as_slice).collect();
            for (lane, out) in evaluator.eval_batch(&refs, n).iter().enumerate() {
                if self.rows.matches(out, &issues) {
                    if rows.len() == max_rows {
                        truncated = true;
                        continue;
                    }
                    rows.push(json!({"inputs":inputs.row(&columns,lane),"outputs":output_map(&output_keys,out)}));
                }
            }
        }
        result["evaluated_vectors"] = count.into();
        result["returned_rows"] = rows.len().into();
        result["truncated"] = truncated.into();
        result["rows"] = Value::Array(rows);
        Ok(result)
    }
}

impl Equivalence {
    pub(crate) fn execute(self, service: &Service, doc: &Session) -> Result<Value> {
        let mode = self.matching;
        let mut response = self.compare(service, doc);
        match &mut response {
            Ok(data) => data["match"] = json!(mode),
            Err(error) => error.details["match"] = json!(mode),
        }
        response
    }

    fn compare(self, service: &Service, doc: &Session) -> Result<Value> {
        let start = Instant::now();
        if self.other_path.is_none() && self.circuit_b.is_none() {
            return Err(Error::invalid("Supply circuit_b or other_path."));
        }
        let max_examples = self.max_counterexamples.unwrap_or(1);
        if !(1..=256).contains(&max_examples)
            || (self.matching == Matching::Explicit) != self.pin_map.is_some()
        {
            return Err(Error::invalid(
                "Use 1..=256 counterexamples and supply pin_map exactly for explicit matching.",
            ));
        }
        let other = self
            .other_path
            .map(|path| {
                let path = service.resolve_path(&path)?;
                if slew_file::ProjectFormat::from_extension(&path).is_none() {
                    return Err(Error::invalid(
                        "other_path must name a .lrs or .circ project.",
                    ));
                }
                Session::open(&path, Default::default(), &service.cache)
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
        if self.matching == Matching::Labels {
            for design in [&a, &b] {
                let inputs: std::collections::BTreeSet<_> =
                    design.model.inputs().iter().map(|pin| &pin.label).collect();
                if design
                    .model
                    .outputs()
                    .iter()
                    .any(|pin| inputs.contains(&pin.label))
                {
                    return Err(Error::new(
                        "interface_mismatch",
                        "Duplicate label across input and output pins.",
                    ));
                }
            }
        }
        let mut mapping = self.pin_map.unwrap_or_default();
        let mut pairs = json!({});
        let mut pair = |direction: &str, left: &[Pin], right: &[Pin]| {
            let group = format!("{direction}s");
            let nested = mapping.get(&group).is_some_and(Value::is_object);
            let order = if nested {
                let mut subset = mapping.remove(&group).unwrap();
                let map = subset.as_object_mut().unwrap();
                let order = match_pins(left, right, direction, self.matching, map)?;
                if !map.is_empty() {
                    return Err(Error::invalid("Unused pin_map entry."));
                }
                order
            } else {
                match_pins(left, right, direction, self.matching, &mut mapping)?
            };
            let (ka, kb) = (keys(left), keys(right));
            pairs[group]=order.iter().enumerate().map(|(i,&j)|json!({"a":ka[i],"b":kb[j],"id_a":left[i].id,"id_b":right[j].id,"bits":left[i].bits})).collect();
            Ok(order)
        };
        let input_order = pair("input", a.model.inputs(), b.model.inputs())?;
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
        let output_order = pair("output", a.model.outputs(), b.model.outputs())?;
        if !mapping.is_empty() {
            return Err(Error::invalid("Unused pin_map entry."));
        }
        let inputs = Inputs::new(a.model.inputs(), self.fixed_inputs)?;
        let mut sweep = Sweep::new(
            &inputs,
            self.strategy,
            self.vectors.as_deref(),
            self.samples,
            self.seed,
            self.four_state_corners,
        )?;
        let mut result = sweep.plan(
            &a.model,
            Some(&b.model),
            self.max_evaluated.unwrap_or(MAX_EVALUATED),
            None,
            self.plan_only,
        )?;
        result["session_id"] = self.session.into();
        result["circuit_a"] = a.info.take();
        result["circuit_b"] = b.info.take();
        result["pairings"] = pairs;
        if self.plan_only {
            return Ok(result);
        }
        let count = sweep.len();
        let _lease = a.admit(service, Some(&b), 2 * max_examples.min(count) + 1)?;
        let (mut left, mut right) = (a.model.evaluator(), b.model.evaluator());
        let mut columns = inputs.columns();
        let mut evaluated = count;
        let mut examples = vec![];
        let keys_a = keys(a.model.outputs());
        let keys_b = keys(b.model.outputs());
        'sweep: for base in (0..count).step_by(LANES) {
            let n = LANES.min(count - base);
            for lane in 0..n {
                sweep.fill(&mut columns, lane, base + lane)?;
            }
            let refs: Vec<_> = columns.iter().map(Vec::as_slice).collect();
            for diff in equivalence_mismatches(
                &mut left,
                &mut right,
                &refs,
                n,
                &input_order,
                &output_order,
                max_examples - examples.len(),
            ) {
                let mut differing = vec![];
                let mut differences = vec![];
                for (i, &j) in output_order.iter().enumerate() {
                    let (x, y) = (diff.outputs_a[i], diff.outputs_b[j]);
                    if x != y {
                        differing.push(&keys_a[i]);
                        let indices: Vec<_> =
                            (0..x.width()).filter(|&k| x.bit(k) != y.bit(k)).collect();
                        differences
                            .push(json!({"a":keys_a[i],"b":keys_b[j],"bit_indices":indices}));
                    }
                }
                let index = base + diff.lane;
                let mut example = json!({"inputs":inputs.row(&columns,diff.lane),"outputs_a":output_map(&keys_a,&diff.outputs_a),"outputs_b":output_map(&keys_b,&diff.outputs_b),"differing_outputs":differing});
                if examples.is_empty() {
                    result["counterexample"] = example.clone();
                }
                example["differences"] = differences.into();
                example["vector_index"] = index.into();
                examples.push(example);
                if examples.len() == max_examples {
                    evaluated = index + 1;
                    break 'sweep;
                }
            }
        }
        result["equivalent"] = examples.is_empty().into();
        result["proof"] = match (examples.is_empty(), self.strategy) {
            (false, _) => "counterexample",
            (true, Strategy::Binary) => "exhaustive",
            (true, Strategy::Sampled) => "sampled",
            (true, Strategy::Vectors) => "vectors",
        }
        .into();
        result["evaluated_vectors"] = evaluated.into();
        result["vector_counts"] = sweep.counts(evaluated);
        result["counterexamples"] = examples.into();
        result["elapsed_ms"] = json!(start.elapsed().as_secs_f64() * 1000.);
        Ok(result)
    }
}
