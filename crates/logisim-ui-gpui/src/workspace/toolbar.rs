use super::*;
use catalogue::Symbol;
use logisim_core::Gate;
use logisim_editor::drawing::icons::Icon;
fn wrapped(width: f32, art: bool) -> bool {
    width - 16. < if art { 1080. } else { 660. }
}
fn height(s: Skin, width: f32, art: bool) -> f32 {
    if wrapped(width, art) {
        s.m.toolbar_wrapped
    } else {
        s.m.toolbar_wide
    }
}
pub(super) fn available(s: Skin, width: f32, h: f32, art: bool) -> f32 {
    (h - s.m.menu - height(s, width, art) - s.m.zoom_bar - 5.).max(1.)
}

impl Ui<'_> {
    pub(super) fn toolbar(&self) -> Div {
        let s = self.skin;
        let art = self.ws.context.appearance_mode;
        let wrap = wrapped(self.width, art);
        let compact = self.width - 16. < 1080.;
        let (first, second) = if art {
            self.art_tools()
        } else {
            (self.tools(compact), self.sim_tools(compact, wrap))
        };
        let bar = column()
            .h(s.px(height(s, self.width, art)))
            .flex_shrink_0()
            .justify_center()
            .gap(s.gap())
            .px(s.px(8.))
            .border_b_1()
            .border_color(color(s.p.border));
        if wrap {
            bar.child(first).child(second)
        } else {
            bar.child(row().gap(s.px(8.)).child(first).child(second))
        }
    }
    fn art_tools(&self) -> (Div, Div) {
        use appearance::Tool::*;
        let s = self.skin;
        let a = &self.model.appearance;
        let mut tools = row().flex_shrink_0().gap(px(1.));
        let mut more = vec![];
        for (i, t) in [
            Select, Text, Line, Curve, Polyline, Rect, Rounded, Ellipse, Polygon,
        ]
        .into_iter()
        .enumerate()
        {
            if self.width < 580. && i >= 5 {
                more.push(Item::new(tr(t.name()), Action::Draw(t)).selected(t == a.tool))
            } else {
                tools = tools.child(self.toggle(tr(t.name()), t == a.tool, Action::Draw(t)))
            }
        }
        if !more.is_empty() {
            tools = tools.child(self.button("…", Button::Icon, true, Action::Popup(more)))
        }
        let controls = row()
            .flex_1()
            .gap(s.gap())
            .child(self.checkbox(tr("Snap"), a.snap, Action::Snap))
            .child(self.button(
                tr("Circuit layout"),
                Button::Secondary,
                true,
                Action::Mode(false),
            ))
            .child(self.undo(true))
            .child(self.zoom_buttons())
            .child(
                label(tr(
                    if self.model.editor.session.circuit.appearance.is_some() {
                        "Custom appearance"
                    } else {
                        "Default appearance"
                    },
                ))
                .text_color(color(s.p.muted)),
            );
        (tools, controls)
    }
    fn undo(&self, art: bool) -> Div {
        use Command::*;
        let s = self.skin;
        let commands = if art {
            [AppearanceUndo, AppearanceRedo]
        } else {
            [Undo, Redo]
        };
        row().children(commands.into_iter().zip(["↶", "↷"]).map(|(c, k)| {
            let item = self.command(c);
            hint(
                self.button(k, Button::Icon, item.enabled, item.action)
                    .text_size(s.px(18.)),
                s,
                format!("{} · {}", item.label, item.hint),
            )
        }))
    }
    fn zoom_buttons(&self) -> Div {
        let s = self.skin;
        row().children(
            [
                ("−", "Zoom out", Zoom::Factor(1. / 1.1)),
                ("⌂", "Reset canvas · Ctrl+0", Zoom::Reset),
                ("+", "Zoom in", Zoom::Factor(1.1)),
                ("⊡", "Fit to canvas", Zoom::Fit),
            ]
            .into_iter()
            .map(|(symbol, k, z)| {
                hint(
                    self.button(symbol, Button::Icon, true, Action::Zoom(z))
                        .text_size(s.px(16.)),
                    s,
                    tr(k).into(),
                )
            }),
        )
    }
    fn tools(&self, compact: bool) -> Div {
        let s = self.skin;
        let m = self.model;
        let selected = m.editor.tool;
        let mut tools = row().flex_shrink_0().gap(px(1.));
        let mut more = vec![];
        let mut extra = false;
        for (i, (icon, t, cmd)) in [
            (Icon::Poke, Tool::Poke, Some(Command::ToolPoke)),
            (Icon::Select, Tool::Select, Some(Command::ToolSelect)),
            (Icon::Wire, Tool::Wire, Some(Command::ToolWire)),
            (Icon::Pin, Tool::Place(Kind::Pin), None),
            (Icon::Text, Tool::Place(Kind::Text), Some(Command::ToolText)),
            (
                Icon::Tunnel,
                Tool::Place(Kind::Tunnel),
                Some(Command::ToolTunnel),
            ),
            (Icon::Not, Tool::Place(Kind::Gate(Gate::Not)), None),
            (Icon::And, Tool::Place(Kind::Gate(Gate::And)), None),
            (Icon::Or, Tool::Place(Kind::Gate(Gate::Or)), None),
        ]
        .into_iter()
        .enumerate()
        {
            let name = if let Some(c) = cmd {
                logisim_editor::shortcuts::caption(&m.settings.shortcuts, c, c.label(), self.mac)
            } else if let Tool::Place(k) = t {
                tr(k.name()).into()
            } else {
                unreachable!()
            };
            if compact && i >= 4 {
                extra |= selected == t;
                more.push(Item::new(name, Action::Tool(t)).selected(selected == t));
                continue;
            }
            let button = self
                .toggle("", t == selected, Action::Tool(t))
                .w(s.px(s.m.icon_button))
                .px_0()
                .child(self.symbol(Symbol::Icon(icon), t == selected));
            tools = tools.child(hint(button, s, name))
        }
        if compact {
            tools = tools.child(hint(
                self.toggle("…", extra, Action::Popup(more)),
                s,
                tr("More editing tools").into(),
            ))
        }
        let rotate = self.command(Command::ToolRotate);
        tools = tools
            .child(hint(
                self.button("", Button::Icon, rotate.enabled, rotate.action)
                    .child(self.symbol(Symbol::Icon(Icon::Rotate), false)),
                s,
                format!("{} · {}", rotate.label, rotate.hint),
            ))
            .child(self.undo(false));
        if !compact || self.width < 676. && self.width > 420. {
            tools = tools.child(self.zoom_buttons())
        }
        tools
    }
    fn sim_tools(&self, compact: bool, wrap: bool) -> Div {
        let s = self.skin;
        let v = &self.model.editor.simulation.view;
        let mut tools = row().flex_1().gap(if compact { px(1.) } else { s.gap() });
        for (c, k) in [
            (Command::Toggle, if v.enabled { "Pause" } else { "Run" }),
            (Command::Step, "Step"),
            (Command::Tick, "Tick"),
            (Command::Reset, "Reset"),
            (Command::AutomaticTicks, "Auto ticks"),
        ] {
            if compact && matches!(c, Command::Reset | Command::AutomaticTicks) {
                continue;
            }
            let i = self.command(c);
            let style = if c == Command::Toggle {
                Button::Primary
            } else if c == Command::AutomaticTicks && v.automatic_ticks {
                Button::Selected
            } else {
                Button::Secondary
            };
            tools = tools.child(hint(
                self.button(tr(k), style, !v.awaiting_snapshot && i.enabled, i.action),
                s,
                format!("{} · {}", i.label, i.hint),
            ))
        }
        if compact {
            tools = tools.child(hint(
                self.button(
                    "…",
                    Button::Icon,
                    !v.awaiting_snapshot,
                    Action::Popup(self.simulation_menu()),
                ),
                s,
                tr("More simulation controls").into(),
            ))
        } else {
            tools = tools.child(self.button(
                format!(
                    "{} Hz ▾",
                    frequency::format_target(self.model.settings.tick_hz.get())
                ),
                Button::Ghost,
                !v.awaiting_snapshot,
                Action::Popup(self.rates()),
            ))
        }
        let mut tail = row()
            .flex_1()
            .justify_end()
            .gap(s.gap())
            .text_size(s.px(11.));
        if self.model.settings.show_telemetry && v.clock_running() {
            let telemetry = v.telemetry();
            let text = telemetry
                .iter()
                .skip(usize::from(compact))
                .map(|(text, _)| text.clone())
                .collect::<Vec<_>>()
                .join("   ");
            let tip = telemetry.map(|(t, h)| format!("{t}  {}", tr(h))).join("\n");
            tail = tail.child(hint(
                row()
                    .id("telemetry")
                    .min_w_0()
                    .text_color(color(s.p.muted))
                    .child(label(text)),
                s,
                tip,
            ))
        }
        let error = v.limited || v.plugin_error_count > 0 || !v.issues.is_empty();
        let tone = if error {
            s.p.danger
        } else if !v.enabled || v.awaiting_snapshot {
            s.p.muted
        } else {
            s.p.success
        };
        let status = if compact || wrap {
            tr(v.state_label()).to_owned()
        } else {
            v.status()
        };
        let tip = v
            .issues
            .first()
            .map_or_else(|| v.status(), |i| i.message.clone());
        let badge = row()
            .id("status")
            .bg(color(tone.opacity(0.10)))
            .text_color(color(tone))
            .rounded(s.px(8.))
            .px(s.px(6.))
            .h(s.px(22.))
            .flex_shrink_0()
            .child(label(format!("●  {status}")));
        tools.child(tail.child(hint(badge, s, tip)))
    }
}
