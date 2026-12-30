//! Circuit ownership, stable item identity and atomic geometry edits.
#[cfg(test)]
mod tests;
mod wires;
pub use wires::{WireCut, WireNormalization};

use crate::{Appearance, CircuitLabel, Component, Id, Kind, Point, Wire, WireIndex};
use std::collections::{BTreeMap, BTreeSet};

/// An additional segment created while retaining connections during an edit.
/// An interior terminal creates a cut, an elbow just extends the route.
#[derive(Clone, Copy, Debug)]
pub struct WireBranch {
    pub source: Id,
    pub segment: Wire,
    pub terminal: Option<Point>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Circuit {
    pub agent_ids: crate::AgentIds,
    pub label: CircuitLabel,
    pub appearance: Option<Appearance>,
    pub components: Vec<Component>,
    pub wires: Vec<Wire>,
    next_id: Id,
}
impl Circuit {
    fn id(&mut self) -> Id {
        self.next_id += 1;
        self.next_id
    }
    /// Allocate a disjoint local namespace for a copied circuit, retaining the
    /// relative order used to break ties in the default Pin layout.
    pub fn remap_item_ids(&mut self, after: Id) -> Result<BTreeMap<Id, Id>, String> {
        let ids = self.ids();
        if ids.len() != self.components.len() + self.wires.len() {
            return Err("Duplicate circuit item ID.".into());
        }
        let end = after
            .checked_add(ids.len() as Id)
            .filter(|&n| n < Id::MAX)
            .ok_or("Circuit item ID limit exceeded.")?;
        let mapping: BTreeMap<_, _> = ids.into_iter().zip((after + 1)..=end).collect();
        if let Some(a) = &mut self.appearance {
            a.ports = a
                .ports
                .iter()
                .map(|(id, point)| Ok((*mapping.get(id).ok_or("Unknown appearance Pin.")?, *point)))
                .collect::<Result<_, String>>()?;
        }
        self.agent_ids.items = self
            .agent_ids
            .items
            .iter()
            .filter_map(|(id, agent)| mapping.get(id).map(|new| (*new, *agent)))
            .collect();
        for c in &mut self.components {
            c.id = mapping[&c.id];
        }
        for w in &mut self.wires {
            w.id = mapping[&w.id];
        }
        self.next_id = end;
        Ok(mapping)
    }
    pub fn add_component(&mut self, mut component: Component) -> Id {
        component.id = self.id();
        let id = component.id;
        self.components.push(component);
        id
    }
    pub fn component(&self, id: Id) -> Option<&Component> {
        self.components.iter().find(|c| c.id == id)
    }
    pub fn ids(&self) -> BTreeSet<Id> {
        self.components
            .iter()
            .map(|c| c.id)
            .chain(self.wires.iter().map(|w| w.id))
            .collect()
    }
    pub(crate) fn retain_agent_ids(&mut self) {
        if !self.agent_ids.items.is_empty() {
            let live = self.ids();
            self.agent_ids.items.retain(|id, _| live.contains(id));
        }
    }
    pub fn remove(&mut self, ids: &BTreeSet<Id>) {
        self.components.retain(|c| !ids.contains(&c.id));
        self.wires.retain(|w| !ids.contains(&w.id));
        for id in ids {
            self.agent_ids.items.remove(id);
        }
    }
    pub fn add_wire(&mut self, a: Point, b: Point) -> Option<Id> {
        if a == b || (a.x != b.x && a.y != b.y) {
            return None;
        }
        if let Some(w) = self
            .wires
            .iter()
            .find(|w| (w.a == a && w.b == b) || (w.a == b && w.b == a))
        {
            return Some(w.id);
        }
        let id = self.id();
        self.wires.push(Wire { id, a, b });
        Some(id)
    }
    pub fn route(a: Point, b: Point, horizontal_first: bool) -> [Point; 3] {
        [
            a,
            if horizontal_first {
                Point::new(b.x, a.y)
            } else {
                Point::new(a.x, b.y)
            },
            b,
        ]
    }
    pub fn add_route(&mut self, a: Point, b: Point, horizontal_first: bool) -> Vec<Id> {
        Self::route(a, b, horizontal_first)
            .windows(2)
            .filter_map(|p| self.add_wire(p[0], p[1]))
            .collect()
    }
    /// Split at terminals before rerouting, so a terminal on a wire's interior stays connected.
    fn split_at(
        &mut self,
        points: &[Point],
        skip: &BTreeSet<Id>,
        branch: &mut impl FnMut(WireBranch),
    ) {
        let old = std::mem::take(&mut self.wires);
        for wire in old {
            if skip.contains(&wire.id) {
                self.wires.push(wire);
                continue;
            }
            let mut stops = vec![wire.a, wire.b];
            stops.extend(points.iter().copied().filter(|p| wire.contains(*p)));
            stops.sort();
            stops.dedup();
            for (index, pair) in stops.windows(2).enumerate() {
                let id = if index == 0 { wire.id } else { self.id() };
                let segment = Wire {
                    id,
                    a: pair[0],
                    b: pair[1],
                };
                if index != 0 {
                    branch(WireBranch {
                        source: wire.id,
                        segment,
                        terminal: Some(pair[0]),
                    });
                }
                self.wires.push(segment);
            }
        }
    }
    pub fn move_selection(&mut self, ids: &BTreeSet<Id>, delta: Point) {
        self.move_selection_with(ids, delta, |_| {});
    }

