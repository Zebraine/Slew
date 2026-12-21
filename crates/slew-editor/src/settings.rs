//! Portable preferences, registry and recovery status.
pub mod model;
pub mod recovery;
pub mod registry;
pub use crate::theme::SignalPalette;
pub use model::{
    DefaultZoom, EditorDisplay, FileDialogMode, FileSettings, FontPreset, MaxFrameRate,
    PlacementDefaults, Settings, TickHz, UiScale, WorkspaceSettings,
};
pub use recovery::{RecoveryView, SnapshotState};
pub use slew_preferences::model::CONFIG_VERSION;
