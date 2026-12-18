//! One FIFO mailbox and owner per session. A fork reserves its ID on the
//! connection thread, takes its snapshot in source order, and binds new VMs
//! on the child thread. Only the source waits for that child's startup.
use super::tool_frame;
use crate::{Error, Request, Service, new_session_id, project::ForkSeed, unknown_session};
use serde_json::Value;
use std::{
    collections::{HashMap, VecDeque},
    panic::{AssertUnwindSafe, catch_unwind},
    path::PathBuf,
    sync::mpsc::{self, Sender},
    thread::{self, JoinHandle},
};

fn stopped() -> Error {
    Error::new("worker_stopped", "The project session worker stopped.")
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Opening,
    Ready,
    Closing,
}

type Notify = Box<dyn Fn(Completion) + Send>;
type Execute = Box<dyn FnMut(&mut Service, Request) -> crate::Result<Value> + Send>;

enum Start {
    Open(PathBuf, Value),
    Fork(Box<ForkSeed>, Sender<crate::Result<Value>>),
}

struct Job {
    id: Value,
    request: crate::Result<Request>,
    fork: Option<(String, Notify)>,
}

struct Pending {
    id: Value,
    reserved: Option<String>,
}

struct Worker {
    jobs: Sender<Job>,
    thread: JoinHandle<()>,
    state: State,
    // Includes calls after a queued close so their errors follow its reply.
    pending: VecDeque<Pending>,
}

pub(super) struct Completion {
    session: String,
    outcome: Outcome,
}

enum Outcome {
    Reply(Vec<u8>, Option<Worker>),
    Last(Vec<u8>),
    Stopped,
}

impl Worker {
    fn spawn(
        host: &Service,
        session: String,
        start: Start,
        mut execute: Execute,
        notify: Notify,
    ) -> crate::Result<Self> {
        let root = host.root.clone();
        let cache = host.cache.clone();
        let wasm_cache = host.wasm_cache.clone();
        let (jobs, mailbox) = mpsc::channel::<Job>();
        let mut pending = VecDeque::new();
        let state = match &start {
            Start::Open(_, id) => {
                pending.push_back(Pending {
                    id: id.clone(),
                    reserved: None,
                });
                State::Opening
            }
            Start::Fork(..) => State::Ready,
        };
        let thread = thread::Builder::new()
            .name(format!("session-{}", &session[..8]))
            .spawn(move || {
                let report = |outcome| {
                    notify(Completion {
                        session: session.clone(),
                        outcome,
                    })
                };
                let mut registered = state == State::Opening;
                let run = || {
                    let mut service = Service {
                        root,
                        wasm_cache,
                        cache,
                        ..Service::default()
                    };
                    match start {
                        Start::Open(path, id) => {
                            let opened = service.open_session(session.clone(), &path);
                            let ready = opened.is_ok();
                            let frame = tool_frame(&id, opened);
                            if !ready {
                                return Some(frame);
                            }
                            report(Outcome::Reply(frame, None));
                        }
                        Start::Fork(seed, ready) => {
                            let opened = service.open_fork(session.clone(), *seed);
                            let success = opened.is_ok();
                            if ready.send(opened).is_err() || !success {
                                return None;
                            }
                            registered = true;
                        }
                    }
                    for job in mailbox {
                        if let Some((key, notify)) = job.fork {
                            let Ok(Request::SimulationFork { checkpoint, .. }) = job.request else {
                                unreachable!()
                            };
                            let result = service
                                .fork_seed(&session, checkpoint)
                                .and_then(|seed| Self::fork(&service, key, seed, notify));
                            let outcome = match result {
                                Ok((worker, data)) => {
                                    Outcome::Reply(tool_frame(&job.id, Ok(data)), Some(worker))
                                }
                                Err(error) => Outcome::Reply(tool_frame(&job.id, Err(error)), None),
                            };
                            report(outcome);
                            continue;
                        }
                        let closing = matches!(job.request, Ok(Request::ProjectClose { .. }));
                        let result = job
                            .request
                            .and_then(|request| execute(&mut service, request));
                        let frame = tool_frame(&job.id, result);
                        if closing {
                            return Some(frame);
                        }
                        report(Outcome::Reply(frame, None));
                    }
                    None
                };
                match catch_unwind(AssertUnwindSafe(run)) {
                    Ok(Some(last)) => report(Outcome::Last(last)),
                    Err(_) if registered => report(Outcome::Stopped),
                    // Startup panic disconnects the private ready channel.
                    Err(_) | Ok(None) => {}
                }
            })
            .map_err(|e| Error::new("worker_stopped", e))?;
        Ok(Self {
            jobs,
            thread,
            state,
            pending,
        })
    }

