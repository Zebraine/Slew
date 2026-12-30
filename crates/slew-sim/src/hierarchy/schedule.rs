//! Bottom-up selection and ordering for a preflighted Stable hierarchy.
use super::*;
use crate::{
    combinational::{self, BoundaryReason, Classification, InlineFrame},
    stable::{Error, Failure, Template},
};
use slew_core::PinPull;
use std::collections::BTreeSet;

const MAX_EXPANSION: usize = 32_768;
const MAX_DEPTH: usize = 16;

#[derive(Default)]
struct Selection {
    pure: bool,
    pins: BTreeMap<Id, (bool, u8)>,
    cost: usize,
    depth: usize,
    children: BTreeSet<Id>,
}

impl Selection {
    fn analyze(sim: &Simulator, children: &BTreeMap<Id, Self>) -> Self {
        let mut selection = Self {
            pure: plan(sim).barrier.is_none(),
            ..Self::default()
        };
        for c in &sim.circuit.components {
            if c.kind == Kind::Pin {
                selection.pins.insert(c.id, (c.output, c.bits));
            }
            match c.kind {
                Kind::Subcircuit(id) => {
                    let child = &children[&id];
                    // Mismatched interface reads require the declared port width.
                    if plan(sim).barrier.is_none()
                        && child.pure
                        && child.pins.len() == c.interface.ports.len()
                        && child.pins
                            == c.interface
                                .ports
                                .iter()
                                .map(|p| (p.pin, (p.output, p.bits)))
                                .collect()
                        && child.depth < MAX_DEPTH
                        && selection.cost + child.cost <= MAX_EXPANSION
                    {
                        selection.children.insert(c.id);
                        selection.cost += child.cost;
                        selection.depth = selection.depth.max(child.depth + 1);
                    } else {
                        selection.pure = false;
                    }
                }
                Kind::Pin if !c.output => {
                    // A pulled three-state pin retains an initial X until the
                    // first external change. This is history, not a pure read.
                    selection.pure &= !c.pin.three_state || c.pin.pull == PinPull::None;
                }
                Kind::Pin => {
                    let port = (c.id, 0);
                    let mut driven = [false; 32];
                    for (bit, _, _) in sim.network.port_sources(port) {
                        driven[usize::from(bit)] = true;
                    }
                    selection.pure &= sim
                        .network
                        .port_pulls(port)
                        .enumerate()
                        .all(|(bit, pull)| driven[bit] || pull != crate::Bit::Unknown);
                }
                Kind::Text
                | Kind::Frame
                | Kind::Callout
                | Kind::Probe
                | Kind::Splitter
                | Kind::Tunnel
                | Kind::PullResistor => {}
                _ => selection.pure &= matches!(combinational::classify(c), Classification::Pure),
            }
        }
        // Count hidden slots and interface operations, including folded and
        // unused drivers. Every expression node has at least one output.
        selection.cost += sim.network.drivers.len() + selection.pins.len() + 1;
        selection
    }
}

pub(super) struct Projection {
    pub owner_depth: usize,
    pub index: usize,
    pub offset: usize,
}

pub(super) struct Active {
    pub path: Path,
    pub net_base: usize,
    pub outgoing: Vec<usize>,
}

pub(super) struct Visit {
    pub owner: usize,
    pub first: bool,
}

#[derive(Default)]
pub(super) struct Schedule {
    pub active: Vec<Active>,
    pub inlined: BTreeMap<Path, Projection>,
    pub programs: BTreeMap<Id, Arc<Template>>,
    pub visits: Vec<Visit>,
    pub observers: Vec<usize>,
    pub cyclic: bool,
    /// Runtime can settle these topologies, but proof tools require a DAG.
    barrier: Option<Box<Error>>,
}

impl Schedule {
    pub fn buffer_bytes(&self) -> usize {
        self.programs
            .values()
            .map(|p| p.buffer_bytes())
            .sum::<usize>()
            + self
                .barrier
                .as_ref()
                .map_or(0, |e| size_of::<Error>() + size_of_val(e.path.as_slice()))
            + self.inlined.len() * size_of::<(Path, Projection)>()
            + size_of_val(self.visits.as_slice())
            + size_of_val(self.observers.as_slice())
            + size_of_val(self.active.as_slice())
            + self
                .inlined
                .keys()
                .map(|p| size_of_val(p.as_slice()))
                .sum::<usize>()
            + self
                .active
                .iter()
                .map(|s| size_of_val(s.path.as_slice()) + size_of_val(s.outgoing.as_slice()))
                .sum::<usize>()
    }

