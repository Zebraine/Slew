mod json;
use crate::{Error, Result};
use serde_json::Value;
use std::{
    fs,
    io::{BufRead, Read, Write},
    path::Path,
};

pub(crate) fn file_error(e: std::io::Error) -> Error {
    Error::new(
        if e.kind() == std::io::ErrorKind::NotFound {
            "not_found"
        } else {
            "io"
        },
        e,
    )
}
pub fn read(path: &Path) -> Result<Vec<u8>> {
    read_limited(path, slew_file::MAX_BYTES)
}
#[cfg(test)]
thread_local! {
    pub(crate) static READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}
pub(crate) fn read_limited(path: &Path, limit: usize) -> Result<Vec<u8>> {
    #[cfg(test)]
    READS.set(READS.get() + 1);
    if path.to_str().is_none() {
        return Err(Error::invalid("Protocol paths must be valid UTF-8."));
    }
    if !fs::metadata(path).map_err(file_error)?.is_file() {
        return Err(Error::invalid("Expected a regular file."));
    }
    let mut bytes = Vec::new();
    fs::File::open(path)
        .map_err(file_error)?
        .take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(file_error)?;
    if bytes.len() > limit {
        return Err(Error::new(
            "too_large",
            format!("File exceeds {} MiB.", limit / (1024 * 1024)),
        ));
    }
    Ok(bytes)
}

pub fn write(out: &mut impl Write, value: &impl serde::Serialize) -> std::io::Result<()> {
    serde_json::to_writer(&mut *out, value)?;
    out.write_all(b"\n")?;
    out.flush()
}

/// Parse a structured command-line option with the same duplicate-key policy as stdio.
pub fn json_option(text: &str) -> Result<Value> {
    if text.len() > slew_file::MAX_BYTES {
        return Err(Error::new("too_large", "Option exceeds 8 MiB."));
    }
    parse_json(text.as_bytes()).map_err(Error::invalid)
}

pub fn parse_json(bytes: &[u8]) -> serde_json::Result<Value> {
    json::decode(bytes, &mut String::new())
}

/// Decode an external JSON document before interpreting its schema.
pub fn document(bytes: &[u8]) -> Result<Value> {
    let mut path = String::new();
    json::decode(bytes, &mut path).map_err(|e| {
        let mut error = if e.is_data() {
            Error::invalid(e)
        } else {
            Error::new("invalid_json", e)
        };
        if !path.is_empty() {
            error.details["field_path"] = path.into();
        }
        error
    })
}

/// Drain oversized lines without accumulating them or treating their suffix as another request.
pub fn lines(
    mut input: impl BufRead,
    mut handle: impl FnMut(Result<Value>) -> std::io::Result<()>,
) -> std::io::Result<()> {
    let mut bytes = Vec::new();
    loop {
        bytes.clear();
        if (&mut input)
            .take(slew_file::MAX_BYTES as u64 + 1)
            .read_until(b'\n', &mut bytes)?
            == 0
        {
            return Ok(());
        }
        let value = if bytes.len() > slew_file::MAX_BYTES {
            if bytes.last() != Some(&b'\n') {
                input.skip_until(b'\n')?;
            }
            Err(Error::new("too_large", "Request exceeds 8 MiB."))
        } else {
            document(&bytes)
        };
        handle(value)?;
    }
}

/// A blocking reader independent of dispatch and stdout. Return a credit
/// only after writing the reply, bounding even an out-of-order backlog.
pub(crate) fn reader<E: Send + 'static>(
    input: impl BufRead + Send + 'static,
    events: std::sync::mpsc::Sender<E>,
    line: fn(Result<Value>) -> E,
    eof: fn(std::io::Result<()>) -> E,
) -> std::io::Result<(std::sync::mpsc::Sender<()>, std::thread::JoinHandle<()>)> {
    use std::{io::ErrorKind, sync::mpsc, thread};
    let (credits, permits) = mpsc::channel();
    for _ in 0..64 {
        credits.send(()).expect("reader permit channel");
    }
    let reader = thread::Builder::new()
        .name("cli-stdin".into())
        .spawn(move || {
            let result = lines(input, |value| {
                permits.recv().map_err(|_| ErrorKind::BrokenPipe)?;
                events
                    .send(line(value))
                    .map_err(|_| ErrorKind::BrokenPipe.into())
            });
            let _ = events.send(eof(result));
        })?;
    Ok((credits, reader))
}
