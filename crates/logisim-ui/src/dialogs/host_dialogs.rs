//! Dialogs carry display data and immutable targets. The host retains any
//! pending transaction (validated bytes, write guard, plugin store).
use super::*;
use logisim_core::plugin::PluginSource;
use logisim_editor::{PluginImportTarget, RecoveryView, SnapshotState, memory::MemoryImportTarget};
use std::path::PathBuf;

pub struct PluginRow {
    pub source: PluginSource,
    pub location: String,
    pub error: Option<String>,
    pub fallback: Option<PathBuf>,
    pub changed: bool,
}
impl PluginRow {
    pub(super) fn edit(&mut self, text: &str) {
        if self.location != text {
            self.location = text.into();
            self.changed = true;
            self.error = None;
            self.fallback = None;
        }
    }
}

pub enum HostDialog {
    Recovery(RecoveryView),
    Plugins(Vec<PluginRow>),
    PluginPicker {
        picker: Picker,
        index: usize,
        rows: Vec<PluginRow>,
    },
    Picker(Picker),
    MemoryPicker {
        picker: Picker,
        target: Box<MemoryImportTarget>,
    },
    PluginImportPicker {
        picker: Picker,
        target: Box<PluginImportTarget>,
    },
    Unsaved,
    ConfirmLegacy(PathBuf),
    Replace(PathBuf),
    ExportPreview(ExportPreview),
    ReplaceImage(PathBuf),
    ImageMessage {
        title: &'static str,
        body: String,
    },
    ReplaceSettings(PathBuf),
    ImportSettings {
        path: PathBuf,
    },
    SettingsMessage {
        title: &'static str,
        body: String,
    },
    Message {
        title: String,
        body: String,
    },
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Response {
    Captured(Result<Vec<u8>, String>),
    Import,
    Recover,
    ConfirmPlugins,
    BrowsePlugin(usize),
    CheckPlugin(usize),
    CheckAll,
    Wait,
    Cancel,
    Save,
    Discard,
    Replace,
    Pick(PathBuf),
}
impl HostDialog {
    pub fn partial_import(report: &str) -> Self {
        Self::Message {
            title: tr("Imported supported content only").into(),
            body: tf!(
                "The original file is protected. To keep the imported subset, use Save As and choose Legacy Logisim (*.circ) for a separate file.\n\n{}",
                report
            ),
        }
    }
    pub fn external_conflict() -> Self {
        let message = "The destination changed, cannot be read, or needs overwrite confirmation. Use Save As and choose the file again.";
        Self::Message {
            title: tr("File operation failed").into(),
            body: tr(message).into(),
        }
    }
    pub fn picker(&self) -> Option<&Picker> {
        match self {
            Self::Picker(p)
            | Self::PluginPicker { picker: p, .. }
            | Self::MemoryPicker { picker: p, .. }
            | Self::PluginImportPicker { picker: p, .. } => Some(p),
            _ => None,
        }
    }
    pub(super) fn picker_mut(&mut self) -> Option<&mut Picker> {
        match self {
            Self::Picker(p)
            | Self::PluginPicker { picker: p, .. }
            | Self::MemoryPicker { picker: p, .. }
            | Self::PluginImportPicker { picker: p, .. } => Some(p),
            _ => None,
        }
    }
    pub fn suspends_simulation(&self) -> bool {
        !matches!(
            self,
            Self::ExportPreview(_)
                | Self::ReplaceImage(_)
                | Self::ImageMessage { .. }
                | Self::ReplaceSettings(_)
                | Self::ImportSettings { .. }
                | Self::SettingsMessage { .. }
        ) && !self.picker().is_some_and(|p| {
            matches!(
                p.mode,
                Mode::Directory | Mode::Settings(_) | Mode::ExportImage
            )
        })
    }
    pub fn escape(&self) -> Option<Response> {
        // Startup must wait for an explicit choice. Do not lose the
        // recovery slot or release the close guard on a repeated Escape.
        (!matches!(self, Self::Recovery(_))).then_some(Response::Cancel)
    }
}
impl GpuiWorkspace {
    /// Route a host-approved action after dirty checks and path binding.
    /// Save here means the project needs a new path. Direct saves stay in
    /// the host. A false result leaves the action with the host.
    pub fn present_file(
        &mut self,
        action: FileAction,
        directory: PathBuf,
        suggested: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let dialog = if action == FileAction::ExportImage {
            HostDialog::ExportPreview(self.export_preview(cx))
        } else {
            let Some(mode) = Mode::from_action(action) else {
                return false;
            };
            let picker = Picker::new(mode, directory, suggested);
            let m = self.model.read(cx);
            match action {
                FileAction::ImportMemory => {
                    let Some(target) = m.editor.memory_import_target() else {
                        return false;
                    };
                    HostDialog::MemoryPicker {
                        picker,
                        target: Box::new(target),
                    }
                }
                FileAction::ImportPlugin { component, import } => {
                    let Some(target) = PluginImportTarget::capture(
                        &m.editor.session,
                        &m.editor.simulation.view,
                        &m.libraries,
                        component,
                        import,
                    ) else {
                        return false;
                    };
                    HostDialog::PluginImportPicker {
                        picker,
                        target: Box::new(target),
                    }
                }
                _ => HostDialog::Picker(picker),
            }
        };
        self.present_host(dialog, w, cx);
        true
    }
    pub fn present_host(&mut self, dialog: HostDialog, w: &mut Window, cx: &mut Context<Self>) {
        self.finish_edit(w, cx);
        self.panels.stop_capture();
        self.panels.clear_preview(w);
        self.panels.preview = matches!(dialog, HostDialog::ExportPreview(_))
            .then(|| Box::new(crate::view::LiveCanvas::new(self.preview_sink(w))));
        self.panels.pan = Default::default();
        self.panels.ring = logisim_editor::i18n::with_language(self.settings(cx).language, || {
            host_controls::Ring::new(&dialog)
        });
        self.panels.page_scroll = gpui::ScrollHandle::new();
        self.panels.picker_list = Default::default();
        self.panels.host = Some(dialog);
        self.panels.scan = self.panels.scan.wrapping_add(1);
        self.restore_focus(w, cx);
        if self.panels.picker().is_some() {
            self.picker_action(picker::Op::Refresh, w, cx)
        }
    }
    pub(super) fn respond(&mut self, r: Response, w: &mut Window, cx: &mut Context<Self>) {
        if r == Response::Wait {
            return;
        }
        let Some(dialog) = self.panels.host.take() else {
            return;
        };
        self.panels.clear_preview(w);
        self.panels.pan = Default::default();
        self.panels.responses.push((dialog, r));
        self.edit = None;
        self.restore_focus(w, cx)
    }
}
impl Ui<'_> {
    pub(super) fn host_view(&self, dialog: &HostDialog) -> Div {
        use HostDialog::*;
        let s = self.skin;
        let cancel = |k| self.btn(k, true, Event::Respond(Response::Cancel));
        let confirm = |k, r| self.primary(k, true, Event::Respond(r));
        let path_card = |path: &std::path::Path| {
            let full = path.to_string_lossy();
            self.stack()
                .child(
                    div()
                        .child(
                            path.file_name()
                                .unwrap_or_default()
                                .to_string_lossy()
                                .to_string(),
                        )
                        .font_weight(gpui::FontWeight::SEMIBOLD),
                )
                .child(self.copy_line(&full))
        };
        let mut footer = self.line();
        let mut b = column().gap(s.gap());
        let title = match dialog {
            Picker(p)
            | MemoryPicker { picker: p, .. }
            | PluginPicker { picker: p, .. }
            | PluginImportPicker { picker: p, .. } => return self.picker_view(p),
            Recovery(r) => {
                b = b
                    .child(self.recovery_details(r))
                    .child(self.note(tr("Discard deletes the recovery copy.")));
                if let SnapshotState::Available {
                    source: Some(source),
                    ..
                } = &r.state
                {
                    b = b.child(path_card(std::path::Path::new(source)))
                } else if !matches!(r.state, SnapshotState::Available { .. }) {
                    let detail = r
                        .error
                        .clone()
                        .unwrap_or_else(|| tr("Damaged recovery snapshot").into());
                    b = b.child(self.btn(
                        "Copy details",
                        true,
                        Event::Settings(settings::Op::Copy(detail)),
                    ));
                }
                footer = footer
                    .child(self.button(
                        tr("Discard"),
                        Button::Danger,
                        true,
                        Action::Panel(Event::Respond(Response::Discard)),
                    ))
                    .child(div().flex_1())
                    .child(self.primary(
                        "Recover",
                        matches!(r.state, SnapshotState::Available { .. }),
                        Event::Respond(Response::Recover),
                    ));
                tr("Recover unsaved changes?")
            }
            Plugins(rows) => {
                let help = "Choose missing plugin locations. Confirm can continue with static graphics for unresolved components.";
                let pending = rows.iter().filter(|p| p.changed).count();
                let errors = rows
                    .iter()
                    .filter(|p| !p.changed && p.error.is_some())
                    .count();
                b = b.child(
                    self.stack().child(tr(help)).child(
                        self.line()
                            .child(tf!(
                                "{} ready · {} unverified · {} unresolved",
                                rows.len() - pending - errors,
                                pending,
                                errors
                            ))
                            .child(self.btn("Next error", errors > 0, Event::NextError))
                            .child(self.btn(
                                "Check all",
                                !rows.is_empty(),
                                Event::Respond(Response::CheckAll),
                            )),
                    ),
                );
                for (i, p) in rows.iter().enumerate() {
                    let mut card =
                        self.section(format!("{} {}", p.source.plugin, p.source.version));
                    for path in [&p.source.path, &p.source.fallback] {
                        if !path.is_empty() {
                            card = card.child(self.copy_line(path))
                        }
                    }
                    card = card.child(
                        self.line()
                            .child(self.field(Input::Location(i), &p.location, 4096))
                            .child(self.btn(
                                "Browse…",
                                true,
                                Event::Respond(Response::BrowsePlugin(i)),
                            ))
                            .child(self.btn(
                                "Check",
                                true,
                                Event::Respond(Response::CheckPlugin(i)),
                            )),
                    );
                    if p.changed {
                        card = card
                            .child(self.note(tr("Location changed; Check or Confirm to validate.")))
                    } else if let Some(e) = &p.error {
                        card = card.child(self.warning(e))
                    } else {
                        card = card.child(label(tr("Plugin ready")));
                        if let Some(path) = &p.fallback {
                            card = card
                                .child(tr("Confirm to use this plugin path in the project."))
                                .child(self.copy_line(&path.to_string_lossy()))
                        }
                    }
                    b = b.child(card)
                }
                footer = footer
                    .child(cancel("Cancel"))
                    .child(confirm("Confirm", Response::ConfirmPlugins));
                tr("Locate circuit plugins")
            }
            Unsaved => {
                b = b
                    .child(if let Some(path) = &self.ws.document.path {
                        path_card(path)
                    } else {
                        label(&self.ws.document.title)
                    })
                    .child(tr("This project has unsaved changes."));
                footer = footer
                    .child(self.button(
                        tr("Discard changes"),
                        Button::Danger,
                        true,
                        Action::Panel(Event::Respond(Response::Discard)),
                    ))
                    .child(div().flex_1())
                    .child(cancel("Cancel"))
                    .child(confirm("Save", Response::Save));
                tr("Save changes?")
            }
            ConfirmLegacy(path) => {
                b = b
                    .child(path_card(path))
                    .child(self.note(tr(picker::LEGACY_WARNING)));
                footer = footer
                    .child(cancel("Cancel"))
                    .child(confirm("Save", Response::Save));
                tr("Save as Legacy .circ?")
            }
            Replace(path) | ReplaceSettings(path) | ReplaceImage(path) => {
                b = b.child(path_card(path));
                footer = footer
                    .child(self.button(
                        tr("Replace"),
                        Button::Danger,
                        true,
                        Action::Panel(Event::Respond(Response::Replace)),
                    ))
                    .child(div().flex_1())
                    .child(cancel("Cancel"));
                tr("Replace existing file?")
            }
            ExportPreview(p) => return self.preview_view(p),
            ImportSettings { path } => {
                b = b.child(path_card(path));
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                b = b.child(tf!(
                    "Replace your current preferences with the settings in {}? Your circuit, recent projects, window and panel layout are preserved.",
                    name
                ));
                footer = footer
                    .child(cancel("Cancel"))
                    .child(confirm("Import settings", Response::Import));
                tr("Import settings?")
            }
            Message { title, body } => {
                b = b.child(body.clone());
                footer = footer.child(cancel("Close"));
                title
            }
            ImageMessage { title, body } | SettingsMessage { title, body } => {
                b = b.child(body.clone());
                footer = footer.child(cancel("Close"));
                tr(title)
            }
        };
        self.frame(title, b, footer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn escape_never_confirms_or_discards() {
        for d in [
            HostDialog::Unsaved,
            HostDialog::ConfirmLegacy("target.circ".into()),
            HostDialog::external_conflict(),
            HostDialog::partial_import("test"),
            HostDialog::Plugins(vec![]),
        ] {
            assert!(d.suspends_simulation());
            assert_eq!(d.escape(), Some(Response::Cancel))
        }
        let recovery = HostDialog::Recovery(RecoveryView::default());
        assert_eq!(recovery.escape(), None);
        for d in [
            HostDialog::Picker(Picker::new(Mode::Directory, PathBuf::new(), "")),
            HostDialog::ReplaceSettings("settings.json".into()),
            HostDialog::ReplaceImage("view.png".into()),
        ] {
            assert!(!d.suspends_simulation());
            assert_eq!(d.escape(), Some(Response::Cancel))
        }
    }
}
