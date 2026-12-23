//! The terminals' own process (`tomasa --server`): it holds every PTY, so the shells (and the
//! claude, the servers, the tests running in them) live on when the window
//! closes, and the window finds them again when it opens.
//!
//! It keeps no screen. It keeps each terminal's last output, raw, and hands
//! it to the window that attaches, which parses it into its own grid: the
//! screen and the history come back as they were. Programs that draw the
//! whole screen (claude, lazygit) redraw anyway when the window gives the
//! terminal its size.
//!
//! The window talks to it over a Unix socket in the user's runtime folder,
//! in frames: `kind: u8, session: u64, len: u32, payload`. Started by the
//! first window, it ends a while after the last terminal and window are gone.
//! Unix only: elsewhere the terminals live in the window, as before.

use std::collections::{HashMap, VecDeque};
use std::io::{self, Read, Write};
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// Bumped when the frames change: a window then starts a server of its own,
/// and the terminals of the old one live on there until they end.
pub const PROTOCOL: u32 = 1;

// Window → server.
pub const HELLO: u8 = 1;
pub const LIST: u8 = 2;
pub const SPAWN: u8 = 3;
pub const ATTACH: u8 = 4;
pub const INPUT: u8 = 5;
pub const RESIZE: u8 = 6;
pub const KILL: u8 = 7;
pub const META: u8 = 8;
// Server → window.
pub const HELLO_OK: u8 = 101;
pub const SESSIONS: u8 = 102;
pub const OUTPUT: u8 = 103;
pub const REPLAY: u8 = 104;
pub const REPLAY_END: u8 = 105;
pub const EXITED: u8 = 106;
pub const FOREGROUND: u8 = 107;
pub const FAILED: u8 = 108;

/// How much of a terminal's output is kept for the next window.
const KEEP: usize = 2 * 1024 * 1024;

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Spawn {
    pub cwd: PathBuf,
    pub env: HashMap<String, String>,
    pub cols: u16,
    pub rows: u16,
    pub cell_w: u16,
    pub cell_h: u16,
    /// Whatever the window wants back when it attaches (worktree, titles).
    pub meta: serde_json::Value,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug)]
pub struct Size {
    pub cols: u16,
    pub rows: u16,
    pub cell_w: u16,
    pub cell_h: u16,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct SessionInfo {
    pub id: u64,
    /// Order of creation: the order the panes come back in.
    pub seq: u64,
    pub cols: u16,
    pub rows: u16,
    pub shell: Option<String>,
    pub foreground: Option<String>,
    pub meta: serde_json::Value,
}

pub fn write_frame(w: &mut dyn Write, kind: u8, id: u64, payload: &[u8]) -> io::Result<()> {
    let mut buf = Vec::with_capacity(13 + payload.len());
    buf.push(kind);
    buf.extend_from_slice(&id.to_le_bytes());
    buf.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    buf.extend_from_slice(payload);
    w.write_all(&buf)?;
    w.flush()
}

pub fn read_frame(r: &mut dyn Read) -> io::Result<(u8, u64, Vec<u8>)> {
    let mut head = [0u8; 13];
    r.read_exact(&mut head)?;
    let id = u64::from_le_bytes(head[1..9].try_into().unwrap_or_default());
    let len = u32::from_le_bytes(head[9..13].try_into().unwrap_or_default()) as usize;
    if len > 64 * 1024 * 1024 {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "frame too big"));
    }
    let mut payload = vec![0u8; len];
    r.read_exact(&mut payload)?;
    Ok((head[0], id, payload))
}

/// Where the server listens: private to the user, one per protocol.
pub fn socket_path() -> PathBuf {
    let dir = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).filter(|d| d.is_dir()).unwrap_or_else(std::env::temp_dir);
    #[cfg(unix)]
    let who = unsafe { libc::getuid() };
    #[cfg(not(unix))]
    let who = 0;
    dir.join(format!("tomasa-{who}-v{PROTOCOL}.sock"))
}

/// The output kept for the next window: the last `KEEP` bytes, cut after a
/// line end so that it does not start in the middle of an escape sequence.
struct Kept(VecDeque<u8>);

