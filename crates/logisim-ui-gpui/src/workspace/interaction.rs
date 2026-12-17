use super::*;
pub(super) enum Modal {
    Color(usize, Vec<u8>),
    Name(NameDialog),
    Remove(Id),
    Rate(String),
    About,
    Error(String),
}
use dialogs::frequency::rate;
fn parse_color(text: &str, len: usize) -> Option<Vec<u8>> {
    let raw = text.trim().trim_start_matches('#');
    if raw.len() != len * 2 || !raw.is_ascii() {
        return None;
    }
    raw.as_bytes()
        .as_chunks::<2>()
        .0
        .iter()
        .map(|p| u8::from_str_radix(std::str::from_utf8(p).ok()?, 16).ok())
        .collect()
}
impl GpuiWorkspace {
    pub(super) fn capturing(&self) -> bool {
        self.drag.is_some() || self.edit.as_ref().is_some_and(|(_, d)| d.selecting)
    }
    pub(crate) fn start_text(
        &mut self,
        field: Field,
        value: String,
        limit: usize,
        multi: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.panels.stop_capture();
        self.edit = Some((field, Draft::new(value, limit, multi)));
        w.focus(&self.focus, cx);
        cx.notify()
    }
    pub(crate) fn text_changed(&mut self, cx: &mut Context<Self>) {
        if let Some((Field::Panel(field), draft)) = &self.edit {
            self.model
                .update(cx, |m, _| self.panels.typing(m, *field, &draft.text))
        }
        if let Some((Field::Search(tab), draft)) = &self.edit {
            self.navigation.set_query(*tab, draft.text.clone())
        }
        cx.notify()
    }
    pub(crate) fn finish_text(&mut self, result: Edit, w: &mut Window, cx: &mut Context<Self>) {
        let Some((field, d)) = self.edit.take() else {
            return;
        };
        if let Field::Panel(field) = field {
            self.finish_panel_field(
                field,
                if result == Edit::Cancel {
                    d.original
                } else {
                    d.text
                },
                cx,
            )
        } else if let Field::Search(tab) = field {
            self.navigation.set_query(
                tab,
                if result == Edit::Cancel {
                    d.original
                } else {
                    d.text
                },
            )
        } else if result == Edit::Commit && d.text != d.original {
            match field {
                Field::Name => {
                    if let Some(Modal::Name(name)) = &mut self.modal {
                        name.name = d.text
                    }
                }
                Field::Rate => {
                    if let Some(Modal::Rate(text)) = &mut self.modal {
                        *text = d.text
                    }
                }
                Field::Zoom => {
                    if let Ok(z) = d.text.trim_end_matches('%').parse::<f32>()
                        && z.is_finite()
                    {
                        self.zoom(Zoom::Set(z / 100.), cx)
                    }
                }
                _ => self.model.update(cx, |m, cx| {
                    match field {
                        Field::Property(i) => Form::apply(m, i, Value::Text(d.text), false),
                        Field::Number(i, n) => {
                            if let Some(v) = n.parse(&d.text) {
                                Form::apply(m, i, Value::Number(v), false)
                            }
                        }
                        Field::Color(i, len) => {
                            if let Some(c) = parse_color(&d.text, len) {
                                Form::apply(m, i, Value::Color(c), false)
                            }
                        }
                        Field::Argument(id, key) => {
                            m.editor
                                .simulation
                                .plugin_arguments
                                .insert((id, key), d.text);
                        }
                        Field::Input(id, bits) => {
                            if let Some(value) =
                                logisim_editor::simulation::parse_input(&d.text, bits)
                            {
                                m.editor
                                    .simulation
                                    .actions
                                    .push(SimulationAction::SetInput { id, value })
                            } else {
                                m.editor.project_error =
                                    Some(tf!("Enter a hexadecimal value within {} bits.", bits))
                            }
                        }
                        _ => {}
                    }
                    m.editor.sync_after_frame();
                    cx.notify()
                }),
            }
        }
        if !self.busy() {
            self.focus_canvas(w, cx)
        }
        cx.notify()
    }
    pub(super) fn key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let key = e.keystroke.key.as_str();
        if self.host_blocked() {
            cx.stop_propagation();
            return;
        }
        if self.modal.is_none() && self.panels.open() && self.panel_key(e, w, cx) {
            cx.stop_propagation();
            w.prevent_default();
            return;
        }
        if let Some((_, d)) = &mut self.edit {
            match d.handle(e, cx) {
                Edit::Pass => return,
                Edit::Changed => self.text_changed(cx),
                result @ (Edit::Commit | Edit::Cancel) => {
                    self.finish_text(result, w, cx);
                    if self.modal.is_some() {
                        match key {
                            "enter" => self.accept(w, cx),
                            "escape" => self.close(w, cx),
                            _ => {}
                        }
                    }
                }
                Edit::Handled => cx.notify(),
            }
        } else if let Some(menu) = &mut self.popup {
            let action = menu.key(key);
            if let Some(action) = action {
                let pos = menu.at;
                self.act(action, pos, w, cx)
            } else {
                cx.notify()
            }
        } else if self.modal.is_some() {
            match key {
                "escape" => self.close(w, cx),
                "enter" => self.accept(w, cx),
                "tab" => self.focus_modal(w, cx),
                _ => {}
            }
        } else {
            let m = self.model.read(cx);
            let mods = crate::input::modifiers(e.keystroke.modifiers, cx.platform_info().is_mac());
            if !m.editor.simulation.typing()
                && !e.prefer_character_input
                && mods.command
                && !mods.alt
                && !mods.shift
                && key.eq_ignore_ascii_case("f")
            {
                let tab = self.layout.tab;
                self.start_text(
                    Field::Search(tab),
                    self.navigation.query(tab).into(),
                    256,
                    false,
                    w,
                    cx,
                )
            } else {
                return;
            }
        }
        cx.stop_propagation();
        w.prevent_default()
    }
    pub(super) fn motion(&mut self, e: &MouseMoveEvent, w: &mut Window, cx: &mut Context<Self>) {
        if let Some((_, d)) = &mut self.edit
            && d.selecting
            && e.pressed_button == Some(MouseButton::Left)
        {
            d.select(e.position, true);
            cx.notify()
        }
        let Some(drag) = self.drag else { return };
        if e.pressed_button != Some(MouseButton::Left) {
            self.end_drag(cx);
            return;
        }
        let s = Skin::new(&self.settings(cx));
        match drag {
            Drag::Slider(..) => self.slide(e.position.x, cx),
            Drag::Panel {
                horizontal,
                at,
                initial,
            } => {
                let delta = e.position - at;
                let size = w.viewport_size();
                let area = toolbar::available(
                    s,
                    f32::from(size.width) / s.scale,
                    f32::from(size.height) / s.scale,
                    self.context.appearance_mode,
                );
                self.layout = sidebar::resize(initial, horizontal, delta, area, s);
                cx.notify()
            }
            Drag::Button => {}
        }
    }
    pub(crate) fn slide(&mut self, x: Pixels, cx: &mut Context<Self>) {
        let Some(Drag::Slider(target, n, b)) = self.drag else {
            return;
        };
        if b.size.width <= px(0.) {
            return;
        }
        let value = n.at(f64::from((x - b.origin.x) / b.size.width));
        match target {
            Slider::Property(i) => self.model.update(cx, |m, cx| {
                Form::apply(m, i, Value::Number(value), true);
                cx.notify()
            }),
            Slider::Channel(i) => {
                if let Some(Modal::Color(_, bytes)) = &mut self.modal {
                    bytes[i] = value as u8;
                    cx.notify()
                }
            }
        }
    }
    pub(super) fn end_drag(&mut self, cx: &mut Context<Self>) {
        if let Some((_, d)) = &mut self.edit {
            d.selecting = false
        }
        if let Some(drag) = self.drag.take() {
            self.model.update(cx, |m, cx| {
                match drag {
                    Drag::Slider(Slider::Property(_), ..) => {
                        m.editor.commit_properties();
                        m.editor.sync_after_frame()
                    }
                    Drag::Button => m.editor.simulation.release_momentary(),
                    _ => {}
                }
                cx.notify()
            })
        }
    }
    fn focus_modal(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        match &self.modal {
            Some(Modal::Name(n)) => self.start_text(Field::Name, n.name.clone(), 256, false, w, cx),
            Some(Modal::Rate(n)) => self.start_text(Field::Rate, n.clone(), 16, false, w, cx),
            _ => w.focus(&self.focus, cx),
        }
    }
    pub(super) fn show_modal(&mut self, modal: Modal, w: &mut Window, cx: &mut Context<Self>) {
        self.popup = None;
        self.modal = Some(modal);
        self.update_block(cx);
        self.focus_modal(w, cx);
        cx.notify()
    }
    fn close(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.edit = None;
        self.popup = None;
        self.modal = None;
        self.update_block(cx);
        if self.panels.open() {
            w.focus(&self.focus, cx)
        } else {
            self.focus_canvas(w, cx);
        }
        cx.notify()
    }
    fn accept(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(mut modal) = self.modal.take() else {
            return;
        };
        let ok = self.model.update(cx, |m, _| match &mut modal {
            Modal::Color(slot, bytes) => {
                Form::apply(m, *slot, Value::Color(bytes.clone()), false);
                true
            }
            Modal::Rate(n) => {
                if let Some(rate) = rate(n) {
                    m.editor
                        .simulation
                        .set_tick_rate(&mut m.settings.tick_hz, rate);
                    true
                } else {
                    false
                }
            }
            Modal::Name(n) => n.apply(&mut m.editor),
            Modal::Remove(id) => {
                if *id == m.editor.session.context.active
                    && m.editor.session.project.can_remove(*id)
                    && let Err(err) = m.editor.edit_project(CircuitCommand::Remove, String::new())
                {
                    m.editor.project_error = Some(err)
                }
                true
            }
            _ => true,
        });
        if ok {
            self.close(w, cx)
        } else {
            self.show_modal(modal, w, cx)
        }
    }
    pub(crate) fn act(
        &mut self,
        a: Action,
        at: Point<Pixels>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.host_blocked() {
            return;
        }
        if let Action::Popup(items) = a {
            let language = self.settings(cx).language;
            if let Some(p) = &mut self.popup {
                i18n::with_language(language, || p.push(items))
            } else {
                self.popup = Some(Popup::new(items, at))
            }
            w.focus(&self.focus, cx);
            cx.notify();
            return;
        }
        if matches!(a, Action::Back) && self.popup.as_mut().is_some_and(Popup::back) {
            cx.notify();
            return;
        }
        self.popup = None;
        match a {
            Action::Panel(event) => {
                let lang = self.settings(cx).language;
                return i18n::with_language(lang, || self.panel_event(event, w, cx));
            }
            Action::Dialog(dialog) => return self.open_dialog(dialog, w, cx),
            Action::Close | Action::Back => return self.close(w, cx),
            Action::Accept => return self.accept(w, cx),
            Action::About => return self.show_modal(Modal::About, w, cx),
            Action::PickColor(slot, bytes) => {
                return self.show_modal(Modal::Color(slot, bytes), w, cx);
            }
            Action::Rate(rate) if matches!(self.modal, Some(Modal::Rate(_))) => {
                self.edit = None;
                self.modal = Some(Modal::Rate(rate.get().to_string()));
                return self.accept(w, cx);
            }
            Action::CustomRate => {
                return self.show_modal(
                    Modal::Rate(self.settings(cx).tick_hz.get().to_string()),
                    w,
                    cx,
                );
            }
            Action::Minimize => w.minimize_window(),
            Action::Maximize => w.zoom_window(),
            Action::Zoom(z) => self.zoom(z, cx),
            Action::Tab(t) => self.layout.tab = t,
            Action::Clear => self.navigation.set_query(self.layout.tab, String::new()),
            Action::Group(k) => self.navigation.toggle(k),
            _ => {
                let mut modal = None;
                let lang = self.settings(cx).language;
                i18n::with_language(lang, || {
                    self.model.update(cx, |m, cx| {
                        let ctx = &m.editor.session.context;
                        match a {
                            Action::Project(id, cmd) => {
                                m.commands().finish_edit();
                                if id != m.editor.session.context.active {
                                    m.editor.switch_circuit(id)
                                }
                                if cmd.enabled(&m.editor.session.project, id) {
                                    match cmd {
                                        CircuitCommand::Rename | CircuitCommand::Add => {
                                            modal = Some(Modal::Name(NameDialog::new(
                                                matches!(cmd, CircuitCommand::Rename),
                                                &m.editor.session.project.circuit(id).unwrap().name,
                                            )))
                                        }
                                        CircuitCommand::Remove => modal = Some(Modal::Remove(id)),
                                        _ => {
                                            if let Err(err) =
                                                m.editor.edit_project(cmd, String::new())
                                            {
                                                m.editor.project_error = Some(err)
                                            }
                                        }
                                    }
                                }
                            }
                            Action::Command(c) => {
                                if Commands::command_enabled(&m.editor, &m.appearance, c) {
                                    m.commands().run_command(c)
                                }
                            }
                            Action::File(f) => m.file_actions.push(f),
                            Action::Sim(s) => m.editor.simulation.actions.push(s),
                            Action::Grid => m.settings.show_grid = !m.settings.show_grid,
                            Action::Mode(art) => {
                                if ctx.appearance_mode != art {
                                    m.commands().run_command(Command::ToggleAppearance)
                                }
                            }
                            Action::Rate(rate) => m
                                .editor
                                .simulation
                                .set_tick_rate(&mut m.settings.tick_hz, rate),
                            Action::Main(id) => m.editor.set_main_circuit(id),
                            Action::Open(id, art) => {
                                m.commands().finish_edit();
                                m.editor.switch_circuit(id);
                                m.editor.session.context.appearance_mode = art
                            }
                            Action::Instance(id) => m.editor.enter_instance(id),
                            Action::Delete => {
                                if ctx.appearance_mode {
                                    m.appearance
                                        .command(&mut m.editor, appearance::Command::Delete)
                                } else {
                                    m.editor.delete()
                                }
                            }
                            Action::Issue(ids) => {
                                m.editor.set_tool(Tool::Select);
                                m.editor.session.selection = ids
                            }
                            Action::Tool(t) => {
                                m.editor.session.context.appearance_mode = false;
                                m.editor.set_tool(t)
                            }
                            Action::Plugin(l, i) => {
                                if let Some(lib) = m.libraries.get(l)
                                    && let Some(p) = lib.manifest.components().into_iter().nth(i)
                                {
                                    m.editor.session.context.appearance_mode = false;
                                    m.editor.set_plugin_tool(p)
                                }
                            }
                            Action::Invoke(id, action) => {
                                let sim = &mut m.editor.simulation;
                                if !sim.view.plugin_errors.contains_key(&id) {
                                    let argument = sim
                                        .plugin_arguments
                                        .get(&(id, action.clone()))
                                        .cloned()
                                        .unwrap_or_default();
                                    sim.actions.push(SimulationAction::PluginAction {
                                        id,
                                        action,
                                        argument,
                                    })
                                }
                            }
                            Action::Artwork(cmd) => m.appearance.command(&mut m.editor, cmd),
                            Action::Draw(t) => m.appearance.set_tool(&mut m.editor, t),
                            Action::Snap => m.appearance.snap = !m.appearance.snap,
                            Action::Vertex(id, i) => m.appearance.vertex = Some((id, i)),
                            Action::Target(t) => m.appearance.select_target(&mut m.editor, t),
                            Action::Revert => m.appearance.revert(&mut m.editor),
                            Action::Generate => m.appearance.generate_package(&mut m.editor),
                            Action::Property(i, v) => Form::apply(m, i, v, false),
                            _ => unreachable!("window action"),
                        }
                        m.editor.sync_after_frame();
                        m.refresh_focus();
                        if let Some(marker) = m
                            .editor
                            .take_clipboard()
                            .or_else(|| m.appearance.take_clipboard())
                        {
                            cx.write_to_clipboard(ClipboardItem::new_string(marker.into()))
                        }
                        cx.notify()
                    })
                });
                if let Some(modal) = modal {
                    return self.show_modal(modal, w, cx);
                }
            }
        }
        self.focus_canvas(w, cx);
        cx.notify()
    }
}
impl Ui<'_> {
    pub(super) fn modal(&self, m: &Modal) -> Div {
        let s = self.skin;
        let mut body = column().gap(s.gap());
        let mut confirm = true;
        let title = match m {
            Modal::Color(_, bytes) => {
                let [r, g, b, a] = [bytes[0], bytes[1], bytes[2], *bytes.get(3).unwrap_or(&255)];
                body = body.child(
                    div()
                        .h(s.px(42.))
                        .rounded_sm()
                        .bg(gpui::rgba(u32::from_be_bytes([r, g, b, a]))),
                );
                for (i, byte) in bytes.iter().enumerate() {
                    let n = Number {
                        value: i64::from(*byte),
                        min: 0,
                        max: 255,
                        hex: false,
                        step: 1,
                    };
                    body = body.child(
                        row()
                            .gap(s.gap())
                            .h(s.height())
                            .child(label(["R", "G", "B", "A"][i]).w(s.px(16.)))
                            .child(div().flex_1().child(self.slider(Slider::Channel(i), n)))
                            .child(label(byte.to_string()).w(s.px(30.))),
                    );
                }
                tr("Color")
            }
            Modal::Name(d) => {
                body = body
                    .child(tr("Circuit name"))
                    .child(row().child(self.text_field(
                        Field::Name,
                        d.name.clone(),
                        256,
                        false,
                        "",
                    )));
                if !d.error.is_empty() {
                    body = body.child(
                        div()
                            .text_color(color(s.p.danger))
                            .child(tr(&d.error).to_owned()),
                    )
                }
                tr(if d.rename {
                    "Rename circuit"
                } else {
                    "Add circuit"
                })
            }
            Modal::Rate(n) => {
                body = self.frequency_body(n);
                tr("Custom tick frequency")
            }
            Modal::Remove(id) => {
                if let Some(c) = self.model.editor.session.project.circuit(*id) {
                    body = body.child(tf!("Remove '{}' ?", c.name))
                }
                tr("Remove circuit")
            }
            Modal::About => {
                confirm = false;
                for message in [
                    "A cleanroom digital circuit workspace.",
                    "Component editing, wiring and canvas navigation are available.",
                    "Combinational and sequential simulation is available. Open and save the supported .circ components.",
                ] {
                    body = body.child(tr(message));
                }
                tr("About logisim-rs")
            }
            Modal::Error(e) => {
                confirm = false;
                body = body.child(tr(e).to_owned());
                tr("Error")
            }
        };
        let mut footer = row().justify_end().gap(s.gap()).child(self.button(
            tr(if confirm { "Cancel" } else { "Close" }),
            Button::Secondary,
            true,
            Action::Close,
        ));
        if confirm {
            let valid = !matches!(m,Modal::Rate(n) if self.frequency_value(n).is_none());
            footer = footer.child(self.button(tr("Apply"), Button::Primary, valid, Action::Accept))
        }
        s.modal_backdrop(title.into(), body, footer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn color_and_frequency_validation_respect_channel_count_and_limits() {
        assert_eq!(parse_color("#12aB3499", 4), Some(vec![18, 171, 52, 153]));
        assert_eq!(parse_color("000000", 4), None);
        assert_eq!(parse_color("zzFF00", 3), None);
        assert_eq!(parse_color("颜色", 3), None);
        assert_eq!(rate("0"), None);
        assert!(rate(&frequency::MAX_TICK_HZ.to_string()).is_some());
        assert_eq!(rate(&(frequency::MAX_TICK_HZ + 1).to_string()), None);
    }
}
