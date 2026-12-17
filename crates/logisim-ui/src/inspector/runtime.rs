use super::*;
use logisim_editor::{FileAction, SimulationAction as Sim, simulation::frequency::format_target};

impl Form {
    pub(super) fn overview(&mut self, m: &CanvasModel) {
        let v = &m.editor.simulation.view;
        self.rows.push(Row::Section(0, tr("Live").into()));
        self.note(v.status());
        let steps = v.steps.saturating_sub(v.initial_steps);
        if steps > 0 {
            self.note(tf!("{} propagation steps", steps))
        }
        if v.has_clocks && (v.ticks > 0 || v.clock_running()) {
            self.note(tf!(
                "{} clock ticks · target {} Hz",
                v.ticks,
                format_target(v.tick_hz)
            ))
        }
        if !v.enabled && v.pending > 0 {
            self.note(tr("Inputs have pending changes. Step or Run to propagate."))
        }
    }
    pub(super) fn runtime(&mut self, m: &CanvasModel, c: &Component) {
        let sim = &m.editor.simulation;
        let v = &sim.view;
        let id = c.id;
        if let Some(p) = &c.plugin {
            let meta = plugins::metadata(&m.libraries, c);
            let ok = meta.is_some() && !v.plugin_errors.contains_key(&id);
            if let Some(e) = v.plugin_errors.get(&id) {
                self.rows.push(Row::Error(e.clone()));
                self.note(tr(
                    "Load the matching plugin, or Reset after correcting the problem.",
                ));
            }
            if let Some(meta) = meta {
                for (import, item) in meta
                    .imports
                    .iter()
                    .enumerate()
                    .filter(|(_, i)| i.tool == p.tool.id)
                {
                    self.button(
                        plugins::text(Some(meta), &item.label),
                        Action::File(FileAction::ImportPlugin {
                            component: id,
                            import,
                        }),
                        ok,
                    )
                }
            }
            let keyboard = plugins::keyboard::binding(&m.libraries, c);
            if keyboard.is_some() {
                self.note(tr(
                    "Poke to capture keyboard input. Escape or Tab releases it.",
                ))
            }
            for a in &p.tool.actions {
                if keyboard.is_some_and(|k| k.action == a.id) {
                    continue;
                }
                if let Some(label) = &a.argument {
                    let argument = sim
                        .plugin_arguments
                        .get(&(id, a.id.clone()))
                        .cloned()
                        .unwrap_or_default();
                    self.rows.push(Row::Argument(
                        id,
                        a.id.clone(),
                        plugins::text(meta, label).into(),
                        argument,
                    ))
                }
                self.button(
                    plugins::text(meta, &a.label),
                    Action::Invoke(id, a.id.clone()),
                    ok,
                )
            }
            return;
        }
        if !v.has_component_controls(c) {
            return;
        }

        match c.kind {
            Kind::Button => self.rows.push(Row::Hold(id)),
            Kind::Keyboard => self.note(tr(
                "Poke: click to type. Enter sends a newline; Esc stops typing.",
            )),
            Kind::Slider => self.note(tr(
                "Poke: drag the handle. The value is saved with the circuit.",
            )),
            Kind::Joystick => self.note(tr("Drag to move; release to center.")),
            Kind::Switch => self.note(tr("Poke: click to open or close the switch.")),
            Kind::DipSwitch => self.note(tr("Poke: click each switch to toggle its output.")),
            _ => {}
        }
        if let Some(s) = v.storage.get(&id) {
            self.note(format!(
                "{} · {}",
                tf!("Stored value: {}", s.text),
                s.binary
            ));
            if matches!(c.kind, Kind::FlipFlop(_) | Kind::Latch(_)) {
                self.button(
                    tr("Toggle stored bit"),
                    Action::Sim(Sim::ToggleStored { id }),
                    true,
                )
            }
        }
        if v.clocks.contains(&id) {
            self.button(
                tr("Toggle clock output"),
                Action::Sim(Sim::PokeClock { id }),
                true,
            )
        }
        if let Some(s) = v.ports.get(&(id, 0)) {
            self.note(format!("{} · {}", tf!("Signal: {}", s.text), s.binary))
        }
        if let Some(input) = v.inputs.get(&id) {
            if c.kind == Kind::Pin && c.pin.three_state {
                self.button(
                    tr("Set input to X"),
                    Action::Sim(Sim::SetInputUnknown { id }),
                    true,
                )
            }
            if input.bits == 1 {
                for value in 0..=1 {
                    self.button(
                        format!("{}  {value}", tr("Input")),
                        Action::Sim(Sim::SetInput { id, value }),
                        true,
                    )
                }
            } else {
                self.rows.push(Row::Input(id, input.bits, input.text()));
                self.rows.push(Row::Bits(
                    (0..input.bits)
                        .rev()
                        .map(|bit| {
                            (
                                input.bit_text(bit).to_string(),
                                Action::Sim(Sim::ToggleInput { id, bit }),
                            )
                        })
                        .collect(),
                ));
            }
        }
    }
}
