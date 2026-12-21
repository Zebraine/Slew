//! The GUI sends ordered intents and takes the latest immutable presentation.
//! Only the worker owns the simulator; no simulation lock is held by the GUI.
mod engine;
mod presentation;
#[cfg(test)]
mod tests;
use super::Host;
use crate::workspace::{Workspace, WorkspaceExt};
use slew_core::{Id, MemoryContents, Project};
use slew_editor::{Language, SimulationAction, SimulationView};
use slew_plugin::Registry;
use std::{
    collections::{BTreeSet, VecDeque},
    sync::{Arc, Condvar, Mutex},
    thread::{self, JoinHandle},
    time::Duration,
};

use slew_editor::pacing::Cadence;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Presentation {
    pub cadence: Cadence,
    pub origin: Option<std::time::Instant>,
    pub visible: bool,
    pub native_opportunities: bool,
}
impl Default for Presentation {
    fn default() -> Self {
        Self {
            cadence: Cadence::new(slew_editor::MaxFrameRate::Hz60, None),
            visible: true,
            native_opportunities: false,
            origin: None,
        }
    }
}

#[derive(Clone)]
struct Context {
    revision: u64,
    project: Arc<Project>,
    root: Id,
    circuit: Id,
    path: Vec<Id>,
    language: Language,
    plugins: Registry,
}
enum Command {
    Configure(Context),
    Action(u64, SimulationAction),
    Memory(u64, Vec<Id>, Id, MemoryContents),
    Suspend(bool),
    NewDocument,
}
struct Snapshot {
    revision: u64,
    view: SimulationView,
    total_ticks: u64,
}
#[derive(Default)]
struct Inbox {
    commands: VecDeque<Command>,
    stop: bool,
    // These never enter the ordered electrical queue. A stale compositor
    // callback may only release a token from its own policy generation.
    policy: Presentation,
    generation: u64,
    outstanding: bool,
}
#[derive(Default)]
struct Shared {
    inbox: Mutex<Inbox>,
    wake: Condvar,
    latest: Mutex<Option<Snapshot>>,
}
impl Shared {
    fn send(&self, command: Command) {
        let discarded = {
            let mut inbox = self.inbox.lock().unwrap();
            // Superseded edits may be skipped, but never cross an action barrier.
            let discarded = if matches!(command, Command::Configure(_))
                && matches!(inbox.commands.back(), Some(Command::Configure(_)))
            {
                inbox.commands.pop_back()
            } else {
                None
            };
            inbox.commands.push_back(command);
            discarded
        };
        self.wake.notify_one();
        drop(discarded); // Potentially large documents are released outside the lock.
    }
}

#[derive(Default)]
pub(crate) struct Delivery {
    pub ticks: u64,
    pub changed: bool,
}

pub(crate) struct Worker {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
    context: Option<Context>,
    revision: u64,
    plugins: Registry,
    suspended: bool,
    ready_memories: BTreeSet<Id>,
    reported_ticks: u64,
    document_revision: Option<u64>,
}
impl Worker {
    #[cfg(test)]
    pub fn new(wake: impl Fn() + Send + 'static) -> Self {
        Self::with_audio(wake, crate::audio::Silent)
    }
    pub fn with_audio(
        wake: impl Fn() + Send + 'static,
        audio: impl crate::AudioSink + Send + 'static,
    ) -> Self {
        let shared = Arc::new(Shared::default());
        let service = Arc::clone(&shared);
        let thread = thread::Builder::new()
            .name("slew-simulation".into())
            .spawn(move || engine::run(service, wake, Box::new(audio)))
            .expect("start simulation worker");
        Self {
            shared,
            thread: Some(thread),
            context: None,
            revision: 0,
            plugins: Registry::default(),
            suspended: false,
            ready_memories: BTreeSet::new(),
            reported_ticks: 0,
            document_revision: None,
        }
    }
    pub fn presentation(&self, policy: Presentation) {
        let mut inbox = self.shared.inbox.lock().unwrap();
        if inbox.generation == 0 || inbox.policy != policy {
            inbox.policy = policy;
            inbox.generation += 1;
            inbox.outstanding = false;
            self.shared.wake.notify_one();
        }
    }

    pub fn frame_opportunity(&self) -> impl FnOnce() + use<> {
        let shared = Arc::clone(&self.shared);
        let generation = shared.inbox.lock().unwrap().generation;
        move || {
            let mut inbox = shared.inbox.lock().unwrap();
            if inbox.generation == generation && inbox.outstanding {
                inbox.outstanding = false;
                shared.wake.notify_one();
            }
        }
    }
    pub fn configured(&self) -> bool {
        self.context.is_some()
    }

