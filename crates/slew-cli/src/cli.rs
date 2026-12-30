//! Serve JSON lines in order, even when workers finish out of order. A command waiting for
//! its session never occupies one of the active execution slots.
mod router;
use crate::{Error, Request, Service, io, wire_envelope};
use router::{Completion, Router};
use serde_json::Value;
use std::{
    collections::{BTreeMap, VecDeque},
    io::{BufRead, Write},
    sync::mpsc,
    thread,
};

enum Event {
    Line(crate::Result<Value>),
    Eof(std::io::Result<()>),
    Session(Completion),
    Global(u64, Vec<u8>),
}

fn frame(result: crate::Result<Value>) -> Vec<u8> {
    let mut frame = serde_json::to_vec(&wire_envelope(result)).expect("JSON envelope");
    frame.push(b'\n');
    frame
}

/// Settings and bundle writes form a barrier across otherwise independent sessions.
fn ready(queue: &VecDeque<(u64, Request)>, router: &Router, active: usize) -> Option<usize> {
    for (i, (_, request)) in queue.iter().enumerate() {
        if matches!(
            request,
            Request::SettingsPatch { .. }
                | Request::BundleImport(_)
                | Request::ProjectExportBundle { .. }
        ) {
            return (i == 0 && active == 0).then_some(i);
        }
        if !request.session().is_some_and(|s| router.busy(s)) {
            return Some(i);
        }
    }
    None
}

pub fn run(
    service: Service,
    jobs: usize,
    input: impl BufRead + Send + 'static,
    mut out: impl Write,
) -> std::io::Result<()> {
    if !(1..=64).contains(&jobs) {
        return Err(std::io::Error::other("Invalid worker count."));
    }
    if jobs == 1 {
        let mut service = service;
        return io::lines(input, |line| {
            let result = line
                .and_then(Request::from_json)
                .and_then(|r| service.call(r));
            io::write(&mut out, &wire_envelope(result))
        });
    }
    let mut router = Router::new(service.peer());
    let (events, inbox) = mpsc::channel();
    let (credits, reader) = io::reader(input, events.clone(), Event::Line, Event::Eof)?;
    let mut queue = VecDeque::new();
    let mut replies = BTreeMap::new();
    let (mut issued, mut next) = (0u64, 0u64);
    let mut active = 0;
    let mut eof = None;
    let mut exporting = false;
    thread::scope(|scope| -> std::io::Result<()> {
        while eof.is_none() || next != issued {
            match inbox.recv().expect("CLI event channel") {
                Event::Line(line) => {
                    let seq = issued;
                    issued += 1;
                    match line.and_then(Request::from_json) {
                        Ok(request) => queue.push_back((seq, request)),
                        Err(e) => {
                            replies.insert(seq, frame(Err(e)));
                        }
                    }
                }
                Event::Eof(result) => eof = Some(result),
                Event::Session(done) => {
                    for (id, reply) in router.finish(done) {
                        replies.insert(id, reply);
                        active -= 1;
                    }
                }
                Event::Global(seq, reply) => {
                    replies.insert(seq, reply);
                    active -= 1;
                }
            }
            exporting &= active != 0;
            while active < jobs && !exporting {
                let Some(i) = ready(&queue, &router, active) else {
                    break;
                };
                let (seq, request) = queue.remove(i).unwrap();
                let export = matches!(request, Request::ProjectExportBundle { .. });
                let tx = events.clone();
                if request.session().is_none()
                    && matches!(
                        request,
                        Request::SettingsCatalog {}
                            | Request::LibraryCatalog { .. }
                            | Request::BundleInspect { .. }
                            | Request::SettingsGet { .. }
                            | Request::ComponentCatalog { .. }
                            | Request::ComponentGeometry(_)
                            | Request::GeometryVariants(_)
                            | Request::PluginCatalog { .. }
                    )
                {
                    let mut worker = service.peer();
                    scope.spawn(move || {
                        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            worker.call(request)
                        }))
                        .unwrap_or_else(|_| {
                            Err(Error::new("worker_stopped", "CLI worker stopped."))
                        });
                        let _ = tx.send(Event::Global(seq, frame(result)));
                    });
                    active += 1;
                } else if let Some(reply) = router.submit(seq, request, move |done| {
                    let _ = tx.send(Event::Session(done));
                }) {
                    replies.insert(seq, reply);
                } else {
                    exporting = export;
                    active += 1;
                }
            }
            while let Some(reply) = replies.remove(&next) {
                out.write_all(&reply)?;
                out.flush()?;
                let _ = credits.send(());
                next += 1;
            }
        }
        Ok(())
    })?;
    reader
        .join()
        .map_err(|_| std::io::Error::other("CLI input reader stopped"))?;
    eof.expect("input ended")
}
