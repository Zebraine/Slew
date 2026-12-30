//! Native edit models live only as long as their fields are mounted. Rune calls
//! the edit lens for focus synchronization as well as keyboard and pointer edits.
use crate::ui::Theme;
use crate::{State, state::Edit};
use rune::{El, Key, KeyEvent, TextEdit, Tx, tok::type_};
use slew_app::{
    Trigger,
    dialogs::{Event, HostDialog, Input, generation, settings},
    inspector::{Form, Value},
    workspace::{
        Action,
        interaction::{Modal, parse_color},
    },
};
use slew_editor::i18n::tr;
use std::{
    cell::RefCell,
    hash::{DefaultHasher, Hash, Hasher},
};

struct Field {
    edit: Edit,
    model: TextEdit,
    visible: bool,
}

#[derive(Default)]
pub struct Fields {
    mounted: RefCell<Vec<Field>>,
    target: RefCell<String>,
    original: String,
    invalid: Option<Edit>,
}

impl Fields {
    /// A memo hit skips input(), but the fields inside it are still mounted.
    /// Hash the native edit state (selection, composition and focus included)
    /// before borrowing anything for a possible rebuild.
    pub fn memo(
        &self,
        pane: &'static str,
        active: Option<Edit>,
        version: impl Hash,
        build: impl FnOnce() -> El,
    ) -> El {
        let belongs = |field: &Field| match field.edit {
            Edit::Catalogue => pane == "project",
            Edit::Text(..)
            | Edit::Color(..)
            | Edit::Number(..)
            | Edit::Argument(..)
            | Edit::Input(..)
            | Edit::Ports => pane == "inspector",
            _ => false,
        };
        let mut h = DefaultHasher::new();
        for field in self.mounted.borrow().iter().filter(|f| belongs(f)) {
            field.model.hash(&mut h);
            (active == Some(field.edit), self.invalid == Some(field.edit)).hash(&mut h);
        }
        let mut rebuilt = false;
        let el = rune::memo(pane, (version, h.finish()), || {
            rebuilt = true;
            build()
        });
        if !rebuilt {
            for field in self.mounted.borrow_mut().iter_mut() {
                if belongs(field) {
                    field.visible = true;
                }
            }
        }
        el
    }

    pub fn inspector(&self, target: &str) {
        let mut current = self.target.borrow_mut();
        if current.as_str() != target {
            self.mounted.borrow_mut().retain(|f| {
                !matches!(
                    f.edit,
                    Edit::Text(..)
                        | Edit::Color(..)
                        | Edit::Number(..)
                        | Edit::Argument(..)
                        | Edit::Input(..)
                )
            });
            *current = target.to_owned();
        }
    }

    pub fn end_view(&self) {
        self.mounted
            .borrow_mut()
            .retain_mut(|field| std::mem::take(&mut field.visible));
    }

    pub fn changed(&self, edit: Edit, value: &str) -> bool {
        self.mounted
            .borrow()
            .iter()
            .any(|f| f.edit == edit && f.model.text != value)
    }

    pub fn model(&mut self, edit: Edit) -> Option<&mut TextEdit> {
        self.mounted
            .get_mut()
            .iter_mut()
            .find(|f| f.edit == edit)
            .map(|f| &mut f.model)
    }

    fn input(&self, t: Theme, edit: Edit, value: &str, active: bool) -> El {
        let mut mounted = self.mounted.borrow_mut();
        let field = if let Some(f) = mounted.iter_mut().find(|f| f.edit == edit) {
            // A lazy table expression can arrive while its field has focus.
            // The revision guard has already rejected replies superseded by typing.
            if (!active || edit == Edit::Panel(Input::Expression)) && f.model.text != value {
                f.model = TextEdit::new(value);
            }
            f
        } else {
            mounted.push(Field {
                edit,
                model: TextEdit::new(value),
                visible: false,
            });
            mounted.last_mut().unwrap()
        };
        field.visible = true;
        field.model.focused = active;
        rune::text_input(&field.model, t.font(type_::LABEL))
    }
}

