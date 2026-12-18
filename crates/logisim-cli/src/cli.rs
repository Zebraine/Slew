//! The idless CLI assigns local sequence numbers. A command waiting for
//! its session never occupies one of the active execution slots.
use crate::{
    Error, Request, Service, envelope, io,
    mcp::router::{Completion, Router},
};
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

fn frame(_: &Value, result: crate::Result<Value>) -> Vec<u8> {
    let mut frame = serde_json::to_vec(&envelope(result)).expect("JSON envelope");
    frame.push(b'\n');
    frame
}

/// Skip busy sessions without letting a later command overtake a settings
/// write. Global reads can overlap, writes run on the coordinator at a barrier.
fn ready(queue: &VecDeque<(u64, Request)>, router: &Router, active: usize) -> Option<usize> {
    for (i, (_, request)) in queue.iter().enumerate() {
        if matches!(request, Request::SettingsPatch { .. }) {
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
    parse: fn(&Service, Value) -> crate::Result<Request>,
) -> std::io::Result<()> {
    if !(1..=64).contains(&jobs) {
        return Err(std::io::Error::other("Invalid worker count."));
    }
    let mut router = Router::with_encoder(service.peer(), frame);
    let (events, inbox) = mpsc::channel();
    let (credits, reader) = io::reader(input, events.clone(), Event::Line, Event::Eof)?;
    let mut queue = VecDeque::new();
    let mut replies = BTreeMap::new();
    let (mut issued, mut next) = (0u64, 0u64);
    let mut active = 0;
    let mut eof = None;
    thread::scope(|scope| -> std::io::Result<()> {
        while eof.is_none() || next != issued {
            match inbox.recv().expect("CLI event channel") {
                Event::Line(line) => {
                    let seq = issued;
                    issued += 1;
                    match line.and_then(|v| parse(&service, v)) {
                        Ok(request) => queue.push_back((seq, request)),
                        Err(e) => {
                            replies.insert(seq, frame(&Value::Null, Err(e)));
                        }
                    }
                }
                Event::Eof(result) => eof = Some(result),
                Event::Session(done) => {
                    for (id, reply) in router.finish_tagged(done) {
                        replies.insert(id.as_u64().expect("CLI sequence number"), reply);
                        active -= 1;
                    }
                }
                Event::Global(seq, reply) => {
                    replies.insert(seq, reply);
                    active -= 1;
                }
            }
            while active < jobs {
                let Some(i) = ready(&queue, &router, active) else {
                    break;
                };
                let (seq, request) = queue.remove(i).unwrap();
                let tx = events.clone();
                if matches!(
                    request,
                    Request::SettingsCatalog {}
                        | Request::SettingsGet { .. }
                        | Request::ProjectCatalog {}
                        | Request::PluginCatalog { .. }
                ) {
                    let mut worker = service.peer();
                    scope.spawn(move || {
                        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            worker.call(request)
                        }))
                        .unwrap_or_else(|_| {
                            Err(Error::new("worker_stopped", "CLI worker stopped."))
                        });
                        let _ = tx.send(Event::Global(seq, frame(&Value::Null, result)));
                    });
                    active += 1;
                } else if let Some(reply) =
                    router.submit(&seq.into(), Ok(request), None, move |done| {
                        let _ = tx.send(Event::Session(done));
                    })
                {
                    replies.insert(seq, reply);
                } else {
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
