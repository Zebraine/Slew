//! Layer the condensation graph, then alternate left and right barycenter sweeps.
use super::{
    Circuit, Component, ConnectivitySource, Id, Kind, LayoutError, Parts, Port, Result, Rules,
};
use std::collections::{BTreeMap, BTreeSet};

type Edges = BTreeMap<Id, BTreeSet<Id>>;
pub(super) struct Order {
    pub columns: Vec<Vec<Id>>,
    pub ties: BTreeMap<Id, Port>,
    forward: Edges,
    level: BTreeMap<Id, usize>,
}

impl Order {
    /// Edges whose forward, backward or same-level relationship has changed.
    pub fn displaced(&self, columns: &[Vec<Id>]) -> Vec<(Id, Id)> {
        let assigned: BTreeMap<_, _> = columns
            .iter()
            .enumerate()
            .flat_map(|(i, ids)| ids.iter().map(move |&id| (id, i)))
            .collect();
        let mut edges = Vec::new();
        for (&from, targets) in &self.forward {
            for &to in targets {
                if let (Some(a), Some(b)) = (assigned.get(&from), assigned.get(&to))
                    && a.cmp(b) != self.level[&from].cmp(&self.level[&to])
                {
                    edges.push((from, to));
                }
            }
        }
        edges
    }
}

fn input(p: &Component) -> bool {
    matches!(
        p.kind,
        Kind::Button | Kind::Clock | Kind::Switch | Kind::DipSwitch
    ) || p.kind == Kind::Pin && !p.output
}

fn output(p: &Component) -> bool {
    matches!(
        p.kind,
        Kind::Probe | Kind::Led | Kind::LedBar | Kind::Breakpoint | Kind::HexDisplay
    ) || p.kind == Kind::Pin && p.output
}

// Iterative Kosaraju avoids recursion even on a full sheet of chained gates.
// The second traversal visits SCCs in topological order, so predecessors
// outside the current SCC already have their final levels.
fn levels(parts: &Parts, forward: &Edges, backward: &Edges) -> BTreeMap<Id, usize> {
    let mut seen = BTreeSet::new();
    let mut finish = Vec::new();
    for &root in forward.keys() {
        let mut stack = vec![(root, false)];
        while let Some((id, done)) = stack.pop() {
            if done {
                finish.push(id);
            } else if seen.insert(id) {
                stack.push((id, true));
                stack.extend(forward[&id].iter().map(|&next| (next, false)));
            }
        }
    }
    let mut result = BTreeMap::new();
    for root in finish.into_iter().rev() {
        if !seen.remove(&root) {
            continue;
        }
        let mut level = usize::from(!input(parts[&root]));
        let mut group = vec![root];
        let mut i = 0;
        while i < group.len() {
            for &prev in &backward[&group[i]] {
                if let Some(&n) = result.get(&prev) {
                    level = level.max(n + 1);
                } else if seen.remove(&prev) {
                    group.push(prev);
                }
            }
            i += 1;
        }
        for id in group {
            result.insert(id, level);
        }
    }
    result
}

pub(super) fn order(
    c: &Circuit,
    parts: &Parts,
    rules: &Rules,
    source: ConnectivitySource,
    nets: Option<&[Vec<Port>]>,
) -> Result<Order> {
    let inferred;
    let nets = match source {
        ConnectivitySource::Explicit => nets.expect("validated explicit nets"),
        ConnectivitySource::None => &[],
        ConnectivitySource::Physical | ConnectivitySource::ContactsOnly => {
            let graph = if source == ConnectivitySource::Physical {
                c.connectivity()
            } else {
                c.connectivity_with(&[])
            };
            let mut groups = vec![vec![]; graph.net_count];
            for t in graph.terminals {
                groups[t.net].push((t.component.id, t.index));
            }
            inferred = groups;
            &inferred[..]
        }
    };
    let mut forward: Edges = parts
        .values()
        .filter(|p| !rules.0[&p.id].keep && !rules.0[&p.id].header)
        .map(|p| (p.id, BTreeSet::new()))
        .collect();
    let mut backward = forward.clone();
    let mut ties = BTreeMap::new();
    let mut used = BTreeSet::new();
    let counts: BTreeMap<_, _> = parts
        .values()
        .map(|p| (p.id, p.local_ports().len()))
        .collect();
    for (i, group) in nets.iter().enumerate() {
        if source == ConnectivitySource::Explicit && !(2..=64).contains(&group.len()) {
            return Err(LayoutError::new(
                format!("nets[{i}]"),
                "Layout nets require 2 to 64 endpoints.",
            ));
        }
        let mut drivers = Vec::new();
        let mut sinks = Vec::new();
        for (j, &(id, index)) in group.iter().enumerate() {
            if !counts.get(&id).is_some_and(|&n| index < n) || !used.insert((id, index)) {
                return Err(rules.error(
                    format!("nets[{i}][{j}]"),
                    "Invalid or repeated layout endpoint.",
                    &[id],
                ));
            }
            if parts[&id].drives_port(index) {
                drivers.push(id);
            } else if !input(parts[&id]) {
                sinks.push((id, index));
            }
        }
        drivers.sort_unstable();
        drivers.dedup();
        let Some(&first) = drivers.first() else {
            continue;
        };
        if group.len() == 2
            && sinks.len() == 1
            && matches!(
                parts[&first].kind,
                Kind::Constant | Kind::Ground | Kind::Power
            )
            && !rules.0[&first].pinned
        {
            ties.insert(first, sinks[0]);
        }
        // Represent a shared driver bus as a star, avoiding a quadratic
        // product of drivers and consumers. Root inputs stay in column zero.
        let mut edge = |a, b| {
            forward.get_mut(&a).unwrap().insert(b);
            backward.get_mut(&b).unwrap().insert(a);
        };
        let hub = drivers
            .iter()
            .copied()
            .find(|id| !input(parts[id]))
            .unwrap_or(first);
        for id in drivers {
            if id != hub && !input(parts[&hub]) {
                edge(id, hub);
                if !input(parts[&id]) {
                    edge(hub, id);
                }
            }
        }
        for (sink, _) in sinks {
            edge(hub, sink);
        }
    }
    let mut level = levels(parts, &forward, &backward);
    let last = 1 + level
        .iter()
        .filter(|(id, _)| !output(parts[id]))
        .map(|(_, n)| *n)
        .max()
        .unwrap_or(0)
        .max(1);
    let mut columns = vec![vec![]; last + 1];
    for (&id, n) in &mut level {
        if output(parts[&id]) {
            *n = last;
        }
        columns[*n].push(id);
    }
    let mut rank: BTreeMap<Id, usize> = columns
        .iter()
        .flat_map(|col| col.iter().enumerate().map(|(i, &id)| (id, i)))
        .collect();
    for pass in 0..4 {
        let right = pass % 2 == 0;
        let edges = if right { &backward } else { &forward };
        for i in 0..=last {
            let n = if right { i } else { last - i };
            let column = &mut columns[n];
            column.sort_by_cached_key(|&id| {
                let mut sum = 0u64;
                let mut count = 0;
                for other in &edges[&id] {
                    if level[other] != n {
                        sum += rank[other] as u64;
                        count += 1;
                    }
                }
                // Fixed point gives distinct ranks for all practical fan-outs.
                let center = (sum << 16)
                    .checked_div(count)
                    .unwrap_or((rank[&id] as u64) << 16);
                (center, id)
            });
            for (i, &id) in column.iter().enumerate() {
                rank.insert(id, i);
            }
        }
    }
    Ok(Order {
        columns,
        ties,
        forward,
        level,
    })
}
