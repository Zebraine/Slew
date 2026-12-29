//! Shared desktop state and services independent of the windowing backend.
#![forbid(unsafe_code)]

pub mod dialogs;
pub mod input;
pub mod inspector;
pub mod menus;
pub mod toolbar;
pub mod workspace;

mod analysis;
mod audio;
mod background;
mod clocks;
mod files;
mod generation;
mod library_import;
/// Publish a native library or an ABI 5 module to the configured user store.
pub fn install_library_file(
    source_path: &std::path::Path,
    user_dir: &std::path::Path,
    force: bool,
) -> Result<slew_file::libraries::InstalledLibrary, slew_file::libraries::InstallError> {
    slew_file::libraries::install_library_file(
        source_path,
        user_dir,
        force,
        slew_plugin::store::validate_wasm,
    )
}

mod memory_import;
mod plugins;
mod preferences;
mod recovery;
mod runtime_rates;
mod session;
mod simulation;
mod storage;
#[cfg(test)]
mod tests;

pub use audio::AudioSink;
pub use preferences::{MIN_WINDOW_SIZE, Preferences, WindowState};
pub use runtime_rates::MAINTENANCE_INTERVAL;
pub use session::{DesktopSession, Layout, Refresh, Trigger, Update};
pub use workspace::{SnapshotReceiver, SnapshotSender, WorkspaceState};

#[cfg(any(test, feature = "test-support"))]
pub mod test_support;