    /// Clone a document only on edits, not at the render or simulation frequency.
    pub fn synchronize(&mut self, workspace: &mut Workspace, suspended: bool) {
        if self.stopped() {
            return;
        }
        if self.suspended != suspended {
            self.suspended = suspended;
            self.shared.send(Command::Suspend(suspended));
        }
        let previous = self.context.as_ref();
        let same_project = self.document_revision == Some(workspace.document_revision());
        let same_instance = previous.is_some_and(|c| {
            c.root == workspace.simulation_root()
                && c.circuit == workspace.active_circuit()
                && c.path == workspace.simulation_path()
                && c.plugins.same(&self.plugins)
        });
        let same_view = same_project
            && same_instance
            && previous.is_some_and(|c| c.language == workspace.language());
        if same_view {
            return;
        }
        self.revision += 1;
        let context = Context {
            revision: self.revision,
            project: if same_project {
                Arc::clone(&previous.unwrap().project)
            } else {
                Arc::new(workspace.project().clone())
            },
            root: workspace.simulation_root(),
            circuit: workspace.active_circuit(),
            path: workspace.simulation_path().to_vec(),
            language: workspace.language(),
            plugins: self.plugins.clone(),
        };
        self.ready_memories.clear();
        if same_instance {
            presentation::retain(
                workspace.simulation_mut(),
                &previous
                    .unwrap()
                    .project
                    .circuit(context.circuit)
                    .unwrap()
                    .circuit,
                &context.project.circuit(context.circuit).unwrap().circuit,
            );
        } else {
            // IDs can be reused by a new document/root: never paint previous values
            // on the newly selected circuit while its first snapshot is in flight.
            let previous_view = std::mem::take(workspace.simulation_mut());
            workspace.set_simulation(SimulationView {
                awaiting_snapshot: true,
                enabled: previous_view.enabled,
                automatic_ticks: previous_view.automatic_ticks,
                tick_hz: if previous_view.tick_hz == 0 {
                    slew_editor::DEFAULT_TICK_HZ
                } else {
                    previous_view.tick_hz
                },
                ..Default::default()
            });
        }
        self.shared.send(Command::Configure(context.clone()));
        self.document_revision = Some(workspace.document_revision());
        self.context = Some(context);
    }
    pub fn action(&self, action: SimulationAction) {
        if self.context.is_some() && !self.stopped() {
            self.shared.send(Command::Action(self.revision, action));
        }
    }
    fn stopped(&self) -> bool {
        self.thread.as_ref().is_none_or(JoinHandle::is_finished)
    }
    /// Consumes at most one snapshot; a slow frame never drains a render backlog.
    pub fn receive(&mut self, workspace: &mut Workspace) -> Delivery {
        if self.stopped() {
            let message = slew_editor::i18n::with_language(workspace.language(), || {
                slew_editor::i18n::tr("Simulation worker stopped. Restart the application.")
                    .to_owned()
            });
            let view = workspace.simulation_mut();
            if !view.awaiting_snapshot
                && !view.enabled
                && matches!(view.issues.as_slice(), [issue] if issue.message == message)
            {
                return Delivery::default();
            }
            view.awaiting_snapshot = false;
            view.enabled = false;
            view.automatic_ticks = false;
            view.pending = 0;
            view.issues.clear();
            view.issues.push(slew_editor::SimulationIssue {
                message,
                targets: Default::default(),
            });
            return Delivery {
                ticks: 0,
                changed: true,
            };
        }
        let snapshot = self.shared.latest.lock().unwrap().take();
        let Some(snapshot) = snapshot else {
            return Delivery::default();
        };
        let ticks = snapshot.total_ticks.saturating_sub(self.reported_ticks);
        self.reported_ticks = snapshot.total_ticks;
        let changed = snapshot.revision == self.revision && self.context.is_some();
        if changed {
            self.ready_memories = snapshot.view.memories.keys().copied().collect();
            workspace.set_simulation(snapshot.view);
        }
        Delivery { ticks, changed }
    }
}
impl Host for Worker {
    fn new_document(&mut self) {
        self.revision += 1;
        self.context = None;
        self.document_revision = None;
        self.ready_memories.clear();
        self.plugins = Registry::default();
        if !self.stopped() {
            self.shared.send(Command::NewDocument);
        }
    }
    fn set_plugins(&mut self, plugins: Registry) {
        self.plugins = plugins;
    }
    fn replace_memory(&mut self, path: &[Id], id: Id, contents: MemoryContents) -> bool {
        if self.stopped()
            || !self.ready_memories.contains(&id)
            || !self.context.as_ref().is_some_and(|c| c.path == path)
        {
            return false;
        }
        self.shared
            .send(Command::Memory(self.revision, path.to_vec(), id, contents));
        true
    }
}
impl Worker {
    pub fn stop(&mut self) {
        self.shared.inbox.lock().unwrap().stop = true;
        self.shared.wake.notify_one();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.stop();
    }
}
