//! Shared state for the circuit and appearance views of one document.
mod actions;
pub mod catalogue;
mod dispatch;
pub mod interaction;
pub mod layout;
mod transactions;
use crate::dialogs::{self, HostDialog};
pub(crate) use WorkspaceState as Workspace;
pub use actions::{Action, Field, Zoom};
pub use dispatch::{ActionContext, ActionEffect, dispatch_action, drain_requests};
use slew_core::{Id, Project};
use slew_editor::SimulationAction;
pub use transactions::WorkspaceExt;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dialog {
    Settings,
    Generator,
    ProjectOptions,
    Analysis(Id),
    Memory { placing: bool, id: Id },
    Pla { placing: bool, id: Id },
}
#[derive(Default)]
pub struct Requests {
    pub cancel_load: bool,
    pub files: Vec<FileAction>,
    pub simulation: Vec<SimulationAction>,
    /// Notifications of opened editor pages. The view handles their input.
    pub dialogs: Vec<Dialog>,
    pub analysis: Option<dialogs::AnalysisRequest>,
    pub responses: Vec<(HostDialog, dialogs::Response)>,
    pub preferences: Vec<dialogs::PreferenceRequest>,
}

use slew_editor::{
    Editor, FileAction, KeyEvent, KeyId, Modifiers, Settings, SimulationView,
    appearance::AppearanceEditor,
    input::{CanvasInput, EditKey},
    project::NameDialog,
    workspace::shortcuts::{Commands, Event, Focus},
};
use slew_plugin_api::presentation::Library;
pub use slew_preferences::host::{LayoutTab, WorkspaceLayout};
use std::time::{Duration, Instant};

#[derive(Default)]
pub struct WorkspaceState {
    pub host: crate::dialogs::HostInfo,
    pub retry_settings: bool,
    pub recent: Vec<String>,
    pub groups: Vec<slew_editor::libraries::LibraryGroup>,
    pub layout: WorkspaceLayout,
    pub memory: slew_editor::memory::MemoryEditor,
    pub editor: Editor,
    pub appearance: AppearanceEditor,
    pub settings: Settings,
    // Only the final value of a drag or hex edit goes to the host.
    color_preview: Option<(slew_editor::theme::ColorSlot, [u8; 3])>,
    pub libraries: Vec<Library>,
    pub file_actions: Vec<FileAction>,
    pub name_dialog: Option<NameDialog>,
    blocked: bool,
    pub display_interval: Option<Duration>,
    /// Shared by the host producer, standalone publisher and camera callbacks.
    pub presentation_origin: Option<Instant>,
    version: u64,
}

/// Single producer, scoped to one simulation context. The ordered action
/// queue stays on the editor. Only completed views may replace earlier ones.
pub struct SnapshotSender(async_channel::Sender<SimulationView>);

impl SnapshotSender {
    pub fn publish(&self, view: SimulationView) -> bool {
        self.0.force_send(view).is_ok()
    }
}

/// Consumer scoped to the document version and simulation instance that
/// created it. A delayed delivery cannot replace a newer context.
pub struct SnapshotReceiver {
    rx: async_channel::Receiver<SimulationView>,
    version: u64,
    context: slew_editor::editor::Context,
}

impl SnapshotReceiver {
    pub async fn recv(&self) -> Option<SimulationView> {
        self.rx.recv().await.ok()
    }
    pub fn try_recv(&self) -> Option<SimulationView> {
        self.rx.try_recv().ok()
    }
    pub fn apply(&self, model: &mut WorkspaceState, view: SimulationView) -> bool {
        model.apply_snapshot(self.version, &self.context, view)
    }
    pub fn disconnected(&self, model: &mut WorkspaceState) -> bool {
        model.disconnected(self.version, &self.context)
    }
}

impl WorkspaceState {
    pub fn new(project: Project, settings: Settings) -> Self {
        Self {
            editor: Editor::new(project, settings.clone()),
            settings,
            ..Default::default()
        }
    }

    pub fn display_settings(&self) -> Settings {
        let mut settings = self.settings.clone();
        if let Some((slot, rgb)) = self.color_preview {
            settings.colors_mut().set(slot, Some(rgb));
        }
        settings
    }
    pub fn preview_color(&mut self, slot: slew_editor::theme::ColorSlot, rgb: [u8; 3]) {
        self.color_preview = Some((slot, rgb));
    }
    pub fn finish_color(&mut self, commit: bool) {
        if commit {
            self.settings = self.display_settings();
        }
        self.color_preview = None;
    }

    pub fn apply_settings(&mut self, s: Settings) {
        self.color_preview = None;
        self.editor
            .simulation
            .set_tick_rate(&mut self.settings.tick_hz, s.tick_hz);
        self.settings = s.normalized();
        self.editor.display = self.settings.editor_display();
        self.editor.wire_overlapping_ports = self.settings.wire_overlapping_ports;
        self.editor.configure_placement(
            self.settings.placement_defaults(),
            self.settings.remember_last_properties,
        );
    }
    pub fn replace_project(&mut self, mut project: Project) {
        project.refresh_interfaces(false);
        self.editor.replace_document(project, self.settings.clone());
        self.appearance = Default::default();
        self.name_dialog = None;
        self.libraries.clear();
        self.file_actions.clear();
        self.host.available_libraries.clear();
        self.host.fallback_sources.clear();
        self.groups.clear();
        self.memory = Default::default();
        self.version += 1;
    }

