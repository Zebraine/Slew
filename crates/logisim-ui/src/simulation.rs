//! Presentation and commands only; the desktop host owns the simulation service.
use crate::shortcuts::ShortcutCaptions as _;
mod frequency;
use crate::shortcuts::{Command, Shortcuts};
use crate::{i18n::tr, tf, theme};
use egui::{Key, Modifiers, Ui};
use logisim_core::{Component, Id, Point};
pub use logisim_editor::simulation::{
    DEFAULT_TICK_HZ, InputValue, MAX_TICK_HZ, SignalTone, SignalView, SimulationAction,
    SimulationIssue, SimulationView,
};
use logisim_editor::simulation::{frequency::format_target, parse_input};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) trait SignalUi {
    fn value_text(&self, ctx: &egui::Context, value: &str) -> egui::RichText;
    fn pill(&self, ui: &mut Ui);
}
impl SignalUi for SignalView {
    fn value_text(&self, ctx: &egui::Context, value: &str) -> egui::RichText {
        egui::RichText::new(value)
            .monospace()
            .color(theme::signal_text(ctx, self.tone))
    }

    fn pill(&self, ui: &mut Ui) {
        egui::Frame::NONE
            .fill(theme::palette(ui.ctx()).sunken)
            .corner_radius(6)
            .inner_margin(egui::Margin::symmetric(8, 4))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let (dot, _) =
                        ui.allocate_exact_size(egui::vec2(10.0, 14.0), egui::Sense::hover());
                    ui.painter().circle_filled(
                        dot.center(),
                        3.5,
                        theme::signal(ui.ctx(), self.tone),
                    );
                    ui.label(self.value_text(ui.ctx(), &self.text));
                    ui.separator();
                    ui.label(
                        egui::RichText::new(tf!("{} bit", self.binary.len()))
                            .color(theme::palette(ui.ctx()).muted),
                    );
                });
            });
        if self.text != self.binary {
            ui.label(self.value_text(ui.ctx(), &self.binary));
        }
    }
}

