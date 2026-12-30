use super::*;
use crate::{WorkspaceState, input::KeyModifiers, workspace::Dialog};
use slew_core::Id;
use slew_editor::{
    FileAction,
    analysis::AnalysisController,
    generation::{Generator, Memory},
    pla::PlaEditor,
};
#[derive(Default)]
pub struct DialogState {
    pub page: Option<Dialog>,
    pub host: Option<HostDialog>,
    pub responses: Vec<(HostDialog, Response)>,
    pub preferences: Vec<PreferenceRequest>,
    pub analysis: AnalysisController,
    pub analysis_snapshot: Option<generation::AnalysisSnapshot>,
    pub generator: Generator,
    pub expressions: Memory,
    pub computation: Option<generation::CancelFlag>,
    pub pla: PlaEditor,
    pub discard: bool,
    pub pla_failed: bool,
    pub grid: grid::Grid,
    pub rename: bool,
    pub hex: memory::Drafts,
    pub settings: settings::SettingsPage,
    pub scan: u64,
    pub ring: host_controls::Ring,
    pub pan: Option<(crate::input::PointerButton, slew_editor::PointF)>,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Input {
    Query,
    LibraryQuery,
    FramingZoom,
    Width,
    Height,
    ThemeColor(slew_editor::theme::ColorSlot),
    Number(usize),
    Variable(bool),
    Name,
    Expression,
    Address,
    Last,
    Word,
    Location(usize),
    Path,
    Directory,
}
#[derive(Clone)]
pub enum Event {
    Close,
    Shift(usize, bool),
    File(FileAction),
    Generation(generation::Op),
    Memory(memory::Op),
    Pla(pla::Op),
    Settings(settings::Op),
    Project(Id, bool),
    Respond(Response),
    Preview(preview::Op),
    NextError,
    JumpIssues,
    Picker(picker::Op),
}
impl DialogState {
    pub fn open(&self) -> bool {
        self.page.is_some() || self.host.is_some()
    }
    pub fn reset(&mut self) {
        // Keep serials monotonic across document replacements.
        self.analysis.cancel();
        self.generator.cancel_computation();
        let serial = self.generator.serial;
        *self = Self {
            analysis: std::mem::take(&mut self.analysis),
            scan: self.scan.wrapping_add(1),
            settings: settings::SettingsPage::at(self.settings.category),
            ..Default::default()
        };
        self.generator.serial = serial;
    }
    pub fn record_modifiers(&mut self, m: KeyModifiers) -> bool {
        let b = &mut self.settings.bindings;
        if b.capture.is_some() && b.modifiers != m {
            b.modifiers = m;
            true
        } else {
            false
        }
    }
    /// Queue a file operation and indicate whether its page should close.
    pub fn request_file(&self, m: &mut WorkspaceState, action: FileAction) -> bool {
        let close = matches!(self.page, Some(Dialog::ProjectOptions))
            || matches!(action, FileAction::OpenRecent(_));
        m.file_actions.push(action);
        close
    }
    pub fn cancel_rename(&mut self, field: Input) -> bool {
        if self.rename
            && let Input::Variable(input) = field
        {
            generation::variable(&mut self.generator, input)
                .name
                .clear();
            self.rename = false;
            return true;
        }
        false
    }
    pub fn stop_capture(&mut self) {
        self.settings.bindings = Default::default()
    }
    pub fn typing(&mut self, model: &mut WorkspaceState, field: Input, text: &str) {
        match field {
            Input::Query => self.settings.search(text),
            Input::LibraryQuery => {
                if let Some(HostDialog::Libraries(m)) = &mut self.host {
                    m.search(text);
                }
            }
            Input::FramingZoom | Input::Width | Input::Height => {
                if let Some(HostDialog::ExportPreview(p)) = &mut self.host {
                    match field {
                        Input::Width => p.edit_size(preview::Side::Width, text),
                        Input::Height => p.edit_size(preview::Side::Height, text),
                        _ => p.edit_zoom(text),
                    }
                }
            }
            Input::Variable(input) => {
                generation::variable(&mut self.generator, input).name = text.into()
            }
            Input::Name => self.generator.name = text.into(),
            Input::Expression => {
                self.generator.draft = text.into();
                self.generator.error = None;
            }
            Input::Address => self.hex.address = text.into(),
            Input::Last => self.hex.through = text.into(),
            Input::Word => {
                self.hex.word = text.into();
                model.memory.value = text.into()
            }
            Input::Path => {
                if let Some(p) = self.picker_mut() {
                    if p.filename != text {
                        p.clear_selection()
                    }
                    p.filename = text.into();
                    p.error = None
                }
            }
            Input::Directory => {
                if let Some(p) = self.picker_mut() {
                    p.path = text.into()
                }
            }
            Input::Location(i) => {
                if let Some(HostDialog::Plugins(rows)) = &mut self.host
                    && let Some(row) = rows.get_mut(i)
                {
                    row.edit(text)
                }
            }
            _ => {}
        }
    }

