//! Process-wide admission for optional tables, including concurrent
//! preparations. Parking a root drops its tables and their leases.
use std::sync::atomic::{AtomicUsize, Ordering};

const LIMIT: usize = 176 * 1024 * 1024;
#[cfg(test)]
mod tests;

#[cfg(test)]
thread_local! {
    static TEST_LIMIT: std::cell::Cell<usize> = const { std::cell::Cell::new(LIMIT) };
}

#[cfg(test)]
pub(crate) fn without_acceleration<T>(run: impl FnOnce() -> T) -> T {
    let old = TEST_LIMIT.replace(0);
    let result = run();
    TEST_LIMIT.set(old);
    result
}

static LIVE: AtomicUsize = AtomicUsize::new(0);

#[derive(Default)]
pub(crate) struct Estimate(usize);
pub(crate) struct Lease(usize);

impl Estimate {
    pub fn array<T>(&mut self, len: usize) -> Option<()> {
        self.0 = self.0.checked_add(size_of::<T>().checked_mul(len)?)?;
        Some(())
    }
    pub fn reserve(self) -> Option<Lease> {
        #[cfg(test)]
        let limit = TEST_LIMIT.get();
        #[cfg(not(test))]
        let limit = LIMIT;
        LIVE.try_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
            n.checked_add(self.0).filter(|&total| total <= limit)
        })
        .ok()?;
        Some(Lease(self.0))
    }
}
impl Lease {
    pub(crate) fn bytes(&self) -> usize {
        self.0
    }
}
impl Drop for Lease {
    fn drop(&mut self) {
        LIVE.fetch_sub(self.0, Ordering::Relaxed);
    }
}