    pub fn move_selection_with(
        &mut self,
        ids: &BTreeSet<Id>,
        delta: Point,
        branch: impl FnMut(WireBranch),
    ) {
        self.move_selection_options(ids, delta, true, branch);
    }

    pub fn move_selection_options(
        &mut self,
        ids: &BTreeSet<Id>,
        delta: Point,
        auto_wire: bool,
        mut branch: impl FnMut(WireBranch),
    ) {
        if delta == Point::ZERO {
            return;
        }
        if !auto_wire {
            for c in &mut self.components {
                if ids.contains(&c.id) {
                    c.position = c.position + delta;
                    if c.kind == crate::Kind::Frame {
                        c.position = c.frame.clamp_position(c.position);
                    } else if c.kind == crate::Kind::Callout {
                        c.position = c.callout.clamp_position(c.position);
                    }
                }
            }
            for w in &mut self.wires {
                if ids.contains(&w.id) {
                    w.a = w.a + delta;
                    w.b = w.b + delta;
                }
            }
            return;
        }
        let mut old_ports: Vec<_> = self
            .components
            .iter()
            .filter(|c| ids.contains(&c.id))
            .flat_map(Component::ports)
            .collect();
        let moving_wires: Vec<_> = self
            .wires
            .iter()
            .filter(|w| ids.contains(&w.id))
            .copied()
            .collect();
        old_ports.extend(
            self.wires
                .iter()
                .flat_map(|w| [w.a, w.b])
                .chain(self.components.iter().flat_map(Component::ports))
                .filter(|point| moving_wires.iter().any(|w| w.contains(*point))),
        );
        old_ports.sort();
        old_ports.dedup();
        self.split_at(&old_ports, ids, &mut branch);
        let fixed: BTreeSet<_> = self
            .components
            .iter()
            .filter(|c| !ids.contains(&c.id))
            .flat_map(Component::ports)
            .collect();
        for c in &mut self.components {
            if ids.contains(&c.id) {
                c.position = c.position + delta;
                if c.kind == crate::Kind::Frame {
                    c.position = c.frame.clamp_position(c.position);
                } else if c.kind == crate::Kind::Callout {
                    c.position = c.callout.clamp_position(c.position);
                }
            }
        }
        let map: BTreeMap<_, _> = old_ports
            .iter()
            .filter(|p| !fixed.contains(p))
            .map(|p| (*p, *p + delta))
            .collect();
        self.reroute(&map, ids, delta, &mut branch);
        for point in old_ports.iter().filter(|p| fixed.contains(p)) {
            self.add_route(*point, *point + delta, true);
        }
    }
    /// Apply an attribute edit using the component family's surviving connection mapping.
    pub fn replace_component(&mut self, replacement: Component) {
        self.replace_component_with(replacement, |_| {});
    }