    pub fn picker(&self) -> Option<&Picker> {
        self.host.as_ref()?.picker()
    }
    pub fn picker_mut(&mut self) -> Option<&mut Picker> {
        self.host.as_mut()?.picker_mut()
    }

    pub fn trap_buttons(&self) -> bool {
        self.host.is_some() || self.discard || self.hex.confirm.is_some()
    }

    /// Both rendering and dispatch use the current model, including when
    /// a directory scan or inline guard changes between frames.
    pub fn enabled(&self, event: &Event) -> bool {
        if self.host.is_none() {
            if self.discard {
                return matches!(event, Event::Close | Event::Pla(pla::Op::Discard));
            }
            if self.hex.confirm.is_some() {
                return matches!(
                    event,
                    Event::Close
                        | Event::Memory(
                            memory::Op::Cancel
                                | memory::Op::Write(slew_editor::memory::Edit::Clear)
                        )
                );
            }
        }
        match event {
            Event::Respond(Response::Library(op)) => match &self.host {
                Some(HostDialog::Libraries(m)) => m.enabled(*op),
                Some(HostDialog::Plugins(_)) => *op == libraries::Op::Project,
                _ => false,
            },
            Event::Picker(op) => self.picker().is_some_and(|p| p.enabled(op)),
            Event::Preview(op) => {
                matches!(&self.host, Some(HostDialog::ExportPreview(v)) if v.enabled(*op))
            }
            Event::Respond(Response::Bundle(bundle::Op::Export)) => matches!(
                &self.host,
                Some(HostDialog::Bundle(bundle::Bundle::Export {
                    destination: Some(_),
                    ..
                }))
            ),
            Event::Respond(Response::Bundle(bundle::Op::Import)) => matches!(
                &self.host,
                Some(HostDialog::Bundle(bundle::Bundle::Import {
                    destination: Some(_),
                    ..
                }))
            ),
            Event::NextError => {
                matches!(&self.host, Some(HostDialog::Plugins(rows)) if rows.iter().any(|row| row.error.is_some()))
            }
            Event::Pla(pla::Op::Undo) => self.pla.can_undo_clear(),
            Event::Pla(pla::Op::Discard)
            | Event::Memory(memory::Op::Write(slew_editor::memory::Edit::Clear)) => false,
            _ => true,
        }
    }

