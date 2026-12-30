//! Read-only adaptation from simulation state to UI values and localized diagnostics.
use super::values::{input_value, probe_text, signal};
use slew_core::{Circuit, Kind};
use slew_core::{Id, Radix, Value, plugin::api::Shape};
use slew_editor::{
    SignalView,
    simulation::{SignalMap, SignalSource},
};
use slew_editor::{SimulationIssue, SimulationView, i18n::tr};
use slew_sim::{Bit, Problem, Simulator};
use std::{
    collections::{BTreeMap, HashMap},
    sync::{Arc, OnceLock},
};

struct Sample {
    raw: Value,
    mismatch: bool,
    radix: Option<Radix>,
    formatted: OnceLock<Arc<SignalView>>,
}
#[derive(Default)]
struct Values(Vec<Sample>);
impl SignalSource for Values {
    fn style(&self, i: usize) -> (slew_editor::SignalTone, bool) {
        let s = &self.0[i];
        (super::values::tone(s.raw, s.mismatch), s.raw.width() > 1)
    }
    fn signal(&self, i: usize) -> &Arc<SignalView> {
        let sample = &self.0[i];
        sample.formatted.get_or_init(|| {
            let mut view = signal(sample.raw, sample.mismatch);
            if let Some(radix) = sample.radix {
                view.text = probe_text(sample.raw, radix);
            }
            Arc::new(view)
        })
    }
}

/// Membership and probe-local projections are rebuilt on every Configure,
/// including instance navigation. No simulator borrow crosses a snapshot.
#[derive(Default)]
pub(crate) struct Projection {
    wires: Arc<HashMap<Id, usize>>,
    ports: Arc<HashMap<(Id, usize), usize>>,
    extras: Vec<(Id, usize, Option<Radix>)>,
    devices: Vec<usize>,
    last: Arc<Values>,
    spare: Option<Arc<Values>>,
    graphics: BTreeMap<Id, Arc<[Shape]>>,
    ready: bool,
}
impl Projection {
    fn prepare(&mut self, circuit: &Circuit, sim: &Simulator) {
        let mut wires = HashMap::new();
        let mut ports = HashMap::new();
        let mut count = 0;
        for (i, net) in sim.signal_nets().enumerate() {
            count += 1;
            for &id in net.wires {
                wires.insert(id, i);
            }
            for &p in net.ports {
                ports.insert(p, i);
            }
        }
        for net in sim.signal_nets().filter(|n| n.width_mismatch) {
            let mut widths = HashMap::new();
            for &(id, index) in net.ports {
                if let Some(v) = sim.port_value(id, index) {
                    let i = widths.entry(v.width()).or_insert_with(|| {
                        self.extras.push((id, index, None));
                        count + self.extras.len() - 1
                    });
                    ports.insert((id, index), *i);
                } else {
                    ports.remove(&(id, index));
                }
            }
        }
        for (i, c) in circuit.components.iter().enumerate() {
            if c.kind == Kind::Probe
                && let Some(slot) = ports.get_mut(&(c.id, 0))
            {
                *slot = count + self.extras.len();
                self.extras.push((c.id, 0, Some(c.radix)));
            }
            if c.kind.is_storage()
                || sim.input(c.id).is_some()
                || matches!(
                    c.kind,
                    Kind::Clock
                        | Kind::Plugin
                        | Kind::Ram
                        | Kind::RgbLed
                        | Kind::DotMatrix
                        | Kind::Keyboard
                        | Kind::Tty
                        | Kind::Joystick
                        | Kind::Led
                        | Kind::SevenSegment
                        | Kind::HexDisplay
                        | Kind::LedBar
                        | Kind::ResetPulse
                        | Kind::Breakpoint
                        | Kind::Button
                )
            {
                self.devices.push(i);
            }
        }
        self.wires = Arc::new(wires);
        self.ports = Arc::new(ports);
        self.ready = true;
    }
    fn signals(&mut self, circuit: &Circuit, sim: &Simulator, view: &mut SimulationView) {
        if !self.ready {
            self.prepare(circuit, sim);
        }
        // The UI usually holds the latest snapshot. Recycle the previous
        // buffer only after every reader has released it.
        let mut next = self
            .spare
            .take()
            .and_then(Arc::into_inner)
            .map_or_else(|| Vec::with_capacity(self.last.0.len()), |values| values.0);
        next.clear();
        let mut push = |raw: Value, mismatch: bool, radix: Option<Radix>| {
            // Reading get() never waits on the consumer's lazy formatting.
            let formatted = self
                .last
                .0
                .get(next.len())
                .and_then(|prev| {
                    prev.formatted.get().filter(|_| {
                        prev.raw == raw && prev.mismatch == mismatch && prev.radix == radix
                    })
                })
                .cloned()
                .map(OnceLock::from)
                .unwrap_or_default();
            next.push(Sample {
                raw,
                mismatch,
                radix,
                formatted,
            });
        };
        for net in sim.signal_nets() {
            push(net.value, net.width_mismatch, None);
        }
        for &(id, index, radix) in &self.extras {
            let value = sim.port_value(id, index).expect("port in current topology");
            push(value, sim.port_mismatch(id, index), radix);
        }
        let values = Arc::new(Values(next));
        self.spare = Some(std::mem::replace(&mut self.last, values.clone()));
        view.wires = SignalMap::shared(self.wires.clone(), values.clone());
        view.ports = SignalMap::shared(self.ports.clone(), values);
    }
}