impl Kept {
    fn push(&mut self, bytes: &[u8]) {
        self.0.extend(bytes);
        if self.0.len() > KEEP {
            let mut cut = self.0.len() - KEEP;
            while cut < self.0.len() && self.0[cut] != b'\n' {
                cut += 1;
            }
            self.0.drain(..(cut + 1).min(self.0.len()));
        }
    }
}

#[cfg(unix)]
pub use daemon::run;

#[cfg(unix)]
mod daemon {
    use super::*;
    use std::fs::File;
    use std::os::fd::AsRawFd;
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use alacritty_terminal::event::{OnResize, WindowSize};
    use alacritty_terminal::tty::{self, Pty};

    type Writer = Arc<Mutex<UnixStream>>;

    struct Session {
        info: Mutex<SessionInfo>,
        /// Dropping it hangs the shell up.
        pty: Mutex<Option<Pty>>,
        input: Mutex<File>,
        master_fd: i32,
        pid: i32,
        kept: Mutex<Kept>,
        /// The windows attached, by connection.
        watchers: Mutex<Vec<u64>>,
    }

    #[derive(Default)]
    struct State {
        sessions: Mutex<HashMap<u64, Arc<Session>>>,
        clients: Mutex<HashMap<u64, Writer>>,
        seq: AtomicU64,
        next_client: AtomicU64,
    }

    impl State {
        fn send(&self, client: u64, kind: u8, id: u64, payload: &[u8]) {
            let w = self.clients.lock().ok().and_then(|c| c.get(&client).cloned());
            if let Some(w) = w {
                let ok = w.lock().map(|mut s| write_frame(&mut *s, kind, id, payload).is_ok()).unwrap_or(false);
                if !ok {
                    self.drop_client(client);
                }
            }
        }

        fn broadcast(&self, kind: u8, id: u64, payload: &[u8]) {
            let all: Vec<u64> = self.clients.lock().map(|c| c.keys().copied().collect()).unwrap_or_default();
            for c in all {
                self.send(c, kind, id, payload);
            }
        }

        fn drop_client(&self, client: u64) {
            if let Ok(mut c) = self.clients.lock() {
                if let Some(w) = c.remove(&client) {
                    if let Ok(s) = w.lock() {
                        let _ = s.shutdown(std::net::Shutdown::Both);
                    }
                }
            }
            if let Ok(sessions) = self.sessions.lock() {
                for s in sessions.values() {
                    if let Ok(mut w) = s.watchers.lock() {
                        w.retain(|c| *c != client);
                    }
                }
            }
        }

        fn end(&self, id: u64) {
            let gone = self.sessions.lock().ok().and_then(|mut s| s.remove(&id));
            if let Some(s) = gone {
                // The hang-up waits for the shell: not on anyone's thread.
                let pty = s.pty.lock().ok().and_then(|mut p| p.take());
                std::thread::spawn(move || drop(pty));
                self.broadcast(EXITED, id, &[]);
            }
        }
    }

