mod input;
use super::*;
use crate::{
    audio::AudioSink,
    clocks::Clocks,
    simulation::{
        apply_project,
        view::{Projection, project},
    },
};
use slew_editor::simulation::BreakpointNotice;
use slew_sim::{PluginStateSnapshot, ProjectSimulator};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

const MAX_PLUGIN_STATE_SNAPSHOT_BYTES: usize = 4 * 1024 * 1024;

#[derive(Default)]
struct Quiescence {
    baseline: Option<u64>,
    plugin_baseline: Option<PluginStateSnapshot>,
    saw_plugin_history_mutation: bool,
    quiet_ticks: u64,
    sleeping: bool,
    tick_in_flight: bool,
}

impl Quiescence {
    fn wake(&mut self) {
        *self = Self::default();
    }

    fn is_sleeping(&self) -> bool {
        self.sleeping
    }

    fn observe_settled_tick(&mut self, sim: &mut ProjectSimulator) -> bool {
        self.tick_in_flight = false;
        let history_mutated = sim.take_plugin_history_mutated();
        if sim.take_state_mutated() || !sim.enabled() || sim.limited() || sim.error().is_some() {
            self.wake();
            return false;
        }
        let Some(period) = sim.quiescence_period() else {
            self.wake();
            return false;
        };
        let fingerprint = sim.visible_output_fingerprint();
        if self.baseline == Some(fingerprint) {
            self.quiet_ticks += 1;
            self.saw_plugin_history_mutation |= history_mutated;
            // Include the return to the baseline phase, not just its first sample.
            if self.quiet_ticks <= period {
                return false;
            }
            if !self.saw_plugin_history_mutation
                || self
                    .plugin_baseline
                    .as_ref()
                    .is_some_and(|snapshot| sim.plugin_states_match(snapshot))
            {
                self.sleeping = true;
                return true;
            }
        }
        // Start a fresh period after visible changes, drift or an unavailable
        // snapshot. The current tick's history is already in this baseline.
        self.baseline = Some(fingerprint);
        self.quiet_ticks = 1;
        self.saw_plugin_history_mutation = false;
        self.plugin_baseline = sim.capture_plugin_states(MAX_PLUGIN_STATE_SNAPSHOT_BYTES);
        false
    }
}

#[derive(Default)]
struct Engine {
    input: Option<Box<slew_editor::PluginInputTarget>>,
    sim: ProjectSimulator,
    projection: Projection,
    clocks: Clocks,
    quiescence: Quiescence,
    // Hierarchy scans belong to reconfiguration, never the tick loop.
    has_wall_clock: bool,
    has_breakpoints: bool,
    breakpoint_hits: Vec<BreakpointNotice>,
    // A Tick at a breakpoint runs one full closure without starting auto ticks.
    breakpoint_stepping: bool,
    last_wall_clock: Option<u64>,
    audio: Box<dyn AudioSink>,
    context: Option<Context>,
    suspended: bool,
    // Only an automatic propagation-limit stop can resume on a topology correction.
    resume_after_feedback: bool,
    dirty: bool,
    urgent: bool,
    phase: Option<Instant>,
    policy: Presentation,
    generation: u64,
    blocked: bool,
    total_ticks: u64,
    // None until the automatic initialization settles or the user supplies a stimulus.
    initial_steps: Option<u64>,
    unsettled_since: Option<Instant>,
}
impl Engine {
    fn dispatch(&mut self, command: Command, shared: &Shared) {
        // Invalidate on the producer thread so an in-flight publication cannot
        // leave the old projection alive while the next circuit settles.
        let invalidate = match &command {
            Command::NewDocument | Command::Configure(_) => true,
            Command::Action(revision, SimulationAction::Reset) => self
                .context
                .as_ref()
                .is_some_and(|context| context.revision == *revision),
            _ => false,
        };
        if invalidate {
            let old = shared.latest.lock().unwrap().take();
            drop(old);
        }
        self.command(command);
    }

