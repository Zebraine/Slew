//! Wall-clock telemetry, independent of document state and simulation scheduling.
use logisim_editor::SimulationView;
use std::time::{Duration, Instant};

pub const MAINTENANCE_INTERVAL: Duration = Duration::from_millis(250);
const SAMPLE_INTERVAL: Duration = Duration::from_secs(1);

#[derive(Default)]
pub struct RuntimeRates {
    baseline: Option<(Instant, u64)>,
    ticks: u64,
    fps: Option<f64>,
    tick_hz: f64,
}

impl RuntimeRates {
    /// Record only ticks actually accepted by the simulator. Restored circuit
    /// counters and resets must never be interpreted as work performed.
    pub fn record_ticks(&mut self, ticks: u64) {
        self.ticks = self.ticks.saturating_add(ticks);
    }

    /// Reapply the last sample to fresh snapshots. On a maintenance tick
    /// only a change to the formatted display warrants another frame.
    pub fn update(
        &mut self,
        now: Instant,
        frames: u64,
        ticks: u64,
        view: &mut SimulationView,
    ) -> bool {
        if !view.clock_running() {
            *self = Self::default();
            return false;
        }
        let sampling = self
            .baseline
            .is_some_and(|(start, _)| now.saturating_duration_since(start) >= SAMPLE_INTERVAL);
        let before = sampling.then(|| view.telemetry());
        self.record_ticks(ticks);
        self.present(now, frames, view);
        before.is_some_and(|old| old != view.telemetry())
    }

    fn present(&mut self, now: Instant, completed_frames: u64, view: &mut SimulationView) {
        let (started, frames) = *self.baseline.get_or_insert((now, completed_frames));
        let elapsed = now.saturating_duration_since(started);
        if elapsed >= SAMPLE_INTERVAL {
            let seconds = elapsed.as_secs_f64();
            self.fps = Some(completed_frames.saturating_sub(frames) as f64 / seconds);
            self.tick_hz = self.ticks as f64 / seconds;
            self.ticks = 0;
            self.baseline = Some((now, completed_frames));
        }
        view.frames_per_second = self.fps;
        view.actual_tick_hz = self.tick_hz;
    }
}

#[cfg(test)]
mod tests;