    pub fn replace_component_with(
        &mut self,
        replacement: Component,
        branch: impl FnMut(WireBranch),
    ) {
        self.replace_component_options(replacement, true, branch);
    }

    pub fn replace_component_options(
        &mut self,
        replacement: Component,
        auto_wire: bool,
        mut branch: impl FnMut(WireBranch),
    ) {
        let Some(old) = self.component(replacement.id).cloned() else {
            return;
        };
        if old == replacement {
            return;
        }
        if !auto_wire {
            *self.components.iter_mut().find(|c| c.id == old.id).unwrap() = replacement;
            return;
        }
        let map = old.connection_map(&replacement);
        if !map.is_empty() {
            self.split_at(&old.ports(), &BTreeSet::new(), &mut branch);
        }
        *self.components.iter_mut().find(|c| c.id == old.id).unwrap() = replacement;
        self.reroute(&map, &BTreeSet::new(), Point::ZERO, &mut branch);
    }
    fn reroute(
        &mut self,
        ports: &BTreeMap<Point, Point>,
        selected: &BTreeSet<Id>,
        delta: Point,
        branch: &mut impl FnMut(WireBranch),
    ) {
        let old = std::mem::take(&mut self.wires);
        for wire in old {
            let (a, b) = if selected.contains(&wire.id) {
                (wire.a + delta, wire.b + delta)
            } else {
                (
                    *ports.get(&wire.a).unwrap_or(&wire.a),
                    *ports.get(&wire.b).unwrap_or(&wire.b),
                )
            };
            let route = Self::route(a, b, wire.horizontal());
            let mut first = true;
            for pair in route.windows(2) {
                if pair[0] != pair[1] {
                    let id = if first { wire.id } else { self.id() };
                    let segment = Wire {
                        id,
                        a: pair[0],
                        b: pair[1],
                    };
                    if !first {
                        branch(WireBranch {
                            source: wire.id,
                            segment,
                            terminal: None,
                        });
                    }
                    self.wires.push(segment);
                    first = false;
                }
            }
        }
    }
    pub fn junctions(&self) -> Vec<Point> {
        let index = WireIndex::new(&self.wires);
        let ports: BTreeSet<_> = self.components.iter().flat_map(Component::ports).collect();
        let points: BTreeSet<_> = self
            .wires
            .iter()
            .flat_map(|w| [w.a, w.b])
            .chain(ports.iter().copied())
            .collect();
        points
            .into_iter()
            .filter(|p| {
                let mut branches = 0;
                index.visit(*p, |_, w| {
                    branches += if w.a == *p || w.b == *p { 1 } else { 2 };
                });
                branches + usize::from(ports.contains(p)) >= 3
            })
            .collect()
    }
    /// Topological highlighting only; no values, propagation or simulation semantics.
    pub fn connected_wires(&self, seed: Id) -> BTreeSet<Id> {
        let mut result = BTreeSet::from([seed]);
        let ports: BTreeSet<_> = self.components.iter().flat_map(Component::ports).collect();
        let tunnels: Vec<_> = self
            .components
            .iter()
            .filter(|c| c.kind == Kind::Tunnel && !c.label.is_empty())
            .collect();
        loop {
            let mut next = result.clone();
            let attached: Vec<_> = tunnels
                .iter()
                .filter(|t| {
                    self.wires
                        .iter()
                        .any(|w| result.contains(&w.id) && w.contains(t.position))
                })
                .collect();
            for wire in &self.wires {
                if self.wires.iter().any(|w| {
                    result.contains(&w.id)
                        && (w.touches(*wire)
                            || ports.iter().any(|p| w.contains(*p) && wire.contains(*p)))
                }) || tunnels.iter().any(|t| {
                    wire.contains(t.position) && attached.iter().any(|a| a.label == t.label)
                }) {
                    next.insert(wire.id);
                }
            }
            if next == result {
                return result;
            }
            result = next;
        }
    }
}
