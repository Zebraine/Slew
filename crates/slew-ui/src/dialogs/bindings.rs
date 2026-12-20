use super::*;
use slew_app::dialogs::settings::{Confirm, Op};
use slew_editor::shortcuts::{Command, Conflict, Scope};

use slew_app::dialogs::bindings::matches;
impl GpuiWorkspace {
    pub(super) fn capture_binding(&mut self, e: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let mut values = self.settings(cx);
        if !self.panels.settings.bindings.handle_key(
            &mut values.shortcuts,
            &e.keystroke.key,
            crate::input::keys(e.keystroke.modifiers),
            e.is_held,
            cx.platform_info().is_mac(),
        ) {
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
                    self.ws.panels.settings_scroll().scroll_to_item(index);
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