#[derive(Default)]
pub(crate) struct SimulationUi {
    pub plugin_keyboard: Option<crate::plugins::keyboard::Focus>,
    pub tick_rate_draft: Option<String>,
    tick_rate_focus: bool,
    pub plugin_arguments: BTreeMap<(Id, String), String>,
    pub view: SimulationView,
    pub actions: Vec<SimulationAction>,
    pub focus_value: bool,
    pub keyboard_focus: Option<Id>,
    draft: Option<(Id, InputValue, String)>,
    held_button: Option<Id>,
    held_joystick: Option<(Id, Point)>,
}
impl SimulationUi {
    pub fn press_button(&mut self, id: Id) {
        if self.held_button != Some(id) {
            self.release_momentary();
            self.held_button = Some(id);
            self.actions.push(SimulationAction::PressButton { id });
        }
    }
    pub fn press_joystick(&mut self, id: Id) {
        self.release_momentary();
        self.held_joystick = Some((id, Point::ZERO));
    }
    pub fn held_joystick(&self) -> Option<Id> {
        self.held_joystick.map(|(id, _)| id)
    }
    pub fn move_joystick(&mut self, offset: Point) {
        if let Some((id, current)) = &mut self.held_joystick {
            let offset = Point::new(offset.x.clamp(-14, 14), offset.y.clamp(-14, 14));
            if *current != offset {
                *current = offset;
                self.actions
                    .push(SimulationAction::SetJoystick { id: *id, offset });
            }
        }
    }
    pub fn release_momentary(&mut self) {
        if self.held_joystick.take().is_some() {
            self.actions.push(SimulationAction::ReleaseJoysticks);
        }
        if self.held_button.take().is_some() {
            self.actions.push(SimulationAction::ReleaseButtons);
        }
    }
    pub fn clock_running(&self) -> bool {
        self.view.clock_running()
    }
    pub fn status(&self) -> String {
        self.view.status()
    }
    pub fn input_shortcuts(&mut self, ui: &Ui, selected: &BTreeSet<Id>) {
        if selected.len() == 1
            && let Some(id) = selected.first()
            && self.view.inputs.contains_key(id)
        {
            for (key, value) in [(Key::Num0, 0), (Key::Num1, 1)] {
                if ui.input_mut(|i| i.consume_key(Modifiers::NONE, key)) {
                    self.actions
                        .push(SimulationAction::SetInput { id: *id, value });
                }
            }
        }
    }
    pub fn menu(&mut self, ui: &mut Ui, rate: &mut crate::TickHz, shortcuts: &Shortcuts) {
        let label = if self.view.enabled { "Pause" } else { "Run" };
        for (label, action, enabled) in [
            (
                shortcuts.caption_with(Command::Toggle, label, ui),
                SimulationAction::ToggleEnabled,
                true,
            ),
            (
                shortcuts.caption(Command::Step, ui),
                SimulationAction::Step,
                !self.view.enabled && !self.view.limited,
            ),
            (
                shortcuts.caption(Command::Reset, ui),
                SimulationAction::Reset,
                true,
            ),
        ] {
            if ui.add_enabled(enabled, egui::Button::new(label)).clicked() {
                self.actions.push(action);
                ui.close();
            }
        }
        ui.separator();
        if ui
            .add_enabled(
                self.can_tick(),
                egui::Button::new(shortcuts.caption(Command::Tick, ui)),
            )
            .clicked()
        {
            self.actions.push(SimulationAction::Tick);
            ui.close();
        }
        let mut automatic = self.view.automatic_ticks;
        if ui
            .add_enabled(
                self.view.has_clocks,
                egui::Checkbox::new(
                    &mut automatic,
                    shortcuts.caption(Command::AutomaticTicks, ui),
                ),
            )
            .changed()
        {
            self.actions.push(SimulationAction::ToggleTicks);
        }
        self.frequency_menu(ui, rate);
    }
    pub fn toolbar(&mut self, ui: &mut Ui, shortcuts: &Shortcuts, compact: bool) {
        let (action, hint) = if self.view.enabled {
            ("Pause", "Pause propagation")
        } else {
            ("Run", "Resume propagation")
        };
        let toggle = if self.view.enabled || self.view.awaiting_snapshot {
            egui::Button::new(tr(action))
        } else {
            egui::Button::new(
                egui::RichText::new(tr(action)).color(theme::palette(ui.ctx()).surface),
            )
            .fill(theme::colors(ui.ctx()).base)
        };
        if ui
            .add(toggle.min_size(egui::vec2(60., theme::metrics(ui.ctx()).row)))
            .on_hover_text(shortcuts.caption_with(Command::Toggle, hint, ui))
            .clicked()
        {
            self.actions.push(SimulationAction::ToggleEnabled);
        }
        if ui
            .add_enabled(
                !self.view.enabled && !self.view.limited,
                egui::Button::new(tr("Step")),
            )
            .on_hover_text(shortcuts.caption_with(Command::Step, "Propagate one batch", ui))
            .clicked()
        {
            self.actions.push(SimulationAction::Step);
        }
        if ui
            .add_enabled(self.can_tick(), egui::Button::new(tr("Tick")))
            .on_hover_text(shortcuts.caption_with(
                Command::Tick,
                "Queue one clock tick; paused simulation uses Step or Run",
                ui,
            ))
            .clicked()
        {
            self.actions.push(SimulationAction::Tick);
        }
        if compact {
            let response = crate::icons::named_button(
                ui,
                crate::icons::Icon::More,
                false,
                true,
                tr("More simulation controls"),
            );
            egui::Popup::menu(&response).show(|ui| self.clock_controls(ui, shortcuts));
        } else {
            self.clock_controls(ui, shortcuts);
        }
    }
    fn clock_controls(&mut self, ui: &mut Ui, shortcuts: &Shortcuts) {
        if ui
            .button(tr("Reset"))
            .on_hover_text(shortcuts.caption_with(
                Command::Reset,
                "Reset inputs, storage and clocks",
                ui,
            ))
            .clicked()
        {
            self.actions.push(SimulationAction::Reset);
        }
        let automatic = self.view.automatic_ticks;
        let switch = ui
            .add_enabled_ui(self.view.has_clocks, |ui| {
                let text = ui.painter().layout_no_wrap(
                    tr("Auto ticks").into(),
                    egui::FontId::proportional(13.0),
                    theme::palette(ui.ctx()).ink,
                );
                let (rect, r) = ui.allocate_exact_size(
                    egui::vec2(36.0 + text.size().x, theme::metrics(ui.ctx()).control),
                    egui::Sense::click(),
                );
                r.widget_info(|| {
                    egui::WidgetInfo::selected(
                        egui::Role::Switch,
                        ui.is_enabled(),
                        automatic,
                        tr("Auto ticks"),
                    )
                });
                let t = ui.ctx().animate_bool_with_time(r.id, automatic, 0.12);
                let rail = egui::Rect::from_center_size(
                    rect.left_center() + egui::vec2(15.0, 0.0),
                    egui::vec2(28.0, 16.0),
                );
                ui.painter().rect_filled(
                    rail,
                    8,
                    theme::palette(ui.ctx())
                        .border_strong
                        .lerp_to_gamma(theme::colors(ui.ctx()).base, t),
                );
                ui.painter().circle_filled(
                    rail.left_center() + egui::vec2(8.0 + t * 12.0, 0.0),
                    6.0,
                    theme::palette(ui.ctx()).surface,
                );
                ui.painter().galley(
                    rect.left_center() + egui::vec2(36.0, -text.size().y / 2.0),
                    text,
                    theme::palette(ui.ctx()).ink,
                );
                theme::focus_ring(ui, &r);
                r
            })
            .inner;
        if switch
            .on_hover_text(shortcuts.caption(Command::AutomaticTicks, ui))
            .clicked()
        {
            self.actions.push(SimulationAction::ToggleTicks);
        }
    }

