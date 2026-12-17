//! Presentation timing is independent of the electrical clock.
use crate::MaxFrameRate;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Cadence {
    numerator: u64,
    denominator: u64,
}
impl Default for Cadence {
    fn default() -> Self {
        Self::new(MaxFrameRate::default(), None)
    }
}
impl Cadence {
    pub fn new(rate: MaxFrameRate, display: Option<Duration>) -> Self {
        let hz = if rate == MaxFrameRate::Hz120 { 120 } else { 60 };
        if let Some(period) = display.filter(|d| !d.is_zero())
            && (rate == MaxFrameRate::Vsync || period.as_nanos() * hz as u128 >= 1_000_000_000)
        {
            return Self {
                numerator: period.as_nanos().min(u64::MAX as u128) as u64,
                denominator: 1,
            };
        }
        Self {
            numerator: 1_000_000_000,
            denominator: hz,
        }
    }

    /// The first slot strictly after now. A late producer never replays missed frames.
    pub fn next(self, origin: Instant, now: Instant) -> Instant {
        let n = u128::from(self.numerator);
        let d = u128::from(self.denominator);
        let k = now.saturating_duration_since(origin).as_nanos() * d / n + 1;
        origin + Duration::from_nanos((n * k).div_ceil(d) as u64)
    }

    pub fn period(self) -> Duration {
        Duration::from_nanos(self.numerator.div_ceil(self.denominator))
    }
}
#[cfg(test)]
mod tests;
