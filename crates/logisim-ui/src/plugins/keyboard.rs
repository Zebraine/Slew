//! Translate window events in order. The editor owns held keys and target identity.
use crate::{
    editor::Editor,
    shortcuts::{logical_key, logical_modifiers},
    simulation::SimulationUi,
};
use egui::{Event, Ui};
use logisim_core::{Id, plugin::api::presentation::Library};
pub use logisim_editor::plugins::keyboard::{Focus, PluginInputTarget, binding};
use logisim_editor::{input::KeyEvent, plugins::keyboard::KeyResponse};

impl Editor {
    pub(crate) fn focus_plugin_keyboard(&mut self, id: Id, libraries: &[Library]) -> bool {
        let Some(focus) = Focus::capture(&self.session, &self.simulation.view, id, libraries)
        else {
            return false;
        };
        self.simulation.plugin_keyboard = Some(focus);
        true
    }
    pub(crate) fn validate_plugin_keyboard(&mut self, libraries: &[Library]) {
        if self
            .simulation
            .plugin_keyboard
            .as_ref()
            .is_some_and(|focus| !focus.is_current(&self.session, &self.simulation.view, libraries))
        {
            self.simulation.release_keyboard();
        }
    }
}
impl SimulationUi {
    pub(crate) fn typing(&self) -> bool {
        self.keyboard_focus.is_some() || self.plugin_keyboard.is_some()
    }
    pub(crate) fn release_keyboard(&mut self) {
        self.keyboard_focus = None;
        if let Some(focus) = self.plugin_keyboard.take() {
            self.actions.push(focus.release());
        }
    }
    pub(crate) fn plugin_keyboard_input(&mut self, ui: &Ui) {
        let Some(focus) = &mut self.plugin_keyboard else {
            return;
        };
        let mut release = false;
        ui.input_mut(|input| {
            input.events.retain(|event| {
                if release {
                    return true;
                }
                match event {
                    Event::Key {
                        key,
                        pressed,
                        repeat,
                        modifiers,
                        ..
                    } => {
                        let event = KeyEvent {
                            key: logical_key(*key),
                            pressed: *pressed,
                            repeat: *repeat,
                            modifiers: logical_modifiers(*modifiers),
                        };
                        let response = focus.handle(event, &mut self.actions);
                        release = response == KeyResponse::Release;
                        response == KeyResponse::Pass
                    }
                    Event::Text(_) | Event::Paste(_) => false,
                    _ => true,
                }
            })
        });
        if release {
            self.release_keyboard();
        }
    }
}