    fn local_barrier(sim: &ProjectSimulator) -> Option<Error> {
        sim.states.iter().find_map(|(path, instance)| {
            let (component, reason) = plan(&instance.sim).barrier?;
            Some(Error {
                path: path.clone(),
                reason: Failure::Topology { component, reason },
            })
        })
    }

    pub(super) fn require_combinational_topology(&self) -> Result<(), Error> {
        match &self.barrier {
            Some(e) => Err((**e).clone()),
            None => Ok(()),
        }
    }

    pub fn compile(sim: &ProjectSimulator) -> Result<Self, Error> {
        let mut choices = BTreeMap::new();
        // Reverse path order visits every descendant before its parent.
        for instance in sim.states.values().rev() {
            if !choices.contains_key(&instance.definition) {
                let choice = Selection::analyze(&instance.sim, &choices);
                choices.insert(instance.definition, choice);
            }
        }
        Self::build(sim, &choices, None)
    }

    fn build(
        sim: &ProjectSimulator,
        choices: &BTreeMap<Id, Selection>,
        feedback: Option<Error>,
    ) -> Result<Self, Error> {
        let cyclic = feedback.is_some();
        let mut schedule = Self {
            cyclic,
            barrier: Self::local_barrier(sim).or(feedback).map(Box::new),
            ..Self::default()
        };
        let mut groups: Vec<Vec<&Path>> = vec![];
        let mut net_base = 0;
        let mut owners = BTreeMap::new();
        let mut offsets = Vec::new();
        for (path, state) in &sim.states {
            let parent = path.split_last().and_then(|(component, parent)| {
                let def = sim.states[parent].definition;
                (!cyclic && choices[&def].children.contains(component)).then_some(parent)
            });
            let owner = if let Some(parent) = parent {
                let owner: usize = owners[parent];
                groups[owner].push(path);
                schedule.inlined.insert(
                    path.clone(),
                    Projection {
                        owner_depth: schedule.active[owner].path.len(),
                        index: schedule.inlined.len(),
                        offset: offsets[owner],
                    },
                );
                offsets[owner] += state.sim.network.drivers.len();
                owner
            } else {
                let owner = schedule.active.len();
                if !state.sim.plan.breakpoints.is_empty() {
                    schedule.observers.push(owner);
                }
                schedule.active.push(Active {
                    path: path.clone(),
                    net_base,
                    outgoing: vec![],
                });
                net_base += state.sim.network.nets.len();
                offsets.push(0);
                groups.push(vec![path]);
                owner
            };
            owners.insert(path.clone(), owner);
        }
        for (i, b) in sim.bridges.iter().enumerate() {
            if !schedule.inlined.contains_key(&b.child) {
                let src = if b.output { &b.child } else { &b.parent };
                schedule.active[owners[src]].outgoing.push(i);
            }
        }
        if cyclic || (sim.bridges.is_empty() && schedule.inlined.is_empty()) {
            schedule
                .visits
                .extend((0..schedule.active.len()).map(|owner| Visit { owner, first: true }));
            return Ok(schedule);
        }
        let ranks = match schedule.check_stable_bridges(sim, &owners) {
            Ok(ranks) => ranks,
            // No topological order exists. Keep all interfaces explicit and
            // visit each runtime once per bounded pass, in instance path order.
            Err(error) => return Self::build(sim, choices, Some(error)),
        };
        for paths in groups {
            let root = paths[0];
            let state = &sim.states[root];
            if paths.len() == 1 || schedule.programs.contains_key(&state.definition) {
                continue;
            }
            let frames = Self::frames(sim, &paths, &ranks);
            let expanded = plan(&state.sim).expanded(&state.sim, &frames);
            schedule.programs.insert(state.definition, expanded);
        }
        Ok(schedule)
    }

    // A verification pass can flatten stateless bridges left by the interactive
    // inlining policy (floating outputs, passive displays and large assemblies).
    // The validated project-wide expansion limits still apply.
    pub(super) fn flatten(sim: &ProjectSimulator) -> Result<combinational::CompiledCircuit, Error> {
        if let Some(error) = Self::local_barrier(sim) {
            return Err(error);
        }
        let owners = sim.states.keys().map(|p| (p.clone(), 0)).collect();
        let mut schedule = Self::default();
        schedule.active.push(Active {
            path: vec![],
            net_base: 0,
            outgoing: vec![],
        });
        let ranks = schedule.check_stable_bridges(sim, &owners)?;
        let paths: Vec<_> = sim.states.keys().collect();
        Ok(combinational::CompiledCircuit::inline(&Self::frames(
            sim, &paths, &ranks,
        )))
    }