    pub fn telemetry(&self, ui: &mut Ui, show_fps: bool) {
        let metrics = self.view.telemetry().map(|(label, hint)| {
            let run = ui.painter().layout_no_wrap(
                label,
                egui::FontId::monospace(12.),
                theme::palette(ui.ctx()).muted,
            );
            (run, hint)
        });
        let visible = &metrics[usize::from(!show_fps)..];
        let width = visible
            .iter()
            .map(|(run, _)| run.size().x + 8.)
            .sum::<f32>()
            + 8.;
        let (rect, _) = ui.allocate_exact_size(egui::vec2(width, 26.0), egui::Sense::hover());
        ui.painter().rect(
            rect,
            4,
            theme::palette(ui.ctx()).surface,
            egui::Stroke::new(1.0, theme::palette(ui.ctx()).border),
            egui::StrokeKind::Inside,
        );
        let mut x = rect.left() + 8.0;
        for (index, (run, hint)) in visible.iter().enumerate() {
            let at = egui::pos2(x, rect.center().y - run.size().y / 2.0);
            let area = egui::Rect::from_min_size(at, run.size());
            ui.interact(
                area,
                ui.make_persistent_id(("runtime-metric", index)),
                egui::Sense::hover(),
            )
            .on_hover_text(tr(hint));
            x += run.size().x + 8.0;
            ui.painter()
                .galley(at, run.clone(), theme::palette(ui.ctx()).muted);
        }
    }
    pub fn status_chip(&self, ui: &mut Ui) {
        let label = self.view.state_label();
        let tone = match label {
            "Error" => theme::signal(ui.ctx(), SignalTone::Error),
            "Propagation limit" => theme::palette(ui.ctx()).warning,
            "Ready" | "Running" => theme::signal(ui.ctx(), SignalTone::High),
            _ => theme::palette(ui.ctx()).muted,
        };
        let name = tr(label).into();
        let run = ui.painter().layout_no_wrap(
            name,
            egui::FontId::proportional(13.0),
            theme::palette(ui.ctx()).ink,
        );
        let (rect, r) =
            ui.allocate_exact_size(egui::vec2(run.size().x + 29.0, 24.0), egui::Sense::hover());
        ui.painter().rect_filled(rect, 4, tone.gamma_multiply(0.08));
        ui.painter()
            .circle_filled(rect.left_center() + egui::vec2(9.0, 0.0), 3.0, tone);
        ui.painter().galley(
            rect.left_center() + egui::vec2(18.0, -run.size().y / 2.0),
            run,
            theme::palette(ui.ctx()).ink,
        );
        r.on_hover_ui(|ui| {
            ui.label(self.status());
            if let Some(issue) = self.view.issues.first() {
                ui.label(&issue.message);
            }
        });
    }
    pub(crate) fn can_tick(&self) -> bool {
        self.view.can_tick()
    }
    pub fn overview(&self, ui: &mut Ui) {
        ui.label(self.status()).on_hover_ui(|ui| {
            ui.label(tr("P: Poke · click a 1-bit input to toggle."));
            ui.label(tr(
                "0 / 1: set selected input. Multi-bit values use hexadecimal.",
            ));
        });
        let steps = self.view.steps.saturating_sub(self.view.initial_steps);
        if steps > 0 {
            ui.weak(tf!("{} propagation steps", steps));
        }
        if self.view.has_clocks && (self.view.ticks > 0 || self.clock_running()) {
            ui.weak(tf!(
                "{} clock ticks · target {} Hz",
                self.view.ticks,
                format_target(self.view.tick_hz)
            ));
        }
        if !self.view.enabled && self.view.pending > 0 {
            ui.weak(tr("Inputs have pending changes. Step or Run to propagate."));
        }
    }
    pub fn has_component_controls(&self, c: &Component) -> bool {
        self.view.has_component_controls(c)
    }
    pub fn component(&mut self, ui: &mut Ui, c: &Component) {
        if c.kind == logisim_core::Kind::Plugin {
            return;
        }
        match c.kind {
            logisim_core::Kind::Keyboard => {
                ui.weak(tr(
                    "Poke: click to type. Enter sends a newline; Esc stops typing.",
                ));
                return;
            }
            logisim_core::Kind::Switch => {
                ui.weak(tr("Poke: click to open or close the switch."));
            }
            logisim_core::Kind::DipSwitch => {
                ui.weak(tr("Poke: click each switch to toggle its output."));
            }
            logisim_core::Kind::Joystick => {
                ui.label(tr("Drag to move; release to center."));
                return;
            }
            logisim_core::Kind::Slider => {
                ui.weak(tr(
                    "Poke: drag the handle. The value is saved with the circuit.",
                ));
            }
            _ => {}
        }
        if c.kind == logisim_core::Kind::Button {
            ui.weak(tr(
                "Poke: hold the left mouse button to press; release anywhere.",
            ));
            if ui.button(tr("Hold to press")).is_pointer_button_down_on() {
                self.press_button(c.id);
            }
        }
        if let Some(state) = self.view.storage.get(&c.id) {
            ui.colored_label(
                theme::signal_text(ui.ctx(), state.tone),
                tf!("Stored value: {}", state.text),
            )
            .on_hover_ui(|ui| state.pill(ui));
            if matches!(
                c.kind,
                logisim_core::Kind::FlipFlop(_) | logisim_core::Kind::Latch(_)
            ) && ui.button(tr("Toggle stored bit")).clicked()
            {
                self.actions
                    .push(SimulationAction::ToggleStored { id: c.id });
            }
        }
        if self.view.clocks.contains(&c.id) && ui.button(tr("Toggle clock output")).clicked() {
            self.actions.push(SimulationAction::PokeClock { id: c.id });
        }
        if let Some(signal) = self.view.ports.get(&(c.id, 0)) {
            ui.colored_label(
                theme::signal_text(ui.ctx(), signal.tone),
                tf!("Signal: {}", signal.text),
            )
            .on_hover_ui(|ui| signal.pill(ui));
        }
        let Some(input) = self.view.inputs.get(&c.id).copied() else {
            return;
        };
        if c.kind == logisim_core::Kind::Pin
            && c.pin.three_state
            && ui.button(tr("Set input to X")).clicked()
        {
            self.actions
                .push(SimulationAction::SetInputUnknown { id: c.id });
        }
        if input.bits == 1 {
            ui.horizontal(|ui| {
                ui.label(tr("Input"));
                for value in [0, 1] {
                    if ui
                        .selectable_label(
                            input.unknown == 0 && input.error == 0 && input.value == value,
                            value.to_string(),
                        )
                        .clicked()
                    {
                        self.actions
                            .push(SimulationAction::SetInput { id: c.id, value });
                    }
                }
            });
            return;
        }
        if self.draft.as_ref().is_none_or(|(id, _, _)| *id != c.id) {
            self.draft = Some((c.id, input, input.text()));
        }
        let (_, previous, text) = self.draft.as_mut().unwrap();
        ui.label(tr("Input (hex)"));
        let response = ui.add(
            egui::TextEdit::singleline(text)
                .id_salt(("simulation_input", c.id))
                .desired_width(130.0)
                .char_limit(10),
        );
        if self.focus_value {
            response.request_focus();
            self.focus_value = false;
        }
        let value = parse_input(text, input.bits);
        let apply = ui
            .add_enabled(value.is_some(), egui::Button::new(tr("Apply")))
            .on_hover_text(tr("Apply the hexadecimal value · Enter"))
            .clicked()
            || (response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)));
        if apply && let Some(value) = value {
            self.actions
                .push(SimulationAction::SetInput { id: c.id, value });
        }
        if value.is_none() {
            ui.colored_label(
                theme::signal_text(ui.ctx(), SignalTone::Error),
                tf!("Enter a hexadecimal value within {} bits.", input.bits),
            );
        }
        if *previous != input {
            if !response.has_focus() {
                *text = input.text();
            }
            *previous = input;
        }
        ui.horizontal_wrapped(|ui| {
            for bit in (0..input.bits).rev() {
                let text = input.bit_text(bit);
                if ui
                    .selectable_label(text == "1", text)
                    .on_hover_text(tf!("Toggle bit {}", bit))
                    .clicked()
                {
                    self.actions
                        .push(SimulationAction::ToggleInput { id: c.id, bit });
                }
            }
        });
    }
}