    pub fn open_page(&mut self, m: &mut WorkspaceState, d: Dialog, partial: bool) -> bool {
        let state = self;
        let ready = {
            let e = &mut m.editor;
            match d {
                Dialog::Memory { placing, id } => {
                    e.memory_target = Some((placing, id));
                    m.memory.prepare(e).is_some_and(|(c, _)| {
                        state.hex.reset(m, &c);
                        true
                    })
                }
                Dialog::Pla { placing, id } => {
                    e.pla_target = Some((placing, id));
                    state.pla.prepare(e).is_some()
                }
                Dialog::Analysis(id) => {
                    if state.analysis.request(
                        &e.session.project,
                        id,
                        partial,
                        &state.expressions,
                        &mut state.generator,
                    ) {
                        state
                            .generator
                            .open_for_project(&e.session.project, m.settings.truth_table);
                    } else if state.analysis.error().is_none() {
                        state.analysis_snapshot =
                            Some(generation::AnalysisSnapshot::new(&e.session.project))
                    }
                    true
                }
                Dialog::Generator => {
                    state
                        .generator
                        .open_for_project(&e.session.project, m.settings.truth_table);
                    true
                }
                _ => true,
            }
        };
        if !ready {
            return false;
        }
        state.page = Some(d);
        state.discard = false;
        state.pla_failed = false;
        state.grid = Default::default();
        state.rename = false;
        true
    }
    /// Return true when no confirmation keeps this page open.
    pub fn request_close(&mut self) -> bool {
        if matches!(self.page, Some(Dialog::Pla { .. })) && self.pla.dirty() {
            self.discard = !self.discard;
            self.ring.active = Some(host_controls::Stop::Keep);
            false
        } else {
            self.hex.confirm.take().is_none()
        }
    }
    pub fn close_page(&mut self, m: &mut WorkspaceState) {
        let state = self;
        state.discard = false;
        state.hex.confirm = None;
        match state.page.take() {
            Some(Dialog::Memory { .. }) => m.memory.close(&mut m.editor),
            Some(Dialog::Pla { .. }) => state.pla.close(&mut m.editor),
            Some(Dialog::Analysis(_) | Dialog::Generator) => {
                state.analysis.cancel();
                state.analysis_snapshot = None;
                state.computation = None;
                state.generator.cancel_computation();
                state.generator.open = false;
            }
            Some(Dialog::Settings) => state.settings.search(""),
            _ => {}
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use slew_core::{Component, Kind, PlaInput, Point};
    use slew_editor::{Editor, SimulationAction, memory::Edit as Write};
    fn fixture(kind: Kind) -> (Editor, Id) {
        let mut e: Editor = Default::default();
        let mut c = Component::new(kind, Point::ZERO);
        c.memory.address_bits = 8;
        c.bits = 6;
        let id = e.session.circuit.add_component(c);
        e.sync_project();
        (e, id)
    }
    #[test]
    fn memory_draft_paging_and_ram_writes_stay_out_of_history() {
        for kind in [Kind::Rom, Kind::Ram] {
            let (mut e, id) = fixture(kind);
            let before = e.session.project.clone();
            e.memory_target = Some((false, id));
            let mut m = WorkspaceState::default();
            let mut s = DialogState::default();
            let (c, data) = m.memory.prepare(&mut e).unwrap();
            let capacity = c.memory_capacity();
            m.memory.set_page(2, capacity);
            assert_eq!(m.memory.addresses(capacity), 64..96);
            m.memory.select_address(126, &data);
            assert_eq!(m.memory.page(), 3);
            s.typing(&mut m, Input::Word, "40");
            assert!(!m.memory.apply(&mut e, Write::Word));
            s.typing(&mut m, Input::Word, "2F");
            m.memory.last = 130;
            assert!(m.memory.apply(&mut e, Write::Range));
            if kind == Kind::Ram {
                assert_eq!(
                    e.simulation.actions,
                    [SimulationAction::FillMemory {
                        id,
                        start: 126,
                        end: 131,
                        value: 47
                    }]
                );
                assert!(!e.can_undo())
            } else {
                let target = e.memory_import_target().unwrap();
                assert_eq!(target.component().memory.contents.get(130), 47);
                assert!(e.simulation.actions.is_empty());
                e.undo();
            }
            assert_eq!(e.session.project, before);
        }
    }
    #[test]
    fn pla_plane_edits_are_one_transaction_and_cancel_drops_the_draft() {
        let (mut e, id) = fixture(Kind::PlaRom);
        let mut s = DialogState::default();
        let before = e.session.project.clone();
        e.pla_target = Some((false, id));
        let p = &mut s.pla;
        p.prepare(&mut e).unwrap();
        p.cycle_input(0, 0);
        p.toggle_output(0, 0);
        p.close(&mut e);
        assert_eq!(e.session.project, before);
        e.pla_target = Some((false, id));
        p.prepare(&mut e).unwrap();
        p.clear();
        p.cycle_input(0, 0);
        p.cycle_input(0, 0);
        p.toggle_output(0, 0);
        assert!(p.apply(&mut e));
        let pla = &e.session.circuit.component(id).unwrap().pla;
        assert_eq!(pla.input(0, 0), PlaInput::Inverted);
        assert!(pla.output(0, 0));
        e.undo();
        assert_eq!(e.session.project, before)
    }
    #[test]
    fn document_replacement_rejects_late_analysis_with_reused_ids() {
        let (e, _) = fixture(Kind::Rom);
        let p = &e.session.project;
        let mut s = DialogState::default();
        for _ in 0..2 {
            assert!(
                !s.analysis
                    .request(p, p.main, false, &s.expressions, &mut s.generator)
            );
            s.analysis_snapshot = Some(generation::AnalysisSnapshot::new(p));
            let request = s.take_analysis().unwrap();
            let serial = request.serial;
            assert_eq!(request.project.as_ref(), p);
            assert!(!request.cancelled());
            assert!(s.analysis.analysis_pending(serial));
            s.reset();
            assert!(request.cancelled());
            assert!(!s.analysis.analysis_pending(serial))
        }
    }

    #[test]
    fn dialog_lifetime_preserves_category_and_invalidates_old_scans() {
        use slew_editor::settings::registry::Category;
        let mut m = WorkspaceState::default();
        let mut s = DialogState::default();
        assert!(!s.open());
        assert!(s.open_page(&mut m, Dialog::Settings, false));
        s.settings.set_category(Category::Files);
        s.typing(&mut m, Input::Query, "recovery");
        assert!(s.open() && !s.trap_buttons());
        assert_eq!(s.settings.query, "recovery");
        s.present_host(HostDialog::Picker(Picker::new(
            Mode::Open,
            PathBuf::new(),
            "",
        )));
        let scan = s.scan;
        assert!(s.trap_buttons());
        s.typing(&mut m, Input::Path, "chip.lrs");
        assert_eq!(s.picker().unwrap().filename, "chip.lrs");
        assert!(!s.respond(Response::Wait));
        assert!(s.respond(Response::Cancel));
        assert!(s.open() && !s.trap_buttons());
        s.reset();
        assert!(!s.open() && s.responses.is_empty());
        assert_ne!(s.scan, scan);
        assert!(s.settings.query.is_empty());
        assert_eq!(s.settings.category, Category::Files);
    }
    #[test]
    fn capture_records_only_changes_and_stops_on_host_dialog() {
        let mut s = DialogState::default();
        let mods = KeyModifiers {
            alt: true,
            ..Default::default()
        };
        assert!(!s.record_modifiers(mods));
        s.settings.bindings.capture = Some(slew_editor::shortcuts::Command::Save);
        assert!(s.record_modifiers(mods));
        assert!(!s.record_modifiers(mods));
        s.present_host(HostDialog::Unsaved);
        assert!(s.settings.bindings.capture.is_none());
    }
}
