//! Framework-independent editing state and presentation models.
#![forbid(unsafe_code)]
pub mod analysis;
pub mod appearance;
pub mod bounds;
pub mod document;
pub mod drawing;
pub mod editor;
pub mod font;
pub mod generation;
pub mod geometry;
pub mod i18n;
pub mod input;
pub mod libraries;
pub mod memory;
pub mod pacing;
pub mod pla;
pub mod plugins;
pub mod project;
pub mod scene;
pub mod settings;
pub mod shortcuts;
pub mod simulation;
pub mod theme;
pub mod workspace;

pub use document::{DocumentView, FileAction, SettingsFileAction};
pub use editor::{EditSession, Editor, History, Snapshot};
pub use font::{Font, FontFamily};
pub use geometry::{Camera, PointF, RectF, Vec2F};
pub use i18n::Language;
pub use input::{KeyEvent, KeyId, Modifiers, PointerButton, PointerEvent, PointerPhase};
pub use plugins::{PluginImportTarget, PluginInputTarget};
pub use scene::BaseVisibility;
pub use settings::{
    CONFIG_VERSION, DefaultZoom, EditorDisplay, FileDialogMode, FileSettings, FontPreset,
    MaxFrameRate, RecoveryView, Settings, SnapshotState, TickHz, UiScale, WorkspaceSettings,
};
pub use simulation::{
    DEFAULT_TICK_HZ, InputValue, MAX_TICK_HZ, SignalTone, SignalView, SimulationAction,
    SimulationIssue, SimulationView, TtyView,
};
pub use theme::{
    Accent, ColorScheme, CustomThemeColors, Density, ResolvedTheme, Rgba8, SignalPalette,
    ThemeColorOverrides, ThemeMode,
};
