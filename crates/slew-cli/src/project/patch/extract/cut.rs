//! Partition by electrical net, then prune only dead branches of boundary trees.
use super::{Error, Result, invalid};
use serde_json::json;
use slew_core::{Circuit, Id, Kind, Point, Wire};
use std::collections::{BTreeMap, BTreeSet};

pub(super) type Port = (Id, usize);
pub(super) type Partition = BTreeMap<Port, usize>;

pub(super) struct Boundary {
    pub net: usize,
    pub inside: Vec<Port>,
    pub outside: Vec<Port>,
    pub bits: u8,
    pub output: bool,
    pub label: String,
    pub y: i32,
    pub drivers: Vec<serde_json::Value>,
}

pub(super) struct Cut {
    pub remove: BTreeSet<Id>,
    pub internal: Vec<Wire>,
    pub boundaries: Vec<Boundary>,
    pub parent: Partition,
    pub child: Partition,
}

#[derive(Default)]
struct Net {
    inside: Vec<Port>,
    outside: Vec<Port>,
    drivers: [bool; 2],
    evidence: Vec<serde_json::Value>,
    splitters: [bool; 2],
    pull: bool,
    widths: BTreeSet<u8>,
    names: BTreeSet<String>,
    y: Option<i32>,
}

impl Net {
    fn boundary(&self) -> bool {
        !self.inside.is_empty() && !self.outside.is_empty()
    }
}

pub(super) fn partition(c: &Circuit, selected: &BTreeSet<Id>, planning: bool) -> Result<Cut> {
    let topology = c.connectivity();
    let mut nets = Vec::new();
    nets.resize_with(topology.net_count, Net::default);
    let mut parent = Partition::new();
    let mut child = Partition::new();
    let mut retained = BTreeSet::new();
    let mut tunnels = BTreeMap::new();
    for t in topology.terminals {
        let part = t.component;
        let net = &mut nets[t.net];
        let inside = selected.contains(&part.id);
        let port = (part.id, t.index);
        if inside {
            net.inside.push(port);
            net.y = Some(net.y.unwrap_or(t.point.y).min(t.point.y));
            child.insert(port, t.net);
        } else {
            net.outside.push(port);
            retained.insert(t.point);
            parent.insert(port, t.net);
        }
        if let Some(bits) = part.port_width(t.index) {
            net.widths.insert(bits);
        }
        if part.kind == Kind::Splitter {
            net.splitters[usize::from(inside)] = true;
        }
        net.pull |= part.kind == Kind::PullResistor;
        if part.drives_port(t.index) || part.kind == Kind::PullResistor {
            net.drivers[usize::from(inside)] = true;
            if planning && part.kind == Kind::PullResistor {
                net.evidence
                    .push(json!({"id":part.id,"port":t.index,"inside":inside,"pull":true}));
            }
        }
        if matches!(part.kind, Kind::Pin | Kind::Tunnel) && !part.label.trim().is_empty() {
            net.names.insert(part.label.trim().to_owned());
        }
        if part.kind == Kind::Tunnel
            && !part.label.is_empty()
            && tunnels
                .insert(&part.label, inside)
                .is_some_and(|old| old != inside)
        {
            return Err(invalid(
                "Keep all tunnels with the same label on one side of the extraction.",
            ));
        }
    }

    // Splitter branches can carry a driver from another bus. The simulator
    // compiles bit aliases over the same core connectivity partition.
    let mut remaining = 32768usize;
    if planning || c.components.iter().any(|p| p.kind == Kind::Splitter) {
        for logical in slew_sim::Topology::new(c).nets() {
            let Some(first) = logical.ports.first() else {
                continue;
            };
            let number = |p: &Port| *parent.get(p).unwrap_or_else(|| &child[p]);
            let index = number(first);
            let net = &mut nets[index];
            if !net.boundary() {
                continue;
            }
            if planning {
                for bit in 0..logical.bit_ids.len() {
                    for (id, port, source_bit) in logical.drivers(bit) {
                        remaining = remaining
                            .checked_sub(1)
                            .ok_or_else(|| invalid("Cut plan exceeds 32768 driver records."))?;
                        net.evidence.push(json!({"id":id,"port":port,"bit":bit,"source_bit":source_bit,
                            "inside":selected.contains(&id),"via_splitter":number(&(id,port))!=index}));
                    }
                    if !net.pull && logical.pull(bit) != slew_core::Bit::Unknown {
                        net.evidence
                            .push(json!({"bit":bit,"pull":true,"via_splitter":true}));
                    }
                }
            }
            if !net.splitters.contains(&true) {
                continue;
            }
            // An indirect drive enters this net through a splitter, even when
            // the original driver will live across another boundary Pin.
            if (0..logical.bit_ids.len()).any(|bit| {
                logical
                    .drivers(bit)
                    .any(|(id, i, _)| number(&(id, i)) != index)
                    || (!net.pull && logical.pull(bit) != slew_core::Bit::Unknown)
            }) {
                for (drive, splitter) in net.drivers.iter_mut().zip(net.splitters) {
                    *drive |= splitter;
                }
            }
        }
    }

    let mut internal = vec![];
    let mut remove = selected.clone();
    let mut branches = vec![];
    for (&wire, n) in c.wires.iter().zip(topology.wire_nets) {
        if nets[n].boundary() {
            branches.push(wire);
        } else if !nets[n].inside.is_empty() {
            remove.insert(wire.id);
            internal.push(wire);
        }
    }
    prune(&branches, &retained, &mut remove);

    let mut boundaries = Vec::new();
    for (index, net) in nets.into_iter().enumerate().filter(|(_, n)| n.boundary()) {
        if net.widths.len() > 1 || net.widths.contains(&0) {
            let mut error = Error::new(
                "width_mismatch",
                "Incompatible widths on an extraction boundary.",
            );
            error.details["net_id"] = index.into();
            error.details["inside"] = json!(net.inside);
            error.details["outside"] = json!(net.outside);
            error.details["widths"] = json!(net.widths);
            return Err(error);
        }
        if net.drivers == [true, true] {
            let mut error = invalid(
                "Drivers on both sides of a net require a bidirectional connection. Extraction requires a directional boundary.",
            );
            error.details["net_id"] = index.into();
            error.details["inside"] = json!(net.inside);
            error.details["outside"] = json!(net.outside);
            return Err(error);
        }
        boundaries.push(Boundary {
            net: index,
            drivers: net.evidence,
            inside: net.inside,
            outside: net.outside,
            bits: net.widths.first().copied().unwrap_or(1),
            output: net.drivers[1],
            y: net.y.expect("inside port"),
            label: if net.names.len() == 1 {
                net.names.into_iter().next().unwrap()
            } else {
                String::new()
            },
        });
    }
    boundaries.sort_by_key(|b| (b.output, b.y, b.inside[0]));
    let mut names = BTreeSet::new();
    for b in &mut boundaries {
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
    Ok(Cut {
        remove,
        internal,
        boundaries,
        parent,
        child,
    })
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
