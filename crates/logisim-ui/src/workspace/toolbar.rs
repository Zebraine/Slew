use super::*;
use catalogue::Symbol;
use logisim_core::Gate;
use logisim_editor::drawing::icons::Icon;
#[derive(Debug, PartialEq)]
struct Layout {
    wrapped: bool,
    overflow: bool,
    zoom: bool,
    fps: bool,
    rates: bool,
}
fn layout(width: f32, art: bool) -> Layout {
    // At comfortable density the two compact groups need 370 and
    // 460 logical pixels respectively (including rates and status).
    let wrapped = width < if art { 1096. } else { 860. };
    let overflow = width < if art { 580. } else { 1140. };
    Layout {
        wrapped,
        overflow,
        zoom: width >= 390.,
        fps: width >= 1250.,
        rates: width >= 500.,
    }
}
fn divider(s: Skin) -> Div {
    div()
        .w(px(1.))
        .h(s.px(18.))
        .mx(s.gap())
        .flex_shrink_0()
        .bg(color(s.p.hairline))
}
pub(super) fn height(s: Skin, width: f32, art: bool) -> f32 {
    if layout(width, art).wrapped {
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
        let plan = layout(self.width, art);
        let wrap = plan.wrapped;
        let (first, second) = if art {
            self.art_tools()
        } else {
            (self.tools(&plan), self.sim_tools(&plan))
        };
        let bar = column()
            .h(s.px(height(s, self.width, art)))
            .flex_shrink_0()
            .justify_center()
            .gap(s.gap())
            .px(s.px(8.))
            .border_b_1()
            .border_color(color(s.p.hairline));
        if wrap {
            bar.child(first).child(second)
        } else {
            bar.child(row().child(first).child(divider(s)).child(second))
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
            if layout(self.width, true).overflow && i >= 5 {
                more.push(Item::new(tr(t.name()), Action::Draw(t)).selected(t == a.tool))
            } else {
                tools = tools.child(
                    self.toggle(tr(t.name()), t == a.tool, Action::Draw(t))
                        .when(t == a.tool, |b| b.child(rail(s))),
                )
            }
        }
        if !more.is_empty() {
            let selected = more.iter().any(|it| it.checked);
            let name = if selected { tr(a.tool.name()) } else { "…" };
            tools = tools.child(
                self.toggle(name, selected, Action::Menu(Trigger::Tools, more))
                    .when(selected, |b| b.child(rail(s))),
            )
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
            tooltip(
                self.button(k, Button::Icon, item.enabled, item.action)
                    .text_size(s.px(18.)),
                s,
                item.label,
                None,
                item.hint,
            )
        }))
    }
    fn zoom_buttons(&self) -> Div {
        let s = self.skin;
        row().debug_selector(|| "toolbar-zoom".into()).children(
            [
                ("−", "Zoom out", Zoom::Factor(1. / 1.1)),
                ("⌂", "Reset canvas", Zoom::Reset),
                ("+", "Zoom in", Zoom::Factor(1.1)),
                ("⊡", "Fit to canvas", Zoom::Fit),
            ]
            .into_iter()
            .map(|(symbol, k, z)| {
                tooltip(
                    self.button(symbol, Button::Icon, true, Action::Zoom(z))
                        .text_size(s.px(16.)),
                    s,
                    tr(k).into(),
                    None,
                    if matches!(z, Zoom::Reset) {
                        menus::reset_chord(self.mac).into()
                    } else {
                        String::new()
                    },
                )
            }),
        )
    }
    fn tools(&self, plan: &Layout) -> Div {
        let s = self.skin;
        let m = self.model;
        let selected = m.editor.tool;
        let mut tools = row().flex_shrink_0().gap(px(1.));
        let mut more = vec![];
        let mut extra = None;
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
            let (name, chord) = if let Some(c) = cmd {
                let item = self.command(c);
                (item.label, item.hint)
            } else if let Tool::Place(k) = t {
                (tr(k.name()).into(), String::new())
            } else {
                unreachable!()
            };
            if plan.overflow && i >= 4 {
                if selected == t {
                    extra = Some(icon)
                }
                more.push(Item {
                    hint: chord,
                    ..Item::new(name, Action::Tool(t)).selected(selected == t)
                });
                continue;
            }
            if i == 3 {
                tools = tools.child(divider(s))
            }
            let button = self
                .toggle("", t == selected, Action::Tool(t))
                .w(s.px(s.m.icon_button))
                .px_0()
                .child(self.symbol(Symbol::Icon(icon), t == selected))
                .when(t == selected, |b| b.child(rail(s)));
            tools = tools.child(tooltip(button, s, name, None, chord))
        }
        if plan.overflow {
            let button = self
                .toggle("", extra.is_some(), Action::Menu(Trigger::Tools, more))
                .w(s.px(s.m.icon_button))
                .px_0()
                .child(self.symbol(Symbol::Icon(extra.unwrap_or(Icon::More)), extra.is_some()))
                .when(extra.is_some(), |b| b.child(rail(s)));
            tools = tools.child(hint(button, s, tr("More editing tools").into()))
        }
        let rotate = self.command(Command::ToolRotate);
        tools = tools
            .child(tooltip(
                self.button("", Button::Icon, rotate.enabled, rotate.action)
                    .child(self.symbol(Symbol::Icon(Icon::Rotate), false)),
                s,
                rotate.label,
                None,
                rotate.hint,
            ))
            .child(divider(s))
            .child(self.undo(false));
        if plan.zoom {
            tools = tools.child(divider(s)).child(self.zoom_buttons())
        }
        tools
    }
    fn sim_tools(&self, plan: &Layout) -> Div {
        let compact = plan.overflow;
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
            let desc = match c {
                Command::Tick => Some("Advance one clock tick"),
                Command::Step => Some("Process one propagation event"),
                _ => None,
            };
            let button = self
                .button("", style, !v.awaiting_snapshot && i.enabled, i.action)
                .when(desc.is_some(), |b| {
                    b.child(transport_icon(s, c == Command::Tick))
                })
                .child(label(tr(k)));
            tools = tools.child(tooltip(
                button,
                s,
                i.label,
                desc.map(|d| tr(d).to_owned()),
                i.hint,
            ))
        }
        if compact {
            tools = tools.child(hint(
                self.button(
                    "…",
                    Button::Icon,
                    !v.awaiting_snapshot,
                    Action::Menu(Trigger::Simulation, Vec::new()),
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
                Action::Menu(Trigger::Rate, Vec::new()),
            ))
        }
        let mut tail = row()
            .flex_1()
            .justify_end()
            .gap(s.gap())
            .text_size(s.px(11.));
        if self.model.settings.show_telemetry && v.clock_running() && plan.rates {
            let telemetry = v.telemetry();
            let rates = telemetry
                .iter()
                .enumerate()
                .skip(usize::from(!plan.fps))
                .map(|(i, (text, _))| {
                    row()
                        .w(s.px(if i == 0 { 86. } else { 108. }))
                        .h(s.px(22.))
                        .px(s.small())
                        .flex_shrink_0()
                        .justify_end()
                        .rounded(s.small())
                        .bg(color(s.p.inset))
                        .child(label(text).font_family(mono()))
                });
            tail = tail.child(live_hint(
                row()
                    .id("telemetry")
                    .debug_selector(|| "telemetry".into())
                    .gap(px(2.))
                    .text_color(color(s.p.muted))
                    .children(rates),
                s,
                &self.ws.model,
                |v| {
                    v.telemetry()
                        .iter()
                        .map(|(t, h)| format!("{t}  {}", tr(h)))
                        .collect::<Vec<_>>()
                        .join("\n")
                },
            ));
        }
        let error = v.limited || v.plugin_error_count > 0 || !v.issues.is_empty();
        let tone = if error {
            s.p.danger
        } else if !v.enabled || v.awaiting_snapshot {
            s.p.muted
        } else {
            s.p.success
        };
        let status = tr(v.state_label());
        let action = if let Some(issue) = v.issues.first() {
            Action::Issue(issue.targets.clone())
        } else if let Some(id) = v.plugin_errors.keys().next() {
            Action::Issue(BTreeSet::from([*id]))
        } else {
            Action::Menu(Trigger::Status, Vec::new())
        };
        let badge = self
            .button_at(
                "toolbar-status".into(),
                String::new(),
                Button::Ghost,
                true,
                action,
            )
            .debug_selector(|| "toolbar-status".into())
            .bg(color(s.p.panel))
            .border_1()
            .border_color(color(s.p.hairline))
            .rounded_none()
            .h(s.px(22.))
            .max_w(s.px(if compact { 96. } else { 128. }))
            .child(div().size(s.px(7.)).flex_shrink_0().bg(color(tone)))
            .child(label(status));
        tools.child(tail.child(live_hint(badge, s, &self.ws.model, |v| {
            v.issues
                .first()
                .map_or_else(|| v.status(), |i| i.message.clone())
        })))
    }
}

