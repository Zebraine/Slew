use super::*;
#[derive(Clone)]
pub(crate) struct Item {
    pub label: String,
    pub hint: String,
    pub enabled: bool,
    pub checked: bool,
    pub action: Action,
}
impl Item {
    pub fn new(label: impl Into<String>, action: Action) -> Self {
        Self {
            label: label.into(),
            action,
            enabled: true,
            checked: false,
            hint: String::new(),
        }
    }
    pub fn selected(mut self, on: bool) -> Self {
        self.checked = on;
        self
    }
    pub fn enabled(mut self, on: bool) -> Self {
        self.enabled = on;
        self
    }
    fn separator() -> Self {
        Self::new("", Action::Close).enabled(false)
    }
    fn caption(mut self, label: &str) -> Self {
        self.label = tr(label).into();
        self
    }
}
fn item(label: &str, action: Action) -> Item {
    Item::new(tr(label), action)
}
pub(super) struct Popup {
    pub at: Point<Pixels>,
    items: Vec<Item>,
    parents: Vec<Vec<Item>>,
    cursor: Option<usize>,
    scroll: gpui::ScrollHandle,
}
impl Popup {
    pub fn new(items: Vec<Item>, at: Point<Pixels>) -> Self {
        Self {
            at,
            items,
            parents: vec![],
            cursor: None,
            scroll: gpui::ScrollHandle::new(),
        }
    }
    pub fn push(&mut self, mut items: Vec<Item>) {
        items.insert(0, item("Back", Action::Back));
        self.parents.push(std::mem::replace(&mut self.items, items));
        self.scroll = gpui::ScrollHandle::new();
        self.cursor = None
    }
    pub fn back(&mut self) -> bool {
        if let Some(items) = self.parents.pop() {
            self.items = items;
            self.cursor = None;
            self.scroll = gpui::ScrollHandle::new();
            true
        } else {
            false
        }
    }
    pub fn key(&mut self, key: &str) -> Option<Action> {
        let len = self.items.len();
        match key {
            "escape" | "left" => return Some(Action::Back),
            "up" | "down" if len > 0 => {
                let mut i = self
                    .cursor
                    .unwrap_or(if key == "down" { len - 1 } else { 0 });
                for _ in 0..len {
                    i = (if key == "up" { i + len - 1 } else { i + 1 }) % len;
                    if self.items[i].enabled {
                        self.cursor = Some(i);
                        self.scroll.scroll_to_item(i);
                        break;
                    }
                }
            }
            "enter" | "right" => {
                return self
                    .cursor
                    .map(|i| self.items[i].action.clone())
                    .filter(|action| key == "enter" || matches!(action, Action::Popup(_)));
            }
            _ => {}
        }
        None
    }
}
impl GpuiWorkspace {
    pub(super) fn context_menu(
        &mut self,
        pos: Point<Pixels>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let m = self.model.read(cx);
        let mac = cx.platform_info().is_mac();
        let items = i18n::with_language(m.settings.language, || {
            let mut menu = edit(m, mac);
            if !self.context.appearance_mode {
                if let Some(id) = m.editor.context_instance
                    && let Some(c) = m.editor.session.circuit.component(id)
                    && let Kind::Subcircuit(target) = c.kind
                {
                    menu.insert(
                        0,
                        Item::new(tf!("View {}", c.interface.name), Action::Instance(id)),
                    );
                    menu.insert(
                        1,
                        item("Analyze Circuit…", Action::Dialog(Dialog::Analysis(target))),
                    );
                }
                menu.push(command(m, Command::ToolRotate, mac));
                menu.push(Item::separator());
                menu.extend(view(m));
            }
            menu
        });
        self.act(Action::Popup(items), pos, w, cx)
    }
}
fn command(m: &CanvasModel, c: Command, mac: bool) -> Item {
    let mut i = item(c.label(), Action::Command(c)).enabled(Commands::command_enabled(
        &m.editor,
        &m.appearance,
        c,
    ));
    i.hint = m.settings.shortcuts.get(c).label(mac);
    i
}
fn edit(m: &CanvasModel, mac: bool) -> Vec<Item> {
    use Command::*;
    let c = |v| command(m, v, mac);
    if m.editor.session.context.appearance_mode {
        let a = &m.appearance;
        vec![
            c(AppearanceUndo),
            c(AppearanceRedo),
            Item::separator(),
            c(AppearanceCut),
            c(AppearanceCopy),
            c(AppearancePaste),
            c(AppearanceDuplicate),
            item("Delete", Action::Delete).enabled(a.has_selected_shape()),
            c(AppearanceSelectAll),
            Item::separator(),
            c(AppearanceRaise),
            c(AppearanceLower),
            c(AppearanceFront),
            c(AppearanceBack),
            item(
                "Add Vertex",
                Action::Artwork(appearance::Command::AddVertex),
            )
            .enabled(a.can_edit_vertex(&m.editor, false)),
            item(
                "Remove Vertex",
                Action::Artwork(appearance::Command::RemoveVertex),
            )
            .enabled(a.can_edit_vertex(&m.editor, true)),
        ]
    } else {
        vec![
            c(Undo),
            c(Redo),
            Item::separator(),
            c(Cut),
            c(Copy),
            c(Paste),
            c(Duplicate),
            item("Delete", Action::Delete).enabled(!m.editor.session.selection.is_empty()),
            c(SelectAll),
        ]
    }
}
fn view(m: &CanvasModel) -> Vec<Item> {
    vec![
        item("Zoom out", Action::Zoom(Zoom::Factor(1. / 1.1))),
        item("Zoom in", Action::Zoom(Zoom::Factor(1.1))),
        item("Reset canvas · Ctrl+0", Action::Zoom(Zoom::Reset)),
        item("Actual size · 100%", Action::Zoom(Zoom::Set(1.))),
        item("Fit to canvas", Action::Zoom(Zoom::Fit)),
        item("Show grid", Action::Grid).selected(m.settings.show_grid),
    ]
}
impl Ui<'_> {
    pub(super) fn command(&self, c: Command) -> Item {
        command(self.model, c, self.mac)
    }
    fn files(&self) -> Vec<Item> {
        use Command::*;
        let mut recent = vec![];
        if self.model.recent.is_empty() {
            recent.push(item("No recent projects", Action::Close).enabled(false))
        }
        for (i, path) in self
            .model
            .recent
            .iter()
            .take(self.model.settings.workspace.recent_limit)
            .enumerate()
        {
            recent.push(Item::new(path, Action::File(FileAction::OpenRecent(i))))
        }
        recent.push(Item::separator());
        recent.push(
            item("Clear recent", Action::File(FileAction::ClearRecent))
                .enabled(!self.model.recent.is_empty()),
        );
        let mut menu = vec![
            self.command(New),
            self.command(Open),
            self.command(Save),
            self.command(SaveAs),
            item("Recent Projects", Action::Popup(recent)),
            Item::separator(),
        ];
        for (k, f) in [
            ("Open .lrs…", FileAction::OpenNative),
            ("Convert to .lrs…", FileAction::ConvertNative),
            ("Export .circ…", FileAction::ExportCirc),
            ("Export Image…", FileAction::ExportImage),
            ("Print…", FileAction::Print),
        ] {
            menu.push(item(k, Action::File(f)))
        }
        menu.extend([
            Item::separator(),
            item("Settings", Action::Dialog(Dialog::Settings)),
            self.command(Exit),
        ]);
        menu
    }
    pub(super) fn project_menu(&self, id: Id, context: bool) -> Vec<Item> {
        let e = &self.model.editor;
        let p = &e.session.project;
        let art = e.session.context.appearance_mode;
        let mut menu = vec![item(
            "Analyze Circuit…",
            Action::Dialog(Dialog::Analysis(id)),
        )];
        if context {
            menu.extend([
                item("Open circuit", Action::Open(id, false)),
                item("Edit appearance", Action::Open(id, true)),
                item(
                    "Place instance",
                    Action::Tool(Tool::Place(Kind::Subcircuit(id))),
                )
                .enabled(p.can_instantiate(e.session.context.active, id)),
            ])
        } else {
            menu.extend([
                Item::separator(),
                item(
                    "Combinational Circuit Generator",
                    Action::Dialog(Dialog::Generator),
                ),
                item("Load Wasm Plugin…", Action::File(FileAction::LoadPlugin)),
                item(
                    "Load .circ Library…",
                    Action::File(FileAction::ImportLibrary),
                ),
            ])
        }
        menu.extend([
            Item::separator(),
            self.command(Command::AddCircuit),
            item(
                "Rename Circuit…",
                Action::Project(id, CircuitCommand::Rename),
            ),
            item("Set as Main Circuit", Action::Main(id)).enabled(id != p.main),
        ]);
        for (k, c) in [
            ("Move Circuit Up", CircuitCommand::Up),
            ("Move Circuit Down", CircuitCommand::Down),
            ("Remove Circuit…", CircuitCommand::Remove),
        ] {
            menu.push(item(k, Action::Project(id, c)).enabled(c.enabled(p, id)))
        }
        if !context {
            let mut toggle = self.command(Command::ToggleAppearance).selected(art);
            toggle.action = Action::Mode(true);
            menu.extend([
                Item::separator(),
                self.command(Command::ReturnParent),
                Item::separator(),
                item("Edit Circuit Layout", Action::Mode(false)).selected(!art),
                toggle,
                item("Revert to Default Appearance", Action::Revert)
                    .enabled(e.session.circuit.appearance.is_some()),
                item("Project Options…", Action::Dialog(Dialog::ProjectOptions)),
            ]);
        }
        menu
    }
    pub(super) fn rates(&self) -> Vec<Item> {
        let mut menu = frequency::PRESETS
            .into_iter()
            .map(|n| {
                Item::new(
                    format!("{} Hz", frequency::format_target(n)),
                    Action::Rate(TickHz::new(n).unwrap()),
                )
                .selected(n == self.model.settings.tick_hz.get())
            })
            .collect::<Vec<_>>();
        menu.extend([Item::separator(), item("Custom…", Action::CustomRate)]);
        menu
    }
    pub(super) fn simulation_menu(&self) -> Vec<Item> {
        use Command::*;
        let v = &self.model.editor.simulation.view;
        vec![
            self.command(Toggle)
                .caption(if v.enabled { "Pause" } else { "Run" }),
            self.command(Step),
            self.command(Reset),
            Item::separator(),
            self.command(Tick),
            self.command(AutomaticTicks).selected(v.automatic_ticks),
            item("Tick frequency", Action::Popup(self.rates())),
        ]
    }
    pub(super) fn menu_bar(&self) -> Div {
        let s = self.skin;
        let window = vec![
            item("Minimize", Action::Minimize),
            item("Maximize / Restore", Action::Maximize),
            item("Close", Action::File(FileAction::Close)),
            Item::separator(),
            Item::new(self.ws.document.label(), Action::Close)
                .enabled(false)
                .selected(true),
        ];
        let menus = [
            ("File", self.files()),
            ("Edit", edit(self.model, self.mac)),
            ("Project", self.project_menu(self.ws.context.active, false)),
            ("Simulate", self.simulation_menu()),
            ("View", view(self.model)),
            ("Window", window),
            ("Help", vec![item("About logisim-rs", Action::About)]),
        ];
        row()
            .flex_shrink_0()
            .h(s.px(s.m.menu))
            .px(s.px(6.))
            .border_b_1()
            .border_color(color(s.p.border))
            .children(menus.into_iter().map(|(k, list)| {
                self.button(tr(k), Button::Ghost, true, Action::Popup(list))
                    .h(s.px(s.m.menu - 2.))
                    .px(s.px(if self.width < 440. { 2. } else { 7. }))
            }))
    }
    pub(super) fn popup_menu(&self, p: &Popup) -> Div {
        let s = self.skin;
        let width: f32 = if p.items.iter().any(|i| i.label.len() > 40) {
            410.
        } else {
            294.
        };
        let width = width.min(self.width);
        let height = p
            .items
            .iter()
            .map(|i| if i.label.is_empty() { 7. } else { s.m.control })
            .sum::<f32>()
            + 12.;
        let x = f32::from(p.at.x)
            .min((self.width - width) * s.scale)
            .max(0.);
        let y = f32::from(p.at.y)
            .min((self.height - height) * s.scale)
            .max(0.);
        let mut list = column()
            .absolute()
            .left(px(x))
            .top(px(y))
            .w(s.px(width))
            .max_h(s.px(self.height))
            .p(s.px(4.))
            .shadow_lg()
            .rounded(s.px(7.))
            .bg(color(s.p.surface))
            .border_1()
            .border_color(color(s.p.border_strong))
            .id(("menu", p.parents.len()))
            .track_scroll(&p.scroll)
            .overflow_y_scroll();
        for (n, it) in p.items.iter().enumerate() {
            if it.label.is_empty() {
                list = list.child(
                    div()
                        .flex_shrink_0()
                        .h(px(1.))
                        .my(s.px(3.))
                        .bg(color(s.p.border)),
                );
                continue;
            }
            let key = if matches!(it.action, Action::Popup(_)) {
                "▸".into()
            } else {
                it.hint.clone()
            };
            let style = if p.cursor == Some(n) {
                Button::Selected
            } else {
                Button::Ghost
            };
            list = list.child(
                self.button("", style, it.enabled, it.action.clone())
                    .w_full()
                    .justify_start()
                    .child(label(if it.checked { "✓" } else { "" }).w(s.px(12.)))
                    .child(label(it.label.clone()).flex_1())
                    .child(label(key).text_size(s.px(11.)).text_color(color(s.p.muted))),
            );
        }
        let owner = self.owner.clone();
        div()
            .absolute()
            .inset_0()
            .occlude()
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .on_any_mouse_down(move |e, w, cx| {
                        let _ = owner.update(cx, |v, cx| v.act(Action::Close, e.position, w, cx));
                        cx.stop_propagation()
                    }),
            )
            .child(list.occlude())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn popup_keyboard_skips_disabled_commands_and_escape_returns_to_parent() {
        let model = CanvasModel::default();
        let mut popup = Popup::new(
            vec![
                command(&model, Command::Undo, false),
                Item::separator(),
                item(
                    "Recent Projects",
                    Action::Popup(vec![Item::new(
                        "one",
                        Action::File(FileAction::OpenRecent(0)),
                    )]),
                ),
            ],
            Default::default(),
        );
        assert!(popup.key("down").is_none());
        assert_eq!(popup.cursor, Some(2));
        let Some(Action::Popup(items)) = popup.key("right") else {
            panic!("submenu")
        };
        popup.push(items);
        popup.key("up");
        assert!(matches!(
            popup.key("enter"),
            Some(Action::File(FileAction::OpenRecent(0)))
        ));
        assert!(matches!(popup.key("escape"), Some(Action::Back)));
        assert!(popup.back());
        assert!(!popup.back());
    }
}
