use super::*;

#[derive(Default)]
pub struct Ring {
    stops: std::cell::RefCell<Vec<(Stop, String)>>,
    pub active: Option<Stop>,
    issue: Option<usize>,
    library_confirmation: bool,
}
#[derive(Clone, PartialEq)]
pub enum Stop {
    Dismiss,
    Listing,
    Respond(Response),
    Field(Input),
    Preview(preview::Op),
    Generation(generation::Op),
    NextError,
    Keep,
    Discard,
    Clear,
    Copy(String),
    Picker(picker::Op),
}
impl Ring {
    pub fn new(dialog: &HostDialog) -> Self {
        use slew_editor::SnapshotState;
        let library_confirmation = matches!(dialog, HostDialog::Libraries(m) if m.guard.is_some());
        let active = match dialog {
            HostDialog::Recovery(r) if matches!(r.state, SnapshotState::Available { .. }) => {
                Some(Stop::Respond(Response::Recover))
            }
            HostDialog::Recovery(r) => Some(Stop::Copy(
                r.error
                    .clone()
                    .unwrap_or_else(|| tr("Damaged recovery snapshot").into()),
            )),
            _ if library_confirmation => Some(Stop::Respond(Response::Cancel)),
            d if d.picker().is_some() => None,
            HostDialog::Unsaved
            | HostDialog::ConfirmLegacy(_)
            | HostDialog::Replace(_)
            | HostDialog::ReplaceImage(_)
            | HostDialog::ReplaceSettings(_)
            | HostDialog::ImportSettings { .. }
            | HostDialog::Plugins(_) => Some(Stop::Respond(Response::Cancel)),
            _ => Some(Stop::Dismiss),
        };
        Self {
            active,
            library_confirmation,
            ..Default::default()
        }
    }
}

