//! Compile the bounded JSON predicate tree once. Every edge detector samples every boundary.
use super::{Bit, Port, ProjectSimulator, Scope, Signal};
use crate::{Error, Result};
use serde_json::Value;
use slew_core::Project;

pub(crate) const MAX_DEPTH: usize = 8;
pub(crate) const MAX_PREDICATES: usize = 64;

pub(super) enum Condition<'p> {
    All(Vec<Self>),
    Any(Vec<Self>),
    Test {
        port: Port<'p>,
        test: Test,
        observed: Signal,
        previous: Option<Signal>,
        matched: bool,
    },
}

pub(super) enum Test {
    Equal(Signal, bool),
    Less(u32),
    LessEqual(u32),
    Greater(u32),
    GreaterEqual(u32),
    Contains(Bit),
    Known,
    Changed(Signal),
    Edge { previous: Bit, to: Bit },
}

pub(super) fn operand(value: &Value, width: u8) -> Result<Signal> {
    if let Some(text) = value.as_str()
        && !text.starts_with("0x")
        && text.contains(['X', 'E'])
    {
        let bits = text.strip_prefix("0b").unwrap_or(text);
        if bits.len() != usize::from(width)
            || !bits.bytes().all(|b| matches!(b, b'0' | b'1' | b'X' | b'E'))
        {
            return Err(Error::invalid(
                "A four-state pattern must have one 0, 1, X or E per signal bit.",
            ));
        }
        return Ok(Signal::from_bits(bits.bytes().rev().map(|b| match b {
            b'0' => Bit::Zero,
            b'1' => Bit::One,
            b'X' => Bit::Unknown,
            _ => Bit::Error,
        })));
    }
    super::word(value, width).map(|n| Signal::known(width, n))
}

impl Test {
    pub(super) fn compile(op: &str, value: Option<&Value>, initial: Signal) -> Result<Self> {
        if let Some(value) = value {
            let expected = operand(value, initial.width())?;
            let number = || {
                expected
                    .number()
                    .ok_or_else(|| Error::invalid("Only eq and ne accept X or E in a pattern."))
            };
            return Ok(match op {
                "eq" | "ne" => Self::Equal(expected, op == "eq"),
                "lt" => Self::Less(number()?),
                "le" => Self::LessEqual(number()?),
                "gt" => Self::Greater(number()?),
                "ge" => Self::GreaterEqual(number()?),
                _ => {
                    return Err(Error::invalid(
                        "Only eq, ne, lt, le, gt and ge accept value.",
                    ));
                }
            });
        }
        Ok(match op {
            "has_x" => Self::Contains(Bit::Unknown),
            "has_e" => Self::Contains(Bit::Error),
            "is_known" => Self::Known,
            "changed" => Self::Changed(initial),
            "rising" | "falling" if initial.width() == 1 => Self::Edge {
                previous: initial.bit(0),
                to: if op == "rising" { Bit::One } else { Bit::Zero },
            },
            "rising" | "falling" => return Err(Error::invalid("Edges require a one-bit target.")),
            _ => {
                return Err(Error::invalid(
                    "Unknown predicate op or missing comparison value.",
                ));
            }
        })
    }

    pub(super) fn sample(&mut self, current: Signal) -> bool {
        match self {
            Self::Equal(expected, equal) => (current == *expected) == *equal,
            Self::Less(n) => current.number().is_some_and(|v| v < *n),
            Self::LessEqual(n) => current.number().is_some_and(|v| v <= *n),
            Self::Greater(n) => current.number().is_some_and(|v| v > *n),
            Self::GreaterEqual(n) => current.number().is_some_and(|v| v >= *n),
            Self::Contains(bit) => current.contains(*bit),
            Self::Known => current.width() > 0 && current.number().is_some(),
            Self::Changed(previous) => std::mem::replace(previous, current) != current,
            Self::Edge { previous, to } => {
                let from = if *to == Bit::One { Bit::Zero } else { Bit::One };
                std::mem::replace(previous, current.bit(0)) == from && current.bit(0) == *to
            }
        }
    }
}

