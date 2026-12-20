//! GPUI notification and frame pacing bridge for shared workbench state.
use gpui::{Context, Task};
use slew_app::workspace::{SnapshotSender, WorkspaceState};
use slew_core::Project;
use slew_editor::Settings;
use std::{
    ops::{Deref, DerefMut},
    time::Instant,
};

#[derive(Default)]
pub struct CanvasModel {
    pub(crate) state: WorkspaceState,
    snapshots: Option<Task<()>>,
}

impl From<WorkspaceState> for CanvasModel {
    fn from(state: WorkspaceState) -> Self {
        Self {
            state,
            snapshots: None,
        }
    }
}
impl Deref for CanvasModel {
    type Target = WorkspaceState;
    fn deref(&self) -> &Self::Target {
        &self.state
    }
}
impl DerefMut for CanvasModel {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.state
    }
}

impl CanvasModel {
    pub fn new(project: Project, settings: Settings) -> Self {
        WorkspaceState::new(project, settings).into()
    }

    pub fn replace_project(&mut self, project: Project) {
        self.snapshots = None;
        self.state.replace_project(project);
    }

    /// Attach a new publisher on every document, runtime or instance replacement.
    pub fn snapshots(&mut self, cx: &mut Context<Self>) -> SnapshotSender {
        let (sender, rx) = self.state.snapshots();
        cx.notify();
        let origin = *self.presentation_origin.get_or_insert_with(Instant::now);
        self.snapshots = Some(cx.spawn(async move |weak, cx| {
            let mut deadline = origin;
            while let Some(mut view) = rx.recv().await {
                let delay = deadline.saturating_duration_since(Instant::now());
                if !delay.is_zero() {
                    cx.background_executor().timer(delay).await;
                    if let Some(newest) = rx.try_recv() {
                        view = newest;
                    }
                }
                if weak
                    .update(cx, |model, cx| {
                        let cadence = slew_editor::pacing::Cadence::new(
                            model.settings.max_frame_rate,
                            model.display_interval,
                        );
                        deadline = cadence.next(origin, Instant::now());
                        if rx.apply(model, view) {
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
            let _ = weak.update(cx, |model, cx| {
                if rx.disconnected(model) {
                    cx.notify();
                }
            });
        }));
        sender
    }
}

#[cfg(test)]
mod tests;
