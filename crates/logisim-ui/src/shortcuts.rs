//! egui keyboard events and localized captions for portable bindings.
use egui::{Key, Modifiers};
use logisim_editor::input::{KeyId, Modifiers as LogicalModifiers};
pub use logisim_editor::shortcuts::*;

pub(crate) fn logical_key(key: Key) -> KeyId {
    if matches!(
        key,
        Key::ShiftLeft
            | Key::ShiftRight
            | Key::ControlLeft
            | Key::ControlRight
            | Key::AltLeft
            | Key::AltRight
            | Key::SuperLeft
            | Key::SuperRight
            | Key::Fn
    ) {
        KeyId::Modifier(key.name())
    } else {
        KeyId::Named(key.name())
    }
}
pub(crate) fn logical_modifiers(mods: Modifiers) -> LogicalModifiers {
    LogicalModifiers {
        command: mods.command || mods.mac_cmd,
        ctrl: mods.ctrl,
        shift: mods.shift,
        alt: mods.alt,
    }
}

/// Canvas input runs before its context menu is painted in the current pass.
pub(crate) fn popup_open(ctx: &egui::Context) -> bool {
    ctx.any_popup_open() || egui::Popup::is_any_open(ctx)
}

pub(crate) trait ChordUi: Sized {
    fn is_modifier(key: Key) -> bool;
    fn consume(ui: &egui::Ui, mods: Modifiers, key: Key) -> bool;
    fn from_event(key: Key, mods: Modifiers, mac: bool) -> Self;
}
impl ChordUi for Chord {
    fn is_modifier(key: Key) -> bool {
        logical_key(key).is_modifier()
    }
    fn consume(ui: &egui::Ui, mods: Modifiers, key: Key) -> bool {
        let mac = ui.ctx().os().is_mac();
        let wanted = Self::from_event(key, mods, mac);
        ui.input_mut(|i| {
            let count = i.events.len();
            i.events.retain(|event| match event {
                egui::Event::Key {
                    key,
                    modifiers,
                    pressed: true,
                    ..
                } => !wanted.matches(Self::from_event(*key, *modifiers, mac), mac),
                _ => true,
            });
            i.events.len() != count
        })
    }
    /// egui sets both ctrl and command for the same key on Windows and Linux.
    fn from_event(key: Key, modifiers: Modifiers, mac: bool) -> Self {
        chord(logical_key(key), logical_modifiers(modifiers), mac)
    }
}
pub(crate) trait ShortcutCaptions {
    fn caption(&self, c: Command, ui: &egui::Ui) -> String;
    fn caption_with(&self, c: Command, label: &str, ui: &egui::Ui) -> String;
}
impl ShortcutCaptions for Shortcuts {
    fn caption(&self, c: Command, ui: &egui::Ui) -> String {
        self.caption_with(c, c.label(), ui)
    }
    fn caption_with(&self, c: Command, label: &str, ui: &egui::Ui) -> String {
        caption(self, c, label, ui.ctx().os().is_mac())
    }
}
#[cfg(test)]
mod tests;
