//! Partition one immutable source topology. A net belongs to one child, stays
//! entirely in the parent, or has one parent link and a Pin per incident child.
use super::{Choice, Result, invalid};
use serde_json::{Value, json};
use slew_core::{Circuit, Connectivity, Id, Kind, Point, Wire};
use std::collections::{BTreeMap, BTreeSet};

#[cfg(test)]
mod tests;

pub(super) type Port = (Id, usize);
pub(super) type Partition = BTreeMap<Port, usize>;
pub(super) type Choices = BTreeMap<usize, (usize, Choice)>;

pub(super) struct Boundary {
    pub net: usize,
    pub inside: Vec<Port>,
    pub outside: Vec<Port>,
    pub bits: u8,
    pub output: bool,
    pub label: String,
    pub y: i32,
    pub drivers: Vec<Value>,
}

#[derive(Default)]
pub(super) struct Cut {
    pub selected: BTreeSet<Id>,
    pub moving: Vec<slew_core::Component>,
    pub choices: Choices,
    pub internal: Vec<Wire>,
    pub boundaries: Vec<Boundary>,
    pub child: Partition,
}

pub(super) struct CutPlan {
    pub remove: BTreeSet<Id>,
    pub parent: Partition,
    pub cuts: Vec<Cut>,
}

#[derive(Default)]
struct Net {
    groups: BTreeSet<Option<usize>>,
    drivers: BTreeSet<Option<usize>>,
    splitters: BTreeSet<Option<usize>>,
    evidence: Vec<Value>,
    pulls: Vec<Port>,
    widths: BTreeSet<u8>,
    names: BTreeSet<String>,
    terminals: Vec<(Port, i32)>,
}

impl Net {
    fn record(&mut self, remaining: &mut usize, value: Value) -> Result<()> {
        let count = self.groups.iter().flatten().count();
        *remaining = remaining.checked_sub(count).ok_or_else(|| {
            invalid("Extraction exceeds 32768 driver and pull records per transaction.")
        })?;
        self.evidence.push(value);
        Ok(())
    }
    fn boundary(
        &self,
        index: usize,
        group: usize,
        membership: &BTreeMap<Id, usize>,
        choices: &Choices,
    ) -> Result<Boundary> {
        let mut inside = vec![];
        let mut outside = vec![];
        let mut y = i32::MAX;
        for &(port, at) in &self.terminals {
            if membership.get(&port.0) == Some(&group) {
                inside.push(port);
                y = y.min(at);
            } else {
                outside.push(port);
            }
        }
        let choice = choices.get(&index);
        let error = |field: &str, message: &str| {
            let mut e = invalid(message);
            if let Some((i, _)) = choice {
                e.details["boundary_index"] = (*i).into();
                e.details["field_path"] = format!("boundaries[{i}].{field}").into();
            } else {
                e.details["field_path"] = "boundaries".into();
            }
            e.details["net_id"] = index.into();
            e.details["inside"] = json!(inside);
            e.details["outside"] = json!(outside);
            e
        };
        let declared = choice.and_then(|(_, c)| c.bits);
        if self.widths.len() > 1
            || self.widths.contains(&0)
            || declared.is_some_and(|bits| {
                !(1..=32).contains(&bits) || !self.widths.is_empty() && !self.widths.contains(&bits)
            })
        {
            let mut e = error("bits", "Incompatible widths on an extraction boundary.");
            e.code = "width_mismatch";
            e.details["widths"] = json!(self.widths);
            return Err(e);
        }
        let bits = self
            .widths
            .first()
            .copied()
            .or(declared)
            .ok_or_else(|| error("bits", "Declare bits for a cut without a known width."))?;
        let direction = choice.and_then(|(_, c)| c.output);
        let output = match (
            self.drivers.contains(&Some(group)),
            self.drivers.iter().any(|&side| side != Some(group)),
        ) {
            (true, true) => {
                return Err(error(
                    "output",
                    "Drivers on both sides require a bidirectional connection.",
                ));
            }
            (false, false) => direction
                .ok_or_else(|| error("output", "Declare output for a cut without a driver."))?,
            (inside, _) => inside,
        };
        if direction.is_some_and(|d| d != output) {
            return Err(error(
                "output",
                "Declared direction contradicts the cut drivers.",
            ));
        }
        let mut drivers = self.evidence.clone();
        for d in &mut drivers {
            if let Some(id) = d["id"].as_u64() {
                d["inside"] = (membership.get(&id) == Some(&group)).into();
            }
        }
        Ok(Boundary {
            net: index,
            inside,
            outside,
            bits,
            output,
            y,
            drivers,
            label: if self.names.len() == 1 {
                self.names.first().unwrap().clone()
            } else {
                String::new()
            },
        })
    }
}

