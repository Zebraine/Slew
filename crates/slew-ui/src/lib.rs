//! Native GPUI workbench and standalone circuit and appearance canvases.
//!
//! Mount [GpuiWorkspace] with one shared [CanvasModel]. Observe the workspace,
//! drain [GpuiWorkspace::take_requests], and pass file and simulation actions
//! to their host services in order. The host owns the close guard, document
//! binding, persisted panel layout and the lifetime of the simulation worker.
//! Use [GpuiWorkspace::replace_project] to start a new document and call
//! [CanvasModel::snapshots] on subsequent context changes. Observe changes
//! to the published project, not the working circuit during a gesture.
//!
//! Pass approved file actions to [GpuiWorkspace::present_file] after dirty
//! checks. Use [GpuiWorkspace::present_host] for confirmations or plugin
//! resolution. [Requests::responses] returns the dialog together with the
//! choice, including the final format, import target or framed image. On
//! [dialogs::Response::Captured], keep the PNG bytes for the lifetime of the
//! export picker and any overwrite prompt.
//!
//! Evaluate [Requests::analysis] off-thread and deliver the result through
//! [GpuiWorkspace::receive_analysis]. Generation runs on the GPUI background
//! executor. Project replacement invalidates pending computations.
//!
//! For headless export, create a [GpuiCanvasSink] at the requested scale, emit the
//! editor scene, and give [export::png] the viewport and [GpuiCanvasSink::take]
//! result. No GPUI application is needed for either step.
#![forbid(unsafe_code)]

pub mod dialogs;
use slew_app::inspector;
mod widgets;
pub mod workspace;
pub use slew_editor::{DocumentView, FileAction, SimulationAction, SimulationView};
pub use workspace::{Dialog, GpuiWorkspace, Requests};
mod canvas;
pub mod export;
mod gpu;
pub mod input;
mod model;
mod view;
pub use canvas::GpuiCanvasSink;
pub use model::CanvasModel;
pub use slew_app::workspace::{SnapshotReceiver, SnapshotSender};
pub use view::{AppearanceCanvasView, CanvasView, CircuitCanvasView};

/// Start GPUI with the native desktop backend.
pub fn application() -> gpui::Application {
    #[cfg(target_os = "linux")]
    let platform = gpui_platform_linux::current_platform(false);
    #[cfg(target_os = "macos")]
    let platform = std::rc::Rc::new(gpui_platform_macos::MacPlatform::new(false));
    #[cfg(target_os = "windows")]
    let platform = std::rc::Rc::new(
        gpui_platform_windows::WindowsPlatform::new(false).expect("Windows platform"),
    );
    gpui::Application::with_platform(platform).with_quit_mode(gpui::QuitMode::LastWindowClosed)
}

#[cfg(test)]
mod support;
#[cfg(test)]
mod tests;
