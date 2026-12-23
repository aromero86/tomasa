//! The window's end of the terminals' server (see `server.rs`): one socket for
//! every terminal, and a thread that hands each one its output.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use crate::server::{self, SessionInfo, Size, Spawn};

/// What a terminal of the window hears from the server.
pub trait Sink: Send {
    /// Output: live, or kept from before this window (`replay`), which must
    /// not be answered (the questions in it were answered long ago).
    fn output(&mut self, bytes: &[u8], replay: bool);
    fn replay_end(&mut self);
    fn exited(&mut self);
    fn foreground(&mut self, name: Option<String>);
}

#[cfg(unix)]
type Stream = std::os::unix::net::UnixStream;

pub struct Link {
    #[cfg(unix)]
    stream: Mutex<Stream>,
    sinks: Mutex<HashMap<u64, Box<dyn Sink>>>,
}

impl Link {
    /// Connects to the server, starting it if it is not running, and lists
    /// the terminals it keeps. `None` where there is no server (Windows) or
    /// it could not start: the terminals then live in the window.
    #[cfg(unix)]
    pub fn connect() -> Option<(Arc<Link>, Vec<SessionInfo>)> {
        let path = server::socket_path();
        let mut stream = match Stream::connect(&path) {
            Ok(s) => s,
            Err(_) => {
                start_server()?;
                let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
                loop {
                    if let Ok(s) = Stream::connect(&path) {
                        break s;
                    }
                    if std::time::Instant::now() > deadline {
                        return None;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(30));
                }
            }
        };
        // Hello and the list, before anything else reads the socket.
        stream.set_read_timeout(Some(std::time::Duration::from_secs(3))).ok()?;
        server::write_frame(&mut stream, server::HELLO, 0, &server::PROTOCOL.to_le_bytes()).ok()?;
        let (kind, _, _) = server::read_frame(&mut stream).ok()?;
        if kind != server::HELLO_OK {
            return None;
        }
        server::write_frame(&mut stream, server::LIST, 0, &[]).ok()?;
        let (kind, _, payload) = server::read_frame(&mut stream).ok()?;
        if kind != server::SESSIONS {
            return None;
        }
        let sessions: Vec<SessionInfo> = serde_json::from_slice(&payload).ok()?;
        stream.set_read_timeout(None).ok()?;

        let mut reader = stream.try_clone().ok()?;
        let link = Arc::new(Link { stream: Mutex::new(stream), sinks: Mutex::new(HashMap::new()) });
        let weak = Arc::downgrade(&link);
        std::thread::Builder::new()
            .name("terminals".into())
            .spawn(move || {
                while let Ok((kind, id, payload)) = server::read_frame(&mut reader) {
                    let Some(link) = weak.upgrade() else { return };
                    let Ok(mut sinks) = link.sinks.lock() else { return };
                    let Some(sink) = sinks.get_mut(&id) else { continue };
                    match kind {
                        server::OUTPUT => sink.output(&payload, false),
                        server::REPLAY => sink.output(&payload, true),
                        server::REPLAY_END => sink.replay_end(),
                        server::FOREGROUND => sink.foreground(serde_json::from_slice(&payload).unwrap_or(None)),
                        server::EXITED | server::FAILED => {
                            if kind == server::FAILED {
                                eprintln!("terminal {id}: {}", String::from_utf8_lossy(&payload));
                            }
                            sink.exited();
                            sinks.remove(&id);
                        }
                        _ => {}
                    }
                }
                // The server is gone: so are its terminals.
                if let Some(link) = weak.upgrade() {
                    if let Ok(mut sinks) = link.sinks.lock() {
                        for (_, mut s) in sinks.drain() {
                            s.exited();
                        }
                    }
                }
            })
            .ok()?;
        Some((link, sessions))
    }

    #[cfg(not(unix))]
    pub fn connect() -> Option<(Arc<Link>, Vec<SessionInfo>)> {
        None
    }

    fn send(&self, kind: u8, id: u64, payload: &[u8]) {
        #[cfg(unix)]
        if let Ok(mut s) = self.stream.lock() {
            let _ = server::write_frame(&mut *s, kind, id, payload);
        }
        #[cfg(not(unix))]
        let _ = (kind, id, payload);
    }

    pub fn spawn(&self, id: u64, req: &Spawn, sink: Box<dyn Sink>) {
        if let Ok(mut s) = self.sinks.lock() {
            s.insert(id, sink);
        }
        self.send(server::SPAWN, id, &serde_json::to_vec(req).unwrap_or_default());
    }

    pub fn attach(&self, id: u64, sink: Box<dyn Sink>) {
        if let Ok(mut s) = self.sinks.lock() {
            s.insert(id, sink);
        }
        self.send(server::ATTACH, id, &[]);
    }

    pub fn input(&self, id: u64, bytes: &[u8]) {
        self.send(server::INPUT, id, bytes);
    }

    pub fn resize(&self, id: u64, size: Size) {
        self.send(server::RESIZE, id, &serde_json::to_vec(&size).unwrap_or_default());
    }

    pub fn meta(&self, id: u64, meta: &serde_json::Value) {
        self.send(server::META, id, &serde_json::to_vec(meta).unwrap_or_default());
    }

    /// Ends the terminal: its shell is hung up.
    pub fn kill(&self, id: u64) {
        self.forget(id);
        self.send(server::KILL, id, &[]);
    }

    /// Stops hearing the terminal here; it lives on in the server.
    pub fn forget(&self, id: u64) {
        if let Ok(mut s) = self.sinks.lock() {
            s.remove(&id);
        }
    }
}

/// The server, as a process of its own that outlives the window: this same
/// executable with `--server`, in a session of its own so that closing the
/// window (or the terminal the app was started from) does not hang it up.
#[cfg(unix)]
fn start_server() -> Option<()> {
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};
    let exe = std::env::current_exe().ok()?;
    let mut cmd = Command::new(exe);
    cmd.arg("--server").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    // SAFETY: setsid is async-signal-safe, and all that runs before exec.
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    cmd.spawn().ok().map(|_| ())
}

/// An id for a new terminal, unique across windows and runs.
pub fn new_id() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(0);
    t ^ ((std::process::id() as u64) << 40) ^ N.fetch_add(1, Ordering::Relaxed).wrapping_mul(0x9E37_79B9_7F4A_7C15)
}
