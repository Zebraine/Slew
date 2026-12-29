//! Bounded hints for a missing label. Hints never retarget a request.
use super::target::{MAX_DEPTH, Scope};
use serde_json::{Value, json};
use slew_core::{AgentIdKind, CircuitDefinition, Component, Kind, Project};
use std::collections::VecDeque;

const MAX_RESULTS: usize = 8;
const MAX_VISITS: usize = 16_384;
const MAX_BYTES: usize = 256;

// A single inserted, removed, replaced or transposed character. Compare
// suffixes after the common prefix without building an edit-distance matrix.
fn close(left: &str, right: &str) -> bool {
    let (mut a, mut b) = (left.chars(), right.chars());
    loop {
        let (x, y) = (a.next(), b.next());
        if x != y || x.is_none() {
            return a.as_str() == b.as_str()
                || a.clone().eq(y.into_iter().chain(b.clone()))
                || b.clone().eq(x.into_iter().chain(a.clone()))
                || (a.next() == y && b.next() == x && a.eq(b));
        }
    }
}

fn segment(def: &CircuitDefinition, part: &Component) -> String {
    let label = part.label.trim();
    let label = if label.is_empty() {
        part.interface.name.trim()
    } else {
        label
    };
    if label.is_empty() || label.len() > MAX_BYTES || label.contains('/') {
        AgentIdKind::Component.encode(def.circuit.agent_ids.items[&part.id])
    } else {
        label.to_owned()
    }
}

pub(super) fn find(
    project: &Project,
    scope: &Scope<'_>,
    name: &str,
    kind: Option<&str>,
) -> Vec<Value> {
    if name.len() > MAX_BYTES {
        return vec![];
    }
    let name = name.to_lowercase();
    let prefix: Vec<_> = scope
        .chain
        .iter()
        .map(|(def, part)| segment(def, part))
        .collect();
    let mut queue = VecDeque::from([(scope.def, prefix)]);
    let mut remaining = MAX_VISITS;
    let mut exact = Vec::new();
    let mut nearby = Vec::new();
    'search: while let Some((def, path)) = queue.pop_front() {
        for part in &def.circuit.components {
            if remaining == 0 {
                break 'search;
            }
            remaining -= 1;
            if path.len() < MAX_DEPTH
                && let Kind::Subcircuit(child) = part.kind
                && let Some(child) = project.circuit(child)
            {
                let mut next = path.clone();
                next.push(segment(def, part));
                queue.push_back((child, next));
            }
            let label = part.label.trim();
            if label.is_empty()
                || label.len() > MAX_BYTES
                || kind.is_some_and(|k| k != part.kind.name())
            {
                continue;
            }
            let lower = label.to_lowercase();
            let results = if lower == name {
                &mut exact
            } else if path.len() == scope.path.len()
                && nearby.len() < MAX_RESULTS
                && close(&lower, &name)
            {
                &mut nearby
            } else {
                continue;
            };
            let target = path
                .iter()
                .map(String::as_str)
                .chain([label])
                .collect::<Vec<_>>()
                .join("/");
            results
                .push(json!({"path":path,"label":label,"kind":part.kind.name(),"target":target}));
            if exact.len() == MAX_RESULTS {
                break 'search;
            }
        }
    }
    exact.extend(nearby.into_iter().take(MAX_RESULTS - exact.len()));
    exact
}