pub fn field(s: &State, t: Theme, edit: Edit, value: &str, id: &str, width: f32) -> El {
    if let Edit::Panel(i) = edit
        && s.panels.trap_buttons()
        && !matches!(&s.panels.host, Some(HostDialog::Libraries(m)) if i == Input::RepositoryRef && m.busy.is_some())
        && !matches!(&s.panels.host, Some(HostDialog::ExportPreview(v))
            if v.encoding())
    {
        s.panels
            .ring
            .register_stop(id, slew_app::dialogs::host_controls::Stop::Field(i));
    }
    let placeholder = tr(match edit {
        Edit::Search | Edit::Catalogue => "Search",
        Edit::Panel(Input::LibraryQuery) => "Search libraries…",
        Edit::Panel(Input::NewRepository | Input::RepositoryRef) => {
            "owner/repo[@tag] or https://…/slew-plugins.json"
        }
        Edit::Panel(Input::FramingZoom) => "Framing zoom",
        Edit::Panel(Input::Width) => "Width",
        Edit::Panel(Input::Height) => "Height",
        Edit::Ports => "Search ports",
        Edit::Panel(Input::Variable(_) | Input::Rename(_)) => "Variable name",
        Edit::Panel(Input::Path) => "File name or full path",
        Edit::Panel(Input::Location(_) | Input::Directory) => "Path",
        Edit::Panel(Input::Name) => "Circuit name",
        Edit::Panel(Input::Address) => "Address",
        Edit::Panel(Input::Word | Input::Last | Input::ThemeColor(_))
        | Edit::Color(..)
        | Edit::Input(..) => "Hex",
        Edit::Panel(Input::Expression) => "Expression",
        Edit::Modal => match s.shell.modal {
            Some(Modal::Name(_)) => "Circuit name",
            Some(Modal::Rate(_)) => "Tick frequency",
            _ => "Hex",
        },
        Edit::Text(..) => "Text",
        _ => "Input",
    });
    let invalid = s.edit == Some(edit)
        && (s.fields.invalid == Some(edit)
            || (s.shell.invalid && matches!(edit, Edit::Modal | Edit::Channel(_))));
    let border = if invalid { t.danger } else { t.focus };
    let active = s.edit == Some(edit);
    let reveal = id.to_owned();
    let mut input = s
        .fields
        .input(t, edit, value, active)
        .key(id)
        .label(placeholder)
        .placeholder(placeholder, t.text_secondary)
        .color(t.text)
        .caret_color(t.accent_text)
        .fill(t.control_fill)
        .px(t.gap * 1.75)
        .py(t.gap * 1.25)
        .w(width)
        .min_h(t.row + 1.)
        .radius(5.)
        .border(
            1.,
            if invalid || active {
                border
            } else {
                t.control_border
            },
        )
        .focus_ring(1.5, 1., border)
        .focus_ring_always()
        .on_edit_opt(move |s: &mut State| s.fields.model(edit))
        .on_focus_change(move |s: &mut State, focused, tx| {
            if focused {
                tx.scroll_into_view(reveal.clone());
                if s.edit != Some(edit)
                    && let Some(model) = s.fields.model(edit)
                {
                    let original = model.text.clone();
                    s.begin(edit, original);
                }
            } else if s.edit == Some(edit) {
                s.finish_field();
                s.edit = None;
            }
        })
        .on_input_change(move |s: &mut State, _| {
            if s.edit == Some(edit)
                && let Some(model) = s.fields.model(edit)
            {
                let value = model.text.clone();
                s.fields.invalid = None;
                s.typed(edit, &value);
            }
        })
        .on_submit(|s: &mut State, tx| s.submit(tx));
    input = match edit {
        Edit::Search | Edit::Panel(Input::LibraryQuery) => input.max_len(256),
        // Retain the first excess character so a long paste fails validation
        // instead of silently becoming a different, valid URL.
        Edit::Panel(Input::NewRepository | Input::RepositoryRef) => {
            input.max_len(slew_preferences::repository::MAX_URL_BYTES + 1)
        }
        Edit::Text(_, limit, _) => input.max_len(limit),
        _ => input,
    };
    input = if matches!(edit, Edit::Text(_, _, true)) {
        input.min_h(54.).indent_with_tab(false)
    } else {
        input.single_line().h(t.row + 1.)
    };
    let container = rune::col().key(format!("{id}-field")).w(width).child(input);
    // Export validation is shared across fields and shown once in the
    // inspector, with the exact violated constraint and recovery action.
    if invalid
        && !matches!(
            edit,
            Edit::Panel(Input::FramingZoom | Input::Width | Input::Height)
        )
    {
        let message = match edit {
            Edit::Color(_, channels) => slew_editor::tf!("Enter {} hex digits", channels * 2),
            Edit::Panel(Input::ThemeColor(_)) => slew_editor::tf!("Enter {} hex digits", 6),
            Edit::Input(_, bits) => {
                slew_editor::tf!("Enter a hexadecimal value within {} bits.", bits)
            }
            Edit::Modal => match &s.shell.modal {
                Some(Modal::Color(_, _, bytes)) => {
                    slew_editor::tf!("Enter {} hex digits", bytes.len() * 2)
                }
                Some(Modal::Rate(_)) => tr("Invalid tick frequency.").into(),
                _ => tr("Choose a nonempty, unique circuit name.").into(),
            },
            _ => tr("Invalid number · Esc to cancel").into(),
        };
        container.child(
            rune::text(message)
                .key("error")
                .font(type_::LABEL)
                .wrap()
                .color(border),
        )
    } else {
        container
    }
}

