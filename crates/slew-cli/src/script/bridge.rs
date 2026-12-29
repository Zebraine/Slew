//! One service per script, including across reconnects. Keep a shutdown
//! handle for each peer so a silent client cannot stall script teardown.
use crate::{Request, Service, io, wire_envelope};
use serde_json::json;
use std::{
    io::{self as stdio, BufRead, BufReader, BufWriter, Read},
    net::{Ipv4Addr, Shutdown, TcpListener, TcpStream},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

struct State {
    token: String,
    service: Mutex<Service>,
    stopped: AtomicBool,
    requests: AtomicUsize,
}

impl State {
    fn serve(&self, socket: &TcpStream) -> stdio::Result<()> {
        // Accepted sockets can inherit nonblocking mode on some platforms.
        socket.set_nonblocking(false)?;
        socket.set_read_timeout(Some(Duration::from_secs(2)))?;
        socket.set_nodelay(true)?;
        let mut reader = BufReader::new(socket);
        let mut auth = Vec::new();
        reader.by_ref().take(256).read_until(b'\n', &mut auth)?;
        if !auth.ends_with(b"\n") || io::parse_json(&auth).ok() != Some(json!({"auth":self.token}))
        {
            return Ok(());
        }
        socket.set_read_timeout(None)?;
        let mut writer = BufWriter::new(socket);
        io::write(&mut writer, &wire_envelope(Ok(json!({}))))?;
        io::lines(reader, |line| {
            let request = line.and_then(Request::from_json);
            let mut service = self
                .service
                .lock()
                .map_err(|_| stdio::Error::other("CLI stopped"))?;
            if self.stopped.load(Ordering::Acquire) {
                return Err(stdio::ErrorKind::Interrupted.into());
            }
            let result = request.and_then(|request| {
                self.requests.fetch_add(1, Ordering::Relaxed);
                service.call(request)
            });
            drop(service);
            io::write(&mut writer, &wire_envelope(result))
        })
    }
}

pub(super) struct Bridge {
    listener: TcpListener,
    state: Arc<State>,
    peers: Vec<(TcpStream, JoinHandle<()>)>,
}

impl Bridge {
    pub fn bind(service: Service, token: String) -> stdio::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        listener.set_nonblocking(true)?;
        Ok(Self {
            listener,
            state: Arc::new(State {
                token,
                service: Mutex::new(service),
                stopped: AtomicBool::new(false),
                requests: AtomicUsize::new(0),
            }),
            peers: Vec::new(),
        })
    }

    pub fn address(&self) -> stdio::Result<String> {
        Ok(self.listener.local_addr()?.to_string())
    }

    pub fn poll(&mut self) -> stdio::Result<()> {
        for i in (0..self.peers.len()).rev() {
            if self.peers[i].1.is_finished() {
                self.peers
                    .swap_remove(i)
                    .1
                    .join()
                    .map_err(|_| stdio::Error::other("CLI bridge stopped"))?;
            }
        }
        let (socket, _) = match self.listener.accept() {
            Ok(peer) => peer,
            Err(e)
                if matches!(
                    e.kind(),
                    stdio::ErrorKind::WouldBlock | stdio::ErrorKind::Interrupted
                ) =>
            {
                return Ok(());
            }
            Err(e) => return Err(e),
        };
        if self.peers.len() < 8 {
            let shutdown = socket.try_clone()?;
            let state = self.state.clone();
            let worker = thread::Builder::new()
                .name("cli-script".into())
                .spawn(move || {
                    // Malformed authentication and disconnects only end this peer.
                    let _ = state.serve(&socket);
                    let _ = socket.shutdown(Shutdown::Both);
                })?;
            self.peers.push((shutdown, worker));
        }
        Ok(())
    }

    pub fn finish(self) -> usize {
        let state = self.state.clone();
        drop(self);
        state.requests.load(Ordering::Relaxed)
    }
}

impl Drop for Bridge {
    fn drop(&mut self) {
        self.state.stopped.store(true, Ordering::Release);
        for (socket, _) in &self.peers {
            let _ = socket.shutdown(Shutdown::Both);
        }
        for (_, worker) in self.peers.drain(..) {
            let _ = worker.join();
        }
    }
}
