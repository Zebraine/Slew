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
    pub attempted: Option<logisim_editor::shortcuts::Chord>,
    pub modifiers: gpui::Modifiers,
    pub highlight: Option<Command>,
    pub unsupported: Option<String>,
}
impl Bindings {
    pub fn bind(
        &mut self,
        keys: &mut Shortcuts,
        c: Command,
        chord: Option<logisim_editor::shortcuts::Chord>,
    ) {
        self.attempted = chord;
        match chord.ok_or(Conflict::Fixed).and_then(|k| keys.bind(c, k)) {
            Ok(()) => *self = Self::default(),
            Err(conflict) => self.error = Some((c, conflict)),
        }
    }
    fn key(&mut self, keys: &mut Shortcuts, e: &KeyDownEvent, mac: bool) -> bool {
        let Some(c) = self.capture else { return false };
        self.modifiers = e.keystroke.modifiers;
        if !e.is_held {
            match e.keystroke.key.as_str() {
                "escape" | "esc" => *self = Self::default(),
                "control" | "ctrl" | "shift" | "alt" | "cmd" | "meta" | "super" => {}
                _ => {
                    let chord = crate::input::chord(&e.keystroke, mac);
                    self.unsupported = chord.is_none().then(|| e.keystroke.key.clone());
                    self.bind(keys, c, chord)
                }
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
        self.panels
            .settings
            .reveal_command
            .set(self.panels.settings.bindings.capture);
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
    pub(super) fn shortcuts(
        &self,
        q: &str,
        mut list: Div,
        mut index: usize,
    ) -> (Div, usize, usize) {
        let s = self.skin;
        let page = &self.ws.panels.settings;
        let b = &page.bindings;
        let keys = self.model.settings.shortcuts;
        let mut count = 0;
        if q.is_empty() {
            list = list.child(self.confirm(
                Confirm::Shortcuts,
                "Reset all shortcuts",
                "Reset all shortcuts to their defaults?",
            ));
            index += 1;
        }
        for (scope, key) in [
            (Scope::Global, "General"),
            (Scope::Canvas, "Circuit"),
            (Scope::Appearance, "Appearance"),
        ] {
            let mut first = true;
            for c in Command::ALL.into_iter().filter(|c| {
                c.scope() == scope
                    && (matches(*c, q) || keys.get(*c).label(self.mac).to_lowercase().contains(q))
            }) {
                if first {
                    list = list.child(
                        label(tr(key))
                            .flex_shrink_0()
                            .font_weight(gpui::FontWeight::BOLD),
                    );
                    index += 1;
                    first = false
                }
                let chord = keys.get(c);
                let capture = b.capture == Some(c);
                let mut line = row().gap(s.gap()).child(label(tr(c.label())).flex_1());
                if capture {
                    let m = b.modifiers;
                    let mods = [
                        (m.control, "Ctrl"),
                        (m.platform, "Cmd"),
                        (m.alt, "Alt"),
                        (m.shift, "Shift"),
                    ]
                    .into_iter()
                    .filter_map(|(on, v)| on.then_some(v))
                    .collect::<Vec<_>>()
                    .join("+");
                    let title = if !mods.is_empty() {
                        mods
                    } else if let Some(k) = b.attempted {
                        k.label(self.mac)
                    } else if let Some(key) = &b.unsupported {
                        key.clone()
                    } else {
                        tr("Press a shortcut… Esc to cancel").into()
                    };
                    line = line
                        .child(
                            row()
                                .border_1()
                                .border_color(color(s.a.focus_ring))
                                .rounded(s.small())
                                .p(s.gap())
                                .child(keycap(s, title)),
                        )
                        .child(self.btn("Cancel", true, Event::Settings(Op::CancelCapture)));
                } else {
                    let rec = self
                        .button(
                            "",
                            Button::Ghost,
                            true,
                            Action::Panel(Event::Settings(Op::Capture(c))),
                        )
                        .debug_selector(|| format!("record-{}", c.id()))
                        .children(
                            chord
                                .label(self.mac)
                                .split('+')
                                .map(|k| keycap(s, k.into())),
                        );
                    line = line.child(hint(rec, s, c.id().to_owned())).child(self.btn(
                        "Restore default",
                        chord != c.default_chord(),
                        Event::Settings(Op::Restore(c)),
                    ));
                }
                let mut item = self
                    .stack()
                    .p(s.gap())
                    .rounded(s.medium())
                    .when(b.highlight == Some(c) || capture, |r| {
                        r.bg(color(s.a.selected))
                    })
                    .child(line);
                if let Some((target, error)) = b.error
                    && c == target
                {
                    item = item.child(self.warning(match error {
                        Conflict::Fixed if b.attempted.is_none() => {
                            tr("Unsupported key combination.").into()
                        }
                        Conflict::Fixed => tr("Reserved by a fixed shortcut.").into(),
                        Conflict::Command(other) => {
                            tf!("Already assigned to “{}”.", tr(other.label()))
                        }
                    }));
                    if let Conflict::Command(other) = error {
                        item = item.child(
                            self.line()
                                .child(self.btn(
                                    "Jump to conflict",
                                    true,
                                    Event::Settings(Op::Jump(other)),
                                ))
                                .when(
                                    keys.swapped(c, other).is_ok()
                                        && b.attempted
                                            .is_some_and(|k| k.matches(keys.get(other), false)),
                                    |r| {
                                        r.child(self.btn(
                                            "Swap",
                                            true,
                                            Event::Settings(Op::Swap(c, other)),
                                        ))
                                    },
                                ),
                        );
                    }
                }
                if page.reveal_command.get() == Some(c) {
                    page.scroll().scroll_to_item(index);
                    page.reveal_command.set(None)
                }
                list = list.child(item);
                index += 1;
                count += 1;
            }
        }
        (list, index, count)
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
                ..Default::default()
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
