use super::{Mode, Picker};
use crate::dialogs::{ExportPreview, HostDialog, PluginRow};
use slew_editor::memory::MemoryImportTarget;
use std::path::PathBuf;
pub(super) enum Dialog {
    Bundle(Box<super::loading::Transfer>),
    BundlePicker(Picker, Box<super::loading::Transfer>),
    Libraries(Box<crate::dialogs::libraries::Manager>),
    LibraryPicker(
        Picker,
        Box<crate::dialogs::libraries::Manager>,
        crate::dialogs::libraries::Op,
    ),
    Recovery {
        cli: Option<PathBuf>,
        view: slew_editor::RecoveryView,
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
        target: Box<slew_editor::PluginImportTarget>,
    },
    MemoryExport {
        picker: Picker,
        bytes: Vec<u8>,
    },
    ReplaceMemory {
        target: super::image::ExportTarget,
        bytes: Vec<u8>,
    },
    Unsaved(super::NextDocument),
    ConfirmLegacy(PathBuf),
    Replace {
        format: slew_file::ProjectFormat,
        path: PathBuf,
        bytes: Vec<u8>,
    },
    ExportPreview(Option<Box<ExportPreview>>),
    ImagePicker {
        picker: Picker,
        preview: Box<ExportPreview>,
        png: Vec<u8>,
    },
    ReplaceImage {
        preview: Box<ExportPreview>,
        target: super::image::ExportTarget,
        png: Vec<u8>,
    },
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
            Self::ExportPreview(_)
                | Self::ImagePicker { .. }
                | Self::ReplaceImage { .. }
                | Self::ImageMessage { .. }
        )
    }
    pub(super) fn is_settings(&self) -> bool {
        matches!(
            self,
            Self::Picker(p) if matches!(p.mode,Mode::Settings(_) | Mode::Directory | Mode::LibraryDirectory))
            || matches!(
                self,
                Self::ReplaceSettings { .. }
                    | Self::ImportSettings { .. }
                    | Self::SettingsMessage { .. }
            )
    }

    // Validated bytes and continuations stay here. Move a restored proof
    // to the page so a superseded full pixmap is released on the next edit.
    pub(super) fn presentation(&mut self, preview: impl FnOnce() -> ExportPreview) -> HostDialog {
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
                    changed: r.loaded.is_none() && r.error.is_none(),
                })
                .collect()
        }
        match self {
            Self::Bundle(transfer) => H::Bundle(transfer.view.clone()),
            Self::BundlePicker(p, ..) => H::Picker(p.clone()),
            Self::Libraries(manager) => H::Libraries(manager.clone()),
            Self::LibraryPicker(p, ..) => H::Picker(p.clone()),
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
            Self::Unsaved(_) => H::Unsaved,
            Self::ConfirmLegacy(path) => H::ConfirmLegacy(path.clone()),
            Self::Replace { path, .. } => H::Replace(path.clone()),
            Self::ExportPreview(saved) => {
                H::ExportPreview(saved.take().unwrap_or_else(|| Box::new(preview())))
            }
            Self::ImagePicker { picker, .. } | Self::MemoryExport { picker, .. } => {
                H::Picker(picker.clone())
            }
            Self::ReplaceMemory { target, .. } => H::Replace(target.path.clone()),
            Self::ReplaceImage { target, .. } => H::ReplaceImage(target.path.clone()),
            Self::ImageMessage { title, body } => H::ImageMessage {
                title,
                body: body.clone(),
            },
            Self::ReplaceSettings { path, .. } => H::ReplaceSettings(path.clone()),
            Self::ImportSettings { path, .. } => H::ImportSettings { path: path.clone() },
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

    pub(super) fn accepts_view(&self, view: &HostDialog) -> bool {
        match (self, view) {
            (Self::Libraries(current), HostDialog::Libraries(view)) => {
                current.stamp == view.stamp
                    && current.remote_serial == view.remote_serial
                    && current.busy == view.busy
                    && current.list_key() == view.list_key()
                    && current.deletion_row().map(|r| r.token)
                        == view.deletion_row().map(|r| r.token)
                    && current.removal_row().map(|r| r.token) == view.removal_row().map(|r| r.token)
            }
            (Self::Libraries(_), _) | (_, HostDialog::Libraries(_)) => false,
            _ => true,
        }
    }

    pub(super) fn accept_edits(&mut self, view: HostDialog) {
        match (self, view) {
            (Self::ExportPreview(saved), HostDialog::ExportPreview(edited)) => {
                *saved = Some(edited)
            }
            (Self::Libraries(manager), HostDialog::Libraries(edited)) => {
                manager.retain_view(&edited)
            }
            (Self::Picker(p), HostDialog::Picker(edited)) => *p = edited,
            (Self::Plugins(resolution), HostDialog::Plugins(rows)) => {
                for (row, edit) in resolution.rows.iter_mut().zip(rows) {
                    if edit.changed {
                        row.location = edit.location;
                        row.loaded = None;
                        row.found = None;
                        row.authority = None;
                        row.digest = None;
                        row.from_directory = false;
                        // No loaded module and no check result means unverified.
                        row.error = None;
                    }
                }
            }
            _ => {}
        }
    }
}
