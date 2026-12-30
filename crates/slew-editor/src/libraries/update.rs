use super::*;
use slew_core::{Interface, Point, WireIndex};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LibraryStatus {
    Synced,
    UpdateAvailable,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LibraryPin {
    pub source_pin_agent_id: String,
    pub label: String,
    pub bits: u8,
    pub output: bool,
    pub offset: Point,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PinChange {
    pub old: LibraryPin,
    pub new: LibraryPin,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParentContact {
    pub parent_circuit: Id,
    pub instance: Id,
    pub source_pin_agent_id: String,
    pub label: String,
    pub old_world: Option<Point>,
    pub new_world: Option<Point>,
    pub disconnects: bool,
    pub width_mismatch: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CircuitUpdate {
    pub circuit: Id,
    pub source_circuit_agent_id: String,
    pub removed_upstream: bool,
    pub retained_as_local: bool,
    pub added_pins: Vec<LibraryPin>,
    pub removed_pins: Vec<LibraryPin>,
    pub changed_pins: Vec<PinChange>,
    pub parent_contacts: Vec<ParentContact>,
    pub interface_compatible: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LibraryUpdatePreview {
    pub status: LibraryStatus,
    pub circuits: Vec<CircuitUpdate>,
    pub interface_compatible: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum LibraryUpdateError {
    Invalid(String),
    Breaking(LibraryUpdatePreview),
}
impl std::fmt::Display for LibraryUpdateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Invalid(e) => f.write_str(e),
            Self::Breaking(_) => f.write_str("The library update changes an existing interface."),
        }
    }
}
impl std::error::Error for LibraryUpdateError {}

type Pins = BTreeMap<String, LibraryPin>;

fn ports(interface: &Interface, keys: &BTreeMap<Id, String>) -> Pins {
    interface
        .ports
        .iter()
        .map(|p| {
            let key = &keys[&p.pin];
            (
                key.clone(),
                LibraryPin {
                    source_pin_agent_id: key.clone(),
                    label: p.label.clone(),
                    bits: p.bits,
                    output: p.output,
                    offset: p.offset,
                },
            )
        })
        .collect()
}

struct Comparison {
    old: Pins,
    new: Pins,
    interface: Interface,
    diff: CircuitUpdate,
}

impl Comparison {
    fn new(
        d: &CircuitDefinition,
        origin: &CircuitOrigin,
        upstream: Option<&CircuitDefinition>,
        retained_as_local: bool,
    ) -> Result<Self, String> {
        let old = ports(&d.interface(), &origin.pin_map);
        let interface = upstream
            .map(CircuitDefinition::interface)
            .unwrap_or_default();
        let new = if let Some(up) = upstream {
            ports(&interface, &pin_keys(up)?)
        } else {
            Pins::new()
        };
        let mut diff = CircuitUpdate {
            circuit: d.id,
            source_circuit_agent_id: origin.source_circuit_agent_id.clone(),
            removed_upstream: upstream.is_none(),
            retained_as_local,
            added_pins: vec![],
            removed_pins: vec![],
            changed_pins: vec![],
            parent_contacts: vec![],
            interface_compatible: true,
        };
        for (key, pin) in &old {
            match new.get(key) {
                None => diff.removed_pins.push(pin.clone()),
                Some(next)
                    if (pin.bits, pin.output, pin.offset)
                        != (next.bits, next.output, next.offset) =>
                {
                    diff.changed_pins.push(PinChange {
                        old: pin.clone(),
                        new: next.clone(),
                    });
                }
                _ => (),
            }
        }
        for (key, pin) in &new {
            if !old.contains_key(key) {
                diff.added_pins.push(pin.clone());
            }
        }
        diff.interface_compatible =
            !diff.removed_upstream && diff.removed_pins.is_empty() && diff.changed_pins.is_empty();
        Ok(Self {
            old,
            new,
            interface,
            diff,
        })
    }
}

/// Inspect the existing parent layout with all proposed interfaces substituted
/// together. The wire net of a moved port can survive a move along a segment.
fn contacts(
    parent: &CircuitDefinition,
    comparisons: &mut BTreeMap<Id, Comparison>,
    remaining: &mut usize,
) -> Result<(), String> {
    if !children(parent).any(|id| comparisons.contains_key(&id)) {
        return Ok(());
    }
    let mut projected = parent.circuit.clone();
    for c in &mut projected.components {
        if let Kind::Subcircuit(id) = c.kind
            && let Some(change) = comparisons.get(&id)
        {
            *remaining = remaining
                .checked_sub(change.old.len().max(change.new.len()))
                .ok_or("Library contact preview limit exceeded.")?;
            if !change.diff.retained_as_local {
                c.interface = change.interface.clone();
            }
        }
    }
    let wires = WireIndex::new(&projected.wires);
    let nets = projected.connectivity();
    let mut widths = vec![BTreeSet::new(); nets.net_count];
    let mut net_at = BTreeMap::new();
    for t in &nets.terminals {
        net_at.insert(t.point, t.net);
        if let Some(width) = t.component.port_width(t.index) {
            widths[t.net].insert(width);
        }
    }
    for c in &projected.components {
        let Kind::Subcircuit(id) = c.kind else {
            continue;
        };
        let Some(change) = comparisons.get_mut(&id) else {
            continue;
        };
        let keys: BTreeSet<_> = change.old.keys().chain(change.new.keys()).collect();
        for key in keys {
            let old = change.old.get(key);
            let new = if change.diff.retained_as_local {
                old
            } else {
                change.new.get(key)
            };
            let world = |p: &LibraryPin| c.position + c.facing.transform(p.offset);
            let old_world = old.map(world);
            let new_world = new.map(world);
            let new_net = new_world.and_then(|point| net_at.get(&point).copied());
            let mut disconnects = false;
            if let Some(point) = old_world {
                wires.visit(point, |i, _| {
                    disconnects |= Some(nets.wire_nets[i]) != new_net;
                });
            }
            let width_mismatch = new_net.is_some_and(|n| widths[n].len() > 1);
            if disconnects {
                change.diff.interface_compatible = false;
            }
            change.diff.parent_contacts.push(ParentContact {
                parent_circuit: parent.id,
                instance: c.id,
                source_pin_agent_id: key.clone(),
                label: old.or(new).unwrap().label.clone(),
                old_world,
                new_world,
                disconnects,
                width_mismatch,
            });
        }
    }
    Ok(())
}

// Ignore the copy's fresh local IDs and derived interface caches. Compare
// component order, circuit references, programming data and geometry directly.
fn same_snapshot(old: &CircuitDefinition, next: &CircuitDefinition) -> bool {
    if old.visibility != next.visibility
        || old.interface_fingerprint() != next.interface_fingerprint()
    {
        return false;
    }
    let a = &old.circuit;
    let b = &next.circuit;
    if a.label != b.label
        || a.components.len() != b.components.len()
        || !a
            .wires
            .iter()
            .map(|w| (w.a, w.b))
            .eq(b.wires.iter().map(|w| (w.a, w.b)))
    {
        return false;
    }
    let mut appearance = b.appearance.clone();
    if let Some(symbol) = &mut appearance {
        symbol.ports = a
            .components
            .iter()
            .zip(&b.components)
            .filter_map(|(a, b)| symbol.ports.get(&b.id).map(|p| (a.id, *p)))
            .collect();
    }
    if a.appearance != appearance {
        return false;
    }
    a.components.iter().zip(&b.components).all(|(a, b)| {
        let mut copy = b.clone();
        copy.id = a.id;
        copy.interface.clone_from(&a.interface);
        a == &copy
    })
}

pub(super) fn prepare_update(
    project: &Project,
    library_id: &str,
    upstream: &Project,
    upstream_sha256: &str,
) -> Result<(LibraryUpdatePreview, Project), String> {
    validate(project)?;
    validate(upstream)?;
    let mut source = project
        .circuit_libraries
        .iter()
        .find(|s| s.id == library_id)
        .ok_or("Unknown circuit library.")?
        .clone();
    let mut synced = source.content_sha256 == upstream_sha256;
    source.content_sha256 = upstream_sha256.into();
    source.validate()?;
    let by_key = upstream
        .circuits
        .iter()
        .map(|d| Ok((circuit_key(d)?, d)))
        .collect::<Result<BTreeMap<_, _>, String>>()?;
    let owned = project
        .circuits
        .iter()
        .filter_map(|d| {
            origin(d, library_id).map(|o| (d, o, by_key.get(&o.source_circuit_agent_id).copied()))
        })
        .collect::<Vec<_>>();
    if owned.is_empty() {
        return Err("No snapshots from this library.".into());
    }
    let roots = owned
        .iter()
        .filter_map(|(_, o, up)| up.filter(|_| !o.transitive).map(|d| d.id))
        .collect();
    let (mut candidate, _) = vendor(project, &source, upstream, &roots)?;
    let mut comparisons = BTreeMap::new();
    for (d, o, up) in owned {
        let next = candidate.circuit_mut(d.id);
        let local = next.as_ref().is_some_and(|d| !d.is_read_only());
        let comparison = Comparison::new(d, o, up, local)?;
        if let Some(next) = next
            && !local
            && o.interface_hash == d.interface_fingerprint()
            && comparison.diff.interface_compatible
            && comparison.diff.added_pins.is_empty()
            && same_snapshot(d, next)
        {
            // Retain local item identities and selections for unchanged sheets.
            *next = d.clone();
        } else {
            synced = false;
        }
        comparisons.insert(d.id, comparison);
    }
    candidate.refresh_interfaces(false);
    validate(&candidate)?;
    let mut remaining = MAX_PROJECT_ITEMS;
    for parent in &project.circuits {
        contacts(parent, &mut comparisons, &mut remaining)?;
    }
    let circuits = comparisons
        .into_values()
        .map(|c| c.diff)
        .collect::<Vec<_>>();
    let interface_compatible = circuits.iter().all(|c| c.interface_compatible);
    let status = if synced {
        LibraryStatus::Synced
    } else {
        LibraryStatus::UpdateAvailable
    };
    Ok((
        LibraryUpdatePreview {
            status,
            circuits,
            interface_compatible,
        },
        candidate,
    ))
}

pub fn preview_library_update(
    project: &Project,
    library_id: &str,
    upstream: &Project,
    upstream_sha256: &str,
) -> Result<LibraryUpdatePreview, String> {
    prepare_update(project, library_id, upstream, upstream_sha256).map(|(preview, _)| preview)
}

impl<O: ProjectObserver> Editor<O> {
    pub fn preview_library_update(
        &self,
        library_id: &str,
        upstream: &Project,
        upstream_sha256: &str,
    ) -> Result<LibraryUpdatePreview, String> {
        preview_library_update(&self.session.project, library_id, upstream, upstream_sha256)
    }

    pub fn apply_library_update(
        &mut self,
        library_id: &str,
        upstream: &Project,
        upstream_sha256: &str,
        allow_breaking: bool,
    ) -> Result<LibraryUpdatePreview, LibraryUpdateError> {
        self.prepare_library();
        let (preview, candidate) =
            prepare_update(&self.session.project, library_id, upstream, upstream_sha256)
                .map_err(LibraryUpdateError::Invalid)?;
        if !allow_breaking && !preview.interface_compatible {
            return Err(LibraryUpdateError::Breaking(preview));
        }
        self.commit_library(candidate);
        Ok(preview)
    }
}
