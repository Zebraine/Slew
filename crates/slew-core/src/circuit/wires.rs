//! Canonical straight segments, retaining explicit electrical junctions.
use crate::{Circuit, Component, Id, Point, Wire, WireIndex};
use std::collections::{BTreeMap, BTreeSet};

type Line = (bool, i32);
fn line(w: Wire) -> Line {
    (w.horizontal(), if w.horizontal() { w.a.y } else { w.a.x })
}
fn coordinate(p: Point, horizontal: bool) -> i32 {
    if horizontal { p.x } else { p.y }
}
fn point(line: Line, at: i32) -> Point {
    if line.0 {
        Point::new(at, line.1)
    } else {
        Point::new(line.1, at)
    }
}
fn interval(w: Wire) -> (i32, i32) {
    let a = coordinate(w.a, w.horizontal());
    let b = coordinate(w.b, w.horizontal());
    (a.min(b), a.max(b))
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum WireCut {
    Terminal(Id),
    PerpendicularEndpoint(Id),
    IntentionalStop,
}

#[derive(Default)]
pub struct WireNormalization {
    pub mapped: BTreeMap<Id, BTreeSet<Id>>,
    /// Interior cut points indexed by source wire and location.
    pub cuts: BTreeMap<(Id, Point), BTreeSet<WireCut>>,
}

impl Circuit {
    /// Run after a complete edit/import, when every wire and terminal is available.
    /// Returns old wire IDs mapped to their surviving segments for selection/history.
    pub fn normalize_wires(&mut self) -> BTreeMap<Id, BTreeSet<Id>> {
        self.normalize_wires_at(&BTreeSet::new())
    }

    /// Keep explicit route stops even on collinear segments.
    pub fn normalize_wires_at(&mut self, stops: &BTreeSet<Point>) -> BTreeMap<Id, BTreeSet<Id>> {
        self.normalize(stops, false, usize::MAX)
            .expect("unlimited normalization")
            .mapped
    }

    /// Bounded provenance for a disposable edit candidate.
    pub fn normalize_with_evidence(
        &mut self,
        stops: &BTreeSet<Point>,
        limit: usize,
    ) -> Result<WireNormalization, crate::ValidationContext> {
        self.normalize(stops, true, limit)
    }

    fn normalize(
        &mut self,
        stops: &BTreeSet<Point>,
        trace: bool,
        limit: usize,
    ) -> Result<WireNormalization, crate::ValidationContext> {
        let mut evidence = WireNormalization::default();
        let mut causes: BTreeMap<Point, BTreeSet<WireCut>> = BTreeMap::new();
        let mut cost = 0;
        let mut admit = |count| {
            cost += count;
            if cost > limit {
                let mut context = crate::ValidationContext::default();
                context.limit("normalization", cost, limit);
                return Err(context);
            }
            Ok(())
        };
        if trace {
            for c in &self.components {
                for p in c.ports() {
                    admit(1)?;
                    causes.entry(p).or_default().insert(WireCut::Terminal(c.id));
                }
            }
            for &p in stops {
                admit(1)?;
                causes
                    .entry(p)
                    .or_default()
                    .insert(WireCut::IntentionalStop);
            }
        }
        let mut groups: BTreeMap<Line, Vec<Wire>> = BTreeMap::new();
        for w in &self.wires {
            if w.a != w.b {
                groups.entry(line(*w)).or_default().push(*w);
            }
        }
        let mut nodes: BTreeSet<_> = self.components.iter().flat_map(Component::ports).collect();
        nodes.extend(stops);
        for w in &self.wires {
            for p in [w.a, w.b] {
                let perpendicular = (!w.horizontal(), coordinate(p, w.horizontal()));
                if groups
                    .get(&perpendicular)
                    .is_some_and(|wires| wires.iter().any(|w| w.contains(p)))
                {
                    nodes.insert(p);
                    if trace {
                        admit(1)?;
                        causes
                            .entry(p)
                            .or_default()
                            .insert(WireCut::PerpendicularEndpoint(w.id));
                    }
                }
            }
        }
        let mut stops: BTreeMap<Line, BTreeSet<i32>> = BTreeMap::new();
        for p in nodes {
            stops.entry((true, p.y)).or_default().insert(p.x);
            stops.entry((false, p.x)).or_default().insert(p.y);
        }
        let mut mapped: BTreeMap<Id, BTreeSet<Id>> = BTreeMap::new();
        let mut used = BTreeSet::new();
        let mut result = Vec::new();
        for (line, mut wires) in groups {
            wires.sort_by_key(|w| (interval(*w), w.id));
            let mut unions: Vec<(i32, i32)> = Vec::new();
            for w in &wires {
                let (a, b) = interval(*w);
                if let Some(last) = unions.last_mut()
                    && a <= last.1
                {
                    last.1 = last.1.max(b);
                } else {
                    unions.push((a, b));
                }
            }
            for (a, b) in unions {
                let mut cuts = vec![a, b];
                if let Some(nodes) = stops.get(&line) {
                    cuts.extend(nodes.range(a..=b));
                }
                cuts.sort_unstable();
                cuts.dedup();
                for ends in cuts.windows(2) {
                    let (a, b) = (ends[0], ends[1]);
                    let members: Vec<_> = wires
                        .iter()
                        .copied()
                        .filter(|w| {
                            let (start, end) = interval(*w);
                            start < b && end > a
                        })
                        .collect();
                    // Exact segments retain identity. A merge reuses one ID; a split allocates
                    // only the extra IDs. Repeating normalization is therefore a no-op.
                    let id = members
                        .iter()
                        .find(|w| interval(**w) == (a, b) && !used.contains(&w.id))
                        .or_else(|| members.iter().find(|w| !used.contains(&w.id)))
                        .map(|w| w.id)
                        .unwrap_or_else(|| self.id());
                    used.insert(id);
                    if trace {
                        admit(members.len())?;
                    }
                    for old in members {
                        if trace && a > interval(old).0 {
                            let p = point(line, a);
                            if let Some(reasons) = causes.get(&p) {
                                admit(reasons.len())?;
                                evidence.cuts.insert((old.id, p), reasons.clone());
                            }
                        }
                        mapped.entry(old.id).or_default().insert(id);
                    }
                    result.push(Wire {
                        id,
                        a: point(line, a),
                        b: point(line, b),
                    });
                }
            }
        }
        result.sort_by_key(|w| w.id);
        // A merge can retain a new numeric ID (e.g. a route extended to the left).
        // Prefer a surviving segment's own tag, then carry an absorbed wire's tag to
        // an untagged survivor. Never copy one identity onto multiple split segments.
        if !self.agent_ids.items.is_empty() {
            for (old, survivors) in &mapped {
                if !used.contains(old)
                    && let Some(tag) = self.agent_ids.items.remove(old)
                    && let Some(id) = survivors
                        .iter()
                        .find(|id| !self.agent_ids.items.contains_key(id))
                {
                    self.agent_ids.items.insert(*id, tag);
                }
            }
        }
        self.wires = result;
        self.retain_agent_ids();
        evidence.mapped = mapped;
        Ok(evidence)
    }

    /// Open wire ends, excluding component terminals, elbows and attached branches.
    pub fn dangling_ends(&self) -> Vec<Point> {
        let index = WireIndex::new(&self.wires);
        let ports: BTreeSet<_> = self.components.iter().flat_map(Component::ports).collect();
        let ends: BTreeSet<_> = self.wires.iter().flat_map(|w| [w.a, w.b]).collect();
        ends.into_iter()
            .filter(|p| {
                if ports.contains(p) {
                    return false;
                }
                let mut count = 0;
                index.visit(*p, |_, _| count += 1);
                count == 1
            })
            .collect()
    }
}

#[cfg(test)]
mod tests;