pub(super) fn partition(
    c: &Circuit,
    topology: &Connectivity<'_>,
    membership: &BTreeMap<Id, usize>,
    mut cuts: Vec<Cut>,
    remaining: &mut usize,
    grouped: bool,
) -> Result<CutPlan> {
    let mut nets = Vec::new();
    nets.resize_with(topology.net_count, Net::default);
    let mut parent = Partition::new();
    let mut retained = BTreeSet::new();
    let mut tunnels = BTreeMap::new();
    let mut numbers = Partition::new();
    for t in &topology.terminals {
        let part = t.component;
        let group = membership.get(&part.id).copied();
        let net = &mut nets[t.net];
        let port = (part.id, t.index);
        numbers.insert(port, t.net);
        net.terminals.push((port, t.point.y));
        net.groups.insert(group);
        if let Some(i) = group {
            cuts[i].child.insert(port, t.net);
        } else {
            retained.insert(t.point);
            parent.insert(port, t.net);
        }
        if let Some(bits) = part.port_width(t.index) {
            net.widths.insert(bits);
        }
        if part.kind == Kind::Splitter {
            net.splitters.insert(group);
        }
        if part.kind == Kind::PullResistor {
            net.pulls.push(port);
        }
        if part.drives_port(t.index) || part.kind == Kind::PullResistor {
            net.drivers.insert(group);
        }
        if matches!(part.kind, Kind::Pin | Kind::Tunnel) && !part.label.trim().is_empty() {
            net.names.insert(part.label.trim().to_owned());
        }
        if part.kind == Kind::Tunnel
            && !part.label.is_empty()
            && let Some(old) = tunnels.insert(&part.label, group)
            && old != group
        {
            return Err(super::at_group(
                grouped,
                group.or(old).unwrap(),
                super::super::field_error(
                    "components",
                    "Keep all tunnels with the same label in one group or in the parent.",
                ),
            ));
        }
    }
    // Bit aliases are compiled once for all groups. Charge evidence once for
    // each boundary that will actually project it, including pull witnesses.
    for logical in slew_sim::Topology::new(c).nets() {
        let Some(first) = logical.ports.first() else {
            continue;
        };
        let index = numbers[first];
        let net = &mut nets[index];
        if net.groups.len() < 2 {
            continue;
        }
        let direct_pull = !net.pulls.is_empty();
        for (id, port) in std::mem::take(&mut net.pulls) {
            net.record(remaining, json!({"id":id,"port":port,"pull":true}))?;
        }
        for bit in 0..logical.bit_ids.len() {
            for (id, port, source_bit) in logical.drivers(bit) {
                let indirect = numbers[&(id, port)] != index;
                net.record(remaining,json!({"id":id,"port":port,"bit":bit,"source_bit":source_bit,"via_splitter":indirect}))?;
                if indirect {
                    net.drivers.extend(&net.splitters);
                }
            }
            if !direct_pull && logical.pull(bit) != slew_core::Bit::Unknown {
                net.record(
                    remaining,
                    json!({"bit":bit,"pull":true,"via_splitter":true}),
                )?;
                net.drivers.extend(&net.splitters);
            }
        }
    }
    let mut remove: BTreeSet<_> = membership.keys().copied().collect();
    let mut branches = vec![];
    for (&wire, &n) in c.wires.iter().zip(&topology.wire_nets) {
        let groups = &nets[n].groups;
        if groups.len() > 1 {
            branches.push(wire);
        } else if let Some(&Some(i)) = groups.first() {
            remove.insert(wire.id);
            cuts[i].internal.push(wire);
        }
    }
    prune(&branches, &retained, &mut remove);
    let mut contacts = 0;
    for (index, net) in nets.iter().enumerate().filter(|(_, n)| n.groups.len() > 1) {
        let mut width = None;
        let mut output = false;
        for &i in net.groups.iter().flatten() {
            contacts += net.terminals.len();
            crate::project::journal::bound(contacts, "boundary_endpoints")?;
            let b = net
                .boundary(index, i, membership, &cuts[i].choices)
                .map_err(|e| super::at_group(grouped, i, e))?;
            if width.replace(b.bits).is_some_and(|old| old != b.bits) || output && b.output {
                return Err(super::at_group(
                    grouped,
                    i,
                    super::super::field_error(
                        "boundaries",
                        "Inconsistent width or multiple outputs on a shared cut.",
                    ),
                ));
            }
            output |= b.output;
            cuts[i].boundaries.push(b);
        }
    }
    for (i, cut) in cuts.iter_mut().enumerate() {
        for (&n, (k, _)) in &cut.choices {
            if !nets[n].groups.contains(&Some(i)) || nets[n].groups.len() < 2 {
                return Err(super::at_group(
                    grouped,
                    i,
                    super::super::field_error(
                        &format!("boundaries[{k}].endpoint"),
                        "Endpoint is not on a cut net.",
                    ),
                ));
            }
        }
        name(&mut cut.boundaries);
    }
    Ok(CutPlan {
        remove,
        parent,
        cuts,
    })
}

