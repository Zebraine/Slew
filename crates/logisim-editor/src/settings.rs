//! Portable preferences, registry and recovery status.
pub mod model;
pub mod recovery;
pub mod registry;
pub use crate::theme::SignalPalette;
pub use logisim_preferences::model::CONFIG_VERSION;
pub use model::{
    DefaultZoom, EditorDisplay, FileSettings, FontPreset, PlacementDefaults, Settings, TickHz,
    UiScale, WasmEnginePreference, WorkspaceSettings,
};
pub use recovery::{RecoveryView, SnapshotState};

/// Retained for v17 preference round trips. Desktop propagation always uses the stable policy.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SimulationMode {
    #[default]
    Stable,
    Event,
}
impl SimulationMode {
    pub const ALL: [Self; 2] = [Self::Stable, Self::Event];
    pub fn code(self) -> &'static str {
        match self {
            Self::Stable => "stable",
            Self::Event => "event",
        }
    }
    pub fn from_code(code: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|mode| mode.code() == code)
    }
}
