//! Loopback manifest and asset server shared by app and Rune integration tests.
use serde_json::json;
use std::{
    io::{BufRead, BufReader, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

#[derive(Default)]
struct State {
    stop: AtomicBool,
    paused: AtomicBool,
    requests: AtomicUsize,
}

pub struct Server {
    state: Arc<State>,
    addr: SocketAddr,
    worker: Option<JoinHandle<()>>,
}

impl Server {
    pub fn new(wasm: &[u8]) -> Self {
        Self::plugin(wasm, "org.slew.input", "input.wasm")
    }

    pub fn plugin(wasm: &[u8], id: &'static str, filename: &'static str) -> Self {
        let wasm = wasm.to_vec();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let state = Arc::new(State::default());
        let shared = state.clone();
        let worker = thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                if shared.stop.load(Ordering::Acquire) {
                    break;
                }
                stream
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut lines = BufReader::new(&stream).lines();
                let Some(Ok(line)) = lines.next() else {
                    continue;
                };
                for header in lines {
                    if header.unwrap().is_empty() {
                        break;
                    }
                }
                let path = line.split_whitespace().nth(1).unwrap();
                shared.requests.fetch_add(1, Ordering::SeqCst);
                super::wait_until(|| !shared.paused.load(Ordering::Acquire));
                let data = if path.strip_prefix('/') == Some(filename) {
                    wasm.to_vec()
                } else {
                    manifest(path, &wasm, id, filename)
                };
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    data.len()
                );
                let _ = stream.write_all(&data);
            }
        });
        Self {
            state,
            addr,
            worker: Some(worker),
        }
    }

    pub fn url(&self, path: &str) -> String {
        format!("http://{}/{path}", self.addr)
    }
    pub fn requests(&self) -> usize {
        self.state.requests.load(Ordering::SeqCst)
    }
    pub fn pause(&self, paused: bool) {
        self.state.paused.store(paused, Ordering::Release);
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.state.stop.store(true, Ordering::Release);
        self.pause(false);
        let _ = TcpStream::connect(self.addr);
        self.worker.take().unwrap().join().unwrap();
    }
}

fn manifest(path: &str, wasm: &[u8], id: &str, filename: &str) -> Vec<u8> {
    let mut entry = json!({
        "kind":"wasm","id":id,"version":"1.0.0","abi":5,
        "name":"Interactive Input","locales":{"zh-CN":"交互输入"},
        "filename":filename,"url":filename,
        "sha256":slew_file::libraries::sha256(wasm),"size":wasm.len()
    });
    let entries = match path {
        "/many" => (0..=crate::dialogs::libraries::WINDOW)
            .map(|i| {
                let mut item = entry.clone();
                item["id"] = format!("test.item{i}").into();
                item["filename"] = format!("item{i}.wasm").into();
                item
            })
            .collect(),
        "/slew-plugins.json" => {
            let mut abi = entry.clone();
            abi["id"] = "test.abi".into();
            abi["name"] = "Future ABI".into();
            abi["locales"] = json!({});
            abi["filename"] = "future.wasm".into();
            abi["abi"] = 6.into();
            let mut min = abi.clone();
            min["abi"] = 5.into();
            min["id"] = "test.version".into();
            min["filename"] = "next.wasm".into();
            min["name"] = "Future Slew".into();
            min["min_slew_version"] = "999.0.0".into();
            vec![abi, entry, min]
        }
        _ => {
            match path {
                "/reserved" => entry["kind"] = "circuit".into(),
                "/bad-digest" => entry["sha256"] = "0".repeat(64).into(),
                "/bad-id" => entry["id"] = "wrong.plugin".into(),
                "/other" => entry["version"] = "2.0.0".into(),
                _ => panic!("unexpected repository request {path}"),
            }
            vec![entry]
        }
    };
    serde_json::to_vec(&json!({"schema":1,"entries":entries})).unwrap()
}