    /// Attach a custom publisher to a standalone view on each document,
    /// runtime or instance replacement. This resets the view and invalidates
    /// prior publishers, even if all component IDs are reused. Live desktop
    /// hosts observe [crate::DesktopSession::snapshot_revision],
    /// [crate::Refresh::snapshot_applied] or [crate::Refresh::snapshot_revision]
    /// to track delivery without disturbing the active simulation worker.
    pub fn snapshots(&mut self) -> (SnapshotSender, SnapshotReceiver) {
        self.version += 1;
        self.editor.window_input(false, false);
        self.editor.simulation.view = SimulationView {
            awaiting_snapshot: true,
            tick_hz: self.settings.tick_hz,
            ..Default::default()
        };
        let (tx, rx) = async_channel::bounded(1);
        (
            SnapshotSender(tx),
            SnapshotReceiver {
                rx,
                version: self.version,
                context: self.editor.session.context.clone(),
            },
        )
    }

    fn apply_snapshot(
        &mut self,
        version: u64,
        context: &slew_editor::editor::Context,
        view: SimulationView,
    ) -> bool {
        if self.version != version || &self.editor.session.context != context {
            return false;
        }
        self.set_simulation(view);
        true
    }

    fn disconnected(&mut self, version: u64, context: &slew_editor::editor::Context) -> bool {
        if !self.editor.simulation.view.awaiting_snapshot {
            return false;
        }
        self.apply_snapshot(
            version,
            context,
            SimulationView {
                tick_hz: self.settings.tick_hz,
                issues: vec![slew_editor::SimulationIssue {
                    message: self
                        .settings
                        .language
                        .translate("Simulation worker stopped. Restart the application.")
                        .into(),
                    targets: Default::default(),
                }],
                ..Default::default()
            },
        )
    }

    pub fn set_simulation(&mut self, mut view: SimulationView) {
        if view.limited || view.plugin_error_count > 0 || !view.issues.is_empty() {
            view.awaiting_snapshot = false;
        }
        self.editor.simulation.view = view;
        self.refresh_focus();
    }

    pub fn commands(&mut self) -> Commands<'_> {
        Commands {
            editor: &mut self.editor,
            appearance: &mut self.appearance,
            file_actions: &mut self.file_actions,
            name_dialog: &mut self.name_dialog,
        }
    }

    /// Block gestures and immediately release captured keys and momentary
    /// inputs when a workbench modal intercepts input.
    pub fn set_blocked(&mut self, blocked: bool) {
        if blocked && !self.blocked {
            self.blur()
        }
        self.blocked = blocked;
    }

    pub fn disabled(&self) -> bool {
        self.blocked || self.name_dialog.is_some() || self.editor.project_error.is_some()
    }

    pub fn refresh_focus(&mut self) {
        let active = !self.disabled() && !self.editor.session.context.appearance_mode;
        self.editor.canvas_focus(active, active, &self.libraries);
        let sim = &mut self.editor.simulation;
        sim.view.keyboard_focus = sim
            .keyboard_focus
            .or_else(|| sim.plugin_keyboard.as_ref().map(|f| f.target.id));
    }

    pub fn blur(&mut self) {
        self.editor.window_input(false, false);
        self.editor.cancel_gesture();
        self.appearance.cancel();
        self.refresh_focus();
    }

    pub fn interact(&mut self, input: &CanvasInput) {
        if self.disabled() || input.blocked {
            self.blur();
            return;
        }
        self.editor.window_input(true, input.down);
        if self.editor.session.context.appearance_mode {
            self.appearance.interact(&mut self.editor, input);
        } else {
            self.editor.interact(input, &self.libraries);
        }
        self.editor.sync_after_frame();
        self.refresh_focus();
    }

    pub fn key(&mut self, mut event: KeyEvent, mac: bool) -> bool {
        self.refresh_focus();
        if self.disabled() {
            return false;
        }
        let mut events = vec![event];
        let shortcuts = self.settings.shortcuts;
        self.commands().dispatch(
            Focus {
                window_focused: true,
                canvas_focused: true,
                mac,
                ..Default::default()
            },
            &shortcuts,
            &mut events,
            |k| Event::Key(*k),
        );
        let mut consumed = events.is_empty();
        if !consumed && self.editor.simulation.typing() {
            // The shortcut layer aliases Control to the primary command modifier
            // on Linux and Windows. Plugin input needs physical modifiers.
            if !mac && event.modifiers.ctrl && self.editor.simulation.plugin_keyboard.is_some() {
                event.modifiers.command = false;
            }
            consumed = self.editor.simulation.keyboard_event(Event::Key(event));
        } else if !consumed
            && event.pressed
            && event.modifiers == Modifiers::default()
            && let Some(key) = edit_key(event.key)
        {
            let edit = |test| {
                consumed |= test == key;
                test == key
            };
            if self.editor.session.context.appearance_mode {
                self.appearance.edit_keys(&mut self.editor, edit);
            } else {
                self.editor.edit_keys(event.modifiers, edit);
            }
        }
        self.editor.sync_after_frame();
        self.refresh_focus();
        consumed
    }

    pub fn text(&mut self, text: &str) -> bool {
        self.refresh_focus();
        self.editor.simulation.keyboard_event(Event::Text(text))
    }
}

fn edit_key(key: KeyId) -> Option<EditKey> {
    Some(match key.name() {
        "Escape" => EditKey::Escape,
        "Backspace" => EditKey::Backspace,
        "Delete" => EditKey::Delete,
        "Enter" => EditKey::Enter,
        "Up" => EditKey::Up,
        "Left" => EditKey::Left,
        "Right" => EditKey::Right,
        "Down" => EditKey::Down,
        "0" => EditKey::Zero,
        "1" => EditKey::One,
        _ => return None,
    })
}

#[cfg(test)]
mod tests;