    fn fork(
        host: &Service,
        key: String,
        seed: ForkSeed,
        notify: Notify,
    ) -> crate::Result<(Self, Value)> {
        let (ready, rx) = mpsc::channel();
        let worker = Self::spawn(
            host,
            key,
            Start::Fork(Box::new(seed), ready),
            Box::new(Service::call),
            notify,
        )?;
        match rx.recv().unwrap_or_else(|_| Err(stopped())) {
            Ok(data) => Ok((worker, data)),
            Err(error) => {
                worker.join();
                Err(error)
            }
        }
    }

    fn join(self) {
        drop(self.jobs);
        let _ = self.thread.join();
    }
}

pub(super) struct Router {
    service: Service,
    // None is a reserved slot, counted immediately against the session limit.
    workers: HashMap<String, Option<Worker>>,
}

impl Router {
    pub fn new(service: Service) -> Self {
        Self {
            service,
            workers: HashMap::new(),
        }
    }

    fn open(
        &mut self,
        id: &Value,
        path: PathBuf,
        execute: impl FnMut(&mut Service, Request) -> crate::Result<Value> + Send + 'static,
        notify: impl Fn(Completion) + Send + 'static,
    ) -> crate::Result<()> {
        let key = new_session_id(&self.workers)?;
        let worker = Worker::spawn(
            &self.service,
            key.clone(),
            Start::Open(path, id.clone()),
            Box::new(execute),
            Box::new(notify),
        )?;
        self.workers.insert(key, Some(worker));
        Ok(())
    }

    /// An immediate frame or one outstanding reply delivered via notify.
    pub fn submit(
        &mut self,
        id: &Value,
        mut request: crate::Result<Request>,
        session_hint: Option<&str>,
        notify: impl Fn(Completion) + Send + 'static,
    ) -> Option<Vec<u8>> {
        if let Ok(Request::ProjectOpen { path }) = request {
            return self
                .open(id, path, Service::call, notify)
                .err()
                .map(|error| tool_frame(id, Err(error)));
        }
        let key = match &request {
            Ok(request) => request.session(),
            Err(_) => session_hint,
        };
        let Some((key, state)) = key
            .and_then(|key| Some((key.to_owned(), self.workers.get(key)?.as_ref()?.state)))
            .filter(|(_, state)| *state != State::Opening)
        else {
            return Some(tool_frame(id, request.and_then(|r| self.service.call(r))));
        };
        // Rejections, including session_limit, follow earlier source commands.
        let mut fork = None;
        let mut reserved = None;
        if state == State::Ready && matches!(request, Ok(Request::SimulationFork { .. })) {
            match new_session_id(&self.workers) {
                Ok(child) => {
                    self.workers.insert(child.clone(), None);
                    reserved = Some(child.clone());
                    fork = Some((child, Box::new(notify) as Notify));
                }
                Err(error) => request = Err(error),
            }
        }
        let worker = self.workers.get_mut(&key).unwrap().as_mut().unwrap();
        worker.pending.push_back(Pending {
            id: id.clone(),
            reserved,
        });
        if state != State::Closing {
            if matches!(request, Ok(Request::ProjectClose { .. })) {
                worker.state = State::Closing;
            }
            // A disconnected receiver has already posted a terminal completion.
            let _ = worker.jobs.send(Job {
                id: id.clone(),
                request,
                fork,
            });
        }
        None
    }

    pub fn finish(&mut self, done: Completion) -> Vec<Vec<u8>> {
        if let Outcome::Reply(frame, child) = done.outcome {
            let worker = self
                .workers
                .get_mut(&done.session)
                .and_then(Option::as_mut)
                .expect("registered worker");
            let pending = worker.pending.pop_front().expect("outstanding request");
            if worker.state == State::Opening {
                worker.state = State::Ready;
            }
            if let Some(key) = pending.reserved {
                if let Some(child) = child {
                    self.workers.insert(key, Some(child));
                } else {
                    self.workers.remove(&key);
                }
            }
            return vec![frame];
        }
        let mut worker = self
            .workers
            .remove(&done.session)
            .flatten()
            .expect("terminal worker");
        let mut frames = Vec::with_capacity(worker.pending.len());
        let error = if let Outcome::Last(frame) = done.outcome {
            worker.pending.pop_front();
            frames.push(frame);
            unknown_session
        } else {
            stopped
        };
        for pending in worker.pending.drain(..) {
            if let Some(key) = pending.reserved {
                self.workers.remove(&key);
            }
            frames.push(tool_frame(&pending.id, Err(error())));
        }
        worker.join();
        frames
    }
}
impl Drop for Router {
    fn drop(&mut self) {
        for worker in self.workers.drain().filter_map(|(_, worker)| worker) {
            worker.join();
        }
    }
}

#[cfg(test)]
mod tests;
