#![forbid(unsafe_code)]
//! Bounded signal propagation and sequential state, independent of the GUI.
pub mod analysis;
mod budget;
mod instruments;
pub use instruments::BreakpointHit;
pub mod combinational;
mod engine;
mod execution;
mod gates;
mod hierarchy;
mod packed;
mod progress;
pub mod stable;
#[cfg(test)]
mod tests;
mod work;
pub use hierarchy::{
    CompiledTemplate, PluginStateSnapshot, ProjectCheckpoint, ProjectSimulator, Savepoint,
    SignalSelection, explain,
};
mod arithmetic;
mod bus;
mod displays;
mod io;
mod joystick;
mod terminal;
pub use terminal::TtyScreen;
mod latches;
mod memory;
mod network;
pub use network::{LogicalNet, Topology};
mod parity;
mod pins;
mod pla;
mod plexers;
mod plugins;
pub use plugins::{PluginFrame, audio::PluginAudioEvent};
mod random;
mod sequential;
mod transistors;
mod value;
pub use slew_core::{Bit, Value};

/// A borrowed, instance-local resolved net. Membership is valid only for this read.
/// On width mismatch, ports must use `Simulator::port_value` for their declared width.
pub struct SignalNet<'a> {
    pub value: Value,
    pub width_mismatch: bool,
    pub wires: &'a [slew_core::Id],
    pub ports: &'a [(slew_core::Id, usize)],
}
use network::Network;
use slew_core::{Circuit, Id, Point};
use std::collections::BTreeMap;
use std::sync::Arc;

const PROPAGATION_LIMIT: usize = 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Problem {
    WidthMismatch,
    ErrorSignal,
    PropagationLimit,
}
#[derive(Clone, Debug)]
pub struct Diagnostic {
    pub problem: Problem,
    pub components: Vec<Id>,
    pub wires: Vec<Id>,
}

/// A definition index belongs to one immutable snapshot. Resolve IDs only
/// during synchronization, never while evaluating a component.
#[derive(Clone)]
enum CircuitSnapshot {
    Standalone(Arc<Circuit>),
    Shared(Arc<slew_core::Project>, usize),
}

impl std::ops::Deref for CircuitSnapshot {
    type Target = Circuit;

    fn deref(&self) -> &Circuit {
        match self {
            Self::Standalone(circuit) => circuit,
            Self::Shared(project, index) => &project.circuits[*index].circuit,
        }
    }
}

pub struct Simulator {
    headless: bool,
    defer_visuals: bool,
    needs_evaluation: bool,
    plugins: slew_plugin::Registry,
    plugin_states: BTreeMap<Id, plugins::State>,
    audio_events: plugins::audio::AudioQueue,
    circuit: CircuitSnapshot,
    network: Arc<Network>,
    initial_resolution: Option<Arc<network::Resolution>>,
    resolution: network::Resolution,
    dense: Option<Box<stable::Dense>>,
    changed_nets: work::WorkSet,
    changes: Option<Box<hierarchy::changes::Changes>>,
    initial_batch: bool,
    plan: Arc<execution::Plan>,
    stable_template: Option<Result<Arc<stable::Template>, stable::Failure>>,
    stable_plan: Option<Result<stable::Plan, stable::Failure>>,
    inputs: BTreeMap<Id, Value>,
    joysticks: BTreeMap<Id, Point>,
    terminals: BTreeMap<Id, terminal::State>,
    matrices: BTreeMap<Id, displays::MatrixState>,
    display_decoders: BTreeMap<Id, [Value; 7]>,
    display_ticks: u64,
    instruments: instruments::Instruments,
    storage: engine::States<sequential::State>,
    memories: engine::States<memory::State>,
    drives: BTreeMap<network::Port, Value>,
    pending: BTreeMap<network::Port, Value>,
    values: Vec<Value>,
    enabled: bool,
    limited: bool,
    progress: progress::Propagation,
}
impl Default for Simulator {
    fn default() -> Self {
        Self {
            headless: false,
            defer_visuals: false,
            needs_evaluation: false,
            plugins: Default::default(),
            plugin_states: BTreeMap::new(),
            audio_events: Default::default(),
            circuit: CircuitSnapshot::Standalone(Arc::default()),
            network: Arc::default(),
            initial_resolution: None,
            resolution: network::Resolution::default(),
            dense: None,
            changed_nets: work::WorkSet::default(),
            changes: None,
            initial_batch: false,
            plan: Arc::default(),
            stable_template: None,
            stable_plan: None,
            inputs: BTreeMap::new(),
            joysticks: BTreeMap::new(),
            terminals: BTreeMap::new(),
            matrices: BTreeMap::new(),
            display_decoders: BTreeMap::new(),
            display_ticks: 0,
            instruments: Default::default(),
            storage: Default::default(),
            memories: Default::default(),
            drives: BTreeMap::new(),
            pending: BTreeMap::new(),
            values: vec![],
            enabled: true,
            limited: false,
            progress: progress::Propagation::default(),
        }
    }
}