    fn command(&mut self, command: Command) {
        let before = self.sim.ticks();
        match command {
            Command::Configure(context) => {
                self.projection = Projection::default();
                self.unsettled_since = None;
                let plugins_changed = self
                    .context
                    .as_ref()
                    .is_none_or(|old| !old.plugins.same(&context.plugins));
                if plugins_changed
                    || self
                        .input
                        .as_ref()
                        .is_some_and(|t| !Self::input_matches(t, &context))
                {
                    self.release_input();
                }
                let recover = self.resume_after_feedback && self.sim.limited();
                self.sim.set_defer_visuals(true);
                self.sim.set_plugins(context.plugins.clone());
                let electrical_changed = self
                    .sim
                    .synchronize_shared(Arc::clone(&context.project), context.root);
                if electrical_changed {
                    self.breakpoint_hits.clear();
                    self.breakpoint_stepping = false;
                    self.has_breakpoints = context.project.circuits.iter().any(|d| {
                        d.circuit
                            .components
                            .iter()
                            .any(|c| c.kind == slew_core::Kind::Breakpoint)
                    });
                    self.initial_steps = None;
                }
                if electrical_changed && recover && self.sim.error().is_none() {
                    self.sim.set_enabled(true);
                }
                self.resume_after_feedback &= self.sim.limited();
                if electrical_changed || plugins_changed {
                    self.quiescence.wake();
                    self.audio.clear();
                    self.has_wall_clock = self.sim.has_wall_clock_plugins();
                    self.last_wall_clock = None;
                    self.clocks.suspend();
                }
                self.context = Some(context);
            }
            Command::Suspend(suspended) => {
                if suspended {
                    self.audio.clear();
                    self.release_input();
                }
                self.suspended = suspended;
                self.clocks.suspend();
            }
            Command::NewDocument => {
                self.quiescence.wake();
                self.audio.clear();
                self.has_wall_clock = false;
                self.has_breakpoints = false;
                self.breakpoint_hits.clear();
                self.breakpoint_stepping = false;
                self.last_wall_clock = None;
                self.projection = Projection::default();
                self.initial_steps = None;
                self.input = None;
                self.resume_after_feedback = false;
                self.sim = ProjectSimulator::default();
                self.context = None;
                self.unsettled_since = None;
                self.clocks.suspend();
            }
            Command::Action(revision, action) => {
                let Some(context) = &self.context else { return };
                if revision != context.revision {
                    return;
                }
                if !matches!(action, SimulationAction::SetTickRate(_)) {
                    self.quiescence.wake();
                }
                let step_from_breakpoint = action == SimulationAction::Tick
                    && (!self.breakpoint_hits.is_empty() || self.breakpoint_stepping)
                    && !self.sim.enabled();
                if matches!(
                    action,
                    SimulationAction::Reset | SimulationAction::ToggleEnabled
                ) {
                    self.breakpoint_hits.clear();
                    self.breakpoint_stepping = false;
                }
                match &action {
                    SimulationAction::Reset => {
                        self.audio.clear();
                        self.last_wall_clock = None;
                        self.projection = Projection::default();
                        self.initial_steps = None;
                    }
                    SimulationAction::SetTickRate(_)
                    | SimulationAction::ToggleTicks
                    | SimulationAction::ToggleEnabled => {}
                    SimulationAction::Tick if self.sim.pending_count() != 0 => {}
                    _ => {
                        self.initial_steps.get_or_insert(self.sim.steps());
                    }
                }
                if let SimulationAction::PluginInput { target, event } = action {
                    self.input_event(target, event);
                } else {
                    self.clocks.action(&action);
                    apply_project(&mut self.sim, &context.path, action);
                    if step_from_breakpoint && self.sim.ticks() > before {
                        self.breakpoint_hits.clear();
                        self.breakpoint_stepping = true;
                        // Long clock phases can advance without a pending drive.
                        // Keep such a step paused even in the command-side snapshot.
                        if self.sim.pending_count() != 0 {
                            self.sim.set_enabled(true);
                        }
                    }
                }
                self.resume_after_feedback &= self.sim.limited();
                self.total_ticks += self.sim.ticks().saturating_sub(before);
            }
            Command::Memory(revision, path, id, contents) => {
                if !self
                    .context
                    .as_ref()
                    .is_some_and(|c| c.revision == revision && c.path == path)
                {
                    return;
                }
                self.initial_steps.get_or_insert(self.sim.steps());
                self.quiescence.wake();
                self.sim.replace_memory(&path, id, contents);
            }
        }
        if self.suspended {
            self.sim.drain_audio();
        } else {
            forward_audio(&mut self.sim, &mut *self.audio);
        }
        self.sync_wall_clock();
        // Binding, reset and action faults can occur before any drive is pending.
        if self.sim.enabled() && self.sim.runtime_plugin_failure().is_some() {
            self.sim.set_enabled(false);
        }
        self.dirty = true;
        self.urgent = true;
    }

    fn clock_enabled(&self) -> bool {
        self.has_wall_clock && !self.suspended && self.sim.enabled()
    }

    fn sync_wall_clock(&mut self) {
        if self.clock_enabled() {
            let now = unix_time().as_secs();
            if self.last_wall_clock != Some(now) {
                if self.sim.sync_wall_clock(now) {
                    self.quiescence.wake();
                    self.dirty = true;
                }
                self.last_wall_clock = Some(now);
                forward_audio(&mut self.sim, &mut *self.audio);
            }
        }
    }

