//! Topology synchronization, retained instance state and electrical invalidation.
use crate::network::Network;
use crate::{CircuitSnapshot, Simulator, Value, io, memory, network, pins, sequential, terminal};
use slew_core::{Circuit, Id, Kind, Point};

/// State is stored once, sorted for infrequent id-based edits and views.
/// A stable plan binds each entry to its slot until the next electrical edit.
#[derive(Clone)]
pub(crate) struct States<T>(Box<[(Id, T)]>);
impl<T> FromIterator<(Id, T)> for States<T> {
    fn from_iter<I: IntoIterator<Item = (Id, T)>>(items: I) -> Self {
        let mut entries: Vec<_> = items.into_iter().collect();
        entries.sort_unstable_by_key(|e| e.0);
        Self(entries.into_boxed_slice())
    }
}
impl<T> Default for States<T> {
    fn default() -> Self {
        Self(Box::default())
    }
}
impl<T> States<T> {
    pub fn entries(&self) -> &[(Id, T)] {
        &self.0
    }
    pub fn slot(&self, id: &Id) -> Option<usize> {
        self.0.binary_search_by_key(id, |e| e.0).ok()
    }
    pub fn get(&self, id: &Id) -> Option<&T> {
        Some(&self.0[self.slot(id)?].1)
    }
    pub fn get_mut(&mut self, id: &Id) -> Option<&mut T> {
        Some(self.by_slot_mut(self.slot(id)?))
    }
    pub fn by_slot_mut(&mut self, index: usize) -> &mut T {
        &mut self.0[index].1
    }
    pub fn take(&mut self) -> std::collections::BTreeMap<Id, T> {
        std::mem::take(&mut self.0).into_iter().collect()
    }
}

impl Simulator {
    /// Recompile edited topology. Selection, input pokes and view changes are not document edits.
    pub fn synchronize(&mut self, circuit: &Circuit) -> bool {
        if *self.circuit == *circuit {
            return false;
        }
        self.replace_circuit(CircuitSnapshot::Standalone(circuit.clone().into()))
    }
    pub(crate) fn synchronize_snapshot(&mut self, snapshot: CircuitSnapshot) -> bool {
        if *self.circuit == *snapshot {
            // Even an unchanged child must release the previous project.
            self.circuit = snapshot;
            return false;
        }
        self.replace_circuit(snapshot)
    }
    fn replace_circuit(&mut self, snapshot: CircuitSnapshot) -> bool {
        let circuit = &*snapshot;
        self.synchronize_displays(circuit);
        self.synchronize_terminals(circuit);
        self.synchronize_plugins(circuit);
        if electrically_equal(&self.circuit, circuit) {
            // Annotation insertion/removal can shift indices without changing any nets.
            self.plan = crate::execution::Plan::compile(circuit, &self.network).into();
            // Persistence edits can add or remove the last stateful observer.
            if let Some(Ok(plan)) = &mut self.stable_plan {
                plan.refresh_tracking(&self.plan);
            }
            self.circuit = snapshot;
            self.update_displays(None);
            return false;
        }
        self.adapt_state(circuit);
        self.network = Network::compile(circuit).into();
        self.initial_resolution = None;
        self.stable_template = None;
        self.plan = crate::execution::Plan::compile(circuit, &self.network).into();
        self.circuit = snapshot;
        self.stable_plan = None;
        self.initialize();
        true
    }
    pub(crate) fn adapt_state(&mut self, circuit: &Circuit) {
        self.instruments.adapt(circuit);
        self.inputs = circuit
            .components
            .iter()
            .filter(|c| io::control_bits(c).is_some())
            .map(|c| {
                let bits = io::control_bits(c).expect("interactive input");
                let previous = self.inputs.get(&c.id).copied().filter(|_| {
                    self.circuit
                        .component(c.id)
                        .is_some_and(|old| old.kind == c.kind)
                });
                let value = if c.kind == Kind::DipSwitch {
                    Value::known(bits, previous.and_then(Value::number).unwrap_or(0))
                } else {
                    previous
                        .filter(|v| v.width() == bits)
                        .unwrap_or_else(|| pins::initial(c, bits))
                };
                (c.id, value)
            })
            .collect();
        self.joysticks = circuit
            .components
            .iter()
            .filter(|c| c.kind == Kind::Joystick)
            .map(|c| (c.id, self.joysticks.get(&c.id).copied().unwrap_or_default()))
            .collect();
        let mut storage = self.storage.take();
        self.storage = circuit
            .components
            .iter()
            .filter(|c| c.kind.is_sequential())
            .map(|c| {
                let state = storage
                    .remove(&c.id)
                    .and_then(|s| s.adapt(c))
                    .unwrap_or_else(|| sequential::State::new(c));
                (c.id, state)
            })
            .collect();
        let mut memories = self.memories.take();
        self.memories = circuit
            .components
            .iter()
            .filter(|c| c.kind == Kind::Ram)
            .map(|c| {
                let config = c.memory_logic().expect("RAM configuration");
                let state = memories
                    .remove(&c.id)
                    .map(|s| s.adapt(&config))
                    .unwrap_or_else(|| memory::State::new(&config));
                (c.id, state)
            })
            .collect();
    }
    pub fn reset(&mut self) {
        self.audio_events.clear();
        self.reset_devices();
    }
    pub(crate) fn reset_devices(&mut self) {
        // Plugin phase VMs (including faulted ones) cannot survive an explicit reset.
        if !self.plugin_states.is_empty() {
            self.stable_plan = None;
        }
        self.plugin_states.clear();
        self.synchronize_plugins(&self.circuit.clone());
        self.reset_displays();
        self.instruments = Default::default();
        self.instruments.adapt(&self.circuit);
        self.terminals = self
            .circuit
            .components
            .iter()
            .filter(|c| c.kind.is_terminal())
            .map(|c| (c.id, terminal::State::new(c)))
            .collect();
        for offset in self.joysticks.values_mut() {
            *offset = Point::ZERO;
        }
        for (id, input) in &mut self.inputs {
            *input = pins::initial(
                self.circuit.component(*id).expect("interactive input"),
                input.width(),
            );
        }
        self.storage = self
            .circuit
            .components
            .iter()
            .filter(|c| c.kind.is_sequential())
            .map(|c| (c.id, sequential::State::new(c)))
            .collect();
        self.memories = self
            .circuit
            .components
            .iter()
            .filter(|c| c.kind == Kind::Ram)
            .map(|c| {
                (
                    c.id,
                    memory::State::new(&c.memory_logic().expect("RAM configuration")),
                )
            })
            .collect();
        self.initialize();
    }
    pub(crate) fn initialize(&mut self) {
        self.invalidate_stable_values();
        self.dense = None;
        self.drives = self
            .display_decoders
            .iter()
            .flat_map(|(&id, segments)| {
                segments.iter().enumerate().map(move |(i, &v)| ((id, i), v))
            })
            .collect();
        self.pending = self
            .inputs
            .iter()
            .filter(|(id, _)| {
                self.circuit
                    .component(**id)
                    .is_some_and(|c| !matches!(c.kind, Kind::Switch | Kind::DipSwitch))
            })
            .map(|(id, value)| ((*id, 0), *value))
            .collect();
        self.initialize_pulses();
        self.resolution = match &self.initial_resolution {
            Some(initial) if self.drives.is_empty() => (**initial).clone(),
            _ => network::Resolution::new(&self.network, &self.drives),
        };
        self.values = self.resolution.values(&self.network);
        self.changed_nets = crate::work::WorkSet::new(self.network.nets.len());
        // Held decoder outputs are restored before their first ordinary sample.
        self.initial_batch = true;
        self.progress.reset();
        self.limited = false;
        // Publish initial device drives. Expressions and RAM reads run on the first pass.
        self.needs_evaluation = !self.network.drivers.is_empty()
            || !self.plugin_states.is_empty()
            || !self.plan.breakpoints.is_empty();
        self.schedule_controls(None);
        self.schedule_storage(None);
        self.schedule_decoders(true, None);
        self.schedule_terminals(None);
        self.initialize_plugins();
    }
}

