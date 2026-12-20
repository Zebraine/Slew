use crate::input::KeyModifiers;
use slew_editor::{
    Language,
    shortcuts::{Command, Conflict, Shortcuts},
};

#[derive(Default)]
pub struct Bindings {
    pub capture: Option<Command>,
    pub error: Option<(Command, Conflict)>,
    pub attempted: Option<slew_editor::shortcuts::Chord>,
    pub modifiers: KeyModifiers,
    pub highlight: Option<Command>,
    pub unsupported: Option<String>,
}
impl Bindings {
    pub fn bind(
        &mut self,
        keys: &mut Shortcuts,
        c: Command,
        chord: Option<slew_editor::shortcuts::Chord>,
    ) {
        self.attempted = chord;
        match chord.ok_or(Conflict::Fixed).and_then(|k| keys.bind(c, k)) {
            Ok(()) => *self = Self::default(),
            Err(conflict) => self.error = Some((c, conflict)),
        }
    }
    pub fn handle_key(
        &mut self,
        keys: &mut Shortcuts,
        key: &str,
        modifiers: KeyModifiers,
        held: bool,
        mac: bool,
    ) -> bool {
        let Some(c) = self.capture else { return false };
        self.modifiers = modifiers;
        if !held {
            match key {
                "escape" | "esc" => *self = Self::default(),
                "control" | "ctrl" | "shift" | "alt" | "cmd" | "meta" | "super" => {}
                _ => {
                    let chord = crate::input::chord(key, modifiers, mac);
                    self.unsupported = chord.is_none().then(|| key.into());
                    self.bind(keys, c, chord)
                }
            }
        }
        true
    }
}
pub fn matches(c: Command, q: &str) -> bool {
    q.is_empty()
        || c.id().contains(q)
        || Language::ALL.into_iter().any(|lang| {
            [c.label(), c.group().label(), "Shortcuts"]
                .iter()
                .any(|s| lang.translate(s).to_lowercase().contains(q))
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn ctrl(alt: bool) -> KeyModifiers {
        KeyModifiers {
            control: true,
            alt,
            ..Default::default()
        }
    }
    #[test]
    fn every_command_can_capture_and_restore_a_portable_chord() {
        let mut keys = Shortcuts::default();
        assert_eq!(Command::ALL.len(), 36);
        for command in Command::ALL {
            let mut capture = Bindings {
                capture: Some(command),
                ..Default::default()
            };
            assert!(matches(command, command.id()));
            assert!(capture.handle_key(&mut keys, "j", ctrl(true), false, false));
            assert_eq!(keys.get(command).label(false), "Ctrl+Alt+J");
            assert!(capture.capture.is_none());
            capture.bind(&mut keys, command, Some(command.default_chord()));
            assert_eq!(keys, Shortcuts::default())
        }
    }
    #[test]
    fn swaps_validate_the_entire_map_including_disjoint_scope_reuse() {
        let keys = Shortcuts::default();
        let k = keys.swapped(Command::Save, Command::New).unwrap();
        assert_eq!(k.get(Command::Save), keys.get(Command::New));
        assert_eq!(k.get(Command::New), keys.get(Command::Save));
        assert!(keys.swapped(Command::Save, Command::Undo).is_err());
        assert_eq!(keys.get(Command::AppearanceUndo), keys.get(Command::Undo));
    }
    #[test]
    fn reserved_conflicts_repeat_and_escape_keep_the_old_chord() {
        let mut keys = Shortcuts::default();
        let mut editor = Bindings {
            capture: Some(Command::Save),
            ..Default::default()
        };
        for (k, error) in [
            ("ctrl-f", Conflict::Fixed),
            ("ctrl-n", Conflict::Command(Command::New)),
            ("delete", Conflict::Fixed),
        ] {
            assert!(editor.handle_key(
                &mut keys,
                k.trim_start_matches("ctrl-"),
                KeyModifiers {
                    control: k.starts_with("ctrl-"),
                    ..Default::default()
                },
                false,
                false
            ));
            assert_eq!(editor.error, Some((Command::Save, error)));
            assert_eq!(editor.capture, Some(Command::Save))
        }
        editor.handle_key(&mut keys, "j", ctrl(true), true, false);
        assert_eq!(editor.modifiers, ctrl(true));
        editor.handle_key(&mut keys, "escape", KeyModifiers::default(), false, false);
        assert_eq!(keys, Shortcuts::default());
        assert_eq!(editor.capture, None);
        assert_eq!(editor.error, None);
    }
}
