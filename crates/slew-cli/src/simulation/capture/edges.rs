//! A second retention limit for sparse watches. Reuse the frame's sample
//! and keep raw words until the caller asks for a projection.
use super::{Port, Project, Signal, Stamp, Terminal};
use serde::{Serialize, Serializer};
use std::{
    collections::{BTreeMap, VecDeque},
    fmt::Write,
};

#[derive(Clone)]
pub(super) struct Options {
    pub max_edges: usize,
    pub include_table: bool,
    pub names: Box<[Box<str>]>,
}

pub(super) fn token(value: &str) -> bool {
    (1..=32).contains(&value.chars().count())
        && value
            .chars()
            .all(|c| c.is_alphanumeric() || "_-.:".contains(c))
}

pub(super) fn display_names(
    ports: &[Port<'_>],
    aliases: &BTreeMap<usize, String>,
) -> crate::Result<Box<[Box<str>]>> {
    let mut labels = BTreeMap::new();
    for p in ports {
        *labels.entry(p.component.label.trim()).or_insert(0) += 1;
    }
    let mut counts = BTreeMap::new();
    let mut names = Vec::with_capacity(ports.len());
    for (index, p) in ports.iter().enumerate() {
        let label = p.component.label.trim();
        let name = if let Some(alias) = aliases.get(&index) {
            alias.clone()
        } else if !token(label) {
            format!("#{index}")
        } else if labels[label] > 1 || p.component.local_ports().len() > 1 {
            match p.component.port_name(p.port) {
                Some(port) if token(&port) => format!("{label}.{port}"),
                _ => format!("#{index}"),
            }
        } else {
            label.to_owned()
        };
        *counts.entry(name.clone()).or_insert(0) += 1;
        names.push(name.into_boxed_str());
    }
    for (index, name) in names.iter_mut().enumerate() {
        if counts[name.as_ref()] > 1 {
            if aliases.contains_key(&index) {
                return Err(crate::Error::invalid(format!(
                    "Capture alias {name} conflicts with another display name."
                )));
            }
            *name = format!("#{index}").into_boxed_str();
        }
    }
    Ok(names.into_boxed_slice())
}

#[derive(Clone)]
pub(super) struct Recorder {
    pub options: Options,
    initial_stamp: Stamp,
    initial_values: Box<[Signal]>,
    last_values: Box<[Signal]>,
    transition_counts: Box<[u64]>,
    boundaries_observed: u64,
    total_edges: u64,
    pub dropped_edges: u64,
    pub events: VecDeque<EdgeEvent>,
}

fn binary<S: Serializer>(value: &Signal, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(&value.binary())
}

#[derive(Clone, Serialize)]
pub(super) struct SignalEdge {
    pub signal: usize,
    #[serde(serialize_with = "binary")]
    pub before: Signal,
    #[serde(serialize_with = "binary")]
    pub after: Signal,
}

#[derive(Clone, Serialize)]
pub(super) struct EdgeEvent {
    #[serde(flatten)]
    pub stamp: Stamp,
    pub changes: Box<[SignalEdge]>,
}

#[derive(Serialize)]
struct EdgeSignalSummary<'a> {
    index: usize,
    #[serde(flatten)]
    terminal: &'a Terminal,
    display_name: &'a str,
    label: &'a str,
    port_name: String,
    bits: u8,
    #[serde(serialize_with = "binary")]
    initial: Signal,
    #[serde(rename = "final", serialize_with = "binary")]
    last: Signal,
    transitions: u64,
}

#[derive(Serialize)]
pub(super) struct EdgeSummary<'a> {
    signals: Vec<EdgeSignalSummary<'a>>,
    initial_stamp: Stamp,
    events: &'a VecDeque<EdgeEvent>,
    boundaries_observed: u64,
    total_edges: u64,
    retained_edges: usize,
    dropped_edges: u64,
    max_edges: usize,
    truncated: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    table: Option<String>,
}

