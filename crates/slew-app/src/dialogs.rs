//! Dialogs carry display data and immutable targets. The host retains any
//! pending transaction (validated bytes, write guard, plugin store).
pub mod bindings;
pub mod bundle;
pub mod frequency;
pub mod generation;
pub mod grid;
pub mod host_controls;
pub mod libraries;
pub mod memory;
pub mod picker;
pub mod pla;
pub mod preview;
pub mod project_options;
pub mod settings;
mod state;
pub use memory::Drafts as MemoryDrafts;
pub use picker::{Format, Mode, Picker};
pub use preview::ExportPreview;
pub use settings::SettingsPage;
use slew_core::plugin::PluginSource;
use slew_editor::{PluginImportTarget, RecoveryView, memory::MemoryImportTarget};
use slew_editor::{i18n::tr, tf};
pub use state::{DialogState, Event, Input};
use std::path::PathBuf;

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

/// Owned by the host while the simulator analyzes an immutable snapshot.
/// Pass `|| request.cancelled()` to the simulation's cancellable evaluator.
pub struct AnalysisRequest {
    pub serial: u64,
    pub root: slew_core::Id,
    pub project: Arc<slew_core::Project>,
    cancel: Arc<AtomicBool>,
}
impl AnalysisRequest {
    pub fn new(
        serial: u64,
        root: slew_core::Id,
        project: Arc<slew_core::Project>,
        cancel: Arc<AtomicBool>,
    ) -> Self {
        Self {
            serial,
            root,
            project,
            cancel,
        }
    }

    pub fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
}

pub struct PluginRow {
    pub source: PluginSource,
    pub location: String,
    pub error: Option<String>,
    pub fallback: Option<PathBuf>,
    pub changed: bool,
}
impl PluginRow {
    pub fn edit(&mut self, text: &str) {
        if self.location != text {
            self.location = text.into();
            self.changed = true;
            self.error = None;
            self.fallback = None;
        }
    }
}

pub enum HostDialog {
    Bundle(bundle::Bundle),
    Libraries(Box<libraries::Manager>),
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
    ExportPreview(Box<ExportPreview>),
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
    Bundle(bundle::Op),
    Library(libraries::Op),
    Captured(preview::Encoded),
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
    pub fn picker_mut(&mut self) -> Option<&mut Picker> {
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
                Mode::Directory | Mode::LibraryDirectory | Mode::Settings(_) | Mode::ExportImage
            )
        })
    }
    pub fn escape(&self) -> Option<Response> {
        // Startup must wait for an explicit choice. Do not lose the
        // recovery slot or release the close guard on a repeated Escape.
        (!matches!(self, Self::Recovery(_))).then_some(Response::Cancel)
    }
}
/// Host-local status. Never written to the project or undo history.
#[derive(Default)]
pub struct HostInfo {
    pub recovery: RecoveryView,
    pub config_path: Option<String>,
    // Filesystem authority must never be reconstructed from lossy UI text.
    pub(crate) config_dir: Option<PathBuf>,
    pub config_error: Option<String>,
    pub fallback_directory: Option<PathBuf>,
    pub libraries: slew_preferences::model::Libraries,
    pub(crate) available_libraries: std::collections::BTreeSet<String>,
    pub fallback_sources: Vec<PluginSource>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreferenceRequest {
    Retry,
    ResetLayout,
    UndoLayout,
    ClearPluginFallback,
    RemoveLibraryDirectory(usize),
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
