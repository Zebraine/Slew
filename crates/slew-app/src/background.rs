//! One worker and its latest replacement request. Cancellation is cooperative;
//! polling never joins a running worker, while shutdown always cancels and joins.
//! Request validity and document changes remain the caller's responsibility.
use std::{
    io,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
};

#[derive(Clone, Default)]
pub(crate) struct Cancellation(Arc<AtomicBool>);

impl Cancellation {
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }

    pub(crate) fn check(&self) -> Result<(), String> {
        if self.is_cancelled() {
            Err("Cancelled".into())
        } else {
            Ok(())
        }
    }

    pub(crate) fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

struct Running<R, T> {
    request: R,
    cancellation: Cancellation,
    thread: JoinHandle<T>,
}

pub(crate) struct LatestJob<R, T> {
    running: Option<Running<R, T>>,
    waiting: Option<R>,
}

impl<R, T> Default for LatestJob<R, T> {
    fn default() -> Self {
        Self {
            running: None,
            waiting: None,
        }
    }
}

impl<R, T> LatestJob<R, T> {
    pub fn submit(&mut self, request: R) {
        self.waiting = Some(request);
        if let Some(running) = &self.running {
            running.cancellation.cancel();
        }
    }

    /// Cancel obsolete work, then deliver an uncancelled completion at most once.
    /// A replacement also suppresses results that finished before this poll.
    pub fn poll(&mut self, pending: impl FnOnce(&R) -> bool) -> Option<(R, thread::Result<T>)> {
        let running = self.running.as_ref()?;
        if !pending(&running.request) {
            running.cancellation.cancel();
        }
        if !running.thread.is_finished() {
            return None;
        }
        let running = self.running.take().unwrap();
        let result = running.thread.join();
        (!running.cancellation.is_cancelled()).then_some((running.request, result))
    }

    pub fn running(&self) -> bool {
        self.running.is_some()
    }
    pub fn is_idle(&self) -> bool {
        self.running.is_none() && self.waiting.is_none()
    }
}

impl<R: Clone + Send + 'static, T: Send + 'static> LatestJob<R, T> {
    /// Start the waiting request once its predecessor has been joined. Return
    /// the request and OS error only if spawning fails; invalid requests expire.
    pub fn start(
        &mut self,
        name: &str,
        pending: impl FnOnce(&R) -> bool,
        execute: impl FnOnce(R, Cancellation) -> T + Send + 'static,
        wake: impl FnOnce() + Send + 'static,
    ) -> Option<(R, io::Error)> {
        if self.running.is_some() {
            return None;
        }
        let request = self.waiting.take()?;
        if !pending(&request) {
            return None;
        }
        let input = request.clone();
        let cancellation = Cancellation::default();
        let flag = cancellation.clone();
        match thread::Builder::new().name(name.into()).spawn(move || {
            let result = execute(input, flag);
            wake();
            result
        }) {
            Ok(thread) => {
                self.running = Some(Running {
                    request,
                    cancellation,
                    thread,
                });
                None
            }
            Err(error) => Some((request, error)),
        }
    }
}

impl<R, T> Drop for LatestJob<R, T> {
    fn drop(&mut self) {
        if let Some(running) = self.running.take() {
            running.cancellation.cancel();
            let _ = running.thread.join();
        }
    }
}

// A persistent, parked worker for latency-sensitive jobs. Unlike LatestJob,
// results are ready before the wake, without polling JoinHandle::is_finished.
// Both mailboxes are bounded to one and accept owned, non-Clone transactions.
type Task<T> = Box<dyn FnOnce(&Cancellation) -> T + Send>;
type Completion<T> = (u64, thread::Result<T>);

pub(crate) struct LatestWorker<T> {
    requests: async_channel::Sender<(u64, Cancellation, Task<T>)>,
    result: Arc<Mutex<Option<Completion<T>>>>,
    generation: u64,
    current: Cancellation,
    thread: Option<JoinHandle<()>>,
}

impl<T: Send + 'static> LatestWorker<T> {
    pub fn new(name: &str, wake: impl Fn() + Send + 'static) -> io::Result<Self> {
        let (requests, queue) = async_channel::bounded::<(u64, Cancellation, Task<T>)>(1);
        let result = Arc::new(Mutex::new(None));
        let done = Arc::clone(&result);
        let thread = thread::Builder::new().name(name.into()).spawn(move || {
            while let Ok((id, token, task)) = queue.recv_blocking() {
                if token.is_cancelled() {
                    continue;
                }
                let result =
                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| task(&token)));
                // Serialize publication with cancellation so a stale result
                // cannot keep a recovery lease while the next job starts.
                let mut slot = done.lock().unwrap();
                if !token.is_cancelled() {
                    *slot = Some((id, result));
                    drop(slot);
                    wake();
                }
            }
        })?;
        Ok(Self {
            requests,
            result,
            generation: 0,
            current: Default::default(),
            thread: Some(thread),
        })
    }

    pub fn submit(&mut self, task: impl FnOnce(&Cancellation) -> T + Send + 'static) {
        self.cancel();
        self.generation += 1;
        self.current = Cancellation::default();
        self.requests
            .force_send((self.generation, self.current.clone(), Box::new(task)))
            .expect("preparation worker stopped");
    }

    pub fn cancel(&self) {
        self.current.cancel();
        let discarded = self.result.lock().unwrap().take();
        drop(discarded);
    }

    pub fn ready(&self) -> bool {
        self.result.lock().unwrap().is_some()
    }

    pub fn take(&self) -> Option<thread::Result<T>> {
        let (id, result) = self.result.lock().unwrap().take()?;
        (self.generation == id && !self.current.is_cancelled()).then_some(result)
    }
}

impl<T> Drop for LatestWorker<T> {
    fn drop(&mut self) {
        self.current.cancel();
        self.requests.close();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
pub(crate) mod support;
