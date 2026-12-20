use super::*;
#[derive(PartialEq, Debug)]
enum Layer {
    Host,
    Popup,
    Modal,
    Panel,
}
fn top_layer(blocked: bool, popup: bool, modal: bool, panel: bool) -> Option<Layer> {
    [
        (blocked, Layer::Host),
        (popup, Layer::Popup),
        (modal, Layer::Modal),
        (panel, Layer::Panel),
    ]
    .into_iter()
    .find_map(|(on, layer)| on.then_some(layer))
}
pub(super) enum Modal {
    Color(usize, Vec<u8>, Vec<u8>),
    Package(bool),
    Name(NameDialog),
    Remove(Id),
    Rate(String),
    About,
    Error(String),
}
use dialogs::frequency::rate;
fn parse_color(text: &str, len: usize) -> Option<Vec<u8>> {
    let raw = text.trim().strip_prefix('#').unwrap_or(text.trim());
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
impl Field {
    pub(super) fn grid(&self) -> bool {
        matches!(
            self,
            Self::Property(_)
                | Self::Number(..)
                | Self::Color(..)
                | Self::Argument(..)
                | Self::Input(..)
        )
    }
    fn same_slot(&self, other: &Self) -> bool {
        matches!((self,other),(Self::Number(i,_),Self::Number(j,_)) if i==j) || self == other
    }
    pub(crate) fn spin(&self, s: Settings) -> Option<Number> {
        match self {
            Field::Channel(_) => Some(Number {
                min: 0,
                max: 255,
                step: 1,
                hex: false,
                value: 0,
            }),
            Field::Number(_, n) => Some(*n),
            Field::Panel(dialogs::Input::Number(i)) => dialogs::settings::spin(*i, s),
            _ => None,
        }
    }
    pub(crate) fn unit(&self) -> Option<&'static str> {
        match self {
            Field::Panel(dialogs::Input::Number(i)) => dialogs::settings::unit(*i),
            _ => None,
        }
    }
}
impl GpuiWorkspace {
    fn next_field(&mut self, old: Field, back: bool, w: &mut Window, cx: &mut Context<Self>) {
        let fields = Form::build(self.model.read(cx))
            .rows
            .into_iter()
            .filter_map(|r| r.editor())
            .collect::<Vec<_>>();
        if let Some(idx) = fields.iter().position(|(f, ..)| f.same_slot(&old)) {
            let idx = (idx + if back { fields.len() - 1 } else { 1 }) % fields.len();
            let (field, value, n, multi) = fields[idx].clone();
            self.start_text(field, value, n, multi, w, cx)
        }
    }
    pub(super) fn capturing(&self) -> bool {
        self.panels.pan.captured()
            || self.catalogue_drag.is_some()
            || self.drag.is_some()
            || self.edit.as_ref().is_some_and(|(_, d)| d.selecting)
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
        let mut draft = Draft::new(value, limit, multi);
        match field {
            Field::Color(_, len) | Field::ColorHex(len) => draft.color_len = Some(len),
            Field::Panel(dialogs::Input::ThemeColor(_)) => draft.color_len = Some(3),
            Field::Input(_, bits) => draft.input_bits = Some(bits),
            _ => {}
        }
        if field.grid() {
            if !self.collapsed.is_empty() {
                let mut section = None;
                for item in Form::build(self.model.read(cx)).rows {
                    if let Row::Section(id, _) = item {
                        section = Some(id)
                    } else if item.editor().is_some_and(|(key, ..)| key == field) {
                        if let Some(id) = section {
                            self.collapsed.remove(&id);
                        }
                        break;
                    }
                }
            }
            self.reveal.set(true);
        }
        draft.spin = field.spin(self.settings(cx));
        self.edit = Some((field, draft));
        w.focus(&self.focus, cx);
        cx.notify()
    }
    pub(crate) fn text_changed(&mut self, cx: &mut Context<Self>) {
        if let Some((field, d)) = &self.edit {
            if let Field::Ports = field {
                self.ports.clone_from(&d.text)
            }
            if let Some(Modal::Color(_, _, bytes)) = &mut self.modal
                && !d.invalid()
            {
                match field {
                    Field::ColorHex(n) => {
                        if let Some(v) = parse_color(&d.text, *n) {
                            *bytes = v
                        }
                    }
                    Field::Channel(i) => {
                        if let Ok(v) = d.text.trim().parse() {
                            bytes[*i] = v
                        }
                    }
                    _ => {}
                }
            }
        }
        if let Some((Field::Panel(dialogs::Input::ThemeColor(slot)), draft)) = &self.edit {
            if !draft.invalid()
                && let Some(value) = parse_color(&draft.text, 3)
            {
                self.model.update(cx, |m, cx| {
                    if draft.text.eq_ignore_ascii_case(&draft.original) {
                        m.finish_color(false);
                    } else {
                        m.preview_color(*slot, [value[0], value[1], value[2]]);
                    }
                    cx.notify()
                })
            }
        } else if let Some((Field::Panel(field), draft)) = &self.edit {
            self.model
                .update(cx, |m, _| self.panels.typing(m, *field, &draft.text))
        }
        if let Some((Field::Search(tab), draft)) = &self.edit {
            self.navigation.set_query(*tab, draft.text.clone())
        }
        cx.notify()
    }
    pub(crate) fn finish_text(&mut self, result: Edit, w: &mut Window, cx: &mut Context<Self>) {
        if result == Edit::Commit && self.edit.as_ref().is_some_and(|(_, d)| d.invalid()) {
            cx.notify();
            return;
        }
        let Some((field, d)) = self.edit.take() else {
            return;
        };
        if let Field::Rename(id) = field {
            if result == Edit::Commit && d.text != d.original {
                let result = self.model.update(cx, |m, cx| {
                    let r =
                        m.editor
                            .edit_project_at(id, CircuitCommand::Rename, d.text.trim().into());
                    cx.notify();
                    r
                });
                if let Err(message) = result {
                    self.navigation.error = Some(message);
                    self.edit = Some((field, d));
                    cx.notify();
                    return;
                }
            }
            self.navigation.error = None;
        } else if field == Field::Ports {
            if result == Edit::Cancel {
                self.ports = d.original
            }
        } else if let Field::Panel(dialogs::Input::ThemeColor(_)) = field {
            self.model.update(cx, |m, cx| {
                m.finish_color(result == Edit::Commit);
                cx.notify();
            });
        } else if let Field::Panel(field) = field {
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
                            if let Some(value) = slew_editor::simulation::parse_input(&d.text, bits)
                            {
                                m.editor
                                    .simulation
                                    .actions
                                    .push(SimulationAction::SetInput { id, value })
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
        let key = crate::input::control_key(&e.keystroke.key);
        if self.loading && self.popup.is_none() {
            let mac = cx.platform_info().is_mac();
            let scope = if self.context.appearance_mode {
                slew_preferences::shortcuts::Scope::Appearance
            } else {
                slew_preferences::shortcuts::Scope::Canvas
            };
            let command = crate::input::chord(&e.keystroke, mac)
                .and_then(|c| self.settings(cx).shortcuts.command(c, scope, mac));
            if key == "escape" {
                self.cancel_load = true;
            } else if let Some(command @ (Command::Open | Command::Exit)) = command {
                self.model.update(cx, |m, _| {
                    m.file_actions.push(if command == Command::Open {
                        FileAction::Open
                    } else {
                        FileAction::Close
                    })
                });
            }
            w.prevent_default();
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if key == "escape"
            && let Some(Drag::Slider(target, n, _)) =
                self.drag.take_if(|d| matches!(d, Drag::Slider(..)))
        {
            self.preview = None;
            if matches!(target, Slider::ThemeColor(..)) {
                self.model.update(cx, |m, cx| {
                    m.finish_color(false);
                    cx.notify()
                });
            }
            if let Slider::Channel(i) = target
                && let Some(Modal::Color(_, _, bytes)) = &mut self.modal
            {
                bytes[i] = n.value as u8
            }
            cx.stop_propagation();
            w.prevent_default();
            cx.notify();
            return;
        }
        let layer = top_layer(
            self.host_blocked(),
            self.popup.is_some(),
            self.modal.is_some(),
            self.panels.open(),
        );
        if matches!(layer, Some(Layer::Host | Layer::Popup)) {
            if layer == Some(Layer::Popup) {
                self.popup_key(key, w, cx)
            }
            w.prevent_default();
            cx.stop_propagation();
            return;
        }
        if layer.is_none()
            && (key == "escape" || e.keystroke.modifiers == gpui::Modifiers::default())
            && self.catalogue_key(key, w, cx)
        {
            cx.stop_propagation();
            w.prevent_default();
            return;
        }
        if layer.is_none()
            && self.edit.is_none()
            && !self.model.read(cx).editor.simulation.typing()
            && matches!(key, "tab" | "iso_left_tab")
        {
            if e.keystroke.modifiers.shift || key == "iso_left_tab" {
                w.focus_prev(cx)
            } else {
                w.focus_next(cx)
            }
            cx.stop_propagation();
            w.prevent_default();
            return;
        }
        if layer == Some(Layer::Panel) && self.panel_key(e, w, cx) {
            cx.stop_propagation();
            w.prevent_default();
            return;
        }
        if let Some((current, d)) = &mut self.edit {
            let next = current.grid().then(|| current.clone());
            match d.handle(e, cx) {
                Edit::Pass => return,
                Edit::Changed => self.text_changed(cx),
                result @ (Edit::Commit | Edit::Cancel) => {
                    let advance = result == Edit::Commit;
                    self.finish_text(result, w, cx);
                    if advance
                        && self.edit.is_none()
                        && let Some(old) = next
                    {
                        self.next_field(
                            old,
                            e.keystroke.modifiers.shift || key == "iso_left_tab",
                            w,
                            cx,
                        );
                    }
                    if self.modal.is_some() && self.edit.is_none() {
                        match key {
                            "enter" => self.accept(w, cx),
                            "escape" => self.close(w, cx),
                            _ => {}
                        }
                    }
                }
                Edit::Handled => cx.notify(),
            }
        } else if self.modal.is_some() {
            match key {
                "escape" => self.close(w, cx),
                "enter" if matches!(self.modal, Some(Modal::Remove(_))) => self.close(w, cx),
                "enter" => self.accept(w, cx),
                "tab" => self.focus_modal(w, cx),
                _ => {}
            }
        } else {
            let m = self.model.read(cx);
            let mac = cx.platform_info().is_mac();
            let mods = crate::input::modifiers(e.keystroke.modifiers, mac);
            let scope = if self.context.appearance_mode {
                slew_preferences::shortcuts::Scope::Appearance
            } else {
                slew_preferences::shortcuts::Scope::Canvas
            };
            // Preserve a configured F10 chord and keyboard input to the circuit.
            if key == "f10"
                && mods == Default::default()
                && !e.prefer_character_input
                && !m.editor.simulation.typing()
                && crate::input::chord(&e.keystroke, mac)
                    .is_some_and(|c| m.settings.shortcuts.command(c, scope, mac).is_none())
            {
                self.focus_menu_bar(w, cx);
                cx.stop_propagation();
                w.prevent_default();
                return;
            }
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
        if self.panels.pan.captured() {
            self.move_preview_pan(e, cx);
            return;
        }
        if let Some((_, d)) = &mut self.edit
            && d.selecting
            && e.pressed_button == Some(MouseButton::Left)
        {
            d.select(e.position, true);
            cx.notify()
        }
        if let Some(d) = &mut self.catalogue_drag
            && e.pressed_button == Some(MouseButton::Left)
        {
            d.motion(e.position);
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
            Slider::Property(i) => {
                // A gesture is only a display value. Destructive transforms run once on release.
                self.preview = Some((i, value));
                cx.notify()
            }
            Slider::ThemeColor(slot, i) => self.model.update(cx, |m, cx| {
                let mut rgb = slew_editor::ResolvedTheme::from(&m.display_settings())
                    .color(slot)
                    .channels();
                rgb[i] = value as u8;
                if value == n.value {
                    m.finish_color(false)
                } else {
                    m.preview_color(slot, rgb)
                }
                cx.notify()
            }),
            Slider::Channel(i) => {
                if let Some(Modal::Color(_, _, bytes)) = &mut self.modal {
                    bytes[i] = value as u8;
                    cx.notify()
                }
            }
        }
    }
    pub(super) fn end_drag(&mut self, cx: &mut Context<Self>) {
        self.panels.pan = Default::default();
        self.catalogue_drag = None;
        if let Some((_, d)) = &mut self.edit
            && d.selecting
        {
            d.selecting = false;
            cx.notify()
        }
        if let Some(drag) = self.drag.take() {
            let preview = self.preview.take();
            self.model.update(cx, |m, cx| {
                match drag {
                    Drag::Slider(Slider::Property(slot), n, _) => {
                        if let Some((i, value)) = preview
                            && slot == i
                            && value != n.value
                        {
                            Form::apply(m, slot, Value::Number(value), false);
                        }
                        m.editor.sync_after_frame()
                    }
                    Drag::Slider(Slider::ThemeColor(..), ..) => m.finish_color(true),
                    Drag::Button => m.editor.simulation.release_momentary(),
                    _ => {}
                }
                cx.notify()
            })
        }
    }
    fn focus_modal(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        match &self.modal {
            Some(Modal::Remove(_)) => w.focus(&self.cancel, cx),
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
    pub(super) fn close(&mut self, w: &mut Window, cx: &mut Context<Self>) {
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
            Modal::Package(generate) => {
                if *generate {
                    m.state.appearance.generate_package(&mut m.state.editor)
                } else {
                    m.state.appearance.revert(&mut m.state.editor)
                }
                m.editor.sync_after_frame();
                true
            }
            Modal::Color(slot, _, bytes) => {
                Form::apply(m, *slot, Value::Color(bytes.clone()), false);
                true
            }
            Modal::Rate(n) => {
                if let Some(rate) = rate(n) {
                    m.state
                        .editor
                        .simulation
                        .set_tick_rate(&mut m.state.settings.tick_hz, rate);
                    true
                } else {
                    false
                }
            }
            Modal::Name(n) => n.apply(&mut m.editor),
            Modal::Remove(id) => {
                if m.editor.session.project.can_remove(*id)
                    && let Err(err) =
                        m.editor
                            .edit_project_at(*id, CircuitCommand::Remove, String::new())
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
        if matches!(a, Action::CancelLoad) {
            self.cancel_load = self.loading;
            cx.notify();
            return;
        }
        match a {
            Action::Popup(items) => return self.open_popup(None, at, items, w, cx),
            Action::Menu(id, items) => return self.open_popup(Some(id), at, items, w, cx),
            Action::MenuRow(depth, n) => return self.activate_row(depth, n, w, cx),
            _ => {}
        }
        self.popup = None;
        match a {
            Action::Panel(event) => {
                let lang = self.settings(cx).language;
                return i18n::with_language(lang, || self.panel_event(event, w, cx));
            }
            Action::Dialog(dialog) => return self.open_dialog(dialog, w, cx),
            Action::Close => return self.close(w, cx),
            Action::Accept => return self.accept(w, cx),
            Action::About => return self.show_modal(Modal::About, w, cx),
            Action::PickColor(slot, bytes) => {
                return self.show_modal(Modal::Color(slot, bytes.clone(), bytes), w, cx);
            }
            Action::Rate(rate) if matches!(self.modal, Some(Modal::Rate(_))) => {
                self.edit = None;
                self.modal = Some(Modal::Rate(rate.get().to_string()));
                return self.focus_modal(w, cx);
            }
            Action::CustomRate => {
                return self.show_modal(
                    Modal::Rate(self.settings(cx).tick_hz.get().to_string()),
                    w,
                    cx,
                );
            }
            Action::Section(n) => {
                if !self.collapsed.remove(&n) {
                    self.collapsed.insert(n);
                }
            }
            Action::Issues => {
                self.collapsed.remove(&4);
                self.reveal_issues.set(true);
            }
            Action::Generate | Action::Revert => {
                return self.show_modal(Modal::Package(matches!(a, Action::Generate)), w, cx);
            }
            Action::Minimize => w.minimize_window(),
            Action::Maximize => w.zoom_window(),
            Action::Zoom(z) => self.zoom(z, cx),
            Action::Project(id, CircuitCommand::Rename) => return self.rename(id, w, cx),
            Action::Tab(t) => {
                self.layout.tab = t;
                self.navigation.focused = None;
            }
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
                                if m.editor.session.project.circuit(id).is_some()
                                    && cmd.enabled(&m.editor.session.project, id)
                                {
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
                                                m.editor.edit_project_at(id, cmd, String::new())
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
                                .state
                                .editor
                                .simulation
                                .set_tick_rate(&mut m.state.settings.tick_hz, rate),
                            Action::Main(id) => m.editor.set_main_circuit(id),
                            Action::Open(id, art) => {
                                m.commands().finish_edit();
                                m.editor.switch_circuit(id);
                                m.editor.session.context.appearance_mode = art
                            }
                            Action::Ancestor(depth) => {
                                for _ in depth..ctx.path.len() {
                                    m.editor.leave_instance()
                                }
                            }
                            Action::Instance(id) => m.editor.enter_instance(id),
                            Action::Delete => {
                                if ctx.appearance_mode {
                                    m.state
                                        .appearance
                                        .command(&mut m.state.editor, appearance::Command::Delete)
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
                            Action::Artwork(cmd) => {
                                m.state.appearance.command(&mut m.state.editor, cmd)
                            }
                            Action::Draw(t) => m.state.appearance.set_tool(&mut m.state.editor, t),
                            Action::Snap => m.appearance.snap = !m.appearance.snap,
                            Action::Vertex(id, i) => m.appearance.vertex = Some((id, i)),
                            Action::Target(t) => {
                                m.state.appearance.select_target(&mut m.state.editor, t)
                            }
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
        if !self.busy() {
            self.focus_canvas(w, cx);
        }
        cx.notify()
    }
}
impl Ui<'_> {
    pub(super) fn modal(&self, m: &Modal) -> Div {
        let s = self.skin;
        let mut body = column().gap(s.gap());
        let mut confirm = true;
        let title = match m {
            Modal::Package(generate) => {
                let a = appearance::AppearanceEditor::current(&self.model.editor);
                body = body.child(tf!(
                    "Replace artwork ({} shapes, {} ports)? Wire coordinates will be preserved.",
                    a.shapes.len(),
                    a.ports.len()
                ));
                tr(if *generate {
                    "Generate package"
                } else {
                    "Revert to default appearance"
                })
            }
            Modal::Color(slot, old, bytes) => {
                let swatch = |name: &str, bytes: &[u8]| {
                    let rgba = u32::from_be_bytes([
                        bytes[0],
                        bytes[1],
                        bytes[2],
                        *bytes.get(3).unwrap_or(&255),
                    ]);
                    column()
                        .flex_1()
                        .overflow_hidden()
                        .child(label(name))
                        .child(
                            column()
                                .relative()
                                .children((0..4).map(|y| {
                                    row().children((0..16).map(move |x| {
                                        div().flex_1().h(s.px(8.)).bg(color(if (x + y) % 2 == 0 {
                                            s.p.inset
                                        } else {
                                            s.p.outline
                                        }))
                                    }))
                                }))
                                .child(div().absolute().inset_0().bg(gpui::rgba(rgba))),
                        )
                };
                let hex = bytes.iter().map(|v| format!("{v:02X}")).collect();
                body = body
                    .child(
                        row()
                            .gap(s.gap())
                            .child(swatch(tr("Original"), old))
                            .child(swatch(tr("Preview"), bytes)),
                    )
                    .child(row().gap(s.gap()).child("#").child(self.text_field(
                        Field::ColorHex(bytes.len()),
                        hex,
                        bytes.len() * 2,
                        false,
                        "",
                    )));
                for (i, &byte) in bytes.iter().enumerate() {
                    let n = Number {
                        value: byte.into(),
                        min: 0,
                        max: 255,
                        step: 1,
                        hex: false,
                    };
                    body = body.child(
                        row()
                            .gap(s.gap())
                            .child(label(["R", "G", "B", "A"][i]).w(s.px(14.)))
                            .child(div().flex_1().child(self.slider(Slider::Channel(i), n)))
                            .child(row().w(s.px(72.)).child(self.text_field(
                                Field::Channel(i),
                                byte.to_string(),
                                3,
                                false,
                                "",
                            ))),
                    );
                }
                let frame = self.popover_frame(*slot, if bytes.len() == 4 { 354. } else { 318. });
                let valid = !self.ws.edit.as_ref().is_some_and(|(_, d)| d.invalid());
                let owner = self.owner.clone();
                return div().absolute().inset_0().occlude().child(
                    column()
                        .id("color-popover")
                        .debug_selector(|| "color-popover".into())
                        .absolute()
                        .occlude()
                        .left(frame.left())
                        .top(frame.top())
                        .w(frame.size.width)
                        .max_h(frame.size.height)
                        .p(s.px(12.))
                        .rounded(s.medium())
                        .border_1()
                        .border_color(color(s.p.outline))
                        .shadow_lg()
                        .bg(color(s.p.elevated))
                        .overflow_y_scroll()
                        .gap(s.gap())
                        .on_mouse_down_out(move |_, w, cx| {
                            let _ = owner.update(cx, |v, cx| v.close(w, cx));
                        })
                        .child(body.flex_shrink_0())
                        .child(
                            row()
                                .justify_end()
                                .gap(s.gap())
                                .child(self.button(
                                    tr("Cancel"),
                                    Button::Secondary,
                                    true,
                                    Action::Close,
                                ))
                                .child(self.button(
                                    tr("Apply"),
                                    Button::Primary,
                                    valid,
                                    Action::Accept,
                                )),
                        ),
                );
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
                tr("About Slew")
            }
            Modal::Error(e) => {
                confirm = false;
                body = body.child(tr(e).to_owned());
                tr("Error")
            }
        };
        let mut footer = row().justify_end().gap(s.gap()).child(
            self.button(
                tr(if confirm { "Cancel" } else { "Close" }),
                Button::Secondary,
                true,
                Action::Close,
            )
            .when(matches!(m, Modal::Remove(_)), |r| {
                r.track_focus(&self.ws.cancel).shadow(s.ring())
            }),
        );
        if matches!(m, Modal::Remove(_)) {
            footer = footer.child(self.button(
                tr("Remove circuit"),
                Button::Danger,
                true,
                Action::Accept,
            ))
        } else if confirm {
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
    fn host_then_popup_then_modal_then_panel_own_key_dispatch() {
        assert_eq!(top_layer(true, true, true, true), Some(Layer::Host));
        assert_eq!(top_layer(false, true, true, true), Some(Layer::Popup));
        assert_eq!(top_layer(false, true, false, true), Some(Layer::Popup));
        assert_eq!(top_layer(false, false, true, true), Some(Layer::Modal));
        assert_eq!(top_layer(false, false, false, true), Some(Layer::Panel));
    }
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