    fn frames<'a>(
        sim: &'a ProjectSimulator,
        paths: &[&Path],
        ranks: &'a BTreeMap<Path, Vec<usize>>,
    ) -> Vec<InlineFrame<'a>> {
        let root = paths[0];
        let mut indices = BTreeMap::new();
        paths
            .iter()
            .enumerate()
            .map(|(index, &path)| {
                indices.insert(path.clone(), index);
                let local = &sim.states[path].sim;
                let parent = (path != root).then(|| {
                    let (id, parent) = path.split_last().unwrap();
                    (
                        indices[parent],
                        sim.states[parent].sim.circuit.component(*id).unwrap(),
                    )
                });
                InlineFrame {
                    network: &local.network,
                    circuit: &local.circuit,
                    analysis: plan(local).compiled.analysis(),
                    parent,
                    ranks: &ranks[path],
                }
            })
            .collect()
    }

    // Check the uncontracted graph first. A state output has no incoming
    // dependencies. Independent paths through an instance need separate ranks.
    fn check_stable_bridges(
        &mut self,
        sim: &ProjectSimulator,
        owners: &BTreeMap<Path, usize>,
    ) -> Result<BTreeMap<Path, Vec<usize>>, Error> {
        let mut vertices = vec![];
        let mut bases = BTreeMap::new();
        for (path, state) in &sim.states {
            bases.insert(path, vertices.len());
            vertices.extend(
                state
                    .sim
                    .network
                    .drivers
                    .iter()
                    .map(|&port| (path, port, owners[path])),
            );
        }
        let index =
            |path: &Path, port| bases[path] + sim.states[path].sim.network.driver_indices[&port];
        let mut edges = vec![vec![]; vertices.len()];
        for (path, instance) in &sim.states {
            for &(source, target) in &plan(&instance.sim).dependencies {
                edges[index(path, source)].push(index(path, target));
            }
        }
        for bridge in sim.bridges.iter() {
            let (source_path, source_port, dest, target) = bridge.endpoints();
            for (_, source, _) in sim.states[source_path]
                .sim
                .network
                .port_sources(source_port)
            {
                edges[index(source_path, source)].push(index(dest, target));
            }
        }
        for list in &mut edges {
            list.sort_unstable();
            list.dedup();
        }
        let (feedback, regions) = combinational::graph::partition(&edges);
        if let Some(&index) = feedback.first() {
            let (path, port, _) = vertices[index];
            return Err(Error {
                path: path.clone(),
                reason: Failure::Topology {
                    component: port.0,
                    reason: BoundaryReason::Feedback,
                },
            });
        }

        // A level counts remaining bridge crossings along the longest path.
        // Revisit a parent only when another branch can feed it later.
        let mut levels = vec![0; vertices.len()];
        let mut ranks = vec![0; vertices.len()];
        let mut visits = BTreeSet::new();
        for (rank, i) in regions.into_iter().flatten().enumerate() {
            ranks[i] = rank;
            let owner = vertices[i].2;
            for &target in &edges[i] {
                let next = vertices[target].2;
                levels[target] = levels[target].max(levels[i] + usize::from(owner != next));
                if owner != next {
                    visits.insert((levels[i], owner));
                    visits.insert((levels[i] + 1, next));
                }
            }
        }
        let mut first = vec![true; self.active.len()];
        for (_, owner) in visits {
            self.visits.push(Visit {
                owner,
                first: std::mem::take(&mut first[owner]),
            });
        }
        self.visits.extend(
            first
                .into_iter()
                .enumerate()
                .filter_map(|(owner, first)| first.then_some(Visit { owner, first })),
        );
        Ok(bases
            .into_iter()
            .map(|(path, start)| {
                let len = sim.states[path].sim.network.drivers.len();
                (path.clone(), ranks[start..start + len].to_vec())
            })
            .collect())
    }
}

fn plan(sim: &Simulator) -> &Template {
    sim.stable_template.as_ref().unwrap().as_ref().unwrap()
}