fn name(boundaries: &mut [Boundary]) {
    boundaries.sort_by_key(|b| (b.output, b.y, b.inside[0]));
    let mut names = BTreeSet::new();
    for b in &mut *boundaries {
        if !names.insert(b.label.clone()) {
            b.label.clear();
        }
    }
    let mut counters = [0; 2];
    for b in boundaries.iter_mut().filter(|b| b.label.is_empty()) {
        let prefix = if b.output { "out" } else { "in" };
        let i = &mut counters[usize::from(b.output)];
        loop {
            b.label = format!("{prefix}_{i}");
            *i += 1;
            if names.insert(b.label.clone()) {
                break;
            }
        }
    }
}

// Source segments are normalized at all electrical junctions. Keep every
// surviving terminal (including tunnels) and peel unanchored leaves inward.
fn prune(wires: &[Wire], retained: &BTreeSet<Point>, remove: &mut BTreeSet<Id>) {
    let mut graph = BTreeMap::<Point, BTreeMap<Id, Point>>::new();
    for w in wires {
        graph.entry(w.a).or_default().insert(w.id, w.b);
        graph.entry(w.b).or_default().insert(w.id, w.a);
    }
    let mut queue: Vec<_> = graph.keys().copied().collect();
    while let Some(p) = queue.pop() {
        if retained.contains(&p) || graph[&p].len() != 1 {
            continue;
        }
        let (id, next) = graph.get_mut(&p).unwrap().pop_first().unwrap();
        graph.get_mut(&next).unwrap().remove(&id);
        remove.insert(id);
        queue.push(next);
    }
}

/// Check both directions of the correspondence. This also catches a new
/// instance landing on a foreign wire before the router sees its endpoints.
pub(super) fn verify(c: &Circuit, expected: &Partition) -> Result<()> {
    let mut old_to_new = BTreeMap::new();
    let mut new_to_old = BTreeMap::new();
    let mut seen = 0;
    for t in c.connectivity().terminals {
        let Some(&before) = expected.get(&(t.component.id, t.index)) else {
            continue;
        };
        seen += 1;
        if old_to_new.insert(before, t.net).is_some_and(|n| n != t.net)
            || new_to_old
                .insert(t.net, before)
                .is_some_and(|n| n != before)
        {
            return Err(invalid(
                "Extraction would split or short existing nets. Choose another instance position.",
            ));
        }
    }
    if seen != expected.len() {
        return Err(invalid("Extraction lost a terminal."));
    }
    Ok(())
}
