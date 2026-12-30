use super::super::{Transport, TransportPolicy};
use serde_json::{Value, json};
use slew_file::libraries::sha256;
use slew_plugin_fixtures::ModuleDir;
use std::{
    io::{BufRead, BufReader, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::Duration,
};
use url::Url;

pub const LOCAL: TransportPolicy = TransportPolicy::LocalAndLoopback;
pub const REMOTE: TransportPolicy = TransportPolicy::HttpsOnly;
pub const BASE: &str = "https://example.org/path/slew-plugins.json";

pub fn local() -> Transport {
    Transport::new(LOCAL)
}

pub fn entry(bytes: &[u8]) -> Value {
    json!({
        "kind":"wasm","id":"org.slew.input","version":"1.0.0","abi":5,
        "name":"Input","locales":{"zh-CN":"输入"},"min_slew_version":"0.8.0",
        "filename":"input.wasm","url":"assets/input.wasm",
        "sha256":sha256(bytes),"size":bytes.len()
    })
}

pub fn document(entry: Value) -> Vec<u8> {
    json!({"schema":1,"entries":[entry]})
        .to_string()
        .into_bytes()
}

pub fn repo(root: &ModuleDir, entry: Value) -> String {
    Url::from_file_path(root.write("repo/slew-plugins.json", &document(entry)))
        .unwrap()
        .into()
}

pub fn response(headers: &str, bytes: &[u8]) -> Vec<u8> {
    let mut data = format!("HTTP/1.1 200 OK\r\nConnection: close\r\n{headers}\r\n").into_bytes();
    data.extend(bytes);
    data
}

pub fn redirect(location: &str) -> Vec<u8> {
    format!("HTTP/1.1 302 Found\r\nLocation: {location}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").into_bytes()
}

pub struct Server {
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl Server {
    pub fn new(handler: impl Fn(&str) -> Vec<u8> + Send + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let worker = thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                if stopped.load(Ordering::Relaxed) {
                    break;
                }
                stream
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                stream
                    .set_write_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut lines = BufReader::new(&stream).lines();
                let line = lines.next().unwrap().unwrap();
                for header in lines {
                    if header.unwrap().is_empty() {
                        break;
                    }
                }
                let path = line.split_whitespace().nth(1).unwrap();
                let _ = stream.write_all(&handler(path));
            }
        });
        Self {
            addr,
            stop,
            worker: Some(worker),
        }
    }

    pub fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.addr)
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = TcpStream::connect(self.addr);
        self.worker.take().unwrap().join().unwrap();
    }
}