fn transport_icon(s: Skin, tick: bool) -> impl IntoElement {
    gpui::canvas(
        |_, _, _| (),
        move |b, _, w, _| {
            let p = |x, y| b.origin + gpui::point(s.px(x), s.px(y));
            let mut path = gpui::PathBuilder::stroke(s.px(1.5));
            if tick {
                path.move_to(p(0., 10.));
                for (x, y) in [(4., 10.), (4., 3.), (10., 3.), (10., 10.), (14., 10.)] {
                    path.line_to(p(x, y))
                }
            } else {
                path.move_to(p(2., 2.));
                path.line_to(p(8., 7.));
                path.line_to(p(2., 12.));
                path.close();
                path.move_to(p(11., 2.));
                path.line_to(p(11., 12.))
            }
            if let Ok(path) = path.build() {
                w.paint_path(path, color(s.p.ink))
            }
        },
    )
    .size(s.px(14.))
    .flex_shrink_0()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn widening_never_hides_zoom_and_groups_expand_in_order() {
        for width in [420., 580., 676., 850., 1096., 1280.] {
            let plan = layout(width, false);
            assert!(plan.zoom);
            assert_eq!(plan.wrapped, width <= 850.);
            assert_eq!(plan.overflow, width <= 1096.);
            assert_eq!(plan.rates, width >= 580.);
            assert_eq!(plan.fps, width >= 1280.);
            let art = layout(width, true);
            assert_eq!(art.overflow, width < 580.);
            assert_eq!(art.wrapped, width < 1096.);
            for density in Density::ALL {
                let s = Skin::new(&Settings {
                    density,
                    ..Default::default()
                });
                let bar = if plan.wrapped {
                    s.m.toolbar_wrapped
                } else {
                    s.m.toolbar_wide
                };
                assert_eq!(
                    available(s, width, 800., false),
                    800. - s.m.menu - bar - s.m.zoom_bar - 5.
                );
            }
        }
    }
}
