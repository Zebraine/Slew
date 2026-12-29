use super::*;

#[derive(Default)]
pub struct Ring {
    stops: std::cell::RefCell<Vec<Stop>>,
    pub active: Option<Stop>,
    issue: Option<usize>,
}
#[derive(Clone, PartialEq)]
pub enum Stop {
    Respond(Response),
    Field(Input),
    Preview(preview::Op),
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
        let active = match dialog {
            HostDialog::Recovery(r) if matches!(r.state, SnapshotState::Available { .. }) => {
                Some(Stop::Respond(Response::Recover))
            }
            HostDialog::Recovery(r) => Some(Stop::Copy(
                r.error
                    .clone()
                    .unwrap_or_else(|| tr("Damaged recovery snapshot").into()),
            )),
            d if d.picker().is_some() => None,
            _ => Some(Stop::Respond(Response::Cancel)),
        };
        Self {
            active,
            ..Default::default()
        }
    }
}

pub enum Step {
    Ignore,
    Handled,
    Focus(Stop),
    Dispatch(Event),
}
impl Ring {
    /// Rebuild in visual order each frame. Focus follows the control, not its position.
    pub fn begin_frame(&self) {
        self.stops.borrow_mut().clear();
    }
    pub fn register_field(&self, input: Input) {
        self.stops.borrow_mut().push(Stop::Field(input));
    }
    pub fn register(&self, event: &Event, editing: bool) -> bool {
        let stop = match event {
            Event::Respond(r) => Stop::Respond(r.clone()),
            Event::Settings(settings::Op::Copy(path)) => Stop::Copy(path.clone()),
            Event::Preview(z) => Stop::Preview(*z),
            Event::NextError => Stop::NextError,
            Event::Memory(memory::Op::Cancel) | Event::Close => Stop::Keep,
            Event::Memory(memory::Op::Write(slew_editor::memory::Edit::Clear)) => Stop::Clear,
            Event::Pla(pla::Op::Discard) => Stop::Discard,
            Event::Picker(op) => Stop::Picker(op.clone()),
            _ => return false,
        };
        let active = !editing && self.active.as_ref() == Some(&stop);
        self.stops.borrow_mut().push(stop);
        active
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
            return if tab { Step::Handled } else { Step::Ignore };
        }
        let pos = stops.iter().position(|v| Some(v) == current.as_ref());
        if tab || matches!(k, "left" | "right") {
            let prev = k == "left" || k == "iso_left_tab" || tab && shift;
            let index = if prev {
                (pos.unwrap_or_default() + n - 1) % n
            } else {
                pos.map_or(0, |i| (i + 1) % n)
            };
            let next = stops[index].clone();

            self.active = Some(next.clone());
            return Step::Focus(next);
        }
        if !matches!(k, "enter" | "space") || pos.is_none() {
            return Step::Ignore;
        }
        drop(stops);
        let event = match current {
            Some(Stop::Respond(r)) => Event::Respond(r),
            Some(Stop::Copy(path)) => Event::Settings(settings::Op::Copy(path)),
            Some(Stop::NextError) => Event::NextError,
            Some(Stop::Keep) => Event::Close,
            Some(Stop::Clear) => Event::Memory(memory::Op::Write(slew_editor::memory::Edit::Clear)),
            Some(Stop::Discard) => Event::Pla(pla::Op::Discard),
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
        camera: slew_editor::Camera,
    ) -> Option<Self> {
        use slew_editor::{FileAction, PluginImportTarget};
        let dialog = if action == FileAction::ExportImage {
            HostDialog::ExportPreview(ExportPreview::new(camera, m.settings.show_grid))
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
        ring.register(&Event::Respond(Response::Cancel), false);
        ring.register(&Event::Respond(Response::Save), false);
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
        assert!(matches!(ring.step("space", false, None), Step::Ignore));
    }
    #[test]
    fn recovery_copy_focus_survives_preceding_controls() {
        let mut ring = Ring::new(&HostDialog::Recovery(RecoveryView {
            state: slew_editor::SnapshotState::Damaged,
            error: Some("details".into()),
            ..Default::default()
        }));
        let copy = Event::Settings(settings::Op::Copy("details".into()));
        assert!(ring.register(&copy, false));
        ring.begin_frame();
        ring.register_field(Input::Name);
        assert!(ring.register(&copy, false));
        assert!(matches!(
            ring.step("enter", false, None),
            Step::Dispatch(Event::Settings(settings::Op::Copy(text))) if text == "details"
        ));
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
