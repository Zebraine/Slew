//! Definition-local inspection filters. Walk component/net incidence edges
//! once per reached vertex, even on nets with many terminals.
use super::catalog;
use crate::{Error, Reference, Result};
use serde::Deserialize;
use slew_core::{AgentIdKind, Component, Id, Point, Project, Wire};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum SnapshotDetail {
    #[default]
    Full,
    Topology,
    Summary,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NeighborhoodQuery {
    pub targets: Vec<Reference>,
    #[serde(default, deserialize_with = "crate::supplied")]
    pub hops: Option<u8>,
    #[serde(default, deserialize_with = "crate::supplied")]
    pub include_tunnels: Option<bool>,
}

type Region = [[i32; 2]; 2];

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SnapshotQuery {
    #[serde(default, deserialize_with = "crate::supplied")]
    pub fields: Option<Vec<String>>,
    #[serde(default)]
    pub detail: SnapshotDetail,
    #[serde(default, deserialize_with = "crate::supplied")]
    pub region: Option<Region>,
    #[serde(default, deserialize_with = "crate::supplied")]
    pub kinds: Option<Vec<String>>,
    #[serde(default, deserialize_with = "crate::supplied")]
    pub label_contains: Option<String>,
    #[serde(default, deserialize_with = "crate::supplied")]
    pub neighborhood: Option<NeighborhoodQuery>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NetlistQuery {
    #[serde(default)]
    pub include_wires: bool,
    #[serde(default)]
    pub include_bits: bool,
    #[serde(default, deserialize_with = "crate::supplied")]
    pub components: Option<Vec<Reference>>,
    #[serde(default, deserialize_with = "crate::supplied")]
    pub hops: Option<u8>,
}

pub(crate) fn targets(
    project: &Project,
    circuit: Id,
    selectors: &[Reference],
) -> Result<HashSet<Id>> {
    if selectors.is_empty() {
        return Err(Error::invalid("Supply at least one component reference."));
    }
    selectors
        .iter()
        .map(|target| {
            let (_, id) = target.resolve(project, AgentIdKind::Component, Some(circuit))?;
            Ok(id)
        })
        .collect()
}

pub(super) struct Neighborhood {
    components: HashSet<Id>,
    pub nets: HashSet<usize>,
}

impl Neighborhood {
    pub(super) fn walk(
        mut components: HashSet<Id>,
        contacts: impl Iterator<Item = (Id, usize)>,
        hops: u8,
    ) -> Self {
        let mut incident = HashMap::<Id, Vec<usize>>::new();
        let mut members = HashMap::<usize, Vec<Id>>::new();
        for (component, net) in contacts {
            incident.entry(component).or_default().push(net);
            members.entry(net).or_default().push(component);
        }
        let mut nets = HashSet::new();
        let mut frontier: Vec<_> = components.iter().copied().collect();
        // At zero hops expose incident wiring but no other components.
        for _ in 0..hops.max(1) {
            let mut next = Vec::new();
            for component in frontier {
                for &net in incident.get(&component).into_iter().flatten() {
                    if nets.insert(net) && hops > 0 {
                        next.extend(
                            members[&net]
                                .iter()
                                .copied()
                                .filter(|id| components.insert(*id)),
                        );
                    }
                }
            }
            if next.is_empty() {
                break;
            }
            frontier = next;
        }
        Self { components, nets }
    }
}

struct Local {
    reached: Neighborhood,
    wire_nets: Vec<usize>,
}

pub(super) struct Filter {
    region: Option<Region>,
    kinds: HashSet<&'static str>,
    label: Option<String>,
    local: Option<Local>,
}

impl SnapshotQuery {
    pub(super) fn filter(&self, project: &Project, selected: Option<Id>) -> Result<Filter> {
        if let Some([[x1, y1], [x2, y2]]) = self.region
            && (x1 > x2 || y1 > y2)
        {
            return Err(Error::invalid("Region minima must not exceed maxima."));
        }
        let mut kinds = HashSet::new();
        if let Some(names) = &self.kinds {
            if names.is_empty() {
                return Err(Error::invalid("Supply at least one kind."));
            }
            for name in names {
                kinds
                    .insert(catalog::kind_name(name).ok_or_else(|| {
                        Error::invalid(format!("Unknown component kind {name}."))
                    })?);
            }
        }
        let label = self.label_contains.as_ref().map(|s| s.to_lowercase());
        if label.as_ref().is_some_and(String::is_empty) {
            return Err(Error::invalid("label_contains must be nonempty."));
        }
        let local = if let Some(query) = &self.neighborhood {
            let id = selected
                .ok_or_else(|| Error::invalid("neighborhood requires a single circuit."))?;
            let hops = query.hops.unwrap_or(1);
            if hops > 8 {
                return Err(Error::invalid(
                    "neighborhood.hops must be from 0 through 8.",
                ));
            }
            let seeds = targets(project, id, &query.targets)?;
            let sheet = &project.circuit(id).expect("selected definition").circuit;
            let partition = if query.include_tunnels.unwrap_or(true) {
                sheet.connectivity()
            } else {
                sheet.physical_connectivity()
            };
            let contacts = partition.terminals.iter().map(|t| (t.component.id, t.net));
            Some(Local {
                reached: Neighborhood::walk(seeds, contacts, hops),
                wire_nets: partition.wire_nets,
            })
        } else {
            None
        };
        Ok(Filter {
            region: self.region,
            kinds,
            label,
            local,
        })
    }
}

fn intersects([[x1, y1], [x2, y2]]: Region, (a, b): (Point, Point)) -> bool {
    a.x.min(b.x) <= x2 && a.x.max(b.x) >= x1 && a.y.min(b.y) <= y2 && a.y.max(b.y) >= y1
}

impl Filter {
    pub(super) fn active(&self) -> bool {
        self.local.is_some()
            || self.region.is_some()
            || !self.kinds.is_empty()
            || self.label.is_some()
    }

    pub(super) fn component(&self, c: &Component) -> bool {
        self.local
            .as_ref()
            .is_none_or(|local| local.reached.components.contains(&c.id))
            && (self.kinds.is_empty() || self.kinds.contains(c.kind.name()))
            && self
                .label
                .as_ref()
                .is_none_or(|s| c.label.to_lowercase().contains(s))
            && self
                .region
                .is_none_or(|region| intersects(region, c.grid_bounds()))
    }

    pub(super) fn wire(&self, index: usize, wire: &Wire) -> bool {
        self.local
            .as_ref()
            .is_none_or(|local| local.reached.nets.contains(&local.wire_nets[index]))
            && self
                .region
                .is_none_or(|region| intersects(region, (wire.a, wire.b)))
    }
}
