use super::*;
use catalogue::Symbol;
use slew_app::toolbar::{
    self as descriptors, Tone, ToolbarLayout, art_toolbar, circuit_toolbar, sim_toolbar,
};
pub(super) use slew_app::toolbar::{available, height};
use slew_editor::drawing::icons::Icon;
fn divider(s: Skin) -> Div {
    div()
        .w(px(1.))
        .h(s.px(18.))
        .mx(s.gap())
        .flex_shrink_0()
        .bg(color(s.p.hairline))
}
impl Ui<'_> {
    pub(super) fn toolbar(&self) -> Div {
        let s = self.skin;
        let art = self.ws.context.appearance_mode;
        let plan = ToolbarLayout::compute(self.width, art);
        let wrap = plan.wrapped;
        let (first, second) = if art {
            self.art_tools(&plan)
        } else {
            (self.tools(&plan), self.sim_tools(&plan))
        };
        let bar = column()
            .h(s.px(height(s.m, self.width, art)))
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

    fn art_tools(&self, plan: &ToolbarLayout) -> (Div, Div) {
        let s = self.skin;
        let art = art_toolbar(self.model, plan);
        let tools = row()
            .flex_shrink_0()
            .gap(px(1.))
            .children(art.tools.into_iter().map(|i| {
                self.toggle(i.label, i.checked, i.action)
                    .when(i.checked, |b| b.child(rail(s)))
            }));
        let controls = row()
            .flex_1()
            .gap(s.gap())
            .child(self.checkbox(&art.snap.label, art.snap.checked, art.snap.action))
            .child(self.button(
                art.circuit.label,
                Button::Secondary,
                art.circuit.enabled,
                art.circuit.action,
            ))
            .child(self.undo(true))
            .child(self.zoom_buttons())
            .child(label(art.status).text_color(color(s.p.muted)));
        (tools, controls)
    }
    fn undo(&self, art: bool) -> Div {
        let s = self.skin;
        row().children(
            descriptors::undo(self.model, self.mac, art)
                .into_iter()
                .map(|(k, item)| {
                    tooltip(
                        self.button(k, Button::Icon, item.enabled, item.action)
                            .text_size(s.px(18.)),
                        s,
                        item.label,
                        None,
                        item.hint,
                    )
                }),
        )
    }
    fn zoom_buttons(&self) -> Div {
        let s = self.skin;
        row().debug_selector(|| "toolbar-zoom".into()).children(
            descriptors::zoom_buttons(self.mac)
                .into_iter()
                .map(|(symbol, item)| {
                    tooltip(
                        self.button(symbol, Button::Icon, item.enabled, item.action)
                            .text_size(s.px(16.)),
                        s,
                        item.label,
                        None,
                        item.hint,
                    )
                }),
        )
    }
    fn tools(&self, plan: &ToolbarLayout) -> Div {
        let s = self.skin;
        let group = circuit_toolbar(self.model, self.mac, plan);
        let mut tools = row().flex_shrink_0().gap(px(1.));
        for tool in group.tools {
            if tool.divider {
                tools = tools.child(divider(s))
            }
            let i = tool.item;
            let button = self
                .toggle("", i.checked, i.action)
                .w(s.px(s.m.icon_button))
                .px_0()
                .child(self.symbol(Symbol::Icon(tool.icon), i.checked))
                .when(i.checked, |b| b.child(rail(s)));
            tools = tools.child(tooltip(button, s, i.label, None, i.hint))
        }
        let rotate = group.rotate;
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
    fn sim_tools(&self, plan: &ToolbarLayout) -> Div {
        let compact = plan.overflow;
        let s = self.skin;
        let group = sim_toolbar(self.model, self.mac, plan);
        let mut tools = row().flex_1().gap(if compact { px(1.) } else { s.gap() });
        for control in group.buttons {
            let i = control.item;
            let style = if control.primary {
                Button::Primary
            } else if i.checked {
                Button::Selected
            } else {
                Button::Secondary
            };
            let button = self
                .button("", style, i.enabled, i.action)
                .when(control.description.is_some(), |b| b.child(tick_icon(s)))
                .child(label(control.caption));
            tools = tools.child(tooltip(
                button,
                s,
                i.label,
                control.description.map(str::to_owned),
                i.hint,
            ))
        }
        let menu = group.menu;
        tools = if compact {
            tools.child(hint(
                self.button("…", Button::Icon, menu.enabled, menu.action),
                s,
                menu.label,
            ))
        } else {
            tools.child(self.button(menu.label, Button::Ghost, menu.enabled, menu.action))
        };
        let mut tail = row()
            .flex_1()
            .justify_end()
            .gap(s.gap())
            .text_size(s.px(11.));
        if !group.rates.is_empty() {
            let rates = group.rates.into_iter().map(|(width, text)| {
                row()
                    .w(s.px(width))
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
                descriptors::telemetry_hint,
            ));
        }
        let tone = match group.tone {
            Tone::Danger => s.p.danger,
            Tone::Muted => s.p.muted,
            Tone::Success => s.p.success,
        };
        let status = group.status.label;
        let action = group.status.action;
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
        tools.child(tail.child(live_hint(
            badge,
            s,
            &self.ws.model,
            descriptors::status_hint,
        )))
    }
}
fn tick_icon(s: Skin) -> impl IntoElement {
    gpui::canvas(
        |_, _, _| (),
        move |b, _, w, _| {
            let p = |x, y| b.origin + gpui::point(s.px(x), s.px(y));
            let mut path = gpui::PathBuilder::stroke(s.px(1.5));

            path.move_to(p(0., 10.));
            for (x, y) in [(4., 10.), (4., 3.), (10., 3.), (10., 10.), (14., 10.)] {
                path.line_to(p(x, y))
            }

            if let Ok(path) = path.build() {
                w.paint_path(path, color(s.p.ink))
            }
        },
    )
    .size(s.px(14.))
    .flex_shrink_0()
}