    /// Runs the server; returns only if another one already listens.
    pub fn run() {
        let path = socket_path();
        if UnixStream::connect(&path).is_ok() {
            return;
        }
        let _ = std::fs::remove_file(&path);
        let Ok(listener) = UnixListener::bind(&path) else { return };
        // Only the user may talk to it.
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
        }
        alacritty_terminal::tty::setup_env();
        let state = Arc::new(State::default());
        {
            let state = state.clone();
            std::thread::spawn(move || watch(&state, &path));
        }
        for conn in listener.incoming() {
            let Ok(conn) = conn else { continue };
            let state = state.clone();
            std::thread::spawn(move || serve(&state, conn));
        }
    }

    /// What runs in the foreground of each terminal, and which shells ended;
    /// and the end of the server once nothing is left to keep.
    fn watch(state: &Arc<State>, path: &std::path::Path) {
        let mut idle_since: Option<Instant> = None;
        loop {
            std::thread::sleep(Duration::from_millis(500));
            let sessions: Vec<Arc<Session>> = state.sessions.lock().map(|s| s.values().cloned().collect()).unwrap_or_default();
            for s in &sessions {
                let id = s.info.lock().map(|i| i.id).unwrap_or_default();
                // SAFETY: plain queries on a descriptor and a child we own.
                let mut status = 0;
                if unsafe { libc::waitpid(s.pid, &mut status, libc::WNOHANG) } == s.pid {
                    state.end(id);
                    continue;
                }
                let pgid = unsafe { libc::tcgetpgrp(s.master_fd) };
                let fg = if pgid <= 0 || pgid == s.pid { None } else { process_name(pgid) };
                let changed = s.info.lock().map(|mut i| {
                    let c = i.foreground != fg;
                    i.foreground = fg.clone();
                    c
                });
                if changed.unwrap_or(false) {
                    state.broadcast(FOREGROUND, id, &serde_json::to_vec(&fg).unwrap_or_default());
                }
            }
            let empty = sessions.is_empty() && state.clients.lock().map(|c| c.is_empty()).unwrap_or(true);
            match (empty, idle_since) {
                (false, _) => idle_since = None,
                (true, None) => idle_since = Some(Instant::now()),
                (true, Some(t)) if t.elapsed() > Duration::from_secs(20) => {
                    let _ = std::fs::remove_file(path);
                    std::process::exit(0);
                }
                _ => {}
            }
        }
    }

    fn serve(state: &Arc<State>, conn: UnixStream) {
        let Ok(mut reader) = conn.try_clone() else { return };
        let client = state.next_client.fetch_add(1, Ordering::Relaxed);
        if let Ok(mut c) = state.clients.lock() {
            c.insert(client, Arc::new(Mutex::new(conn)));
        }
        while let Ok((kind, id, payload)) = read_frame(&mut reader) {
            match kind {
                HELLO => state.send(client, HELLO_OK, 0, &PROTOCOL.to_le_bytes()),
                LIST => {
                    let mut list: Vec<SessionInfo> = state
                        .sessions
                        .lock()
                        .map(|s| s.values().filter_map(|s| s.info.lock().ok().map(|i| i.clone())).collect())
                        .unwrap_or_default();
                    list.sort_by_key(|i| i.seq);
                    state.send(client, SESSIONS, 0, &serde_json::to_vec(&list).unwrap_or_default());
                }
                SPAWN => match serde_json::from_slice::<Spawn>(&payload) {
                    Ok(req) => {
                        if let Err(e) = spawn(state, client, id, req) {
                            state.send(client, FAILED, id, e.as_bytes());
                        }
                    }
                    Err(e) => state.send(client, FAILED, id, e.to_string().as_bytes()),
                },
                ATTACH => attach(state, client, id),
                INPUT => {
                    if let Some(s) = session(state, id) {
                        if let Ok(mut f) = s.input.lock() {
                            let _ = f.write_all(&payload);
                        }
                    }
                }
                RESIZE => {
                    if let (Some(s), Ok(size)) = (session(state, id), serde_json::from_slice::<Size>(&payload)) {
                        let win = WindowSize { num_lines: size.rows, num_cols: size.cols, cell_width: size.cell_w, cell_height: size.cell_h };
                        if let Ok(mut p) = s.pty.lock() {
                            if let Some(p) = p.as_mut() {
                                p.on_resize(win);
                            }
                        }
                        if let Ok(mut i) = s.info.lock() {
                            i.cols = size.cols;
                            i.rows = size.rows;
                        }
                    }
                }
                KILL => state.end(id),
                META => {
                    if let (Some(s), Ok(meta)) = (session(state, id), serde_json::from_slice(&payload)) {
                        if let Ok(mut i) = s.info.lock() {
                            i.meta = meta;
                        }
                    }
                }
                _ => {}
            }
        }
        state.drop_client(client);
    }

    fn session(state: &State, id: u64) -> Option<Arc<Session>> {
        state.sessions.lock().ok()?.get(&id).cloned()
    }

    /// Starts a terminal; the window that asked hears it from the start.
    fn spawn(state: &Arc<State>, client: u64, id: u64, req: Spawn) -> Result<(), String> {
        let size = WindowSize { num_lines: req.rows.max(1), num_cols: req.cols.max(2), cell_width: req.cell_w, cell_height: req.cell_h };
        let opts = tty::Options { shell: None, working_directory: Some(req.cwd.clone()), drain_on_exit: false, env: req.env, ..Default::default() };
        let pty = tty::new(&opts, size, id).map_err(|e| format!("no se pudo abrir el PTY: {e}"))?;
        let output = pty.file().try_clone().map_err(|e| e.to_string())?;
        let input = pty.file().try_clone().map_err(|e| e.to_string())?;
        let master_fd = pty.file().as_raw_fd();
        // alacritty leaves the master non-blocking, for its own loop: ours
        // blocks, a thread for each terminal.
        // SAFETY: flags of a descriptor we own.
        unsafe {
            let flags = libc::fcntl(master_fd, libc::F_GETFL);
            libc::fcntl(master_fd, libc::F_SETFL, flags & !libc::O_NONBLOCK);
        }
        let pid = pty.child().id() as i32;
        let info = SessionInfo {
            id,
            seq: state.seq.fetch_add(1, Ordering::Relaxed),
            cols: size.num_cols,
            rows: size.num_lines,
            shell: process_name(pid),
            foreground: None,
            meta: req.meta,
        };
        let session = Arc::new(Session {
            info: Mutex::new(info),
            pty: Mutex::new(Some(pty)),
            input: Mutex::new(input),
            master_fd,
            pid,
            kept: Mutex::new(Kept(VecDeque::new())),
            watchers: Mutex::new(vec![client]),
        });
        if let Ok(mut s) = state.sessions.lock() {
            s.insert(id, session.clone());
        }
        let state = state.clone();
        std::thread::spawn(move || pump(&state, &session, id, output));
        Ok(())
    }

    /// The terminal's output: kept, and sent to the windows attached. Under
    /// one lock, so a window attaching gets what was kept and then the rest,
    /// with nothing lost or twice.
    fn pump(state: &Arc<State>, s: &Arc<Session>, id: u64, mut output: File) {
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            match output.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    if let Ok(mut kept) = s.kept.lock() {
                        kept.push(&buf[..n]);
                        let watchers = s.watchers.lock().map(|w| w.clone()).unwrap_or_default();
                        for c in watchers {
                            state.send(c, OUTPUT, id, &buf[..n]);
                        }
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                // EIO: every process left the terminal.
                Err(_) => break,
            }
        }
        state.end(id);
    }

    fn attach(state: &State, client: u64, id: u64) {
        let Some(s) = session(state, id) else {
            state.send(client, EXITED, id, &[]);
            return;
        };
        if let Ok(kept) = s.kept.lock() {
            let (a, b) = kept.0.as_slices();
            for part in [a, b] {
                for chunk in part.chunks(256 * 1024) {
                    state.send(client, REPLAY, id, chunk);
                }
            }
            state.send(client, REPLAY_END, id, &[]);
            if let Ok(mut w) = s.watchers.lock() {
                if !w.contains(&client) {
                    w.push(client);
                }
            }
        }
    }
}

