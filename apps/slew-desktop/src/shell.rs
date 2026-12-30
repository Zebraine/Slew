#![forbid(unsafe_code)]
use crate::{State, state::Edit};
mod native;
use slew_app::{
    Trigger,
    dialogs::{
        AnalysisRequest, Event, HostDialog, Input, Response, generation,
        host_controls::{Step, Stop},
        memory, picker, project_options,
    },
    workspace::{
        Action, Dialog, WorkspaceExt,
        catalogue::Navigation,
        interaction::{Modal, parse_color},
    },
};
use slew_editor::project::{CircuitCommand, NameDialog};
use std::collections::BTreeSet;

type Scan = std::thread::JoinHandle<(u64, picker::Op, Result<picker::Outcome, String>)>;
#[derive(Default)]
pub struct Shell {
    scans: Vec<Scan>,
    native: native::Dialog,
    picker_fallback_used: bool,
    show_entry: Option<usize>,
    pub nav: Navigation,
    pub layout: Option<slew_app::workspace::WorkspaceLayout>,
    pub issues: bool,
    pub collapsed: BTreeSet<usize>,
    pub opened: Vec<Dialog>,
    pub cancel: bool,
    pub initial_focus: Option<String>,
    pub library_scroll: Option<(&'static str, f32)>,
    pub library_focus: bool,
    pub reset_pointer: bool,
    focus_rename: bool,
    pub copy: Option<String>,
    pub modal: Option<Modal>,
    pub ports: String,
    pub invalid: bool,
    pub number_preview: Option<(String, usize, i64)>,
    pub reassign: Option<(
        slew_editor::shortcuts::Command,
        slew_editor::shortcuts::Chord,
    )>,
    pub presets_scroll: [f32; 3],
    pub presets_grab: Option<f32>,
    rename: Option<slew_core::Id>,
}
impl Shell {
    pub fn reset(&mut self) {
        let scans = std::mem::take(&mut self.scans);
        *self = Self {
            scans,
            ..Self::default()
        }
    }
    pub fn join_scans(&mut self) {
        for scan in self.scans.drain(..) {
            let _ = scan.join();
        }
    }
    pub fn clear_native_dialog(&mut self) {
        self.native = native::Dialog::Idle;
    }
    pub fn flush(&mut self, tx: &mut rune::Tx) {
        if let Some(i) = self.show_entry.take() {
            tx.scroll_into_view_in("listing", format!("entry{i}"));
        }
        if let Some(s) = self.copy.take() {
            tx.copy(s)
        }
    }
}
impl State {
    pub fn blocked(&self) -> bool {
        self.panels.open() || self.shell.modal.is_some() || self.session.loading()
    }
    pub fn collect_effects(&mut self) {
        if let Some(s) = self
            .m
            .editor
            .take_clipboard()
            .or_else(|| self.m.appearance.take_clipboard())
        {
            self.shell.copy = Some(s.into())
        }
        if let Some(n) = self.m.name_dialog.take() {
            self.show(Modal::Name(n))
        }
        if let Some(e) = self.m.editor.project_error.take() {
            self.show(Modal::Error(e))
        }
    }
    pub fn jobs(&mut self, analysis: Option<AnalysisRequest>) {
        let p = &mut self.panels;
        if let Some((n, r)) = self
            .session
            .update_analysis(&self.m, analysis, |i| p.analysis.analysis_pending(i))
        {
            p.receive_analysis(&self.m, n, r);
        }
        let task = p.generator.take_request();
        if let Some((n, r)) = self
            .session
            .update_generation(&self.m, task, |i| p.generator.generation_pending(i))
            && p.receive_generation(&mut self.m, n, r)
        {
            p.close_page(&mut self.m);
            self.recenter();
            self.sync(Trigger::Workspace);
        }
    }
    pub fn analysis_effects(&mut self, tx: &mut rune::Tx) {
        let p = &mut self.panels;
        if !p.generator.open || p.host.is_some() {
            return;
        }
        if std::mem::take(&mut p.workspace.reset_scroll) {
            for scope in ["truth", "analysisPane", "expressionPane", "buildPane"] {
                tx.scroll_to_instant(scope, 0., 0.);
            }
        }
        if let Some((side, i)) = p.workspace.reveal_variable.take() {
            let (scope, prefix) = match side {
                generation::Side::Input => ("inputVars", "var"),
                generation::Side::Output => ("outputVars", "outVar"),
            };
            tx.scroll_into_view_in(scope, format!("{prefix}{i}"));
        }
        if std::mem::take(&mut self.shell.focus_rename) && p.workspace.rename.is_some() {
            tx.focus_in_and_reveal("dialog", "renameField", true);
        }
        if p.workspace.prompt.is_some() && p.ring.active.is_none() {
            p.ring.active = Some(Stop::Generation(generation::Op::Cancel));
            self.shell.initial_focus = Some("cancel".into());
        }
    }
    pub fn present_host(&mut self, h: HostDialog) {
        self.placement = None;
        self.popup = None;
        self.edit = None;
        self.ime.unmark();
        self.shell.reassign = None;
        self.shell.reset_pointer = true;
        slew_editor::i18n::with_language(self.m.language(), || self.panels.present_host(h));
        self.shell.initial_focus = match self.panels.ring.active {
            Some(Stop::Dismiss) => Some("dismiss"),
            Some(Stop::Respond(Response::Recover)) => Some("recover"),
            Some(Stop::Respond(Response::Cancel)) => Some("cancel"),
            Some(Stop::Copy(_)) => Some("copyDetails"),
            _ => None,
        }
        .map(str::to_owned);
        self.restore_library_view();
        self.shell.native = native::Dialog::Idle;
        self.shell.picker_fallback_used = false;
        if self.panels.picker().is_some_and(|p| !p.scanned) {
            if self.m.settings.files.file_dialog == slew_editor::FileDialogMode::System {
                self.shell.native = native::Dialog::Queued;
            } else {
                self.pick(picker::Op::Refresh)
            }
        }
    }
    pub fn restore_library_view(&mut self) {
        let Some(HostDialog::Libraries(m)) = &self.panels.host else {
            return;
        };
        if let Some(list) = m.list_key() {
            self.shell.library_scroll = Some((list, m.scroll()));
            if self.edit.is_none() && m.busy.is_none() {
                self.shell.initial_focus = None;
                let focus = m.focus();
                self.panels.ring.active = Some(match focus {
                    Some(op) => Stop::Respond(Response::Library(op)),
                    None => Stop::Field(Input::LibraryQuery),
                });
                self.shell.library_focus = true;
            }
        }
    }
    // The file workflow replaces each dialog with its continuation. Restore
    // the invoking control only when we actually return to its parent.
    pub fn restore_picker_focus(&mut self, mode: picker::Mode, row: Option<usize>) {
        use picker::Mode::*;
        use slew_app::dialogs::{bundle, libraries, preview};
        let (stop, key) = match (&self.panels.host, mode) {
            (Some(HostDialog::Plugins(rows)), _)
                if let Some(i) = row
                    && i < rows.len() =>
            {
                (
                    Stop::Respond(Response::BrowsePlugin(i)),
                    format!("browse{i}"),
                )
            }
            (Some(HostDialog::ExportPreview(_)), ExportImage) => {
                (Stop::Preview(preview::Op::ChoosePath), "capture".into())
            }
            (Some(HostDialog::Bundle(_)), ExportBundle | BundleDirectory) => (
                Stop::Respond(Response::Bundle(bundle::Op::Destination)),
                "chooseDestination".into(),
            ),
            (Some(HostDialog::Libraries(manager)), InstallLibrary)
                if matches!(manager.page, libraries::Page::Browse(_)) =>
            {
                (
                    Stop::Respond(Response::Library(libraries::Op::Install)),
                    "install".into(),
                )
            }
            _ => return,
        };
        self.panels.ring.active = Some(stop);
        self.shell.initial_focus = Some(key);
    }
    fn pick(&mut self, op: picker::Op) {
        use picker::Effect;
        match self.panels.picker_action(op) {
            Effect::Edit(v) => self.begin(Edit::Panel(Input::Directory), v),
            Effect::Resolve(req) => {
                let wake = self.wake.clone();
                self.shell.scans.push(std::thread::spawn(move || {
                    let result = (req.serial, req.op.clone(), req.resolve_all());
                    if let Some(w) = wake.get() {
                        w()
                    }
                    result
                }));
            }
            Effect::Reveal(i) => {
                self.panels.ring.active = Some(Stop::Listing);
                self.shell.initial_focus = Some("listing".into());
                self.shell.show_entry = Some(i);
            }
            Effect::None => {}
        }
    }
    pub fn scans(&mut self, tx: &mut rune::Tx) -> bool {
        let mut changed = false;
        for scan in std::mem::take(&mut self.shell.scans) {
            if scan.is_finished() || self.session.closed() {
                let (serial, op, result) = scan.join().expect("directory worker");
                if !self.session.closed()
                    && let Some(update) = self.panels.receive_picker(serial, &op, result)
                {
                    changed = true;
                    if matches!(op, picker::Op::Choose(_)) {
                        self.shell.native = native::Dialog::Idle;
                    }
                    match update {
                        picker::Update::Pick(path) => {
                            let memory =
                                matches!(self.panels.host, Some(HostDialog::MemoryPicker { .. }));
                            self.answer(Response::Pick(path));
                            if let picker::Op::Choose(original) = op {
                                self.confirm_native_overwrite(&original);
                            }
                            if memory
                                && self.panels.host.is_none()
                                && let Some(t) = self.m.editor.memory_import_target()
                            {
                                self.panels.hex.reset(&self.m, t.component());
                            }
                        }
                        picker::Update::List { crumb, changed, .. } => {
                            if let Some(i) = crumb {
                                tx.scroll_into_view_in("breadcrumbs", format!("crumb{i}"));
                            }
                            if changed {
                                tx.scroll_to_instant("listing", 0., 0.);
                            }
                        }
                        picker::Update::Error if matches!(op, picker::Op::Choose(_)) => {
                            // Keep the validation message visible while loading the fallback list.
                            self.shell.picker_fallback_used = true;
                            let error = self.panels.picker_mut().and_then(|p| p.error.take());
                            self.pick(picker::Op::Refresh);
                            if let Some(p) = self.panels.picker_mut() {
                                p.error = error;
                            }
                        }
                        picker::Update::Error
                            if matches!(op, picker::Op::Refresh)
                                && !self.shell.picker_fallback_used
                                && self.panels.picker().is_some_and(|p| !p.scanned) =>
                        {
                            self.shell.picker_fallback_used = true;
                            self.shell.native = native::Dialog::Queued;
                        }
                        picker::Update::Error => {}
                    }
                }
            } else {
                self.shell.scans.push(scan);
                tx.wake_after_key(rune::WakeKey::new(3), std::time::Duration::from_millis(25))
            }
        }
        changed
    }
    pub fn panel(&mut self, event: Event) {
        let p = &mut self.panels;
        match event {
            Event::Close => self.dismiss(),
            Event::Shift(i, right) => p.grid.shift(i, right),
            Event::File(f) => {
                if p.request_file(&mut self.m, f) {
                    p.close_page(&mut self.m)
                }
            }
            Event::Generation(op) => {
                if p.generation_action(&mut self.m, op) {
                    p.close_page(&mut self.m);
                    self.recenter();
                } else if matches!(op, generation::Op::Rename(_) | generation::Op::Commit(_))
                    && let Some((side, value)) = p.workspace.rename.clone()
                {
                    self.begin(Edit::Panel(Input::Rename(side)), value);
                    self.shell.focus_rename = true;
                }
            }
            Event::Memory(op) => {
                p.memory_action(&mut self.m, op);
                if p.hex.confirm.is_some() {
                    self.shell.initial_focus = Some("keep".into());
                }
            }
            Event::Pla(op) => {
                if p.pla_action(&mut self.m, op) {
                    p.close_page(&mut self.m)
                }
            }
            Event::Project(id, main) => {
                project_options::select(&mut self.m, id, main);
                if !main {
                    p.close_page(&mut self.m);
                }
            }
            Event::Settings(op) => self.setting(op),
            Event::Respond(r) => {
                p.respond(r);
            }
            Event::Preview(op) => self.preview_op(op, false),
            Event::NextError => {
                if let Some((i, v)) = p.next_error() {
                    self.begin(Edit::Panel(Input::Location(i)), v)
                }
            }
            Event::JumpIssues => {
                p.close_page(&mut self.m);
                self.shell.issues = true
            }
            Event::Picker(op) => self.pick(op),
        }
    }
    pub fn preview_op(&mut self, op: slew_app::dialogs::preview::Op, shift: bool) {
        if let Some(HostDialog::ExportPreview(v)) = &mut self.panels.host {
            slew_editor::i18n::with_language(self.m.settings.language, || {
                v.follow(&self.m, self.revision);
                v.apply(op, shift, &self.fonts)
            });
        }
    }
    pub fn show(&mut self, m: Modal) {
        self.shell.nav.focused = None;
        self.shell.rename = None;
        self.shell.reset_pointer = true;
        self.shell.initial_focus = match m {
            Modal::Remove(_) | Modal::Package(_) => Some("cancel"),
            Modal::Error(_) | Modal::About => Some("dismiss"),
            _ => None,
        }
        .map(str::to_owned);
        self.shell.modal = Some(m);
        self.shell.invalid = false;
        self.focus_modal();
    }
    pub fn focus_modal(&mut self) {
        match &self.shell.modal {
            Some(Modal::Name(n)) => self.begin(Edit::Modal, n.name.clone()),
            Some(Modal::Rate(v)) => self.begin(Edit::Modal, v.clone()),
            Some(Modal::Color(_, _, bytes)) => self.begin(Edit::Modal, crate::ui::hex(bytes)),
            _ => {}
        }
    }
    pub fn rename(&mut self, id: slew_core::Id) {
        if self
            .m
            .editor
            .session
            .project
            .circuit(id)
            .is_some_and(|c| c.is_read_only())
        {
            self.show(Modal::Error(slew_editor::libraries::READ_ONLY.into()));
            return;
        }
        if let Some(n) = self.shell.nav.prepare_rename(&self.m, id) {
            self.show(Modal::Name(NameDialog::new(true, &n)));
            self.shell.rename = Some(id)
        }
    }
    pub fn accept(&mut self) {
        if self.shell.invalid {
            return;
        }
        let Some(m) = &mut self.shell.modal else {
            return;
        };
        let ok = if let (Some(id), Modal::Name(n)) = (self.shell.rename, &mut *m) {
            match self
                .m
                .editor
                .edit_project_at(id, CircuitCommand::Rename, n.name.trim().into())
            {
                Ok(()) => true,
                Err(e) => {
                    n.error = e;
                    false
                }
            }
        } else {
            m.accept(&mut self.m)
        };
        if ok {
            self.shell.modal = None;
            self.edit = None;
            self.m.editor.sync_after_frame()
        }
    }
    pub fn typed(&mut self, e: Edit, v: &str) {
        match e {
            Edit::Search => {
                let was_open = self.recovery_settings_open();
                self.panels.settings.search(v);
                if was_open != self.recovery_settings_open() {
                    self.sync(Trigger::Workspace);
                }
            }
            // These fields invalidate a selection or a plugin check on change.
            // Keep their shared state intact until validation or focus loss.
            Edit::Panel(Input::Location(_) | Input::Path) => {}
            Edit::Panel(i) => {
                if i == Input::LibraryQuery
                    && let Some(HostDialog::Libraries(m)) = &self.panels.host
                    && v != m.query()
                    && let Some(list) = m.list_key()
                {
                    self.shell.library_scroll = Some((list, 0.));
                }
                self.panels.typing(&mut self.m, i, v)
            }
            Edit::Catalogue => {
                self.shell.nav.set_query(self.m.layout.tab, v.to_owned());
            }
            Edit::Ports => self.shell.ports = v.to_owned(),
            Edit::Modal | Edit::Channel(_) => {
                self.shell.invalid = false;
                match self.shell.modal.as_mut() {
                    Some(Modal::Name(n)) => {
                        n.name = v.to_owned();
                        n.error.clear()
                    }
                    Some(Modal::Rate(r)) => *r = v.to_owned(),
                    Some(Modal::Color(_, _, bytes)) => {
                        if let Edit::Channel(i) = e {
                            if let Ok(b) = v.parse::<u8>() {
                                bytes[i] = b
                            } else {
                                self.shell.invalid = true
                            }
                        } else if let Some(b) = parse_color(v, bytes.len()) {
                            *bytes = b
                        } else {
                            self.shell.invalid = true
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
    fn focus_field(&mut self, f: Input) {
        let val = match (f, &self.panels.host) {
            (Input::RepositoryRef, Some(HostDialog::Libraries(m))) => {
                return self.begin(Edit::Panel(f), m.reference().into());
            }
            (Input::LibraryQuery, Some(HostDialog::Libraries(m))) => {
                return self.begin(Edit::Panel(f), m.query().into());
            }
            (Input::Location(i), Some(HostDialog::Plugins(rows))) => &rows[i].location,
            (Input::FramingZoom, Some(HostDialog::ExportPreview(v))) => &v.zoom,
            (Input::Width, Some(HostDialog::ExportPreview(v))) => &v.resolution.width_text,
            (Input::Height, Some(HostDialog::ExportPreview(v))) => &v.resolution.height_text,
            (Input::Path, _) => &self.panels.picker().unwrap().filename,
            (Input::Directory, _) => &self.panels.picker().unwrap().path,
            _ => return,
        };
        self.begin(Edit::Panel(f), val.clone())
    }
    pub fn panel_key(&mut self, k: &str, mods: rune::Mods) -> bool {
        let field = match self.edit {
            Some(Edit::Panel(f)) => Some(f),
            _ => None,
        };
        let cmd = mods.cmd || (!crate::MAC && mods.ctrl);
        let p = &mut self.panels;
        use slew_app::dialogs::preview::Op as Image;
        if field.is_none()
            && p.ring.active == Some(Stop::Preview(Image::Viewport))
            && matches!(p.host, Some(HostDialog::ExportPreview(_)))
        {
            let op = match k {
                "up" => Some(Image::Pan(0, 1)),
                "down" => Some(Image::Pan(0, -1)),
                "left" => Some(Image::Pan(1, 0)),
                "right" => Some(Image::Pan(-1, 0)),
                "+" | "=" => Some(Image::Zoom(true)),
                "-" | "−" => Some(Image::Zoom(false)),
                "f" => Some(Image::FitAll),
                _ => None,
            };
            if let Some(op) = op {
                self.preview_op(op, mods.shift);
                return true;
            }
        }
        if p.generator.open && p.host.is_none() && k == "escape" {
            if p.workspace.prompt.is_some() {
                p.cancel_prompt();
                return true;
            }
            if (p.generator.section == slew_editor::generation::Section::InputsOutputs
                && p.workspace.rename.take().is_some())
                || std::mem::take(&mut p.workspace.choosing)
            {
                return true;
            }
        }
        let event = if p.trap_buttons() {
            match p.ring.step(k, mods.shift, field) {
                Step::Focus(s) => {
                    self.edit = None;
                    if let Stop::Respond(Response::Library(op)) = s
                        && op.row().is_some()
                        && let Some(HostDialog::Libraries(m)) = &mut self.panels.host
                        && m.list_key().is_some()
                    {
                        m.select(op);
                    }
                    if let Stop::Field(f) = s {
                        self.focus_field(f)
                    }
                    return true;
                }
                Step::Handled => return true,
                Step::Dismiss => {
                    self.dismiss_dialog();
                    return true;
                }
                Step::Dispatch(Event::Preview(op)) => {
                    self.preview_op(op, mods.shift);
                    return true;
                }
                Step::Dispatch(e) => e,
                Step::Ignore => match p.picker_key(k, cmd, mods.alt, field.is_some()) {
                    picker::Key::Apply(op) => Event::Picker(op),
                    picker::Key::Handled => return true,
                    picker::Key::CancelEdit => {
                        self.edit = None;
                        return true;
                    }
                    picker::Key::Ignore => return false,
                },
            }
        } else if self.shell.modal.is_some() {
            // Rune activates the focused control. A modal never has an
            // implicit Enter command when there is no focused field.
            return false;
        } else {
            match p.page {
                Some(Dialog::Pla { .. }) => {
                    if k == "escape" {
                        return false;
                    }
                    if let Some(op) = p.pla_key(k, cmd, mods.shift) {
                        Event::Pla(op)
                    } else {
                        return true;
                    }
                }
                Some(Dialog::Memory { .. }) => match p.hex.key(&self.m, k, mods.shift, field) {
                    memory::Key::Ignore => return false,
                    memory::Key::Handled => return true,
                    memory::Key::EditWord => {
                        let v = p.hex.word.clone();
                        self.begin(Edit::Panel(Input::Word), v);
                        return true;
                    }
                    memory::Key::Apply(op) => Event::Memory(op),
                },
                Some(Dialog::Analysis(_) | Dialog::Generator) => {
                    match p.generation_key(k, cmd, field) {
                        generation::Key::Ignore => return false,
                        generation::Key::Handled => return true,
                        generation::Key::Apply(op) => Event::Generation(op),
                    }
                }
                _ => return false,
            }
        };
        self.act(Action::Panel(event), [0.; 2]);
        true
    }
}
