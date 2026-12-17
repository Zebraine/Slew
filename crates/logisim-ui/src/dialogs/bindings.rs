use super::settings::{Confirm, Op};
use super::*;
use logisim_editor::{
    Language,
    shortcuts::{Command, Conflict, Scope, Shortcuts},
};

#[derive(Default)]
pub(super) struct Bindings {
    pub capture: Option<Command>,
    pub error: Option<(Command, Conflict)>,
}
impl Bindings {
    pub fn bind(
        &mut self,
        keys: &mut Shortcuts,
        c: Command,
        chord: Option<logisim_editor::shortcuts::Chord>,
    ) {
        match chord.ok_or(Conflict::Fixed).and_then(|k| keys.bind(c, k)) {
            Ok(()) => *self = Self::default(),
            Err(conflict) => self.error = Some((c, conflict)),
        }
    }
    fn key(&mut self, keys: &mut Shortcuts, e: &KeyDownEvent, mac: bool) -> bool {
        let Some(c) = self.capture else { return false };
        if !e.is_held {
            match e.keystroke.key.as_str() {
                "escape" | "esc" => *self = Self::default(),
                "control" | "ctrl" | "shift" | "alt" | "cmd" | "meta" | "super" => {}
                _ => self.bind(keys, c, crate::input::chord(&e.keystroke, mac)),
            }
        }
        true
    }
}
impl GpuiWorkspace {
    pub(super) fn capture_binding(&mut self, e: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let mut values = self.settings(cx);
        if !self
            .panels
            .settings
            .bindings
            .key(&mut values.shortcuts, e, cx.platform_info().is_mac())
        {
            return false;
        }
        self.set_settings(values, cx);
        cx.notify();
        true
    }
}
fn matches(c: Command, q: &str) -> bool {
    q.is_empty()
        || c.id().contains(q)
        || Language::ALL.into_iter().any(|lang| {
            [c.label(), c.group().label(), "Shortcuts"]
                .iter()
                .any(|s| lang.translate(s).to_lowercase().contains(q))
        })
}
impl Ui<'_> {
    pub(super) fn shortcuts(&self, q: &str) -> Option<Div> {
        let page = &self.ws.panels.settings;
        let bindings = &page.bindings;
        let mut content = self.stack();
        let mut found = false;
        if q.is_empty() {
            content = content.child(self.confirm(
                Confirm::Shortcuts,
                "Reset all shortcuts",
                "Reset all shortcuts to their defaults?",
            ))
        }
        for (scope, key) in [
            (Scope::Global, "General"),
            (Scope::Canvas, "Circuit"),
            (Scope::Appearance, "Appearance"),
        ] {
            let mut rows = self.section(tr(key));
            let mut any = false;
            for c in Command::ALL
                .into_iter()
                .filter(|c| c.scope() == scope && matches(*c, q))
            {
                found = true;
                any = true;
                let chord = self.model.settings.shortcuts.get(c);
                let capture = bindings.capture == Some(c);
                rows = rows.child(
                    self.line()
                        .child(label(tr(c.label())).flex_1())
                        .child(hint(
                            self.toggle(
                                chord.label(self.mac),
                                capture,
                                Action::Panel(Event::Settings(Op::Capture(c))),
                            ),
                            self.skin,
                            c.id().to_owned(),
                        ))
                        .child(self.btn(
                            "Restore default",
                            chord != c.default_chord(),
                            Event::Settings(Op::Restore(c)),
                        )),
                );
                if capture {
                    rows = rows.child(self.note(tr("Press a shortcut… Esc to cancel")))
                }
                if let Some((target, error)) = bindings.error
                    && c == target
                {
                    rows = rows.child(self.warning(match error {
                        Conflict::Fixed => tr("Reserved by a fixed shortcut.").into(),
                        Conflict::Command(other) => {
                            tf!("Already assigned to “{}”.", tr(other.label()))
                        }
                    }))
                }
            }
            if any {
                content = content.child(rows)
            }
        }
        found.then_some(content)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn event(k: &'static str) -> KeyDownEvent {
        KeyDownEvent {
            keystroke: gpui::Keystroke::parse(k).unwrap(),
            is_held: false,
            prefer_character_input: false,
        }
    }
    #[test]
    fn every_v17_command_can_capture_and_restore_a_portable_chord() {
        let mut keys = Shortcuts::default();
        assert_eq!(Command::ALL.len(), 37);
        for command in Command::ALL {
            let mut capture = Bindings {
                capture: Some(command),
                error: None,
            };
            assert!(matches(command, command.id()));
            assert!(capture.key(&mut keys, &event("ctrl-alt-j"), false));
            assert_eq!(keys.get(command).label(false), "Ctrl+Alt+J");
            assert!(capture.capture.is_none());
            capture.bind(&mut keys, command, Some(command.default_chord()));
            assert_eq!(keys, Shortcuts::default())
        }
    }
    #[test]
    fn reserved_conflicts_repeat_and_escape_keep_the_old_chord() {
        let mut keys = Shortcuts::default();
        let mut editor = Bindings {
            capture: Some(Command::Save),
            error: None,
        };
        for (k, error) in [
            ("ctrl-f", Conflict::Fixed),
            ("ctrl-n", Conflict::Command(Command::New)),
            ("delete", Conflict::Fixed),
        ] {
            assert!(editor.key(&mut keys, &event(k), false));
            assert_eq!(editor.error, Some((Command::Save, error)));
            assert_eq!(editor.capture, Some(Command::Save))
        }
        let mut repeat = event("ctrl-alt-j");
        repeat.is_held = true;
        editor.key(&mut keys, &repeat, false);
        editor.key(&mut keys, &event("escape"), false);
        assert_eq!(keys, Shortcuts::default());
        assert_eq!(editor.capture, None);
        assert_eq!(editor.error, None);
    }
}