impl<'p> Condition<'p> {
    pub fn compile(
        project: &'p Project,
        sim: &ProjectSimulator,
        scope: &Scope<'p>,
        spec: &Value,
        depth: usize,
        remaining: &mut usize,
    ) -> Result<Self> {
        if depth > MAX_DEPTH || *remaining == 0 {
            return Err(Error::invalid(
                "until is limited to 8 levels and 64 predicates.",
            ));
        }
        let obj = spec
            .as_object()
            .ok_or_else(|| Error::invalid("Expected an until predicate object."))?;
        if let Some(group) = obj.get("all").or_else(|| obj.get("any")) {
            let children = group
                .as_array()
                .filter(|v| obj.len() == 1 && !v.is_empty() && v.len() <= *remaining)
                .ok_or_else(|| {
                    Error::invalid(
                        "Expected one nonempty all or any array within the predicate budget.",
                    )
                })?;
            let tests = children
                .iter()
                .map(|item| Self::compile(project, sim, scope, item, depth + 1, remaining))
                .collect::<Result<_>>()?;
            return Ok(if obj.contains_key("all") {
                Self::All(tests)
            } else {
                Self::Any(tests)
            });
        }
        *remaining -= 1;
        if !obj.contains_key("target")
            || obj
                .keys()
                .any(|k| !matches!(k.as_str(), "target" | "op" | "value"))
        {
            return Err(Error::invalid("Expected target, op and optional value."));
        }
        let op = spec["op"]
            .as_str()
            .ok_or_else(|| Error::invalid("Missing predicate op."))?;
        let port = Port::resolve(project, sim, scope, &spec["target"])?;
        let test = Test::compile(op, obj.get("value"), port.read(sim))?;
        Ok(Self::Test {
            observed: port.read(sim),
            previous: None,
            port,
            test,
            matched: false,
        })
    }

    // Project only the final observation. Sampling again would consume
    // the edge detector and change the result for temporal predicates.
    pub fn deadline(
        &self,
        spec: &Value,
        ticks: u64,
        advanced: u64,
        matched: bool,
        required: bool,
    ) -> Value {
        let mut leaves = Vec::new();
        self.leaves(spec, &mut leaves);
        let matched_leaves: Vec<_> = leaves
            .iter()
            .enumerate()
            .filter_map(|(i, l)| (l["matched"] == true).then_some(i))
            .collect();
        serde_json::json!({"ticks":ticks,"ticks_advanced":advanced,"matched":matched,
            "expired":!matched && advanced==ticks,"require_match":required,
            "matched_leaves":matched_leaves,"leaves":leaves})
    }

    fn leaves(&self, spec: &Value, leaves: &mut Vec<Value>) {
        match self {
            Self::All(children) | Self::Any(children) => {
                let items = spec.get("all").unwrap_or(&spec["any"]).as_array().unwrap();
                for (child, item) in children.iter().zip(items) {
                    child.leaves(item, leaves);
                }
            }
            Self::Test {
                port,
                observed,
                previous,
                matched,
                ..
            } => {
                let mut leaf = port.resolved();
                leaf["predicate"] = spec.clone();
                leaf["observed"] = super::value(*observed);
                leaf["previous"] = previous.map(super::value).unwrap_or(Value::Null);
                leaf["matched"] = (*matched).into();
                leaves.push(leaf);
            }
        }
    }

    pub fn sample(&mut self, sim: &ProjectSimulator) -> bool {
        // Deliberately avoid short-circuiting so edge history never skips a tick.
        match self {
            Self::All(children) => children
                .iter_mut()
                .fold(true, |result, child| result & child.sample(sim)),
            Self::Any(children) => children
                .iter_mut()
                .fold(false, |result, child| result | child.sample(sim)),
            Self::Test {
                port,
                test,
                observed,
                previous,
                matched,
            } => {
                *previous = Some(*observed);
                *observed = port.read(sim);
                *matched = test.sample(*observed);
                *matched
            }
        }
    }
}
