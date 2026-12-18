//! Supervise a trusted Python script. Root checks apply to Agent file operations.
//! The interpreter itself runs with the caller's OS permissions.
mod bridge;
mod options;
pub(crate) use options::usage;

use crate::{Error, Result, Service, io, schema::SDK};
use bridge::Bridge;
use options::Options;
use serde_json::{Value, json};
use std::{
    env,
    ffi::{OsStr, OsString},
    fs,
    io::{self as stdio, Read},
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

fn random_hex() -> Result<String> {
    let mut bytes = [0; 16];
    getrandom::fill(&mut bytes).map_err(|e| Error::new("unavailable", e))?;
    Ok(format!("{:032x}", u128::from_be_bytes(bytes)))
}

struct Directory(PathBuf);

impl Directory {
    fn create() -> Result<Self> {
        let path = env::temp_dir().join(format!("logisim-agent-{}", random_hex()?));
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(&path).map_err(io::file_error)?;
        let dir = Self(path);
        fs::write(dir.0.join("logisim_agent.py"), SDK).map_err(io::file_error)?;
        Ok(dir)
    }
}

impl Drop for Directory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

// Drain both pipes concurrently even after reaching the retained prefix.
// A subprocess started by a script may keep a pipe open beyond Python's exit.
const CAPTURE: usize = 64 * 1024;
struct Capture {
    bytes: Arc<Mutex<Vec<u8>>>,
    reader: JoinHandle<()>,
}

impl Capture {
    fn start(mut pipe: impl Read + Send + 'static) -> Result<Self> {
        let bytes = Arc::new(Mutex::new(Vec::new()));
        let buffer = bytes.clone();
        let reader = thread::Builder::new()
            .spawn(move || {
                let mut chunk = [0; 8192];
                loop {
                    match pipe.read(&mut chunk) {
                        Ok(0) => break,
                        Ok(n) => {
                            let mut data = buffer.lock().unwrap();
                            let keep = n.min(CAPTURE + 1 - data.len());
                            data.extend_from_slice(&chunk[..keep]);
                            if data.len() > CAPTURE {
                                drop(data);
                                let _ = stdio::copy(&mut pipe, &mut stdio::sink());
                                break;
                            }
                        }
                        Err(e) if e.kind() == stdio::ErrorKind::Interrupted => continue,
                        Err(_) => break,
                    }
                }
            })
            .map_err(io::file_error)?;
        Ok(Self { bytes, reader })
    }

    fn finish(self) -> (String, bool) {
        let deadline = Instant::now() + Duration::from_millis(100);
        while !self.reader.is_finished() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(1));
        }
        let done = self.reader.is_finished() && self.reader.join().is_ok();
        let data = self.bytes.lock().unwrap();
        (
            String::from_utf8_lossy(&data[..data.len().min(CAPTURE)]).into_owned(),
            !done || data.len() > CAPTURE,
        )
    }
}

struct Interpreter(Child);

impl Drop for Interpreter {
    fn drop(&mut self) {
        if !matches!(self.0.try_wait(), Ok(Some(_))) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

// Load the injected SDK before adding the script's own directory, which
// might contain a different exported SDK. Keep sibling imports and argv.
const BOOTSTRAP: &str = r#"
import sys
if sys.version_info < (3, 10):
    sys.exit("logisim-agent requires Python 3.10 or later")
sys.argv.pop(0)
sys.path[0] = sys.argv.pop(0)
import logisim_agent, os, runpy
sys.path[0] = os.path.dirname(sys.argv[0])
runpy.run_path(sys.argv[0], run_name="__main__")
"#;

pub fn run(service: Service, args: &[OsString]) -> Result<Value> {
    let opts = Options::parse(&service, args)?;
    let directory = Directory::create()?;
    let mut paths = vec![directory.0.clone()];
    if let Some(existing) = env::var_os("PYTHONPATH") {
        paths.extend(env::split_paths(&existing));
    }
    let python_path = env::join_paths(paths).map_err(Error::invalid)?;
    let root = service
        .root
        .as_ref()
        .map(|root| root.resolve(std::path::Path::new(".")))
        .transpose()?;
    let token = random_hex()?;
    let mut bridge = Bridge::bind(service, token.clone()).map_err(io::file_error)?;
    let address = bridge.address().map_err(io::file_error)?;
    let spawn = |python: &OsStr| {
        let mut command = Command::new(python);
        command
            .args(["-B", "-u", "-c", BOOTSTRAP])
            .arg(&directory.0)
            .arg(&opts.script)
            .args(opts.args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .env("PYTHONPATH", &python_path)
            .env("PYTHONIOENCODING", "utf-8")
            .env("LOGISIM_AGENT_ADDR", &address)
            .env("LOGISIM_AGENT_TOKEN", &token)
            .env(
                "LOGISIM_AGENT_POLICY_FIELDS",
                json!(opts.policy_fields).to_string(),
            )
            .env("LOGISIM_AGENT_POLICY", json!(opts.policy).to_string());
        for (key, path) in [
            ("LOGISIM_AGENT_OUTPUT", &opts.output),
            ("LOGISIM_AGENT_ROOT", &root),
        ] {
            if let Some(path) = path {
                command.env(key, path);
            } else {
                command.env_remove(key);
            }
        }
        command.spawn()
    };
    let start = Instant::now();
    let child = spawn(opts.python.unwrap_or(OsStr::new("python3")))
        .or_else(|e| {
            if cfg!(windows) && opts.python.is_none() && e.kind() == stdio::ErrorKind::NotFound {
                spawn(OsStr::new("python"))
            } else {
                Err(e)
            }
        })
        .map_err(|e| {
            Error::new(
                "python_unavailable",
                format!("Could not launch Python: {e}"),
            )
        })?;
    let mut child = Interpreter(child);
    let stdout = Capture::start(child.0.stdout.take().unwrap())?;
    let stderr = Capture::start(child.0.stderr.take().unwrap())?;
    let (status, timeout) = loop {
        if let Some(status) = child.0.try_wait().map_err(io::file_error)? {
            break (status, false);
        }
        if start.elapsed() >= opts.timeout {
            child.0.kill().map_err(io::file_error)?;
            break (child.0.wait().map_err(io::file_error)?, true);
        }
        bridge.poll().map_err(io::file_error)?;
        thread::sleep(Duration::from_millis(5));
    };
    let requests = bridge.finish();
    let (stdout, stdout_truncated) = stdout.finish();
    let (stderr, stderr_truncated) = stderr.finish();
    let result = json!({
        "script":opts.script, "exit_code":status.code(), "output":opts.output,
        "policy":opts.policy, "requests_served":requests, "duration_ms":start.elapsed().as_millis(),
        "stdout":stdout,"stderr":stderr, "stdout_truncated":stdout_truncated,"stderr_truncated":stderr_truncated
    });
    let mut error = if timeout {
        Error::new(
            "script_timeout",
            format!("Script exceeded {} seconds.", opts.timeout.as_secs()),
        )
    } else if !status.success() {
        Error::new("script_failed", format!("Python exited with {status}."))
    } else {
        return Ok(result);
    };
    error.details = result;
    Err(error)
}