pub enum Step {
    Ignore,
    Handled,
    Dismiss,
    Focus(Stop),
    Dispatch(Event),
}
impl Ring {
    /// Rebuild in visual order each frame. Focus follows the control, not its position.
    pub fn begin_frame(&self) {
        self.stops.borrow_mut().clear();
    }
    pub fn register_stop(&self, id: &str, stop: Stop) {
        self.stops.borrow_mut().push((stop, id.to_owned()));
    }
    pub fn register(&self, id: &str, event: &Event) {
        let stop = match event {
            Event::Respond(r) => Stop::Respond(r.clone()),
            Event::Settings(settings::Op::Copy(path)) => Stop::Copy(path.clone()),
            Event::Generation(op) => Stop::Generation(*op),
            Event::Preview(z) => Stop::Preview(*z),
            Event::NextError => Stop::NextError,
            Event::Memory(memory::Op::Cancel) | Event::Close => Stop::Keep,
            Event::Memory(memory::Op::Write(slew_editor::memory::Edit::Clear)) => Stop::Clear,
            Event::Pla(pla::Op::Discard) => Stop::Discard,
            Event::Picker(op) => Stop::Picker(op.clone()),
            _ => return,
        };
        self.register_stop(id, stop);
    }
    /// Repeated row actions have local widget keys. Keep the row scope
    /// with the semantic command when moving native focus.
    pub fn target(&self) -> Option<(String, String)> {
        let active = self.active.as_ref()?;
        let stops = self.stops.borrow();
        let (_, key) = stops.iter().find(|(s, _)| s == active)?;
        let scope = match active {
            Stop::Respond(Response::Library(
                libraries::Op::ToggleRepository(i) | libraries::Op::RefreshRepository(i),
            )) => libraries::Repository::widget_key(*i),
            Stop::Respond(Response::Library(op))
                if !self.library_confirmation
                    && let Some(token) = op.row() =>
            {
                token.widget_key()
            }
            _ => "dialog".into(),
        };
        Some((scope, key.clone()))
    }
    pub fn step(&mut self, k: &str, shift: bool, field: Option<Input>) -> Step {
        let tab = matches!(k, "tab" | "iso_left_tab");
        if !tab && field.is_some() {
            return Step::Ignore;
        }
        let current = field.map(Stop::Field).or_else(|| self.active.clone());
        let stops = self.stops.borrow();
        let n = stops.len();
        if n == 0 {
            return if tab || current.is_some() && matches!(k, "enter" | "space") {
                Step::Handled
            } else {
                Step::Ignore
            };
        }
        let pos = stops.iter().position(|(v, _)| Some(v) == current.as_ref());
        if tab || matches!(k, "left" | "right") {
            let prev = k == "left" || k == "iso_left_tab" || tab && shift;
            let index = if prev {
                (pos.unwrap_or_default() + n - 1) % n
            } else {
                pos.map_or(0, |i| (i + 1) % n)
            };
            let next = stops[index].0.clone();

            self.active = Some(next.clone());
            return Step::Focus(next);
        }
        if !matches!(k, "enter" | "space") || current.is_none() {
            return Step::Ignore;
        }
        if pos.is_none() {
            // A disappearing or disabled button must not fall through to
            // the picker's default action on the same key press.
            return Step::Handled;
        }
        drop(stops);
        // Destructive operations require an explicit click or Space, even
        // when a repeat of Enter lands on a newly opened confirmation.
        if k == "enter"
            && matches!(
                current,
                Some(
                    Stop::Clear
                        | Stop::Generation(generation::Op::Confirm | generation::Op::Revert)
                        | Stop::Discard
                        | Stop::Respond(
                            Response::Discard
                                | Response::Replace
                                | Response::Import
                                | Response::Bundle(bundle::Op::Import | bundle::Op::Export)
                                | Response::Library(
                                    libraries::Op::Apply
                                        | libraries::Op::Detach(_)
                                        | libraries::Op::Remove(_)
                                        | libraries::Op::DiscardClose
                                        | libraries::Op::Discard
                                        | libraries::Op::Confirm
                                        | libraries::Op::Download(_)
                                        | libraries::Op::Delete(_)
                                        | libraries::Op::Commit
                                )
                        )
                )
            )
        {
            return Step::Handled;
        }
        let event = match current {
            Some(Stop::Dismiss) => return Step::Dismiss,
            Some(Stop::Respond(r)) => Event::Respond(r),
            Some(Stop::Copy(path)) => Event::Settings(settings::Op::Copy(path)),
            Some(Stop::NextError) => Event::NextError,
            Some(Stop::Keep) => Event::Close,
            Some(Stop::Clear) => Event::Memory(memory::Op::Write(slew_editor::memory::Edit::Clear)),
            Some(Stop::Discard) => Event::Pla(pla::Op::Discard),
            Some(Stop::Generation(op)) => Event::Generation(op),
            Some(Stop::Preview(z)) => Event::Preview(z),
            Some(Stop::Picker(op)) => Event::Picker(op),
            _ => return Step::Ignore,
        };
        Step::Dispatch(event)
    }
    pub fn next_error_index(&mut self, rows: &[PluginRow]) -> Option<usize> {
        let start = self.issue.map_or(0, |i| i + 1);
        let i = (0..rows.len())
            .map(|i| (i + start) % rows.len())
            .find(|&i| rows[i].error.is_some())?;
        self.issue = Some(i);
        self.active = None;
        Some(i)
    }
}
impl DialogState {
    pub fn next_error(&mut self) -> Option<(usize, String)> {
        let Some(HostDialog::Plugins(rows)) = &self.host else {
            return None;
        };
        let index = self.ring.next_error_index(rows)?;
        Some((index, rows[index].location.clone()))
    }

