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
pub(super) fn target_id(m: &CanvasModel) -> String {
    let e = &m.editor;
    if e.session.context.appearance_mode {
        let a = &m.appearance;
        format!(
            "art/{}/{:?}/{:?}/{}",
            e.session.context.active,
            a.tool,
            a.selected.first(),
            a.selected.len()
        )
    } else {
        let plugin = Form::target(m)
            .and_then(|c| c.plugin.as_ref())
            .map(|p| (&p.plugin, &p.tool.id));
        format!(
            "inspector/{}/{:?}/{:?}/{}/{plugin:?}",
            e.session.context.active,
            e.tool,
            e.session.selection.first(),
            e.session.selection.len()
        )
    }
}
impl Row {
    pub(super) fn editor(&self) -> Option<(Field, String, usize, bool)> {
        Some(match self {
            Row::Field(i, _, Control::Text(v, n, m)) => (Field::Property(*i), v.clone(), *n, *m),
            Row::Field(i, _, Control::Number(n)) => (Field::Number(*i, *n), n.format(), 24, false),
            Row::Field(i, _, Control::Color(c)) => (
                Field::Color(*i, c.len()),
                c.iter().map(|b| format!("{b:02X}")).collect(),
                c.len() * 2,
                false,
            ),
            Row::Input(id, b, v) => (Field::Input(*id, *b), v.clone(), 10, false),
            Row::Argument(id, k, _, v) => (Field::Argument(*id, k.clone()), v.clone(), 1024, false),
            _ => return None,
        })
    }
}
impl Ui<'_> {
    fn bit_strip(&self, bits: Vec<(String, Action)>) -> Div {
        let s = self.skin;
        let mut strip = column().gap(px(2.)).child(
            row()
                .justify_between()
                .text_color(color(s.p.muted))
                .text_size(s.px(11.))
                .child(tr("MSB"))
                .child(tr("LSB")),
        );
        let mut idx = bits.len();
        let mut line = row().w_full().gap(px(1.));
        for (v, action) in bits {
            idx -= 1;
            let on = v == "1";
            let name = if matches!(action, Action::Sim(_)) {
                tf!("Bit {}", idx)
            } else {
                tf!("Invert input {}", idx + 1)
            };
            let bit = self
                .toggle(v, on, action)
                .debug_selector(|| format!("bit-{idx}"))
                .when(!on, |b| b.bg(color(s.p.inset)))
                .border_1()
                .border_color(color(if on { s.a.base } else { s.p.outline }))
                .font_family(mono())
                .px_0()
                .flex_1()
                .min_w_0()
                .h(s.px(22.));
            line = line.child(hint(self.interactive(bit, true), s, name));
            if idx.is_multiple_of(8) {
                strip = strip.child(line);
                line = row().w_full().gap(px(1.));
            } else if idx.is_multiple_of(4) {
                line = line.child(div().w(s.px(5.)))
            }
        }
        strip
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
            .id(self.ws.inspector_target.clone())
            .track_scroll(&self.ws.inspector_scroll)
            .overflow_y_scroll();
        let mut rows = Form::build(self.model).rows.into_iter().peekable();
        let title = if let Some(Row::Header(v)) = rows.next() {
            v
        } else {
            tr("Inspector").into()
        };
        let e = &self.model.editor;
        let issues = e.simulation.view.issues.len();
        let mut header = row()
            .px(s.gap())
            .gap(s.gap())
            .h(s.height())
            .flex_shrink_0()
            .border_b_1()
            .border_color(color(s.p.hairline))
            .child(
                label(title)
                    .flex_1()
                    .font_weight(gpui::FontWeight::SEMIBOLD),
            );
        if let Some(c) = Form::target(self.model)
            && !matches!(e.tool, Tool::Place(_))
            && !self.ws.context.appearance_mode
        {
            header = header.child(
                label(format!("#{} {}", c.id, c.label))
                    .max_w(gpui::relative(0.35))
                    .text_color(color(s.p.muted)),
            )
        }
        if Form::target(self.model).is_some() && !self.ws.context.appearance_mode {
            header = header.child(keycap(
                s,
                tr(if matches!(e.tool, Tool::Place(_)) {
                    "Placement"
                } else {
                    "Live"
                })
                .into(),
            ))
        }
        if issues > 0 && !self.ws.context.appearance_mode {
            header = header.child(self.button(
                format!("! {issues}"),
                Button::Danger,
                true,
                Action::Issues,
            ));
        }
        let mut hidden = false;
        let mut index = 0;
        let mut mappings = 0;

        while let Some(item) = rows.next() {
            if let Row::Section(id, _) = &item {
                hidden = self.ws.collapsed.contains(id)
            } else if hidden {
                continue;
            }
            if let Row::Button(name, Action::Target(Target::Port(_)), _) = &item
                && !name
                    .to_lowercase()
                    .contains(&self.ws.ports.trim().to_lowercase())
            {
                continue;
            }
            let reveal = |r: &Row| {
                if self.ws.reveal.get()
                    && let Some((current, _)) = &self.ws.edit
                    && r.editor().is_some_and(|(key, ..)| key == *current)
                {
                    self.ws.inspector_scroll.scroll_to_item(index);
                    self.ws.reveal.set(false);
                }
            };
            reveal(&item);
            let row = match item {
                Row::Section(id, title) => {
                    if id == 4 && self.ws.reveal_issues.replace(false) {
                        self.ws.inspector_scroll.scroll_to_top_of_item(index)
                    }
                    row().border_t_1().border_color(color(s.p.hairline)).child(
                        self.button(
                            format!("{}  {}", if hidden { "▸" } else { "▾" }, title),
                            Button::Ghost,
                            true,
                            Action::Section(id),
                        )
                        .w_full()
                        .justify_start()
                        .text_color(color(s.a.selected_fg))
                        .font_weight(gpui::FontWeight::SEMIBOLD),
                    )
                }
                Row::Ports => row().child(self.text_field(
                    Field::Ports,
                    self.ws.ports.clone(),
                    128,
                    false,
                    tr("Search ports"),
                )),
                Row::Bits(bits) => self.bit_strip(bits),
                Row::Mapping(n) => {
                    mappings = n;
                    continue;
                }
                Row::Field(i, name, Control::Choice(values, selected)) if mappings > 0 => {
                    let mut line = row().gap(px(2.));
                    let mut cell = Some((i, name, values, selected));
                    for _ in 0..4 {
                        let (i, name, v, j) = if let Some(cell) = cell.take() {
                            cell
                        } else if let Some(Row::Field(i, name, Control::Choice(v, j))) = rows.next()
                        {
                            (i, name, v, j)
                        } else {
                            break;
                        };
                        let caption = if j == 0 {
                            "–".into()
                        } else {
                            (j - 1).to_string()
                        };
                        let menu = v
                            .into_iter()
                            .enumerate()
                            .map(|(n, t)| {
                                Item::new(t, Action::Property(i, Value::Index(n))).selected(j == n)
                            })
                            .collect();
                        line = line.child(
                            column()
                                .flex_1()
                                .child(label(name).text_size(s.px(10.)))
                                .child(row().child(
                                    self.select(Trigger::Property(i), caption, menu).px(px(2.)),
                                )),
                        );
                        mappings -= 1;
                        if mappings == 0 {
                            break;
                        }
                    }
                    line
                }
                Row::Coordinates | Row::Button(_, Action::Vertex(..), _) => {
                    let mut line = row().gap(px(2.));
                    if let Row::Button(name, Action::Vertex(id, k), _) = item {
                        let active = self.model.appearance.vertex == Some((id, k));
                        line = line.when(active, |r| r.bg(color(s.a.selected))).child(hint(
                            self.toggle(format!("#{}", k + 1), active, Action::Vertex(id, k)),
                            s,
                            name,
                        ));
                        debug_assert!(matches!(rows.peek(), Some(Row::Coordinates)));
                        rows.next();
                    }
                    for _ in 0..2 {
                        let coord = rows.next().expect("coordinate pair");
                        reveal(&coord);
                        let Row::Field(i, k, Control::Number(n)) = coord else {
                            unreachable!()
                        };
                        line = line.child(k).child(self.text_field(
                            Field::Number(i, n),
                            n.format(),
                            24,
                            false,
                            "",
                        ));
                    }
                    line
                }
                Row::Paint(stroke) => {
                    let Some(Row::Field(i, name, Control::Check(on))) = rows.next() else {
                        unreachable!()
                    };
                    let mut line = row().gap(px(2.)).child(self.checkbox(
                        &name,
                        on,
                        Action::Property(i, Value::Check(!on)),
                    ));
                    if on {
                        let swatch = rows.next().expect("enabled paint has a color");
                        reveal(&swatch);
                        let Row::Field(j, _, c) = swatch else {
                            unreachable!()
                        };
                        line = line.child(self.control(j, c));
                        if stroke {
                            let width = rows.next().expect("stroke has a width");
                            reveal(&width);
                            if let Row::Field(k, _, Control::Number(n)) = width {
                                line = line.child(row().w(s.px(44.)).child(self.text_field(
                                    Field::Number(k, n),
                                    n.format(),
                                    3,
                                    false,
                                    "",
                                )))
                            }
                        }
                    }
                    line
                }
                Row::Order => {
                    let mut line = row().gap(px(2.));
                    for (n, cmd) in [
                        Command::AppearanceRaise,
                        Command::AppearanceLower,
                        Command::AppearanceFront,
                        Command::AppearanceBack,
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        line = line.child(hint(
                            self.button(
                                ["↑", "↓", "⇈", "⇊"][n],
                                Button::Secondary,
                                true,
                                Action::Command(cmd),
                            )
                            .flex_1(),
                            s,
                            tr(cmd.label()).into(),
                        ))
                    }
                    line
                }
                Row::Header(title) => label(title)
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .py(s.gap())
                    .text_color(color(s.a.selected_fg)),
                Row::Note(note) => div().text_color(color(s.p.muted)).child(note),
                Row::Error(error) => div().text_color(color(s.p.danger)).child(error),
                Row::Button(title, a, on) => {
                    let active = match &a {
                        Action::Target(t) => self.model.appearance.selected.contains(t),
                        _ => false,
                    };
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
                            if active {
                                Button::Selected
                            } else if danger {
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
                    .debug_selector(|| format!("field-{name}"))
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
            index += 1;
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
            .child(header)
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
        self.ws.navigation.begin();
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
            let names = self.model.editor.session.breadcrumbs();
            let mut crumbs = row().w_full();
            for (depth, name) in names.iter().enumerate() {
                if names.len() > 3 && depth > 0 && depth + 2 < names.len() {
                    if depth == 1 {
                        crumbs = crumbs.child(
                            self.button(
                                "…",
                                Button::Icon,
                                true,
                                Action::Popup(
                                    names
                                        .iter()
                                        .enumerate()
                                        .skip(1)
                                        .take(names.len() - 3)
                                        .map(|(i, n)| Item::new(n, Action::Ancestor(i)))
                                        .collect(),
                                ),
                            ),
                        )
                    }
                    continue;
                }
                crumbs = crumbs.child(hint(
                    self.button(
                        name,
                        Button::Ghost,
                        depth + 1 < names.len(),
                        Action::Ancestor(depth),
                    )
                    .flex_1()
                    .min_w_0(),
                    s,
                    name.clone(),
                ));
                if depth + 1 < names.len() {
                    crumbs = crumbs.child("›")
                }
            }
            header = header.child(crumbs)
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
                        tr("Search"),
                    ))
                    .when(q.is_empty(), |r| {
                        r.child(keycap(s, if self.mac { "Cmd+F" } else { "Ctrl+F" }.into()))
                    })
                    .when(!q.is_empty(), |r| {
                        r.child(hint(
                            self.button("×", Button::Icon, true, Action::Clear),
                            s,
                            tr("Clear search").into(),
                        ))
                    })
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
        panel.child(header).child(
            list.flex_1()
                .min_h_0()
                .id(("catalogue", tab as usize))
                .track_scroll(self.ws.navigation.scroll(tab))
                .overflow_y_scroll(),
        )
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