impl State {
    pub fn begin(&mut self, edit: Edit, value: String) {
        if matches!(edit, Edit::Modal | Edit::Channel(_)) {
            // A newly focused control starts from the last valid modal value.
            self.shell.invalid = false;
        }
        if let Some(model) = self.fields.model(edit)
            && model.text != value
        {
            *model = TextEdit::new(&value);
        }
        if self.panels.trap_buttons() {
            self.panels.ring.active = None;
        }
        self.edit = Some(edit);
        self.fields.original = value;
        self.fields.invalid = None;
        self.ime.unmark();
    }

    fn cancel_field(&mut self, edit: Edit) {
        self.edit = None;
        self.fields.invalid = None;
        self.shell.invalid = false;
        let original = std::mem::take(&mut self.fields.original);
        self.typed(edit, &original);
        if let Edit::Panel(f) = edit {
            self.panels.cancel_rename(f);
            if f == Input::Directory {
                self.panels.picker_key("escape", false, false, true);
            }
        }
        if let Some(model) = self.fields.model(edit) {
            *model = TextEdit::new(original);
        }
    }

    // Rune keeps caret navigation, clipboard, composition, selection and
    // undo/redo local to the focused TextEdit.
    pub fn capture(&mut self, e: &KeyEvent, tx: &mut Tx) -> bool {
        if self.native_dialog_active() {
            return true;
        }
        if self.panels.settings.bindings.capture.is_some() && self.edit.is_none() {
            return self.key(e, true, tx);
        }
        if self.popup.is_some() {
            self.menu_key(&e.key, tx);
            return true;
        }
        if self.edit.is_none()
            && !self.blocked()
            && self.m.editor.simulation.typing()
            && e.key == Key::Tab
        {
            return self.key(e, true, tx);
        }
        if self.edit == Some(Edit::Panel(Input::Expression))
            && e.key == Key::Enter
            && (e.mods.ctrl || e.mods.cmd)
            && self
                .fields
                .model(Edit::Panel(Input::Expression))
                .is_some_and(|m| m.preedit().is_none())
        {
            self.submit(tx);
            return true;
        }
        if self.edit == Some(Edit::Catalogue) && e.key == Key::Down {
            let nav = &mut self.shell.nav;
            nav.focused = nav
                .rows
                .borrow()
                .iter()
                .position(|a| !matches!(a, Action::Group(_)));
            if nav.focused.is_some() {
                self.edit = None;
                tx.blur();
            }
            return true;
        }
        if let Some(edit) = self.edit
            && matches!(e.key, Key::Up | Key::Down)
            && !(e.mods.alt || e.mods.ctrl || e.mods.cmd || e.mods.logo)
        {
            let spin = match edit {
                Edit::Number(_, n) => Some(n),
                Edit::Panel(Input::Number(i)) => settings::spin(i, self.m.settings.clone()),
                _ => None,
            };
            if let Some(mut n) = spin
                && let Some(model) = self.fields.model(edit)
                && model.preedit().is_none()
                && let Some(value) = n.parse(&model.text)
            {
                n.value = value;
                let steps = if e.mods.shift { 10 } else { 1 };
                n.value = n.offset(if e.key == Key::Up { steps } else { -steps });
                model.set_selection(0, model.text.len());
                model.insert(&n.format());
                self.fields.invalid = None;
                return true;
            }
        }
        let find = !e.mods.shift
            && !e.mods.alt
            && (matches!(e.key, Key::Command('f' | 'F'))
                || ((e.mods.cmd || !crate::MAC && e.mods.ctrl)
                    && matches!(&e.key, Key::Text(v) if v.eq_ignore_ascii_case("f"))));
        if let Some(HostDialog::Libraries(manager)) = &self.panels.host
            && manager.list_key().is_some()
        {
            let edit = Edit::Panel(Input::LibraryQuery);
            if find {
                let query = manager.query().to_owned();
                self.begin(edit, query);
                tx.focus("librarySearch", true);
                return true;
            }
            if e.key == Key::Escape && (self.edit == Some(edit) || !manager.query().is_empty()) {
                if self.edit == Some(edit)
                    && self
                        .fields
                        .model(edit)
                        .is_some_and(|m| m.preedit().is_some())
                {
                    return false;
                }
                self.edit = None;
                self.typed(edit, "");
                tx.blur();
                return true;
            }
            if self.edit == Some(edit)
                && e.key == Key::Enter
                && self
                    .fields
                    .model(edit)
                    .is_none_or(|m| m.preedit().is_none())
            {
                return true;
            }
        }
        if find && !self.blocked() && self.placement.is_none() && !self.m.editor.simulation.typing()
        {
            if self.edit != Some(Edit::Catalogue) && self.finish_field() {
                self.shell.issues = false;
                self.shell.nav.focused = None;
                self.begin(
                    Edit::Catalogue,
                    self.shell.nav.query(self.m.layout.tab).to_owned(),
                );
            }
            return true;
        }
        if self.panels.host.is_none()
            && self.shell.modal.is_none()
            && self.panels.page == Some(slew_app::workspace::Dialog::Settings)
        {
            if find {
                if self.edit != Some(Edit::Search) && self.finish_field() {
                    self.begin(Edit::Search, self.panels.settings.query.clone());
                }
                return true;
            }
            if self.edit == Some(Edit::Search)
                && e.key == Key::Tab
                && !e.mods.shift
                && !self.panels.settings.query.trim().is_empty()
            {
                self.edit = None;
                tx.focus_next_in("settingsList", true);
                return true;
            }
            if self.edit.is_none()
                && matches!(e.key, Key::Left | Key::Right)
                && let Some(key) = tx.focused()
            {
                use slew_editor::MaxFrameRate::{Hz60, Hz120, Vsync};
                let rates = [("hz60", Hz60), ("hz120", Hz120), ("vsync", Vsync)];
                if rates.iter().any(|(k, _)| *k == key)
                    && let Some(i) = rates
                        .iter()
                        .position(|(_, v)| *v == self.m.settings.max_frame_rate)
                {
                    let index = if e.key == Key::Right {
                        (i + 1).min(2)
                    } else {
                        i.saturating_sub(1)
                    };
                    let (key, max_frame_rate) = rates[index];
                    let mut settings = self.m.settings.clone();
                    settings.max_frame_rate = max_frame_rate;
                    self.m.apply_settings(settings);
                    self.sync(Trigger::Workspace);
                    tx.focus(key, true);
                    return true;
                }
            }
            if self.edit.is_none() && matches!(e.key, Key::Up | Key::Down) {
                let category = self.panels.settings.adjacent(e.key == Key::Up);
                self.setting(settings::Op::Category(category));
                return true;
            }
        }
        if self.placement.is_some() {
            if e.key == Key::Escape {
                self.placement = None;
                tx.cancel_pointer();
            }
            return true;
        }
        if e.key == Key::Function(12)
            && e.mods == rune::Mods::NONE
            && !self.blocked()
            && self.edit.is_none()
            && !self.m.editor.simulation.typing()
            && self.performance_key_available()
        {
            if !tx.key_repeat() {
                self.toggle_performance();
            }
            return true;
        }
        if e.key == Key::Escape
            && let Some(edit) = self.edit
        {
            // Rune retains Escape during IME composition. Only an Escape
            // delivered after composition ends should cancel the field.
            self.cancel_field(edit);
            if edit == Edit::Modal && matches!(self.shell.modal, Some(Modal::Name(_))) {
                self.dismiss();
            }
            tx.blur();
            return true;
        }
        // Trapped buttons use Rune for focus paint/reveal only. Capture
        // activation before press_on_return can invoke the same command.
        if self.panels.trap_buttons() {
            if e.key == Key::Tab {
                if matches!(
                    self.edit,
                    Some(Edit::Panel(Input::Path | Input::Location(_)))
                ) {
                    self.finish_field();
                }
                self.panel_key("tab", e.mods);
            } else if self.edit.is_none()
                && (matches!(e.key, Key::Left | Key::Right | Key::Enter)
                    || matches!(&e.key, Key::Text(t) if t == " "))
            {
                if !tx.key_repeat() || matches!(e.key, Key::Left | Key::Right) {
                    self.key(e, true, tx);
                }
            } else {
                return false;
            }
            if self.edit.is_none()
                && self.panels.trap_buttons()
                && let Some((scope, key)) = self.panels.ring.target()
            {
                tx.focus_in_and_reveal(scope, key, true);
            }
            return true;
        }
        if self.blocked() && self.edit.is_none() && e.key == Key::Enter {
            let guarded_modal =
                matches!(self.shell.modal, Some(Modal::Remove(_) | Modal::Package(_)));
            if matches!(tx.focused(), Some("remove" | "confirmSettings"))
                || guarded_modal && tx.focused() == Some("accept")
                || tx.focused() == Some("build") && self.panels.generator.replace_target
            {
                return true;
            }
        }
        false
    }

