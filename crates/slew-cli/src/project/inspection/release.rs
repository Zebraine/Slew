//! Intentional electrical release, independent of transient unknown data.
use serde::Serialize;
use serde_json::{Value, json};
use slew_core::{Bit, Component, Id, Kind, ParityOutput, PinPull, Plexer, Project};
use slew_core::{MemoryRole, PlexerRole};
use slew_sim::LogicalNet;
use slew_sim::combinational::{Source, hierarchy::Analysis};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum ReleaseCapability {
    Never,
    Possible,
    Unknown,
}

use ReleaseCapability::*;

fn builtin(c: &Component, port: usize) -> ReleaseCapability {
    let possible = match c.kind {
        Kind::Subcircuit(_) | Kind::Plugin => return Unknown,
        Kind::Parity(_) => c.parity.output != ParityOutput::Normal,
        Kind::ControlledBuffer
        | Kind::ControlledInverter
        | Kind::Transistor
        | Kind::TransmissionGate
        | Kind::Switch
        | Kind::Rom
        | Kind::Register
        | Kind::PlaRom => true,
        Kind::Ram => !c.memory_logic().unwrap().separate() || !c.memory.simple,
        // Root pokes bypass PinPull. It only participates in external transfers.
        Kind::Pin => c.pin.three_state,
        Kind::Plexer(Plexer::PriorityEncoder) => {
            port == 0 && (!c.plexing.disabled_zero || !c.plexing.no_input_zero)
        }
        Kind::Plexer(Plexer::Multiplexer) => c.plexing.enable && !c.plexing.disabled_zero,
        Kind::Plexer(Plexer::Decoder | Plexer::Demultiplexer) => {
            (c.plexing.enable && !c.plexing.disabled_zero) || c.plexing.three_state
        }
        Kind::Plexer(Plexer::BitSelector | Plexer::DisplayDecoder)
        | Kind::Gate(_)
        | Kind::Constant
        | Kind::Power
        | Kind::Ground
        | Kind::Arithmetic(_)
        | Kind::BitSlice
        | Kind::ReductionGate
        | Kind::ResetPulse
        | Kind::BitExtender
        | Kind::Clock
        | Kind::FlipFlop(_)
        | Kind::Latch(_)
        | Kind::Counter
        | Kind::ShiftRegister
        | Kind::Random
        | Kind::Button
        | Kind::DipSwitch
        | Kind::Slider
        | Kind::Joystick
        | Kind::Keyboard => false,
        // Passive terminals never appear in the strong-driver list.
        Kind::PullResistor
        | Kind::Tunnel
        | Kind::Text
        | Kind::Frame
        | Kind::Callout
        | Kind::LedBar
        | Kind::Breakpoint
        | Kind::Probe
        | Kind::Splitter
        | Kind::Tty
        | Kind::Led
        | Kind::SevenSegment
        | Kind::HexDisplay
        | Kind::RgbLed
        | Kind::DotMatrix => return Unknown,
    };
    if possible { Possible } else { Never }
}

/// Only a unique constant drive on a width-valid control net is evidence
/// of a tie. Do not infer values through gates, pulls or instance boundaries.
#[derive(Default)]
pub(super) struct ControlTies(BTreeMap<(Id, usize), u8>);

impl ControlTies {
    pub fn observe(&mut self, net: &LogicalNet<'_>, components: &super::Components<'_>) {
        if net.bit_ids.len() != 1 {
            return;
        }
        let mut drivers = net.drivers(0);
        let Some((id, _, bit)) = drivers.next() else {
            return;
        };
        let c = components[&id];
        let value = match c.kind {
            Kind::Constant => ((c.constant >> bit) & 1) as u8,
            Kind::Power => 1,
            Kind::Ground => 0,
            _ => return,
        };
        if drivers.next().is_none() {
            self.0.extend(net.ports.iter().map(|&p| (p, value)));
        }
    }

    pub fn controls(&self, c: &Component) -> Vec<Value> {
        let mut controls = Vec::new();
        Self::visit(c, |port, high| {
            let active = u8::from(high);
            let tied = self.0.get(&(c.id, port)).copied();
            let mut item = json!({"component_id":c.id, "control_port":port,
                "control_port_name":c.port_name(port), "active_level":active,
                "constant_enabled": tied == Some(active)});
            if let Some(value) = tied {
                item["tied_constant"] = value.into();
            }
            controls.push(item);
        });
        controls
    }

