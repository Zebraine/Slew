//! Wall-clock pacing belongs to the host. The simulator accepts deterministic integer ticks.
use slew_editor::{SimulationAction, SimulationView, TickHz};
use slew_sim::ProjectSimulator;
use std::time::{Duration, Instant};

const MAX_STEPS: usize = 4096;
const SLICE: Duration = Duration::from_millis(4);

#[derive(Default)]
pub struct Clocks {
    automatic: bool,
    hz: TickHz,
    deadline: Option<Instant>,
}
impl Clocks {
    pub fn rate(&self) -> TickHz {
        self.hz
    }

    pub fn action(&mut self, action: &SimulationAction) {
        match action {
            SimulationAction::ToggleTicks => {
                self.automatic = !self.automatic;
                self.deadline = None;
            }
            SimulationAction::SetTickRate(hz) => {
                self.hz = *hz;
                self.deadline = None;
            }
            SimulationAction::Reset | SimulationAction::ToggleEnabled => self.deadline = None,
            _ => {}
        }
    }
    pub fn present(&self, view: &mut SimulationView) {
        view.automatic_ticks = self.automatic;
        view.tick_hz = self.hz;
    }
    pub fn suspend(&mut self) {
        self.deadline = None;
    }
    #[cfg(test)]
    pub fn poll(
        &mut self,
        now: Instant,
        sim: &mut ProjectSimulator,
        display: Option<Instant>,
        propagate: impl FnMut(&mut ProjectSimulator) -> bool,
    ) -> Option<Duration> {
        self.poll_with_quiescence(now, sim, display, propagate, |_| false)
    }
    pub fn poll_with_quiescence(
        &mut self,
        now: Instant,
        sim: &mut ProjectSimulator,
        display: Option<Instant>,
        propagate: impl FnMut(&mut ProjectSimulator) -> bool,
        settled: impl FnMut(&mut ProjectSimulator) -> bool,
    ) -> Option<Duration> {
        let started = Instant::now();
        self.poll_slice(now, sim, propagate, || started.elapsed(), display, settled)
    }
    #[cfg(test)]
    fn poll_with_elapsed(
        &mut self,
        now: Instant,
        sim: &mut ProjectSimulator,
        propagate: impl FnMut(&mut ProjectSimulator) -> bool,
        elapsed: impl FnMut() -> Duration,
    ) -> Option<Duration> {
        self.poll_slice(now, sim, propagate, elapsed, None, |_| false)
    }
    fn poll_slice(
        &mut self,
        now: Instant,
        sim: &mut ProjectSimulator,
        mut propagate: impl FnMut(&mut ProjectSimulator) -> bool,
        mut elapsed: impl FnMut() -> Duration,
        display: Option<Instant>,
        mut settled: impl FnMut(&mut ProjectSimulator) -> bool,
    ) -> Option<Duration> {
        if !self.automatic
            || !sim.enabled()
            || sim.limited()
            || sim.error().is_some()
            || !sim.has_clocks()
        {
            self.deadline = None;
            return None;
        }
        let Some(hz) = self.hz.hz() else {
            self.suspend();
            return Self::poll_unlimited(now, sim, propagate, elapsed, display, settled);
        };
        let period = Duration::from_secs_f64(1.0 / f64::from(hz.get()));
        let mut due = *self.deadline.get_or_insert(now + period);
        // Absorb normal scheduling jitter, but never replay a stalled worker's backlog.
        if now.saturating_duration_since(due) > Duration::from_millis(50) {
            due = now;
        }
        let mut ticks = 0;
        let mut steps = 0;
        while due <= now {
            if !sim.tick() {
                due = now + period;
                break;
            }
            ticks += 1;
            due += period;
            // Every edge propagates fully before the next one. Bound both work and
            // elapsed time so high rates cannot delay queued commands on a costly circuit.
            while sim.pending_count() > 0
                && sim.enabled()
                && !sim.limited()
                && steps < MAX_STEPS
                && elapsed() < SLICE
            {
                steps += 1;
                if !propagate(sim) {
                    break;
                }
            }
            let pending = sim.pending_count() > 0;
            if sim.limited()
                || !sim.enabled()
                || sim.error().is_some()
                || (!pending && settled(sim))
            {
                self.suspend();
                return None;
            }
            if pending || ticks >= 256 || steps >= MAX_STEPS || elapsed() >= SLICE {
                due = now + elapsed() + period;
                break;
            }
            // Yield between settled edges without changing the next edge's
            // deadline. The caller can service commands or publish immediately.
            if display.is_some_and(|deadline| now + elapsed() >= deadline) {
                break;
            }
        }
        self.deadline = Some(due);
        Some(due.saturating_duration_since(now + elapsed()))
    }

    fn poll_unlimited(
        now: Instant,
        sim: &mut ProjectSimulator,
        mut propagate: impl FnMut(&mut ProjectSimulator) -> bool,
        mut elapsed: impl FnMut() -> Duration,
        display: Option<Instant>,
        mut settled: impl FnMut(&mut ProjectSimulator) -> bool,
    ) -> Option<Duration> {
        let mut ticks = 0u32;
        let mut steps = 0;
        let mut pending = sim.pending_count() > 0;
        loop {
            if !pending {
                if ticks >= 4096 || !sim.tick() {
                    break;
                }
                ticks += 1;
                pending = sim.pending_count() > 0;
            }
            let drive_free = !pending;
            let mut advanced = true;
            if pending {
                steps += 1;
                advanced = propagate(sim);
                if sim.limited() || !sim.enabled() || sim.error().is_some() {
                    return None;
                }
                pending = sim.pending_count() > 0;
            }
            // Observe every tick begun here, including drive-free phases and
            // the last batch in a slice. The caller owns any previous edge.
            if !pending && ticks > 0 && settled(sim) {
                return None;
            }
            if !advanced || steps >= MAX_STEPS {
                break;
            }
            if drive_free && !ticks.is_multiple_of(16) {
                continue;
            }
            let spent = elapsed();
            // A time slice can end mid-edge. Present only at settled boundaries,
            // including the initial settle before the worker records setup steps.
            if spent >= SLICE
                || (!pending
                    && (ticks == 0 || display.is_some_and(|deadline| now + spent >= deadline)))
            {
                break;
            }
        }
        Some(Duration::ZERO)
    }
}

#[cfg(test)]
mod tests;