impl Recorder {
    pub fn new(options: Options, stamp: Stamp, initial: &[Signal]) -> Self {
        Self {
            options,
            initial_stamp: stamp,
            initial_values: initial.into(),
            last_values: initial.into(),
            transition_counts: vec![0; initial.len()].into_boxed_slice(),
            boundaries_observed: 1,
            total_edges: 0,
            dropped_edges: 0,
            events: VecDeque::new(),
        }
    }

    fn retained_edges(&self) -> usize {
        (self.total_edges - self.dropped_edges) as usize
    }

    pub fn estimated_bytes(&self) -> usize {
        size_of::<Self>()
            + size_of_val(&*self.initial_values)
            + size_of_val(&*self.last_values)
            + size_of_val(&*self.transition_counts)
            + self.events.capacity() * size_of::<EdgeEvent>()
            + self.retained_edges() * size_of::<SignalEdge>()
    }

    pub fn push(&mut self, stamp: Stamp, values: &[Signal]) {
        self.boundaries_observed += 1;
        let mut changes = Vec::new();
        for (signal, &after) in values.iter().enumerate() {
            let before = self.last_values[signal];
            if before == after {
                continue;
            }
            self.last_values[signal] = after;
            self.transition_counts[signal] += 1;
            self.total_edges += 1;
            if changes.len() < self.options.max_edges {
                changes.push(SignalEdge {
                    signal,
                    before,
                    after,
                });
            } else {
                // The new boundary alone exceeds the cap. Keep its watch-order prefix.
                self.dropped_edges += 1;
            }
        }
        if changes.is_empty() {
            return;
        }
        while self.retained_edges() > self.options.max_edges {
            let oldest = self.events.pop_front().unwrap();
            self.dropped_edges += oldest.changes.len() as u64;
        }
        self.events.push_back(EdgeEvent {
            stamp,
            changes: changes.into_boxed_slice(),
        });
    }

    pub fn summary<'a>(&'a self, project: &'a Project, watch: &'a [Terminal]) -> EdgeSummary<'a> {
        let signals: Vec<_> = watch
            .iter()
            .enumerate()
            .map(|(index, terminal)| {
                let component = project
                    .circuit(terminal.circuit)
                    .and_then(|def| def.circuit.component(terminal.component))
                    .expect("capture plan shares the project topology");
                EdgeSignalSummary {
                    index,
                    terminal,
                    display_name: &self.options.names[index],
                    label: &component.label,
                    port_name: component.port_name(terminal.port).unwrap_or_default(),
                    bits: self.initial_values[index].width(),
                    initial: self.initial_values[index],
                    last: self.last_values[index],
                    transitions: self.transition_counts[index],
                }
            })
            .collect();
        EdgeSummary {
            table: self.options.include_table.then(|| self.table(&signals)),
            signals,
            initial_stamp: self.initial_stamp,
            events: &self.events,
            boundaries_observed: self.boundaries_observed,
            total_edges: self.total_edges,
            retained_edges: self.retained_edges(),
            dropped_edges: self.dropped_edges,
            max_edges: self.options.max_edges,
            truncated: self.dropped_edges != 0,
        }
    }

    fn table(&self, signals: &[EdgeSignalSummary<'_>]) -> String {
        let mut text = format!("@{} init", self.initial_stamp.tick);
        for s in signals {
            write!(text, " {}={}", s.display_name, compact(s.initial)).unwrap();
        }
        for event in &self.events {
            write!(text, "\n@{}", event.stamp.tick).unwrap();
            for edge in &event.changes {
                write!(
                    text,
                    " {}:{}->{}",
                    signals[edge.signal].display_name,
                    compact(edge.before),
                    compact(edge.after)
                )
                .unwrap();
            }
        }
        if self.dropped_edges != 0 {
            write!(
                text,
                "\n# truncated: dropped {} earlier edges",
                self.dropped_edges
            )
            .unwrap();
        }
        text
    }
}

fn compact(value: Signal) -> String {
    if value.width() > 1
        && let Some(number) = value.number()
    {
        format!("0x{number:X}")
    } else {
        value.binary()
    }
}