    fn enabled(&self, c: &Component) -> bool {
        // Some plexers can also release unselected or empty outputs.
        if let Kind::Plexer(kind) = c.kind
            && match kind {
                Plexer::PriorityEncoder => !c.plexing.no_input_zero,
                Plexer::Decoder | Plexer::Demultiplexer => c.plexing.three_state,
                _ => false,
            }
        {
            return false;
        }
        let mut known = false;
        let mut active = true;
        Self::visit(c, |port, high| {
            known = true;
            active &= self.0.get(&(c.id, port)) == Some(&u8::from(high));
        });
        known && active
    }

    fn visit(c: &Component, mut add: impl FnMut(usize, bool)) {
        match c.kind {
            Kind::Register => add(4, c.sequential.select_high),
            Kind::Rom | Kind::Ram => {
                if let Some(port) = c.memory_port(MemoryRole::Select) {
                    add(port, c.memory.select_high);
                }
                if let Some(port) = c.memory_port(MemoryRole::Load) {
                    add(port, true);
                }
            }
            Kind::PlaRom => add(2, c.pla.select_high),
            Kind::ControlledBuffer | Kind::ControlledInverter => add(2, !c.bus.negate_control),
            Kind::Plexer(_) => {
                if let Some(port) = c.plexer_logic().unwrap().port_index(PlexerRole::Enable) {
                    add(port, true);
                }
            }
            _ => {}
        }
    }
}

// Collapse fan-in by definition and driver port, not by bit or instance.
// Bound every intermediate union, retaining certainty independently of the cap.
const ROOT_LIMIT: usize = 64;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
struct Driver {
    circuit_id: Id,
    component_id: Id,
    port: usize,
    kind: &'static str,
    constant_enabled: bool,
    release_capability: ReleaseCapability,
}

impl Driver {
    fn report(self, project: &Project) -> Value {
        let mut driver = json!(self);
        driver["circuit_name"] = json!(project.circuit(self.circuit_id).unwrap().name);
        driver
    }
}

#[derive(Clone, Default)]
pub(super) struct Origins {
    drivers: BTreeSet<Driver>,
    variable: bool,
    missing: bool,
    propagated: bool,
}

impl Origins {
    fn insert(&mut self, driver: Driver) {
        self.variable |= !driver.constant_enabled;
        self.drivers.insert(driver);
        if self.drivers.len() > ROOT_LIMIT {
            self.drivers.pop_last();
        }
    }

    fn local(
        &mut self,
        circuit_id: Id,
        c: &Component,
        port: usize,
        capability: ReleaseCapability,
        ties: &ControlTies,
    ) {
        if capability == Never {
            return;
        }
        self.insert(Driver {
            circuit_id,
            component_id: c.id,
            kind: c.kind.name(),
            port,
            constant_enabled: capability == Possible && ties.enabled(c),
            release_capability: capability,
        });
    }

    fn merge(&mut self, other: &Self) {
        self.variable |= other.variable;
        self.missing |= other.missing || other.drivers.is_empty();
        for &driver in &other.drivers {
            self.insert(driver);
        }
    }

    pub fn attach(&self, project: &Project, d: &mut Value) -> &'static str {
        let class = if self.variable || self.missing || self.drivers.is_empty() {
            "variable_or_unknown"
        } else {
            "tied_active"
        };
        d["release_classification"] = class.into();
        d["propagated"] = self.propagated.into();
        d["root_sources"] = self.drivers.iter().map(|r| r.report(project)).collect();
        class
    }
}

#[derive(Default)]
struct Group {
    count: usize,
    circuits: BTreeSet<Id>,
    samples: Vec<Value>,
}

#[derive(Default)]
pub(super) struct Summary {
    total: usize,
    tied: usize,
    groups: BTreeMap<(Option<Driver>, &'static str), Group>,
}

impl Summary {
    pub fn record(
        &mut self,
        circuit_id: Id,
        net_id: usize,
        origins: &Origins,
        class: &'static str,
    ) {
        self.total += 1;
        self.tied += usize::from(class == "tied_active");
        let unknown = origins.missing || origins.drivers.is_empty();
        for source in origins
            .drivers
            .iter()
            .copied()
            .map(Some)
            .chain(unknown.then_some(None))
        {
            let group = self.groups.entry((source, class)).or_default();
            group.count += 1;
            group.circuits.insert(circuit_id);
            if group.samples.len() < 8 {
                group
                    .samples
                    .push(json!({"circuit_id":circuit_id,"net_id":net_id}));
            }
        }
    }

