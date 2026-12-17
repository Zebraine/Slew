//! Portable command routing using the preferences registry and stable key names.
use crate::input::{KeyId, Modifiers};
pub use logisim_preferences::shortcuts::{Chord, Command, Conflict, Group, Scope, Shortcuts};

pub fn chord(key: KeyId, modifiers: Modifiers, mac: bool) -> Chord {
    Chord::from_key(
        key.name(),
        modifiers.command || (!mac && modifiers.ctrl),
        modifiers.shift,
        modifiers.alt,
        mac && modifiers.ctrl,
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShortcutEvent {
    Key(KeyId, Modifiers),
    Copy,
    Cut,
    Paste { local_selection: bool },
}

impl ShortcutEvent {
    pub fn resolve(
        self,
        bindings: &Shortcuts,
        scope: Scope,
        mac: bool,
        terminal: bool,
    ) -> Option<Command> {
        use Command::*;
        let command = match self {
            Self::Key(key, modifiers) => {
                let command = bindings.command(chord(key, modifiers, mac), scope, mac)?;
                if terminal
                    && (command.group() != Group::Simulation || modifiers == Modifiers::default())
                {
                    return None;
                }
                command
            }
            _ if terminal => return None,
            Self::Copy if scope == Scope::Appearance => AppearanceCopy,
            Self::Copy => Copy,
            Self::Cut if scope == Scope::Appearance => AppearanceCut,
            Self::Cut => Cut,
            Self::Paste { .. } if scope == Scope::Appearance => AppearancePaste,
            Self::Paste {
                local_selection: true,
            } => Paste,
            Self::Paste {
                local_selection: false,
            } => return None,
        };
        Some(command)
    }
}

pub fn caption(bindings: &Shortcuts, command: Command, label: &str, mac: bool) -> String {
    format!(
        "{} · {}",
        crate::i18n::tr(label),
        bindings.get(command).label(mac)
    )
}

#[cfg(test)]
mod tests;
