//! One read-only export of the selected instance. Normal execution stays headless.
use super::{MemoryLease, Runtime, Scope};
use crate::{Error, Result};
use serde_json::Value;
use slew_core::{Bit, Id, Kind, Project};
use slew_editor::{
    SimulationView,
    simulation::values::{input_value, probe_text, signal},
};
use std::sync::Arc;

impl Runtime {
    pub(crate) fn render_view(
        &self,
        project: &Project,
        path: &[Value],
        circuit: Option<Id>,
        lease: &mut MemoryLease,
    ) -> Result<(Id, SimulationView)> {
        let scope = Scope::resolve(project, &self.sim, path)?;
        if circuit.is_some_and(|id| id != scope.def.id) {
            return Err(Error::new(
                "invalid_circuit",
                "Circuit does not match the simulation instance. Supply its instance_path or disable include_simulation.",
            ));
        }
        let sim = self.sim.view(&scope.path).expect("resolved instance");
        let mut view = SimulationView {
            enabled: self.sim.enabled(),
            pending: self.sim.pending_count(),
            steps: self.sim.steps() - self.step_origin,
            limited: self.sim.limited(),
            has_clocks: self.sim.has_clocks(),
            ticks: self.sim.ticks(),
            ..Default::default()
        };
        for net in sim.signal_nets() {
            let shared = Arc::new(signal(net.value, net.width_mismatch));
            for &id in net.wires {
                view.wires.insert(id, shared.clone());
            }
            for &(id, port) in net.ports {
                let value = if net.width_mismatch {
                    let Some(raw) = sim.port_value(id, port) else {
                        continue;
                    };
                    Arc::new(signal(raw, true))
                } else {
                    shared.clone()
                };
                view.ports.insert((id, port), value);
            }
        }
        for c in &scope.def.circuit.components {
            if c.kind == Kind::Probe
                && let Some(raw) = sim.port_value(c.id, 0)
            {
                let mut value = signal(raw, sim.port_mismatch(c.id, 0));
                value.text = probe_text(raw, c.radix);
                view.ports.insert((c.id, 0), Arc::new(value));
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
            match c.kind {
                Kind::HexDisplay => {
                    if let Some(digits) = sim.hex_indicators(c.id) {
                        if let Some(first) = digits.first() {
                            view.indicators.insert(c.id, *first);
                        }
                        view.hex_indicators.insert(c.id, digits);
                    }
                }
                Kind::LedBar => {
                    if let Some(lights) = sim.led_bar_lights(c.id) {
                        view.led_bar_lights.insert(c.id, lights);
                    }
                }
                Kind::ResetPulse => {
                    if let Some(ticks) = sim.reset_pulse_remaining(c.id) {
                        view.reset_pulse_remaining.insert(c.id, ticks);
                    }
                }
                Kind::Breakpoint if sim.is_breakpoint_active(c.id) => {
                    view.active_breakpoints.insert(c.id);
                }
                _ => {}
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
                && (scope.path.is_empty() || matches!(c.kind, Kind::Switch | Kind::DipSwitch))
                && let Some(value) = sim.input(c.id)
            {
                view.inputs.insert(c.id, input_value(value));
            }
        }
        for (id, message) in sim.plugin_errors() {
            view.plugin_errors.insert(id, message.into());
        }
        view.plugin_error_count = view.plugin_errors.len();
        for frame in sim.plugin_frames() {
            let frame = frame.map_err(|e| Error::new("plugin_error", e))?;
            lease.resize(lease.bytes() + frame.estimated_bytes())?;
            view.plugin_graphics.insert(frame.id, frame.graphics.into());
            if let Some(image) = frame.raster {
                view.plugin_rasters.insert(frame.id, image);
            }
        }
        Ok((scope.def.id, view))
    }
}

#[cfg(test)]
mod tests;