    pub fn finish(self, project: &Project) -> Value {
        let groups: Vec<_> = self
            .groups
            .into_iter()
            .map(|((driver, classification), group)| {
                let root = driver.map(|r| {
                    let mut value = r.report(project);
                    value.as_object_mut().unwrap().remove("release_capability");
                    value
                });
                json!({"classification":classification,"root_source":root,
                "release_capability":driver.map_or(Unknown, |d|d.release_capability),
                "warning_count":group.count,"affected_circuits":group.circuits,
                "sample_nets":group.samples})
            })
            .collect();
        json!({"total_warnings":self.total,"tied_active_warnings":self.tied,
            "variable_or_unknown_warnings":self.total-self.tied,"groups":groups})
    }
}

#[derive(Default)]
pub(super) struct Releases {
    bridges: BTreeMap<(Id, Source), (ReleaseCapability, Origins)>,
    ties: BTreeMap<Id, ControlTies>,
}

impl Releases {
    pub fn get(&self, circuit: Id, c: &Component, port: usize, bit: u8) -> ReleaseCapability {
        self.bridges
            .get(&(
                circuit,
                Source {
                    port: (c.id, port),
                    bit,
                },
            ))
            .map_or_else(|| builtin(c, port), |entry| entry.0)
    }

    pub fn ties(&self, id: Id) -> Option<&ControlTies> {
        self.ties.get(&id)
    }

    pub fn origins(
        &self,
        evidence: &super::Evidence<'_>,
        net: &LogicalNet<'_>,
        bits: &[usize],
    ) -> Origins {
        let id = evidence.def.id;
        let mut out = Origins::default();
        for &bit in bits {
            for (cid, port, bit) in net.drivers(bit) {
                let key = (
                    id,
                    Source {
                        port: (cid, port),
                        bit,
                    },
                );
                if let Some((capability, roots)) = self.bridges.get(&key) {
                    if *capability != Never {
                        out.propagated = true;
                        out.merge(roots);
                        out.variable |= *capability == Unknown;
                    }
                } else {
                    let c = evidence.components[&cid];
                    out.local(id, c, port, builtin(c, port), evidence.ties);
                }
            }
        }
        out
    }