    fn wall_clock_wait(&self) -> Option<Duration> {
        if !self.policy.visible || !self.clock_enabled() {
            return None;
        }
        let now = unix_time();
        // A boundary (or a system time correction) may have occurred while
        // propagating. Do not sleep through that update.
        if self.last_wall_clock != Some(now.as_secs()) {
            return Some(Duration::ZERO);
        }
        Some(Duration::from_millis(1002 - u64::from(now.subsec_millis())))
    }
    #[cfg(test)]
    fn advance(&mut self) -> Option<Duration> {
        self.advance_until(None)
    }
    fn advance_until(&mut self, display: Option<Instant>) -> Option<Duration> {
        if self.suspended || self.context.is_none() {
            return None;
        }
        if self.sim.pending_count() == 0 {
            self.initial_steps.get_or_insert(self.sim.steps());
            if self.quiescence.is_sleeping() {
                return None;
            }
        }
        let before = (self.sim.ticks(), self.sim.steps(), self.sim.enabled());
        let mut propagate = |sim: &mut ProjectSimulator| {
            let advanced = sim.step_batch().is_ok();
            if !advanced {
                sim.set_enabled(false);
            } else if self.has_breakpoints && sim.pending_count() == 0 {
                // Clocks may consume many complete edges per slice. Stop here,
                // before the scheduler can start the next edge.
                let hits = sim.take_breakpoint_hits();
                if !hits.is_empty() {
                    self.breakpoint_hits = hits
                        .into_iter()
                        .map(|hit| BreakpointNotice {
                            instance_path: hit.instance_path,
                            component: hit.component,
                            label: hit.label,
                            message: hit.message,
                            mode: hit.mode,
                            actual: hit.actual,
                            expected: hit.expected,
                            hit_count: hit.hit_count,
                        })
                        .collect();
                    sim.set_enabled(false);
                }
            }
            forward_audio(sim, &mut *self.audio);
            advanced
        };
        let mut delay = if self.breakpoint_stepping {
            None
        } else {
            self.clocks.poll_with_quiescence(
                Instant::now(),
                &mut self.sim,
                display,
                &mut propagate,
                |sim| self.quiescence.observe_settled_tick(sim),
            )
        };
        if self.sim.ticks() > before.0 && self.sim.pending_count() != 0 {
            self.quiescence.tick_in_flight = true;
        }
        self.total_ticks += self.sim.ticks().saturating_sub(before.0);
        let started = Instant::now();
        // Unlimited already spent its propagation budget. Manual and paced
        // work still needs a turn, even when the next paced tick is overdue.
        if delay.is_none() || !self.clocks.rate().is_unlimited() {
            for _ in 0..4096 {
                if !self.sim.enabled() || self.sim.pending_count() == 0 || !propagate(&mut self.sim)
                {
                    break;
                }
                if started.elapsed() >= Duration::from_millis(2) {
                    break;
                }
            }
        }
        // Paced work may finish above. Unlimited yields after settling an
        // earlier slice's edge, before beginning a new one.
        if self.quiescence.tick_in_flight
            && self.sim.pending_count() == 0
            && self.quiescence.observe_settled_tick(&mut self.sim)
        {
            self.clocks.suspend();
            delay = None;
        }
        if self.breakpoint_stepping && self.sim.enabled() && self.sim.pending_count() == 0 {
            self.sim.set_enabled(false);
            self.audio.clear();
        }
        if before.2 && self.sim.limited() {
            self.resume_after_feedback = true;
        }
        self.urgent |=
            before.2 != self.sim.enabled() || self.sim.limited() || self.sim.error().is_some();
        self.dirty |= before != (self.sim.ticks(), self.sim.steps(), self.sim.enabled());
        if self.sim.enabled()
            && !self.sim.limited()
            && self.sim.error().is_none()
            && self.sim.pending_count() > 0
        {
            Some(Duration::ZERO)
        } else {
            delay.map(|delay| delay.saturating_sub(started.elapsed()))
        }
    }
    fn snapshot_ready(&mut self, now: Instant) -> bool {
        if !self.sim.enabled()
            || self.suspended
            || self.sim.limited()
            || self.sim.error().is_some()
            || self.sim.pending_count() == 0
        {
            self.unsettled_since = None;
            return true;
        }
        // Short propagation transients should not toggle controls and status at
        // the display rate. Long-running propagation still needs visible progress.
        let since = *self.unsettled_since.get_or_insert(now);
        now.saturating_duration_since(since) >= Duration::from_millis(100)
    }
    fn wanted(&self) -> bool {
        self.dirty
            && self.context.is_some()
            && (self.urgent || (self.policy.visible && !self.blocked))
    }
    fn publish_if_due(
        &mut self,
        shared: &Shared,
        next: &mut Instant,
        now: Instant,
        wake: impl FnOnce(),
    ) {
        // NewDocument can arrive before Configure. Only an actual publication
        // spends this frame's budget, even across a document boundary.
        let early = if self.generation == 0 || self.urgent {
            Duration::ZERO
        } else {
            Duration::from_micros(350).min(self.policy.cadence.period() / 10)
        };
        if self.snapshot_ready(now)
            && self.wanted()
            && now + early >= *next
            && let Some(snapshot) = self.snapshot()
        {
            let origin = *self.phase.get_or_insert(now);
            *next = self.policy.cadence.next(origin, now.max(*next));
            self.urgent = false;
            if self.generation != 0 {
                let mut inbox = shared.inbox.lock().unwrap();
                if inbox.generation == self.generation {
                    inbox.outstanding = true;
                    self.blocked = true;
                }
            }
            // Register demand before making the snapshot observable. A wake from
            // another source can cause the UI to receive it immediately.
            let old = shared.latest.lock().unwrap().replace(snapshot);
            drop(old);
            wake();
        }
    }
    fn snapshot(&mut self) -> Option<Snapshot> {
        let context = self.context.as_ref()?;
        let circuit = &context.project.circuit(context.circuit)?.circuit;
        if self.sim.sync_visuals(&context.path).is_err() {
            // The failed plugin has already published its error drives and
            // paused the hierarchy. Stop playback before exposing the fault.
            self.audio.clear();
        }
        let mut view = slew_editor::i18n::with_language(context.language, || {
            project(circuit, &self.sim, &context.path, &mut self.projection)
        });
        view.breakpoint_hits.clone_from(&self.breakpoint_hits);
        view.initial_steps = self.initial_steps.unwrap_or(view.steps);
        self.clocks.present(&mut view);
        self.dirty = false;
        Some(Snapshot {
            revision: context.revision,
            view,
            total_ticks: self.total_ticks,
        })
    }
}

