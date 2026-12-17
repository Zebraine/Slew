use super::*;
pub(super) fn bounded(mut p: WorkspaceLayout) -> WorkspaceLayout {
    if !p.sidebar_width.is_finite() {
        p.sidebar_width = WorkspaceLayout::default().sidebar_width
    }
    if !p.split.is_finite() {
        p.split = WorkspaceLayout::default().split
    }
    p.sidebar_width = p.sidebar_width.clamp(230., 380.);
    p.split = p.split.clamp(0.25, 0.75);
    p
}
pub(super) fn resize(
    mut p: WorkspaceLayout,
    horizontal: bool,
    delta: Point<Pixels>,
    height: f32,
    s: Skin,
) -> WorkspaceLayout {
    if horizontal {
        let canonical = Density::Comfortable.metrics().sidebar;
        let width = canonical.project(p.sidebar_width, s.m.sidebar) + f32::from(delta.x) / s.scale;
        p.sidebar_width = s.m.sidebar.project(width, canonical)
    } else {
        p.split += f32::from(delta.y) / (height * s.scale)
    }
    bounded(p)
}
impl Ui<'_> {
    fn inspector_id(&self) -> String {
        let e = &self.model.editor;
        if e.session.context.appearance_mode {
            let a = &self.model.appearance;
            format!(
                "art/{}/{:?}/{:?}/{}",
                self.ws.context.active,
                a.tool,
                a.selected.first(),
                a.selected.len()
            )
        } else {
            format!(
                "inspector/{}/{:?}/{:?}/{}",
                self.ws.context.active,
                e.tool,
                e.session.selection.first(),
                e.session.selection.len()
            )
        }
    }
    pub(super) fn sidebar_width(&self) -> f32 {
        let s = self.skin;
        let m = s.m;
        Density::Comfortable
            .metrics()
            .sidebar
            .project(self.ws.layout.sidebar_width, m.sidebar)
            .min((self.width - 452. / s.scale.max(1.)).max(m.sidebar.min / s.scale.max(1.)))
    }
    pub(super) fn sidebar(&self) -> Div {
        let s = self.skin;
        let m = s.m;
        let p = self.ws.layout;
        let width = self.sidebar_width();
        let height =
            toolbar::available(s, self.width, self.height, self.ws.context.appearance_mode);
        let min = (height * 0.25).max(144.).min(height * 0.52);
        let max = (height * 0.75).min(height - 100.).max(min);
        let mut size = (height * p.split).clamp(min, max);
        if p.tab == LayoutTab::Circuits
            && p.split == WorkspaceLayout::default().split
            && self.model.groups.is_empty()
        {
            size = size
                .min(
                    3. * (m.control + f32::from(m.gap))
                        + 18.
                        + self.model.editor.session.project.circuits.len() as f32
                            * (38. + 2. * f32::from(m.gap)),
                )
                .max(min)
        }
        let top = self.catalogue(size);
        let mut bottom = column()
            .flex_1()
            .gap(s.gap())
            .p(s.px(m.card_margin.into()))
            .id(self.inspector_id())
            .overflow_y_scroll();
        bottom = bottom.child(
            label(tr("Inspector"))
                .flex_shrink_0()
                .text_color(color(s.p.muted))
                .text_size(s.px(11.)),
        );
        for item in Form::build(self.model).rows {
            let row = match item {
                Row::Header(title) => label(title)
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .py(s.gap())
                    .text_color(color(s.a.selected_fg)),
                Row::Note(note) => div().text_color(color(s.p.muted)).child(note),
                Row::Error(error) => div().text_color(color(s.p.danger)).child(error),
                Row::Button(title, a, on) => {
                    let danger = matches!(a, Action::Delete);
                    let caption = if let Action::Command(c) = &a {
                        format!(
                            "{} · {}",
                            title,
                            self.model.settings.shortcuts.get(*c).label(self.mac)
                        )
                    } else {
                        title
                    };
                    let button = self
                        .button(
                            &caption,
                            if danger {
                                Button::Danger
                            } else {
                                Button::Secondary
                            },
                            on,
                            a,
                        )
                        .w_full()
                        .max_w_full();
                    div().child(hint(button, s, caption))
                }
                Row::Field(i, name, control) => row()
                    .w_full()
                    .gap(s.gap())
                    .child(self.property_name(name))
                    .child(self.control(i, control)),
                Row::Argument(id, key, name, value) => column().child(name).child(
                    row().child(self.text_field(Field::Argument(id, key), value, 1024, false, "")),
                ),
                Row::Input(id, bits, value) => row()
                    .child(self.property_name(tr("Input (hex)").into()))
                    .child(self.text_field(Field::Input(id, bits), value, 10, false, "")),
                Row::Hold(id) => {
                    let owner = self.owner.clone();
                    row()
                        .justify_center()
                        .rounded(s.small())
                        .bg(color(s.a.soft))
                        .cursor_pointer()
                        .h(s.height())
                        .child(tr("Hold to press"))
                        .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                            let _ = owner.update(cx, |v, cx| {
                                v.drag = Some(Drag::Button);
                                v.model.update(cx, |m, cx| {
                                    m.editor.simulation.press_button(id);
                                    cx.notify()
                                })
                            });
                        })
                }
            };
            bottom = bottom.child(row.flex_shrink_0())
        }
        column()
            .flex_shrink_0()
            .bg(color(s.p.panel))
            .w(s.px(width))
            .h_full()
            .overflow_hidden()
            .child(top)
            .child(self.split_pane(
                false,
                WorkspaceLayout {
                    split: size / height,
                    ..p
                },
            ))
            .child(bottom)
            .child(self.zoom_bar())
    }
    fn property_name(&self, name: String) -> ControlDiv {
        hint(
            row()
                .id(("property", self.id()))
                .w(gpui::relative(0.41))
                .child(label(&name)),
            self.skin,
            name,
        )
    }
    fn catalogue(&self, size: f32) -> Div {
        let s = self.skin;
        let tab = self.ws.layout.tab;
        let query = self.ws.navigation.query(tab);
        let q = query.trim().to_lowercase();
        let components = tab == LayoutTab::Components;
        let (mut list, count) = if components {
            self.components(&q)
        } else {
            self.circuits(&q)
        };
        if count == 0 {
            list = list.child(tr(if components {
                "No matching components"
            } else {
                "No matching circuits"
            }));
            if !q.is_empty() {
                list =
                    list.child(self.button(tr("Clear search"), Button::Ghost, true, Action::Clear))
            }
        }
        let mut header = column().flex_shrink_0().gap(s.gap()).child(
            row()
                .gap(s.gap())
                .child(
                    label(self.ws.document.label())
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .flex_1(),
                )
                .child(self.button(
                    "+",
                    Button::Icon,
                    true,
                    Action::Command(Command::AddCircuit),
                ))
                .child(self.button(
                    "…",
                    Button::Icon,
                    true,
                    Action::Menu(
                        Trigger::Project,
                        self.project_menu(self.ws.context.active, false),
                    ),
                )),
        );
        if !self.ws.context.path.is_empty() {
            header = header.child(
                row()
                    .child(self.button(
                        tr("Back"),
                        Button::Secondary,
                        true,
                        Action::Command(Command::ReturnParent),
                    ))
                    .child(label(self.model.editor.context_label())),
            )
        }
        header = header
            .child(
                self.segmented(
                    "catalogue-tabs",
                    [
                        (LayoutTab::Circuits, "Circuits"),
                        (LayoutTab::Components, "Components"),
                    ]
                    .map(|(t, k)| (tr(k).into(), tab == t, Action::Tab(t))),
                ),
            )
            .child(
                row()
                    .gap(s.gap())
                    .child(self.text_field(
                        Field::Search(tab),
                        query.into(),
                        256,
                        false,
                        tr("Search · Ctrl+F"),
                    ))
                    .child(
                        label(count.to_string())
                            .text_color(color(s.p.muted))
                            .px(s.gap()),
                    ),
            );
        let panel = column()
            .flex_shrink_0()
            .h(s.px(size))
            .gap(s.gap())
            .px(s.px(s.m.card_margin.into()))
            .py(s.gap());
        if size < 3. * (s.m.control + f32::from(s.m.gap)) + 50. {
            panel.child(
                column()
                    .flex_1()
                    .id("short-catalogue")
                    .overflow_y_scroll()
                    .child(header)
                    .child(list.flex_shrink_0()),
            )
        } else {
            panel.child(header).child(
                column()
                    .flex_1()
                    .id(("catalogue", tab as usize))
                    .overflow_y_scroll()
                    .child(list.flex_shrink_0()),
            )
        }
    }
    fn zoom_bar(&self) -> Div {
        let s = self.skin;
        let btn = |label, k, z| {
            tooltip(
                self.button(label, Button::Icon, true, Action::Zoom(z)),
                s,
                tr(k).into(),
                None,
                if matches!(z, Zoom::Reset) {
                    menus::reset_chord(self.mac).into()
                } else {
                    String::new()
                },
            )
        };
        row()
            .flex_shrink_0()
            .h(s.px(s.m.zoom_bar))
            .px(s.gap())
            .border_t_1()
            .border_color(color(s.p.hairline))
            .child(btn("−", "Zoom out", Zoom::Factor(1. / 1.1)))
            .child(self.text_field(
                Field::Zoom,
                format!("{:.0}%", self.zoom * 100.),
                8,
                false,
                "",
            ))
            .child(btn("+", "Zoom in", Zoom::Factor(1.1)))
            .child(btn("⌂", "Reset canvas", Zoom::Reset))
            .child(btn("⊡", "Fit to canvas", Zoom::Fit))
            .child(self.checkbox(tr("Grid"), self.model.settings.show_grid, Action::Grid))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn split_and_width_project_without_mutating_saved_layout_on_resize() {
        for density in Density::ALL {
            let s = Skin::new(&Settings {
                density,
                ..Default::default()
            });
            let initial = WorkspaceLayout::default();
            for (delta, width, split) in [(-900., 230., 0.25), (900., 380., 0.75)] {
                let d = gpui::point(px(delta), px(delta));
                assert_eq!(resize(initial, true, d, 480., s).sidebar_width, width);
                assert_eq!(resize(initial, false, d, 480., s).split, split)
            }
            assert_eq!(initial, resize(initial, true, Default::default(), 480., s));
            assert_eq!(
                initial,
                bounded(WorkspaceLayout {
                    sidebar_width: f32::NAN,
                    split: f32::INFINITY,
                    ..initial
                })
            );
        }
    }
}