    fn submit(&mut self, tx: &mut Tx) {
        let Some(edit) = self.edit else { return };
        if !self.finish_field() {
            return;
        }
        match edit {
            Edit::Modal | Edit::Channel(_) => {
                self.act(Action::Accept, [0.; 2]);
                if self.shell.modal.is_some() {
                    self.edit = Some(edit);
                    self.fields.invalid = Some(edit);
                    return;
                }
            }
            Edit::Panel(Input::RepositoryRef) => self.answer(slew_app::dialogs::Response::Library(
                slew_app::dialogs::libraries::Op::Fetch,
            )),
            Edit::Panel(Input::NewRepository) => self.setting(settings::Op::AddRepository),
            Edit::Panel(Input::Location(i)) => self.act(
                Action::Panel(Event::Respond(slew_app::dialogs::Response::CheckPlugin(i))),
                [0.; 2],
            ),
            Edit::Panel(Input::Expression) => self.act(
                Action::Panel(Event::Generation(generation::Op::Apply)),
                [0.; 2],
            ),
            Edit::Panel(
                Input::Variable(_)
                | Input::Rename(_)
                | Input::Address
                | Input::Word
                | Input::Path
                | Input::Directory,
            ) => {
                self.panel_key("enter", tx.mods());
            }
            _ => {}
        }
        if matches!(
            edit,
            Edit::Panel(Input::Expression | Input::Variable(_) | Input::Rename(_))
        ) && self.panels.generator.error.is_some()
        {
            self.edit = Some(edit);
            return;
        }
        self.edit = None;
        tx.blur();
    }