fn unix_time() -> Duration {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
}

fn forward_audio(sim: &mut ProjectSimulator, sink: &mut dyn AudioSink) {
    let events = sim.drain_audio();
    if sim.enabled() {
        for event in events {
            sink.push(event);
        }
    } else {
        sink.clear();
    }
}

pub(super) fn run(shared: Arc<Shared>, wake: impl Fn(), audio: Box<dyn AudioSink>, rate: TickHz) {
    let mut engine = Engine {
        audio,
        ..Default::default()
    };
    // Configure can publish before the first foreground action reaches the inbox.
    engine.clocks.action(&SimulationAction::SetTickRate(rate));
    let mut next_display = Instant::now();
    loop {
        let commands = {
            let mut inbox = shared.inbox.lock().unwrap();
            if inbox.stop {
                return;
            }
            if engine.generation != inbox.generation {
                engine.generation = inbox.generation;
                engine.policy = inbox.policy;
                engine.phase = inbox.policy.origin;
                next_display = Instant::now();
            } else if engine.policy.native_opportunities && engine.blocked && !inbox.outstanding {
                // X11 can supply a native frame callback without a per-window
                // refresh interval. Each returned token opens exactly one slot.
                next_display = Instant::now();
            }
            engine.blocked = inbox.outstanding;
            std::mem::take(&mut inbox.commands)
        };
        if commands.is_empty() && engine.policy.visible {
            engine.sync_wall_clock();
        }
        for command in commands {
            engine.dispatch(command, &shared);
        }
        // Observe a settled boundary before the scheduler can start another edge.
        // Paused and faulted states remain eligible even with pending work.
        engine.publish_if_due(&shared, &mut next_display, Instant::now(), &wake);
        let until = (engine.policy.visible && !engine.blocked).then_some(next_display);
        let mut delay = engine.advance_until(until);
        if engine.wanted() {
            // A final propagation batch may have settled without another clock
            // deadline. Wake for its snapshot instead of leaving the old view up.
            let display_delay = next_display.saturating_duration_since(Instant::now());
            delay = Some(delay.map_or(display_delay, |d| d.min(display_delay)));
        }
        if let Some(clock) = engine.wall_clock_wait() {
            delay = Some(delay.map_or(clock, |d| d.min(clock)));
        }
        let inbox = shared.inbox.lock().unwrap();
        if inbox.stop {
            return;
        }
        if !inbox.commands.is_empty()
            || inbox.generation != engine.generation
            || inbox.outstanding != engine.blocked
        {
            continue;
        }
        match delay {
            Some(delay) if delay.is_zero() => {
                drop(inbox);
            }
            Some(delay) => {
                drop(shared.wake.wait_timeout(inbox, delay).unwrap());
            }
            None => {
                drop(shared.wake.wait(inbox).unwrap());
            }
        }
    }
}

#[cfg(test)]
mod tests;