fn present(circuit: &Circuit, sim: &Simulator, cache: &mut Projection) -> SimulationView {
    let mut view = SimulationView {
        enabled: sim.enabled(),
        pending: sim.pending_count(),
        steps: sim.steps(),
        limited: sim.limited(),
        ..Default::default()
    };
    cache.signals(circuit, sim, &mut view);
    for &index in &cache.devices {
        let c = &circuit.components[index];
        if c.kind == Kind::Plugin {
            if let Some(image) = sim.plugin_raster(c.id) {
                view.plugin_rasters.insert(c.id, image.clone());
            }
            if let Some(graphics) = sim.plugin_graphics(c.id) {
                let shared = cache.graphics.entry(c.id).or_default();
                if shared.as_ref() != graphics {
                    *shared = graphics.into();
                }
                view.plugin_graphics.insert(c.id, shared.clone());
            }
        }
        if c.kind == Kind::Clock {
            view.clocks.insert(c.id);
        }
        if c.kind == Kind::Ram
            && let Some(contents) = sim.memory_contents(c.id)
        {
            view.memories.insert(c.id, contents.clone());
        }
        if c.kind.is_storage()
            && let Some(value) = sim.stored_value(c.id)
        {
            view.storage.insert(c.id, signal(value, false));
        }
        if c.kind == Kind::RgbLed
            && let Some(rgb) = sim.rgb_color(c.id)
        {
            view.rgb.insert(c.id, rgb);
        }
        if c.kind == Kind::DotMatrix
            && let Some(cells) = sim.matrix_cells(c.id)
        {
            view.matrices.insert(
                c.id,
                cells
                    .into_iter()
                    .map(|bit| match bit {
                        Bit::One => Some(true),
                        Bit::Zero => Some(false),
                        _ => None,
                    })
                    .collect(),
            );
        }
        if c.kind == Kind::Keyboard
            && let Some(buffer) = sim.keyboard_buffer(c.id)
        {
            view.keyboards.insert(c.id, buffer);
        }
        if c.kind == Kind::Tty
            && let Some(screen) = sim.tty(c.id)
        {
            view.ttys.insert(
                c.id,
                slew_editor::TtyView {
                    lines: screen.lines.clone(),
                    row: screen.row,
                    column: screen.column,
                },
            );
        }
        if c.kind == Kind::Joystick
            && let Some(offset) = sim.joystick(c.id)
        {
            view.joysticks.insert(c.id, offset);
        }
        if c.kind == Kind::HexDisplay
            && let Some(digits) = sim.hex_indicators(c.id)
        {
            view.indicators.insert(c.id, digits[0]);
            view.hex_indicators.insert(c.id, digits);
        }
        if c.kind == Kind::LedBar
            && let Some(lights) = sim.led_bar_lights(c.id)
        {
            view.led_bar_lights.insert(c.id, lights);
        }
        if c.kind == Kind::ResetPulse
            && let Some(ticks) = sim.reset_pulse_remaining(c.id)
        {
            view.reset_pulse_remaining.insert(c.id, ticks);
        }
        if c.kind == Kind::Breakpoint && sim.is_breakpoint_active(c.id) {
            view.active_breakpoints.insert(c.id);
        }
        if matches!(c.kind, Kind::Led | Kind::SevenSegment)
            && let Some(lights) = sim.indicator(c.id)
        {
            view.indicators.insert(c.id, lights);
        }
        if c.kind == Kind::Button {
            view.buttons
                .insert(c.id, sim.input(c.id).is_some_and(|v| v.number() == Some(1)));
        }
        if c.kind != Kind::Button
            && let Some(value) = sim.input(c.id)
        {
            view.inputs.insert(c.id, input_value(value));
        }
    }
    view.has_clocks = sim.has_clocks();
    for (id, error) in sim.plugin_errors() {
        view.plugin_errors.insert(id, error.into());
    }
    view
}
fn append_issues(
    view: &mut SimulationView,
    circuit: &Circuit,
    diagnostics: Vec<slew_sim::Diagnostic>,
) {
    for diagnostic in diagnostics {
        let message = match diagnostic.problem {
            Problem::WidthMismatch => "Incompatible bit widths",
            Problem::ErrorSignal => "Error signal: conflicting drivers / undefined input",
            Problem::PropagationLimit => "Propagation limit: check feedback, then Reset or Run",
        };
        let names: Vec<_> = diagnostic
            .components
            .iter()
            .take(3)
            .filter_map(|id| circuit.component(*id))
            .map(|c| {
                if c.label.is_empty() {
                    format!("{} #{}", tr(c.kind.name()), c.id)
                } else {
                    c.label.clone()
                }
            })
            .collect();
        view.issues.push(SimulationIssue {
            message: format!("{}\n{}", tr(message), names.join(", ")),
            targets: diagnostic
                .components
                .into_iter()
                .chain(diagnostic.wires)
                .collect(),
        });
    }
}
#[cfg(any(test, feature = "test-support"))]
pub fn present_project(
    circuit: &Circuit,
    sim: &slew_sim::ProjectSimulator,
    path: &[Id],
) -> SimulationView {
    project(circuit, sim, path, &mut Projection::default())
}
pub(crate) fn project(
    circuit: &Circuit,
    sim: &slew_sim::ProjectSimulator,
    path: &[slew_core::Id],
    cache: &mut Projection,
) -> SimulationView {
    let mut view = sim
        .view(path)
        .map(|s| present(circuit, s, cache))
        .unwrap_or_default();
    view.enabled = sim.enabled();
    view.pending = sim.pending_count();
    view.steps = sim.steps();
    view.limited = sim.limited();
    view.has_clocks = sim.has_clocks();
    view.ticks = sim.ticks();
    if !path.is_empty() {
        view.inputs.retain(|id, _| {
            circuit
                .component(*id)
                .is_some_and(|c| matches!(c.kind, Kind::Switch | Kind::DipSwitch))
        });
    }
    let plugin_failures = sim.plugin_failures();
    view.plugin_error_count = plugin_failures.len();
    for (instance, id, error) in plugin_failures {
        if instance.starts_with(path) {
            let target = instance.get(path.len()).copied().unwrap_or(id);
            view.issues.push(SimulationIssue {
                message: format!("{} #{}: {error}", tr("Plugin"), id),
                targets: std::collections::BTreeSet::from([target]),
            });
        }
    }
    append_issues(&mut view, circuit, sim.diagnostics(path));
    if let Some(error) = sim.error() {
        view.issues.push(SimulationIssue {
            message: tr(error).into(),
            targets: Default::default(),
        });
    }
    view
}
