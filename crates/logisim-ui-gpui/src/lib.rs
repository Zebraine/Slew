//! GPUI circuit and appearance canvases.
//!
//! Share a single [CanvasModel] entity between the workbench and its active
//! surface. Mount [AppearanceCanvasView] when the editor context is in
//! appearance mode and [CircuitCanvasView] otherwise. Observe the model to
//! drain file and simulation actions in order. Call [CanvasModel::snapshots]
//! whenever the host changes the simulation context.
//!
//! For export, create a [GpuiCanvasSink] at the requested scale, emit the
//! editor scene, and give [export::png] the viewport and [GpuiCanvasSink::take]
//! result. No GPUI application is needed for either step.
mod canvas;
pub mod export;
pub mod input;
mod model;
mod paint;
mod raster;
mod text;
mod view;
pub use canvas::GpuiCanvasSink;
pub use model::{CanvasModel, SnapshotSender};
pub use view::{AppearanceCanvasView, CanvasView, CircuitCanvasView};

/// Standalone native backend during egui coexistence.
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