    /// Resolve only direct bridge transfers. Every ordinary component terminates
    /// the walk at its own contract. Work is bounded by the inspected graph's
    /// bridge and source edges. A bridge-only cycle stays unknown.
    pub fn hierarchy(project: &Project, analysis: &Analysis<'_>) -> Self {
        let mut releases = Self::default();
        let mut components = BTreeMap::new();
        for (&id, topology) in &analysis.topologies {
            let local: super::Components = project
                .circuit(id)
                .unwrap()
                .circuit
                .components
                .iter()
                .map(|c| (c.id, c))
                .collect();
            let ties = releases.ties.entry(id).or_default();
            for net in topology.nets().filter(|n| !n.mismatch) {
                ties.observe(&net, &local);
            }
            components.insert(id, local);
        }
        let bridges = &analysis.bridges;
        let drives: BTreeMap<_, _> = bridges
            .iter()
            .enumerate()
            .map(|(i, (_, to))| ((to.sheet, to.terminal), i))
            .collect();
        let mut readers = vec![vec![]; bridges.len()];
        let mut waiting = vec![0; bridges.len()];
        let mut values = vec![Possible; bridges.len()];
        let mut roots = vec![Origins::default(); bridges.len()];
        let mut ready = vec![];
        for (i, (from, to)) in bridges.iter().enumerate() {
            let id = analysis.sheets[from.sheet].circuit_id;
            let net = analysis.topologies[&id].net(from.net_id).unwrap();
            let bit = usize::from(from.terminal.bit);
            let target = components[&analysis.sheets[to.sheet].circuit_id][&to.terminal.port.0];
            if net.pull(bit) != Bit::Unknown
                // A pulled three-state Pin can retain an initial all-X input.
                || (target.kind == Kind::Pin && !target.pin.three_state && target.pin.pull != PinPull::None)
            {
                values[i] = Never;
            } else {
                for (component, port, bit) in net.drivers(bit) {
                    let source = Source {
                        port: (component, port),
                        bit,
                    };
                    if let Some(&j) = drives.get(&(from.sheet, source)) {
                        readers[j].push(i);
                        waiting[i] += 1;
                    } else {
                        let c = components[&id][&component];
                        let value = if c.kind == Kind::Pin && from.sheet != 0 {
                            Unknown // unbound or mismatched input bridge
                        } else {
                            builtin(c, port)
                        };
                        values[i] = resolve(values[i], value);
                        roots[i].local(id, c, port, value, &releases.ties[&id]);
                    }
                }
            }
            if waiting[i] == 0 {
                ready.push(i);
            }
        }
        while let Some(j) = ready.pop() {
            for &i in &readers[j] {
                values[i] = resolve(values[i], values[j]);
                if values[i] != Never {
                    // A ready bridge cannot still be waiting on itself.
                    let [target, source] = roots.get_disjoint_mut([i, j]).unwrap();
                    target.merge(source);
                }
                waiting[i] -= 1;
                if waiting[i] == 0 {
                    ready.push(i);
                }
            }
        }
        // Net findings are per definition. Only publish a definite capability
        // when all occurrences agree, including occurrences with a broken link.
        for (sheet, instance) in analysis.sheets.iter().enumerate() {
            let id = instance.circuit_id;
            for c in &project.circuit(id).unwrap().circuit.components {
                if !matches!(c.kind, Kind::Subcircuit(_))
                    && !(sheet != 0 && c.kind == Kind::Pin && !c.output)
                {
                    continue;
                }
                for port in (0..c.ports().len()).filter(|&p| c.drives_port(p)) {
                    for bit in 0..c.port_width(port).unwrap() {
                        let source = Source {
                            port: (c.id, port),
                            bit,
                        };
                        let bridge = drives.get(&(sheet, source)).filter(|&&i| waiting[i] == 0);
                        let value = bridge.map_or(Unknown, |&i| values[i]);
                        let (old, origins) = releases
                            .bridges
                            .entry((id, source))
                            .or_insert_with(|| (value, Origins::default()));
                        if *old != value {
                            *old = Unknown;
                        }
                        if let Some(&i) = bridge
                            && value != Never
                        {
                            origins.merge(&roots[i]);
                        }
                    }
                }
            }
        }
        releases
    }
}

fn resolve(left: ReleaseCapability, right: ReleaseCapability) -> ReleaseCapability {
    match (left, right) {
        (Never, _) | (_, Never) => Never,
        (Unknown, _) | (_, Unknown) => Unknown,
        _ => Possible,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use slew_core::{MemoryInterface, Point};

    #[test]
    fn w6_release_follows_actual_enable_and_output_modes() {
        let mut pin = Component::new(Kind::Pin, Point::ZERO);
        pin.pin.pull = PinPull::Up;
        assert_eq!(builtin(&pin, 0), Never);
        pin.pin.three_state = true;
        assert_eq!(builtin(&pin, 0), Possible);
        let mut ram = Component::new(Kind::Ram, Point::ZERO);
        ram.memory.interface = MemoryInterface::Separate;
        ram.memory.simple = true;
        assert_eq!(builtin(&ram, 0), Never);
        ram.memory.simple = false;
        assert_eq!(builtin(&ram, 0), Possible);
        ram.memory.simple = true;
        ram.memory.interface = MemoryInterface::SharedAsync;
        assert_eq!(builtin(&ram, 0), Possible);
        for kind in Plexer::ALL {
            let mut c = Component::new(Kind::Plexer(kind), Point::ZERO);
            c.plexing.enable = true;
            let out = (0..c.ports().len()).find(|&i| c.drives_port(i)).unwrap();
            let can_disable = !matches!(kind, Plexer::DisplayDecoder | Plexer::BitSelector);
            assert_eq!(builtin(&c, out), if can_disable { Possible } else { Never });
            c.plexing.disabled_zero = true;
            if kind == Plexer::PriorityEncoder {
                assert_eq!(builtin(&c, 0), Possible);
                assert_eq!(builtin(&c, 1), Never);
                assert_eq!(builtin(&c, 2), Never);
                c.plexing.no_input_zero = true;
            }
            assert_eq!(builtin(&c, out), Never);
            c.plexing.three_state = true;
            assert_eq!(
                builtin(&c, out),
                if matches!(kind, Plexer::Decoder | Plexer::Demultiplexer) {
                    Possible
                } else {
                    Never
                }
            );
        }
        for kind in [
            Kind::Rom,
            Kind::PlaRom,
            Kind::Transistor,
            Kind::TransmissionGate,
            Kind::Register,
        ] {
            assert_eq!(builtin(&Component::new(kind, Point::ZERO), 0), Possible);
        }
    }
}