    pub(crate) fn finish_field(&mut self) -> bool {
        let Some(edit) = self.edit else { return true };
        let Some(model) = self.fields.model(edit) else {
            return true;
        };
        let text = model.text.clone();
        if text == self.fields.original && !matches!(edit, Edit::Modal | Edit::Channel(_)) {
            return true;
        }
        let valid = self.apply_field(edit, &text).is_some();
        self.fields.invalid = (!valid).then_some(edit);
        valid
    }

    fn apply_field(&mut self, edit: Edit, text: &str) -> Option<()> {
        match edit {
            Edit::Panel(Input::ThemeColor(slot)) => {
                let rgb = parse_color(text, 3)?;
                self.m.preview_color(slot, rgb.try_into().ok()?);
                self.m.finish_color(true);
            }
            Edit::Panel(Input::Number(i)) => {
                let mut prefs = self.m.settings.clone();
                let value = settings::spin(i, prefs.clone())?.parse(text)?;
                settings::assign_number(
                    &slew_editor::settings::registry::REGISTRY[i],
                    &mut prefs,
                    value as u32,
                );
                self.setting(settings::Op::Set(i, Box::new(prefs)));
                return Some(());
            }
            Edit::Input(id, bits) => {
                let value = slew_editor::simulation::parse_input(text, bits)?;
                self.m
                    .editor
                    .simulation
                    .actions
                    .push(slew_editor::SimulationAction::SetInput { id, value });
            }
            Edit::Argument(id, index) => {
                let target = Form::target(&self.m).filter(|c| c.id == id)?;
                let action = target.plugin.as_ref()?.tool.actions.get(index)?;
                action.argument.as_ref()?;
                let key = action.id.clone();
                self.m
                    .editor
                    .simulation
                    .plugin_arguments
                    .insert((id, key), text.to_owned());
            }
            Edit::Text(i, _, _) => {
                Form::apply(&mut self.m, i, Value::Text(text.into()), false);
            }
            Edit::Color(i, channels) => {
                Form::apply(
                    &mut self.m,
                    i,
                    Value::Color(parse_color(text, channels)?),
                    false,
                );
            }
            Edit::Number(i, n) => {
                Form::apply(&mut self.m, i, Value::Number(n.parse(text)?), false);
            }
            Edit::Modal | Edit::Channel(_) => {
                if matches!(self.shell.modal, Some(Modal::Rate(_))) {
                    slew_app::dialogs::frequency::rate(text)?;
                }
                return (!self.shell.invalid).then_some(());
            }
            Edit::Panel(field @ (Input::Location(_) | Input::Path)) => {
                self.panels.typing(&mut self.m, field, text);
                return Some(());
            }
            Edit::Panel(Input::Address) => {
                let part = self.m.editor.memory_import_target()?;
                slew_app::dialogs::memory::parse_word(text, part.component().memory.address_bits)?;
                return Some(());
            }
            Edit::Panel(Input::Word | Input::Last) => {
                let part = self.m.editor.memory_import_target()?;
                self.panels.hex.validate(part.component()).ok()?;
                return Some(());
            }
            Edit::Panel(Input::FramingZoom | Input::Width | Input::Height) => {
                let Some(HostDialog::ExportPreview(v)) = &self.panels.host else {
                    return None;
                };
                v.validate().ok()?;
                return Some(());
            }
            _ => return Some(()),
        }
        self.sync(Trigger::Workspace);
        Some(())
    }
}