/// The name of a process, from the OS.
#[cfg(target_os = "linux")]
pub fn process_name(pid: i32) -> Option<String> {
    let s = std::fs::read_to_string(format!("/proc/{pid}/comm")).ok()?;
    let s = s.trim();
    (!s.is_empty()).then(|| s.to_owned())
}

#[cfg(target_os = "macos")]
pub fn process_name(pid: i32) -> Option<String> {
    let mut buf = [0u8; 256];
    // SAFETY: the buffer is as long as we say.
    let n = unsafe { libc::proc_name(pid, buf.as_mut_ptr().cast(), buf.len() as u32) };
    (n > 0).then(|| String::from_utf8_lossy(&buf[..n as usize]).into_owned())
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub fn process_name(_pid: i32) -> Option<String> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_round_trip_and_kept_output_starts_on_a_line() {
        let mut buf = Vec::new();
        write_frame(&mut buf, OUTPUT, 7, b"hola").unwrap();
        let (k, id, p) = read_frame(&mut buf.as_slice()).unwrap();
        assert_eq!((k, id, p.as_slice()), (OUTPUT, 7, &b"hola"[..]));

        let mut kept = Kept(VecDeque::new());
        let line = vec![b'x'; 1000];
        for _ in 0..(KEEP / 1000 + 50) {
            kept.push(&line);
            kept.push(b"\n");
        }
        assert!(kept.0.len() <= KEEP);
        assert_eq!(kept.0.front(), Some(&b'x'));
    }
}