fn electrically_equal(a: &Circuit, b: &Circuit) -> bool {
    let components = |c: &slew_core::Component| {
        (
            c.id,
            c.kind,
            c.ports(),
            c.bits.clamp(1, 32),
            c.interface
                .ports
                .iter()
                .map(|p| (p.pin, p.bits, p.output))
                .collect::<Vec<_>>(),
            (
                (c.kind == Kind::Pin).then_some((c.output, c.pin)),
                c.gate_logic(),
                c.plugin.clone(),
            ),
            (c.kind == Kind::Constant).then_some(c.constant),
            (c.kind == Kind::Splitter).then_some(c.splitter.clone()),
            (
                (c.kind == Kind::BitExtender).then_some((c.input_bits, c.extension)),
                (c.kind == Kind::BitSlice).then_some((c.input_bits, c.bit_slice)),
                (c.kind == Kind::ReductionGate).then_some(c.reduction),
                (c.kind == Kind::HexDisplay).then_some(c.io.hex_digits),
                (c.kind == Kind::ResetPulse).then_some(c.reset_pulse),
                (c.kind == Kind::Breakpoint).then_some((
                    c.breakpoint.mode,
                    c.breakpoint.active_high,
                    c.breakpoint.enabled,
                )),
            ),
            c.kind.is_sequential().then_some(c.sequential),
            (
                (
                    c.controlled_logic(),
                    (c.kind == Kind::PullResistor).then_some(c.bus.pull),
                ),
                c.kind.is_transistor().then_some(c.transistor),
                c.parity_logic(),
                matches!(c.kind, Kind::Latch(_)).then_some(c.latch_enable),
                c.plexer_logic(),
                c.arithmetic_logic(),
                (
                    c.memory_logic(),
                    (c.kind == Kind::Rom).then(|| c.memory.contents.clone()),
                ),
                (c.kind == Kind::PlaRom).then_some(c.pla.clone()),
                c.kind.is_terminal().then_some(c.terminal),
                (c.kind == Kind::Slider).then_some(c.io.slider_value),
                (c.kind == Kind::RgbLed).then_some(c.io.rgb_multibit),
                (c.kind == Kind::DotMatrix).then_some((
                    c.io.matrix_columns,
                    c.io.matrix_rows,
                    c.io.matrix_input,
                )),
            ),
            if c.kind == Kind::Tunnel {
                c.label.clone()
            } else {
                String::new()
            },
        )
    };
    a.wires == b.wires
        && a.components
            .iter()
            .filter(|c| !c.kind.is_annotation())
            .map(components)
            .eq(b
                .components
                .iter()
                .filter(|c| !c.kind.is_annotation())
                .map(components))
}
