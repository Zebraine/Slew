//! Shared workbench state for both GPUI views. The host drains file and
//! simulation requests and supplies the next context's snapshot publisher.
use crate::input;
use gpui::{Context, Task};
use logisim_core::Project;
use logisim_editor::{
    Editor, FileAction, KeyEvent, Modifiers, Settings, SimulationView,
    appearance::AppearanceEditor,
    input::CanvasInput,
    project::NameDialog,
    workspace::shortcuts::{Commands, Event, Focus},
};
use logisim_plugin_api::presentation::Library;
use std::time::{Duration, Instant};

#[derive(Default)]
pub struct CanvasModel {
    pub host: crate::dialogs::HostInfo,
    pub retry_settings: bool,
    pub recent: Vec<String>,
    pub groups: Vec<logisim_editor::libraries::LibraryGroup>,
    pub layout: crate::workspace::WorkspaceLayout,
    pub memory: logisim_editor::memory::MemoryEditor,
    pub editor: Editor,
    pub appearance: AppearanceEditor,
    pub settings: Settings,
    // Only the final value of a drag or hex edit goes to the host.
    color_preview: Option<(logisim_editor::theme::ColorSlot, [u8; 3])>,
    pub libraries: Vec<Library>,
    pub file_actions: Vec<FileAction>,
    pub name_dialog: Option<NameDialog>,
    blocked: bool,
    snapshots: Option<Task<()>>,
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

impl CanvasModel {
    pub fn new(project: Project, settings: Settings) -> Self {
        Self {
            editor: Editor::new(project, settings),
            settings,
            ..Default::default()
        }
    }

    pub(crate) fn display_settings(&self) -> Settings {
        let mut settings = self.settings;
        if let Some((slot, rgb)) = self.color_preview {
            settings.colors_mut().set(slot, Some(rgb));
        }
        settings
    }
    pub(crate) fn preview_color(&mut self, slot: logisim_editor::theme::ColorSlot, rgb: [u8; 3]) {
        self.color_preview = Some((slot, rgb));
    }
    pub(crate) fn finish_color(&mut self, commit: bool) {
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
        self.editor.configure_placement(
            self.settings.placement_defaults(),
            s.remember_last_properties,
        );
    }
    pub fn replace_project(&mut self, mut project: Project) {
        project.refresh_interfaces(false);
        self.editor.replace_document(project, self.settings);
        self.appearance = Default::default();
        self.name_dialog = None;
        self.libraries.clear();
        self.file_actions.clear();
        self.host.fallback_sources.clear();
        self.groups.clear();
        self.memory = Default::default();
        self.snapshots = None;
        self.version += 1;
    }

    /// Call on every document, runtime or instance replacement, including
    /// resets that reuse all of the previous component IDs.
    pub fn snapshots(&mut self, cx: &mut Context<Self>) -> SnapshotSender {
        self.version += 1;
        self.editor.window_input(false, false);
        self.editor.simulation.view = SimulationView {
            awaiting_snapshot: true,
            ..Default::default()
        };
        cx.notify();
        let version = self.version;
        let context = self.editor.session.context.clone();
        let (tx, rx) = async_channel::bounded(1);
        let origin = *self.presentation_origin.get_or_insert_with(Instant::now);
        self.snapshots = Some(cx.spawn(async move |weak, cx| {
            let mut deadline = origin;
            while let Ok(mut view) = rx.recv().await {
                let delay = deadline.saturating_duration_since(Instant::now());
                if !delay.is_zero() {
                    cx.background_executor().timer(delay).await;
                    if let Ok(newest) = rx.try_recv() {
                        view = newest;
                    }
                }
                if weak
                    .update(cx, |model, cx| {
                        let cadence = logisim_editor::pacing::Cadence::new(
                            model.settings.max_frame_rate,
                            model.display_interval,
                        );
                        deadline = cadence.next(origin, Instant::now());
                        if model.apply_snapshot(version, &context, view) {
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
            let _ = weak.update(cx, |model, cx| {
                if model.disconnected(version, &context) {
                    cx.notify();
                }
            });
        }));
        SnapshotSender(tx)
    }

    fn apply_snapshot(
        &mut self,
        version: u64,
        context: &logisim_editor::editor::Context,
        view: SimulationView,
    ) -> bool {
        if self.version != version || &self.editor.session.context != context {
            return false;
        }
        self.set_simulation(view);
        true
    }

    fn disconnected(&mut self, version: u64, context: &logisim_editor::editor::Context) -> bool {
        if !self.editor.simulation.view.awaiting_snapshot {
            return false;
        }
        self.apply_snapshot(
            version,
            context,
            SimulationView {
                issues: vec![logisim_editor::SimulationIssue {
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

    pub(crate) fn disabled(&self) -> bool {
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

    pub(crate) fn blur(&mut self) {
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
            && let Some(key) = input::edit_key(event.key)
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

#[cfg(test)]
mod tests;
