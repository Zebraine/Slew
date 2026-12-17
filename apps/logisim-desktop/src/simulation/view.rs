//! Read-only adaptation from simulation state to UI values and localized diagnostics.
use super::values::{input_value, probe_text, signal};
use logisim_core::{Circuit, Kind};
use logisim_editor::{SimulationIssue, SimulationView, i18n::tr};
use logisim_sim::{Bit, Problem, Simulator};
use std::{collections::BTreeMap, sync::Arc};

fn present(circuit: &Circuit, sim: &Simulator) -> SimulationView {
    let mut view = SimulationView {
        enabled: sim.enabled(),
        pending: sim.pending_count(),
        steps: sim.steps(),
        limited: sim.limited(),
        ..Default::default()
    };
    // Net membership is borrowed from this instance for this snapshot only. All ordinary
    // wires/ports (including tunnels) share one formatting allocation per resolved net.
    for net in sim.signal_nets() {
        let presented = Arc::new(signal(net.value, net.width_mismatch));
        for &id in net.wires {
            view.wires.insert(id, Arc::clone(&presented));
        }
        let mut mismatched = BTreeMap::new();
        for &(id, index) in net.ports {
            let port = if net.width_mismatch {
                let Some(value) = sim.port_value(id, index) else {
                    continue;
                };
                Arc::clone(
                    mismatched
                        .entry(value.width())
                        .or_insert_with(|| Arc::new(signal(value, true))),
                )
            } else {
                Arc::clone(&presented)
            };
            view.ports.insert((id, index), port);
        }
    }
    for c in &circuit.components {
        if let Some(image) = sim.plugin_raster(c.id) {
            view.plugin_rasters.insert(c.id, Arc::clone(image));
        }
        if c.kind == Kind::Plugin
            && let Some(graphics) = sim.plugin_graphics(c.id)
        {
            view.plugin_graphics.insert(c.id, graphics.to_vec());
        }
        if c.kind == Kind::Probe
            && let Some(value) = sim.port_value(c.id, 0)
            && let Some(presented) = view.ports.get_mut(&(c.id, 0))
        {
            // A probe's radix is local to the probe, not a property of its net.
            Arc::make_mut(presented).text = probe_text(value, c.radix);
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
                logisim_editor::TtyView {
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
        if matches!(c.kind, Kind::Led | Kind::SevenSegment | Kind::HexDisplay)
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
    diagnostics: Vec<logisim_sim::Diagnostic>,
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
pub fn present_project(
    circuit: &Circuit,
    sim: &logisim_sim::ProjectSimulator,
    path: &[logisim_core::Id],
) -> SimulationView {
    let mut view = sim
        .view(path)
        .map(|s| present(circuit, s))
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