    pub fn present_host(&mut self, dialog: HostDialog) {
        self.stop_capture();
        self.pan = Default::default();
        self.ring = Ring::new(&dialog);
        self.host = Some(dialog);
        self.scan = self.scan.wrapping_add(1);
    }
    pub fn respond(&mut self, r: Response) -> bool {
        if r == Response::Wait {
            return false;
        }
        let Some(dialog) = self.host.take() else {
            return false;
        };
        self.pan = Default::default();
        self.responses.push((dialog, r));
        true
    }
}
impl HostDialog {
    pub fn for_file(
        m: &crate::WorkspaceState,
        action: slew_editor::FileAction,
        directory: PathBuf,
        suggested: &str,
        preview: impl FnOnce() -> ExportPreview,
    ) -> Option<Self> {
        use slew_editor::{FileAction, PluginImportTarget};
        let dialog = if action == FileAction::ExportImage {
            HostDialog::ExportPreview(Box::new(preview()))
        } else {
            let mode = Mode::from_action(action)?;
            let picker = Picker::new(mode, directory, suggested);
            match action {
                FileAction::ImportMemory => {
                    let target = m.editor.memory_import_target()?;
                    HostDialog::MemoryPicker {
                        picker,
                        target: Box::new(target),
                    }
                }
                FileAction::ImportPlugin { component, import } => {
                    let target = PluginImportTarget::capture(
                        &m.editor.session,
                        &m.editor.simulation.view,
                        &m.libraries,
                        component,
                        import,
                    )?;
                    HostDialog::PluginImportPicker {
                        picker,
                        target: Box::new(target),
                    }
                }
                _ => HostDialog::Picker(picker),
            }
        };
        Some(dialog)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ring_wraps_and_dispatches_only_current_stops() {
        let mut ring = Ring::new(&HostDialog::Unsaved);
        ring.register("cancel", &Event::Respond(Response::Cancel));
        ring.register("save", &Event::Respond(Response::Save));
        for (key, back, response) in [
            ("tab", false, Response::Save),
            ("right", false, Response::Cancel),
            ("left", false, Response::Save),
            ("tab", true, Response::Cancel),
        ] {
            assert!(
                matches!(ring.step(key,back,None),Step::Focus(Stop::Respond(r)) if r==response)
            );
        }
        assert!(matches!(
            ring.step("enter", false, None),
            Step::Dispatch(Event::Respond(Response::Cancel))
        ));
        ring.begin_frame();
        assert!(matches!(ring.step("space", false, None), Step::Handled));
    }
    #[test]
    fn recovery_copy_focus_survives_preceding_controls() {
        let mut ring = Ring::new(&HostDialog::Recovery(RecoveryView {
            state: slew_editor::SnapshotState::Damaged,
            error: Some("details".into()),
            ..Default::default()
        }));
        let copy = Event::Settings(settings::Op::Copy("details".into()));
        ring.register("copyDetails", &copy);
        assert_eq!(ring.target().unwrap().1, "copyDetails");
        ring.begin_frame();
        ring.register_stop("dismiss", Stop::Dismiss);
        ring.register("copyDetails", &copy);
        assert_eq!(ring.target().unwrap().1, "copyDetails");
        assert!(matches!(
            ring.step("enter", false, None),
            Step::Dispatch(Event::Settings(settings::Op::Copy(text))) if text == "details"
        ));
    }
    #[test]
    fn dismiss_and_cancel_are_distinct_and_enter_cannot_replace() {
        let mut ring = Ring::new(&HostDialog::Replace("file.lrs".into()));
        ring.register_stop("dismiss", Stop::Dismiss);
        ring.register("cancel", &Event::Respond(Response::Cancel));
        ring.register("replace", &Event::Respond(Response::Replace));
        assert_eq!(ring.target().unwrap().1, "cancel");
        assert!(matches!(
            ring.step("tab", true, None),
            Step::Focus(Stop::Dismiss)
        ));
        assert!(matches!(ring.step("enter", false, None), Step::Dismiss));
        ring.step("tab", true, None);
        assert_eq!(ring.target().unwrap().1, "replace");
        assert!(matches!(ring.step("enter", false, None), Step::Handled));
        assert!(matches!(
            ring.step("space", false, None),
            Step::Dispatch(Event::Respond(Response::Replace))
        ));
        ring.begin_frame();
        ring.register_stop("dismiss", Stop::Dismiss);
        assert!(ring.target().is_none());
        assert!(matches!(ring.step("space", false, None), Step::Handled));
    }

    #[test]
    fn next_error_skips_resolved_plugins_and_wraps() {
        let mut ring = Ring::default();
        let mut rows = [true, false, true].map(|failed| PluginRow {
            source: PluginSource {
                plugin: "test".into(),
                version: "1".into(),
                path: "p.wasm".into(),
                fallback: String::new(),
            },
            error: failed.then(|| "missing".into()),
            location: String::new(),
            fallback: None,
            changed: false,
        });
        for i in [0, 2, 0] {
            assert_eq!(ring.next_error_index(&rows), Some(i))
        }
        for row in &mut rows {
            row.edit("new.wasm")
        }
        assert_eq!(ring.next_error_index(&rows), None);
    }
}
