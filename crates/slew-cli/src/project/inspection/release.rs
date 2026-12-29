//! Intentional electrical release, independent of transient unknown data.
use serde::Serialize;
use serde_json::{Value, json};
use slew_core::{Bit, Component, Id, Kind, ParityOutput, PinPull, Plexer, Project};
use slew_core::{MemoryRole, PlexerRole};
use slew_sim::LogicalNet;
use slew_sim::combinational::{Source, hierarchy::Analysis};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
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
        let mut add = |port: usize, high: bool| {
            let active = u8::from(high);
            let tied = self.0.get(&(c.id, port)).copied();
            let mut item = json!({"component_id":c.id, "control_port":port,
                "control_port_name":c.port_name(port), "active_level":active,
                "constant_enabled": tied == Some(active)});
            if let Some(value) = tied {
                item["tied_constant"] = value.into();
            }
            controls.push(item);
        };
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
        controls
    }
}

#[derive(Default)]
pub(super) struct Releases(BTreeMap<(Id, Source), ReleaseCapability>);

impl Releases {
    pub fn get(&self, circuit: Id, c: &Component, port: usize, bit: u8) -> ReleaseCapability {
        self.0
            .get(&(
                circuit,
                Source {
                    port: (c.id, port),
                    bit,
                },
            ))
            .copied()
            .unwrap_or_else(|| builtin(c, port))
    }

    /// Resolve only direct bridge transfers. Every ordinary component terminates
    /// the walk at its own contract. Work is bounded by the inspected graph's
    /// bridge and source edges. A bridge-only cycle stays unknown.
    pub fn hierarchy(project: &Project, analysis: &Analysis<'_>) -> Self {
        let mut components = BTreeMap::new();
        for &id in analysis.topologies.keys() {
            for c in &project.circuit(id).unwrap().circuit.components {
                components.insert((id, c.id), c);
            }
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
        let mut ready = vec![];
        for (i, (from, to)) in bridges.iter().enumerate() {
            let id = analysis.sheets[from.sheet].circuit_id;
            let net = analysis.topologies[&id].net(from.net_id).unwrap();
            let bit = usize::from(from.terminal.bit);
            let target = components[&(analysis.sheets[to.sheet].circuit_id, to.terminal.port.0)];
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
                        let c = components[&(id, component)];
                        let value = if c.kind == Kind::Pin && from.sheet != 0 {
                            Unknown // unbound or mismatched input bridge
                        } else {
                            builtin(c, port)
                        };
                        values[i] = resolve(values[i], value);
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
                waiting[i] -= 1;
                if waiting[i] == 0 {
                    ready.push(i);
                }
            }
        }
        // Net findings are per definition. Only publish a definite capability
        // when all occurrences agree, including occurrences with a broken link.
        let mut releases = Self::default();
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
                        let value = drives
                            .get(&(sheet, source))
                            .filter(|&&i| waiting[i] == 0)
                            .map_or(Unknown, |&i| values[i]);
                        releases
                            .0
                            .entry((id, source))
                            .and_modify(|old| {
                                if *old != value {
                                    *old = Unknown;
                                }
                            })
                            .or_insert(value);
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
