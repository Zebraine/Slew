//! Portable preferences, registry and recovery status.
pub mod model;
pub mod recovery;
pub mod registry;
use crate::i18n::tr;
pub use crate::theme::SignalPalette;
pub use logisim_preferences::model::CONFIG_VERSION;
pub use model::{
    DefaultZoom, EditorDisplay, FileSettings, FontPreset, PlacementDefaults, Settings, TickHz,
    UiScale, WasmEnginePreference, WorkspaceSettings,
};
pub use recovery::{RecoveryView, SnapshotState};

/// Host execution preference, independent of the document and its undo history.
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
    pub fn name(self) -> &'static str {
        tr(match self {
            Self::Stable => "Stable state",
            Self::Event => "Event propagation",
        })
    }
}
