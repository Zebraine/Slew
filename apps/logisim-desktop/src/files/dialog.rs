use super::{Mode, Picker};
use logisim_editor::i18n::tr;
use logisim_editor::memory::MemoryImportTarget;
use logisim_ui_gpui::dialogs::{HostDialog, PluginRow, Preview};
use std::path::PathBuf;
pub(super) enum Dialog {
    Recovery {
        cli: Option<PathBuf>,
        view: logisim_editor::RecoveryView,
    },
    Plugins(Box<crate::plugins::Resolution>),
    PluginPicker {
        picker: Picker,
        resolution: Box<crate::plugins::Resolution>,
        index: usize,
    },
    Picker(Picker),
    MemoryPicker {
        picker: Picker,
        target: Box<MemoryImportTarget>,
    },
    PluginImportPicker {
        picker: Picker,
        target: Box<logisim_editor::PluginImportTarget>,
    },
    Unsaved(super::NextDocument),
    ReplaceCopy {
        path: PathBuf,
        bytes: Vec<u8>,
        format: logisim_file::ProjectFormat,
    },
    ConfirmLegacy(PathBuf),
    Replace {
        format: logisim_file::ProjectFormat,
        path: PathBuf,
        bytes: Vec<u8>,
    },
    PrintPreview(Preview),
    Printing(super::print::Job),
    ReplaceImage(super::image::ImageTarget),
    ImageMessage {
        title: &'static str,
        body: String,
    },
    ReplaceSettings {
        path: PathBuf,
        bytes: Vec<u8>,
    },
    ImportSettings {
        path: PathBuf,
        settings: Box<crate::preferences::ValidatedSettings>,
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
impl Dialog {
    pub(super) fn is_image(&self) -> bool {
        matches!(
            self,
            Self::Picker(p) if p.mode== Mode::ExportImage)
            || matches!(
                self,
                Self::PrintPreview(_)
                    | Self::Printing(_)
                    | Self::ReplaceImage(_)
                    | Self::ImageMessage { .. }
            )
    }
    pub(super) fn is_settings(&self) -> bool {
        matches!(
            self,
            Self::Picker(p) if matches!(p.mode,Mode::Settings(_) | Mode::Directory))
            || matches!(
                self,
                Self::ReplaceSettings { .. }
                    | Self::ImportSettings { .. }
                    | Self::SettingsMessage { .. }
            )
    }

    // The view edits a copy. Validated bytes, job handles and continuations stay here.
    pub(super) fn presentation(&self) -> HostDialog {
        use HostDialog as H;
        fn rows(resolution: &crate::plugins::Resolution) -> Vec<PluginRow> {
            resolution
                .rows
                .iter()
                .map(|r| PluginRow {
                    source: r.source.clone(),
                    location: r.location.clone(),
                    error: r.error.clone(),
                    fallback: r.found.clone().filter(|_| r.from_directory),
                    changed: false,
                })
                .collect()
        }
        match self {
            Self::Recovery { view, .. } => H::Recovery(view.clone()),
            Self::Plugins(resolution) => H::Plugins(rows(resolution)),
            Self::PluginPicker {
                picker,
                index,
                resolution,
            } => H::PluginPicker {
                picker: picker.clone(),
                index: *index,
                rows: rows(resolution),
            },
            Self::Picker(p) => H::Picker(p.clone()),
            Self::MemoryPicker { picker, target } => H::MemoryPicker {
                picker: picker.clone(),
                target: target.clone(),
            },
            Self::PluginImportPicker { picker, target } => H::PluginImportPicker {
                picker: picker.clone(),
                target: target.clone(),
            },
            Self::Unsaved(target) => H::Unsaved {
                restart: matches!(target, super::NextDocument::Restart),
            },
            Self::ReplaceCopy { path, .. } => H::ReplaceCopy(path.clone()),
            Self::ConfirmLegacy(path) => H::ConfirmLegacy(path.clone()),
            Self::Replace { path, .. } => H::Replace(path.clone()),
            Self::PrintPreview(preview) => H::PrintPreview(preview.clone()),
            Self::Printing(_) => H::Printing {
                progress: 0,
                cancelling: false,
            },
            Self::ReplaceImage(t) => H::ReplaceImage(t.path.clone()),
            Self::ImageMessage { title, body } => H::ImageMessage {
                title,
                body: body.clone(),
            },
            Self::ReplaceSettings { path, .. } => H::ReplaceSettings(path.clone()),
            Self::ImportSettings { path, settings } => H::ImportSettings {
                path: path.clone(),
                requests_wasmtime: settings.requests_wasmtime(),
            },
            Self::SettingsMessage { title, body } => H::SettingsMessage {
                title,
                body: body.clone(),
            },
            Self::Message { title, body } => H::Message {
                title: title.clone(),
                body: body.clone(),
            },
        }
    }

    pub(super) fn accept_edits(&mut self, view: HostDialog) {
        match (self, view) {
            (Self::Picker(p), HostDialog::Picker(edited)) => *p = edited,
            (Self::Plugins(resolution), HostDialog::Plugins(rows)) => {
                for (row, edit) in resolution.rows.iter_mut().zip(rows) {
                    if edit.changed {
                        row.location = edit.location;
                        row.loaded = None;
                        row.found = None;
                        row.from_directory = false;
                        row.error =
                            Some(tr("Location changed; Check or Confirm to validate.").into());
                    }
                }
            }
            _ => {}
        }
    }
}
