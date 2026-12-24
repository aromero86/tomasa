//! A terminal: a PTY running a shell, parsed by `alacritty_terminal` on its own
//! thread, and painted here cell by cell into an egui rect.
//!
//! Memory is bounded per terminal: the grid is the visible screen plus at most
//! the configured lines of history (5,000 by default: a full line of 200
//! columns is about 5 KB), grown only as output scrolls off the top.
//! A terminal that is not on screen costs no painting at all: its thread keeps
//! parsing output into the grid, and only wakes the UI once, to say "there is
//! something new here".

use std::borrow::Cow;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use alacritty_terminal::event::{Event as TEvent, EventListener, WindowSize};
use alacritty_terminal::event_loop::{EventLoop, EventLoopSender, Msg};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{Config, Term, TermMode};
use alacritty_terminal::tty;
use alacritty_terminal::vte::ansi::{Color, CursorShape, CursorStyle, Rgb};
use eframe::egui::{
    self, Align2, Color32, EventFilter, FontId, Key, Modifiers, PointerButton, Pos2, Rect, Sense,
    Stroke, Vec2,
};

use crate::link::{Link, Sink};
use crate::server::{SessionInfo, Size as WinSize, Spawn};
use crate::theme::Theme;

const PAD: f32 = 6.0;

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

/// The cursor a terminal shows until its program asks for another (nvim's
/// insert mode, say): 0 block, 1 bar, 2 underline.
static CURSOR: AtomicU8 = AtomicU8::new(1);

/// `block`, `bar` or `underline`, from the settings.
pub fn set_cursor_style(name: &str) {
    let n = match name {
        "block" => 0,
        "underline" => 2,
        _ => 1,
    };
    CURSOR.store(n, Ordering::Relaxed);
}

fn term_config(scrollback: usize) -> Config {
    let shape = match CURSOR.load(Ordering::Relaxed) {
        0 => CursorShape::Block,
        2 => CursorShape::Underline,
        _ => CursorShape::Beam,
    };
    Config { scrolling_history: scrollback, default_cursor_style: CursorStyle { shape, blinking: false }, ..Default::default() }
}

/// A new pane id, shared by every kind of pane.
pub fn next_id() -> u64 {
    NEXT_ID.fetch_add(1, Ordering::Relaxed)
}

/// Where a terminal's shell runs: in this window (its PTY read by
/// alacritty's own thread), or in the terminals' server, which outlives it.
#[derive(Clone)]
enum Io {
    Local(EventLoopSender),
    Server(Arc<Link>, u64),
}

impl Io {
    fn input(&self, bytes: Cow<'static, [u8]>) {
        match self {
            Io::Local(tx) => {
                let _ = tx.send(Msg::Input(bytes));
            }
            Io::Server(link, id) => link.input(*id, &bytes),
        }
    }
}

/// What the PTY thread tells the UI, without ever taking the terminal lock
/// (the thread holds it while it parses).
struct Shared {
    ctx: egui::Context,
    io: OnceLock<Io>,
    /// Output kept from before this window is being parsed: the questions in
    /// it (where is the cursor, which colours) were answered long ago.
    replaying: AtomicBool,
    /// From the server: what runs in the foreground, and the shell.
    foreground: Mutex<Option<String>>,
    shell: Mutex<Option<String>>,
    title: Mutex<Option<String>>,
    clipboard: Mutex<Option<String>>,
    size: Mutex<WindowSize>,
    exited: AtomicBool,
    /// Output arrived while the terminal was not on screen.
    unseen: AtomicBool,
    bell: AtomicBool,
    visible: AtomicBool,
    /// Typed into the shell once it has drawn its prompt.
    pending: Mutex<Option<Vec<u8>>>,
}

impl Shared {
    fn write(&self, bytes: impl Into<Cow<'static, [u8]>>) {
        let bytes = bytes.into();
        if bytes.is_empty() {
            return;
        }
        if let Some(io) = self.io.get() {
            io.input(bytes);
        }
    }

    /// An answer of the terminal's own to the program: not while replaying.
    fn answer(&self, bytes: Vec<u8>) {
        if !self.replaying.load(Ordering::Relaxed) {
            self.write(bytes);
        }
    }

    /// New output: what waited for the prompt goes in, and the UI hears it.
    fn on_output(&self) {
        // The shell's first output: a moment for the prompt to finish, then
        // what was waiting for it, so it is not echoed twice.
        if let Some(bytes) = self.pending.lock().unwrap().take() {
            if let Some(io) = self.io.get().cloned() {
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_millis(150));
                    io.input(bytes.into());
                });
            }
        }
        if self.visible.load(Ordering::Relaxed) {
            self.ctx.request_repaint();
        } else if !self.unseen.swap(true, Ordering::Relaxed) {
            // Off screen: one repaint, for the "new output" dot.
            self.ctx.request_repaint();
        }
    }
}

#[derive(Clone)]
struct Listener(Arc<Shared>);

impl EventListener for Listener {
    fn send_event(&self, event: TEvent) {
        let s = &self.0;
        match event {
            TEvent::Wakeup => s.on_output(),
            TEvent::Title(t) => {
                *s.title.lock().unwrap() = Some(t);
                s.ctx.request_repaint();
            }
            TEvent::ResetTitle => *s.title.lock().unwrap() = None,
            TEvent::ClipboardStore(_, text) => {
                *s.clipboard.lock().unwrap() = Some(text);
                s.ctx.request_repaint();
            }
            TEvent::PtyWrite(text) => s.answer(text.into_bytes()),
            TEvent::ColorRequest(index, format) => {
                let c = Theme::get().color_at(index);
                s.answer(format(Rgb { r: c.r(), g: c.g(), b: c.b() }).into_bytes());
            }
            TEvent::TextAreaSizeRequest(format) => {
                let size = *s.size.lock().unwrap();
                s.answer(format(size).into_bytes());
            }
            TEvent::Bell => {
                s.bell.store(true, Ordering::Relaxed);
                s.ctx.request_repaint();
            }
            TEvent::ChildExit(_) | TEvent::Exit => {
                s.exited.store(true, Ordering::Relaxed);
                s.ctx.request_repaint();
            }
            _ => {}
        }
    }
}

struct Size {
    cols: usize,
    lines: usize,
}

impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.lines
    }
    fn screen_lines(&self) -> usize {
        self.lines
    }
    fn columns(&self) -> usize {
        self.cols
    }
}

/// The font a terminal is painted with, and the cell it makes.
#[derive(Clone)]
pub struct TermFont {
    pub regular: FontId,
    pub bold: FontId,
    /// Whole pixels, so the grid stays sharp.
    pub cell: Vec2,
    /// What each font's glyphs advance on their own. Text is laid out with
    /// the difference to the cell added between letters, so a run of text
    /// stays on the grid however long it is.
    pub advance: f32,
    pub advance_bold: f32,
}

/// One cell as painted: colours already resolved, so the lock is held only
/// while copying.
#[derive(Clone, Copy)]
struct PaintCell {
    c: char,
    fg: Color32,
    bg: Color32,
    flags: Flags,
}

pub struct Terminal {
    pub id: u64,
    /// Shown on its tab until the program sets a title.
    pub name: String,
    /// A title the user gave it, over whatever the program says.
    pub custom_title: Option<String>,
    term: Arc<FairMutex<Term<Listener>>>,
    shared: Arc<Shared>,
    cols: usize,
    lines: usize,
    cells: Vec<PaintCell>,
    zerowidth: HashMap<usize, Vec<char>>,
    scroll_acc: f32,
    had_focus: bool,
    mouse_down: Option<u8>,
    /// Shape, screen row and column of the cursor in the last snapshot.
    cursor: (CursorShape, i32, usize),
    /// A shell of this window: the PTY's master side, to ask which process
    /// group is in the foreground, and the shell's pid. The server asks for
    /// its own and says.
    #[cfg(unix)]
    local: Option<(std::fs::File, i32)>,
    foreground: std::cell::RefCell<(Option<std::time::Instant>, Option<String>)>,
    /// What the server keeps for the next window: worktree, repo, titles.
    meta: serde_json::Value,
}

/// A window closing lets go of its terminals: those in the server live on.
/// Closing a pane is `kill`.
impl Drop for Terminal {
    fn drop(&mut self) {
        match self.shared.io.get() {
            Some(Io::Local(tx)) => {
                let _ = tx.send(Msg::Shutdown);
            }
            Some(Io::Server(link, id)) => link.forget(*id),
            None => {}
        }
    }
}

/// A server terminal's grid, fed with what the server sends.
struct Feed {
    term: Arc<FairMutex<Term<Listener>>>,
    parser: alacritty_terminal::vte::ansi::Processor,
    shared: Arc<Shared>,
}

impl Sink for Feed {
    fn output(&mut self, bytes: &[u8], replay: bool) {
        self.shared.replaying.store(replay, Ordering::Relaxed);
        {
            let mut term = self.term.lock();
            self.parser.advance(&mut *term, bytes);
        }
        if replay {
            self.shared.ctx.request_repaint();
        } else {
            self.shared.on_output();
        }
    }

    fn replay_end(&mut self) {
        self.shared.replaying.store(false, Ordering::Relaxed);
        self.shared.ctx.request_repaint();
    }

    fn exited(&mut self) {
        self.shared.exited.store(true, Ordering::Relaxed);
        self.shared.ctx.request_repaint();
    }

    fn foreground(&mut self, name: Option<String>) {
        *self.shared.foreground.lock().unwrap() = name;
        self.shared.ctx.request_repaint();
    }
}

fn new_shared(ctx: &egui::Context, size: WindowSize) -> Arc<Shared> {
    Arc::new(Shared {
        ctx: ctx.clone(),
        io: OnceLock::new(),
        replaying: AtomicBool::new(false),
        foreground: Mutex::new(None),
        shell: Mutex::new(None),
        title: Mutex::new(None),
        clipboard: Mutex::new(None),
        size: Mutex::new(size),
        exited: AtomicBool::new(false),
        unseen: AtomicBool::new(false),
        bell: AtomicBool::new(false),
        visible: AtomicBool::new(false),
        pending: Mutex::new(None),
    })
}

impl Terminal {
    /// Starts the user's shell in `cwd`: in the server when there is one,
    /// so that it outlives the window, else in the window. `meta` is what
    /// the server keeps for the next window.
    #[allow(clippy::too_many_arguments)]
    pub fn spawn(
        ctx: &egui::Context,
        link: Option<&Arc<Link>>,
        cwd: &Path,
        name: String,
        env: HashMap<String, String>,
        font: &TermFont,
        scrollback: usize,
        meta: serde_json::Value,
    ) -> Result<Self, String> {
        let (cols, lines) = (80, 24);
        let size = WindowSize {
            num_lines: lines as u16,
            num_cols: cols as u16,
            cell_width: font.cell.x as u16,
            cell_height: font.cell.y as u16,
        };
        let shared = new_shared(ctx, size);
        let listener = Listener(shared.clone());
        let config = term_config(scrollback);
        let term = Arc::new(FairMutex::new(Term::new(config, &Size { cols, lines }, listener.clone())));

        if let Some(link) = link {
            let sid = crate::link::new_id();
            let _ = shared.io.set(Io::Server(link.clone(), sid));
            let req = Spawn { cwd: cwd.to_path_buf(), env, cols: cols as u16, rows: lines as u16, cell_w: size.cell_width, cell_h: size.cell_height, meta: meta.clone() };
            let feed = Feed { term: term.clone(), parser: Default::default(), shared: shared.clone() };
            link.spawn(sid, &req, Box::new(feed));
            return Ok(Self::with(name, None, term, shared, cols, lines, meta, None));
        }

        let opts = tty::Options {
            shell: None,
            working_directory: Some(cwd.to_path_buf()),
            drain_on_exit: false,
            env,
            ..Default::default()
        };
        let pty = tty::new(&opts, size, next_id()).map_err(|e| format!("no se pudo abrir el PTY: {e}"))?;
        #[cfg(unix)]
        let local = Some((pty.file().try_clone().map_err(|e| format!("no se pudo abrir el PTY: {e}"))?, pty.child().id() as i32));
        #[cfg(not(unix))]
        let local = None::<()>;
        let event_loop = EventLoop::new(term.clone(), listener, pty, false, false)
            .map_err(|e| format!("no se pudo arrancar la terminal: {e}"))?;
        let _ = shared.io.set(Io::Local(event_loop.channel()));
        event_loop.spawn();
        #[cfg(not(unix))]
        let _ = local;
        Ok(Self::with(
            name,
            None,
            term,
            shared,
            cols,
            lines,
            meta,
            #[cfg(unix)]
            local,
            #[cfg(not(unix))]
            None,
        ))
    }

    /// A terminal the server kept from an earlier window: its output comes
    /// back first, then the live one.
    pub fn attach(ctx: &egui::Context, link: &Arc<Link>, info: &SessionInfo, font: &TermFont, scrollback: usize) -> Self {
        // The grid it was printed at, so the history comes back as it was;
        // the pane's own size follows when it is first shown.
        let (cols, lines) = (info.cols.max(2) as usize, info.rows.max(1) as usize);
        let size = WindowSize { num_lines: lines as u16, num_cols: cols as u16, cell_width: font.cell.x as u16, cell_height: font.cell.y as u16 };
        let shared = new_shared(ctx, size);
        *shared.shell.lock().unwrap() = info.shell.clone();
        *shared.foreground.lock().unwrap() = info.foreground.clone();
        let _ = shared.io.set(Io::Server(link.clone(), info.id));
        let listener = Listener(shared.clone());
        let config = term_config(scrollback);
        let term = Arc::new(FairMutex::new(Term::new(config, &Size { cols, lines }, listener)));
        let feed = Feed { term: term.clone(), parser: Default::default(), shared: shared.clone() };
        link.attach(info.id, Box::new(feed));
        let name = info.meta.get("name").and_then(|v| v.as_str()).unwrap_or("terminal").to_owned();
        let custom = info.meta.get("custom_title").and_then(|v| v.as_str()).map(str::to_owned);
        Self::with(name, custom, term, shared, cols, lines, info.meta.clone(), None)
    }

    #[allow(clippy::too_many_arguments)]
    fn with(
        name: String,
        custom_title: Option<String>,
        term: Arc<FairMutex<Term<Listener>>>,
        shared: Arc<Shared>,
        cols: usize,
        lines: usize,
        meta: serde_json::Value,
        #[cfg(unix)] local: Option<(std::fs::File, i32)>,
        #[cfg(not(unix))] _local: Option<()>,
    ) -> Self {
        Self {
            id: next_id(),
            name,
            custom_title,
            term,
            shared,
            cols,
            lines,
            cells: Vec::new(),
            zerowidth: HashMap::new(),
            scroll_acc: 0.0,
            had_focus: false,
            mouse_down: None,
            cursor: (CursorShape::Hidden, 0, 0),
            #[cfg(unix)]
            local,
            foreground: std::cell::RefCell::new((None, None)),
            meta,
        }
    }

    /// Ends it: its shell is hung up, wherever it runs.
    pub fn kill(&self) {
        match self.shared.io.get() {
            Some(Io::Local(tx)) => {
                let _ = tx.send(Msg::Shutdown);
            }
            Some(Io::Server(link, id)) => link.kill(*id),
            None => {}
        }
    }

    /// The worktree it was opened in (kept in the server, for the next window).
    pub fn worktree(&self) -> Option<PathBuf> {
        self.meta.get("worktree").and_then(|v| v.as_str()).map(PathBuf::from)
    }

    /// A title of the user's: kept in the server too.
    pub fn set_custom_title(&mut self, title: Option<String>) {
        self.custom_title = title;
        self.meta["custom_title"] = match &self.custom_title {
            Some(t) => serde_json::Value::String(t.clone()),
            None => serde_json::Value::Null,
        };
        if let Some(Io::Server(link, id)) = self.shared.io.get() {
            link.meta(*id, &self.meta);
        }
    }


    /// What its tab says: the program running in it (`lazygit`, `claude`), or,
    /// at the shell's prompt, the title the shell set without its `user@host:`.
    pub fn title(&self) -> String {
        if let Some(name) = self.foreground() {
            return name;
        }
        let title = self.shared.title.lock().unwrap().clone().filter(|t| !t.trim().is_empty());
        match title {
            // A shell's own `user@host:path` says nothing the rail does not.
            Some(t) if !t.split_once(':').is_some_and(|(who, _)| who.contains('@') && !who.contains(' ')) => t,
            _ => self.shell_name().unwrap_or_else(|| self.name.clone()),
        }
    }

    /// What its header says: the user's title, else what runs in it.
    pub fn display_title(&self) -> String {
        self.custom_title.clone().unwrap_or_else(|| self.title())
    }

    /// The full title the program set, for the tab's tooltip.
    pub fn full_title(&self) -> Option<String> {
        self.shared.title.lock().unwrap().clone()
    }

    /// The name of the process in the foreground, when it is not the shell.
    /// Asked of the OS at most twice a second.
    fn foreground(&self) -> Option<String> {
        let mut cache = self.foreground.borrow_mut();
        if cache.0.is_some_and(|t| t.elapsed() < std::time::Duration::from_millis(500)) {
            return cache.1.clone();
        }
        cache.0 = Some(std::time::Instant::now());
        cache.1 = self.query_foreground();
        cache.1.clone()
    }

    fn query_foreground(&self) -> Option<String> {
        #[cfg(unix)]
        if let Some((master, shell_pid)) = &self.local {
            use std::os::fd::AsRawFd;
            // SAFETY: a plain query on a descriptor we own.
            let pgid = unsafe { libc::tcgetpgrp(master.as_raw_fd()) };
            if pgid <= 0 || pgid == *shell_pid {
                return None;
            }
            return crate::server::process_name(pgid);
        }
        self.shared.foreground.lock().unwrap().clone()
    }

    fn shell_name(&self) -> Option<String> {
        #[cfg(unix)]
        if let Some((_, shell_pid)) = &self.local {
            return crate::server::process_name(*shell_pid);
        }
        // From the server; until it says, the user's shell.
        self.shared.shell.lock().unwrap().clone().or_else(|| {
            let sh = std::env::var("SHELL").ok()?;
            Some(Path::new(&sh).file_name()?.to_string_lossy().into_owned())
        })
    }

    pub fn exited(&self) -> bool {
        self.shared.exited.load(Ordering::Relaxed)
    }

    /// New output since it was last on screen.
    pub fn unseen(&self) -> bool {
        self.shared.unseen.load(Ordering::Relaxed)
    }

    pub fn set_visible(&self, visible: bool) {
        self.shared.visible.store(visible, Ordering::Relaxed);
        if visible {
            self.shared.unseen.store(false, Ordering::Relaxed);
            self.shared.bell.store(false, Ordering::Relaxed);
        }
    }

    /// History and cursor from the settings, for a terminal already open.
    pub fn set_options(&self, scrollback: usize) {
        self.term.lock().set_options(term_config(scrollback));
        self.shared.ctx.request_repaint();
    }

    pub fn write(&self, bytes: impl Into<Cow<'static, [u8]>>) {
        self.shared.write(bytes);
    }

    /// Types `line` into the shell as soon as it shows its prompt.
    pub fn type_when_ready(&self, line: &str) {
        let text = format!("{}\r", line.trim().replace('\n', "\r"));
        *self.shared.pending.lock().unwrap() = Some(text.into_bytes());
    }

    fn resize(&mut self, cols: usize, lines: usize, font: &TermFont) {
        if cols == self.cols && lines == self.lines {
            return;
        }
        self.cols = cols;
        self.lines = lines;
        let size = WindowSize {
            num_lines: lines as u16,
            num_cols: cols as u16,
            cell_width: font.cell.x as u16,
            cell_height: font.cell.y as u16,
        };
        *self.shared.size.lock().unwrap() = size;
        self.term.lock().resize(Size { cols, lines });
        match self.shared.io.get() {
            Some(Io::Local(tx)) => {
                let _ = tx.send(Msg::Resize(size));
            }
            Some(Io::Server(link, id)) => link.resize(
                *id,
                WinSize { cols: size.num_cols, rows: size.num_lines, cell_w: size.cell_width, cell_h: size.cell_height },
            ),
            None => {}
        }
    }

    fn paste(&self, text: &str, mode: TermMode) {
        if mode.contains(TermMode::BRACKETED_PASTE) {
            // The program sees the text as pasted, not typed: never let the
            // text close the bracket early.
            let clean = text.replace('\x1b', "");
            self.write(format!("\x1b[200~{clean}\x1b[201~").into_bytes());
        } else {
            self.write(text.replace("\r\n", "\r").replace('\n', "\r").into_bytes());
        }
    }

    /// Paints the terminal in `rect` and, while it has the keyboard focus,
    /// feeds it the keys. Returns whether it has the focus.
    pub fn show(&mut self, ui: &mut egui::Ui, rect: Rect, font: &TermFont, take_focus: bool) -> bool {
        let theme = Theme::get();
        // An id of its own, so the focus follows the terminal when tiles move.
        let resp = ui.interact(rect, egui::Id::unique(("terminal", self.id)), Sense::click_and_drag());
        let inner = rect.shrink(PAD);
        // A PTY counts in u16; a font with no width would make endless columns.
        let cols = ((inner.width() / font.cell.x.max(1.0)).floor() as usize).clamp(2, 1000);
        let lines = ((inner.height() / font.cell.y.max(1.0)).floor() as usize).clamp(1, 1000);
        self.resize(cols, lines, font);

        if take_focus || resp.clicked() || resp.drag_started() {
            resp.request_focus();
        }
        let focused = resp.has_focus();
        if focused {
            ui.memory_mut(|m| {
                m.set_focus_lock_filter(
                    resp.id,
                    EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: true },
                )
            });
        }

        let mode = *self.term.lock().mode();
        if focused != self.had_focus {
            self.had_focus = focused;
            if mode.contains(TermMode::FOCUS_IN_OUT) {
                self.write(if focused { &b"\x1b[I"[..] } else { &b"\x1b[O"[..] });
            }
        }
        if focused {
            self.handle_keys(ui, mode);
        }
        self.handle_mouse(ui, &resp, inner, font, mode);

        if let Some(text) = self.shared.clipboard.lock().unwrap().take() {
            ui.ctx().copy_text(text);
        }

        self.snapshot(&theme, focused);
        self.paint(ui, rect, inner, font, &theme, focused);
        focused
    }

    fn handle_keys(&mut self, ui: &mut egui::Ui, mode: TermMode) {
        let (events, mods) = ui.input(|i| (i.events.clone(), i.modifiers));
        let mut out: Vec<u8> = Vec::new();
        let mut typed = false;
        for ev in events {
            match ev {
                egui::Event::Text(t) => {
                    if mods.alt && !cfg!(target_os = "macos") {
                        out.push(0x1b);
                    }
                    out.extend_from_slice(t.as_bytes());
                    typed = true;
                }
                egui::Event::Paste(t) => {
                    if !out.is_empty() {
                        self.write(std::mem::take(&mut out));
                    }
                    self.paste(&t, mode);
                    typed = true;
                }
                egui::Event::Key { key, pressed: true, modifiers, .. } => {
                    if let Some(bytes) = key_bytes(key, modifiers, mode) {
                        out.extend_from_slice(&bytes);
                        typed = true;
                    } else if modifiers.shift && !modifiers.ctrl && matches!(key, Key::PageUp | Key::PageDown) {
                        let lines = self.lines as i32 / 2;
                        let delta = if key == Key::PageUp { lines } else { -lines };
                        self.term.lock().scroll_display(Scroll::Delta(delta));
                    }
                }
                _ => {}
            }
        }
        if typed {
            let mut t = self.term.lock();
            t.scroll_display(Scroll::Bottom);
            t.selection = None;
        }
        if !out.is_empty() {
            self.write(out);
        }
    }

    fn point_at(&self, pos: Pos2, inner: Rect, font: &TermFont, offset: usize) -> (Point, Side, usize, usize) {
        let x = ((pos.x - inner.left()) / font.cell.x).max(0.0);
        let y = ((pos.y - inner.top()) / font.cell.y).max(0.0);
        let col = (x as usize).min(self.cols - 1);
        let row = (y as usize).min(self.lines - 1);
        let side = if x.fract() > 0.5 { Side::Right } else { Side::Left };
        (Point::new(Line(row as i32 - offset as i32), Column(col)), side, col, row)
    }

    fn handle_mouse(&mut self, ui: &mut egui::Ui, resp: &egui::Response, inner: Rect, font: &TermFont, mode: TermMode) {
        let (events, mods) = ui.input(|i| (i.events.clone(), i.modifiers));
        let hovered = resp.hovered();
        // A program that asked for the mouse gets it, unless shift is held:
        // then the mouse selects text, as in any terminal.
        let report = mode.intersects(TermMode::MOUSE_MODE) && mode.contains(TermMode::SGR_MOUSE) && !mods.shift;
        let offset = self.term.lock().grid().display_offset();

        for ev in &events {
            match ev {
                egui::Event::MouseWheel { unit, delta, .. } if hovered => {
                    let lines = match unit {
                        egui::MouseWheelUnit::Point => delta.y / font.cell.y,
                        egui::MouseWheelUnit::Line => delta.y,
                        egui::MouseWheelUnit::Page => delta.y * self.lines as f32,
                    };
                    self.scroll_acc += lines;
                    let n = self.scroll_acc.trunc() as i32;
                    if n == 0 {
                        continue;
                    }
                    self.scroll_acc -= n as f32;
                    if report {
                        let pos = ui.input(|i| i.pointer.hover_pos()).unwrap_or(inner.min);
                        let (_, _, col, row) = self.point_at(pos, inner, font, 0);
                        let button = if n > 0 { 64 } else { 65 };
                        for _ in 0..n.unsigned_abs() {
                            self.write(format!("\x1b[<{button};{};{}M", col + 1, row + 1).into_bytes());
                        }
                    } else if mode.contains(TermMode::ALT_SCREEN) && mode.contains(TermMode::ALTERNATE_SCROLL) {
                        let seq: &[u8] = match (n > 0, mode.contains(TermMode::APP_CURSOR)) {
                            (true, true) => b"\x1bOA",
                            (true, false) => b"\x1b[A",
                            (false, true) => b"\x1bOB",
                            (false, false) => b"\x1b[B",
                        };
                        self.write(seq.repeat(n.unsigned_abs() as usize));
                    } else {
                        self.term.lock().scroll_display(Scroll::Delta(n));
                    }
                }
                egui::Event::PointerButton { pos, button, pressed, modifiers } if report => {
                    if *pressed && !inner.expand(PAD).contains(*pos) {
                        continue;
                    }
                    if !*pressed && self.mouse_down.is_none() {
                        continue;
                    }
                    let b = match button {
                        PointerButton::Primary => 0,
                        PointerButton::Middle => 1,
                        PointerButton::Secondary => 2,
                        _ => continue,
                    };
                    let (_, _, col, row) = self.point_at(*pos, inner, font, 0);
                    let code = b + mouse_mods(*modifiers);
                    let end = if *pressed { 'M' } else { 'm' };
                    self.mouse_down = pressed.then_some(b);
                    self.write(format!("\x1b[<{code};{};{}{end}", col + 1, row + 1).into_bytes());
                }
                egui::Event::PointerMoved(pos)
                    if report && (mode.contains(TermMode::MOUSE_MOTION) || (mode.contains(TermMode::MOUSE_DRAG) && self.mouse_down.is_some())) =>
                {
                    if !inner.contains(*pos) {
                        continue;
                    }
                    let (_, _, col, row) = self.point_at(*pos, inner, font, 0);
                    let code = 32 + self.mouse_down.unwrap_or(3) + mouse_mods(mods);
                    self.write(format!("\x1b[<{code};{};{}M", col + 1, row + 1).into_bytes());
                }
                _ => {}
            }
        }

        if report {
            return;
        }
        // Selection, kept by alacritty in grid coordinates so it scrolls with the text.
        if let Some(pos) = resp.interact_pointer_pos() {
            let (point, side, _, _) = self.point_at(pos, inner, font, offset);
            if resp.double_clicked() {
                self.term.lock().selection = Some(Selection::new(SelectionType::Semantic, point, side));
            } else if resp.triple_clicked() {
                self.term.lock().selection = Some(Selection::new(SelectionType::Lines, point, side));
            } else if resp.drag_started_by(PointerButton::Primary) {
                let ty = if mods.alt { SelectionType::Block } else { SelectionType::Simple };
                self.term.lock().selection = Some(Selection::new(ty, point, side));
            } else if resp.dragged_by(PointerButton::Primary) {
                if let Some(sel) = self.term.lock().selection.as_mut() {
                    sel.update(point, side);
                }
            } else if resp.clicked() {
                self.term.lock().selection = None;
            }
        }
    }

    /// Copies the selection to the clipboard; false when there is none.
    pub fn copy_selection(&self, ctx: &egui::Context) -> bool {
        match self.term.lock().selection_to_string() {
            Some(text) if !text.is_empty() => {
                ctx.copy_text(text);
                true
            }
            _ => false,
        }
    }

    /// Copies what is on screen, under the lock, with colours resolved.
    fn snapshot(&mut self, theme: &Theme, focused: bool) {
        let t = self.term.lock();
        let content = t.renderable_content();
        let offset = content.display_offset as i32;
        let colors = content.colors;
        let n = self.cols * self.lines;
        let blank = PaintCell { c: ' ', fg: theme.fg, bg: theme.bg, flags: Flags::empty() };
        self.cells.clear();
        self.cells.resize(n, blank);
        self.zerowidth.clear();
        let sel = content.selection;
        let cursor = content.cursor;

        for ind in content.display_iter {
            let row = ind.point.line.0 + offset;
            if row < 0 || row as usize >= self.lines || ind.point.column.0 >= self.cols {
                continue;
            }
            let idx = row as usize * self.cols + ind.point.column.0;
            let cell = ind.cell;
            let mut fg = resolve(cell.fg, colors, theme);
            let mut bg = resolve(cell.bg, colors, theme);
            if cell.flags.contains(Flags::DIM) {
                fg = fg.gamma_multiply(0.66);
            }
            if cell.flags.contains(Flags::INVERSE) {
                std::mem::swap(&mut fg, &mut bg);
            }
            if cell.flags.contains(Flags::HIDDEN) {
                fg = bg;
            }
            if sel.is_some_and(|s| s.contains(ind.point)) {
                bg = theme.selection;
                fg = theme.fg;
            }
            if focused
                && cursor.shape == CursorShape::Block
                && ind.point == cursor.point
            {
                fg = bg;
                bg = theme.cursor;
            }
            if let Some(zw) = cell.zerowidth() {
                self.zerowidth.insert(idx, zw.to_vec());
            }
            self.cells[idx] = PaintCell { c: cell.c, fg, bg, flags: cell.flags };
        }
        self.cursor = (cursor.shape, cursor.point.line.0 + offset, cursor.point.column.0);
    }

    fn paint(&self, ui: &egui::Ui, rect: Rect, inner: Rect, font: &TermFont, theme: &Theme, focused: bool) {
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, theme.bg);
        let cw = font.cell.x;
        let ch = font.cell.y;
        let mut run = String::with_capacity(self.cols);

        for row in 0..self.lines {
            let y = inner.top() + row as f32 * ch;
            let line = &self.cells[row * self.cols..(row + 1) * self.cols];

            // Backgrounds, merged into one rect per run of the same colour.
            let mut col = 0;
            while col < self.cols {
                let bg = line[col].bg;
                let start = col;
                while col < self.cols && line[col].bg == bg {
                    col += 1;
                }
                if bg != theme.bg {
                    let r = Rect::from_min_size(
                        Pos2::new(inner.left() + start as f32 * cw, y),
                        Vec2::new((col - start) as f32 * cw, ch),
                    );
                    painter.rect_filled(r, 0.0, bg);
                }
            }

            // Text: ASCII in runs of the same style (one galley each, cached by
            // egui across frames); anything else on its own, at its column, so a
            // glyph from a fallback font never pushes the rest out of the grid.
            let mut col = 0;
            while col < self.cols {
                let cell = line[col];
                if cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                    col += 1;
                    continue;
                }
                let x = inner.left() + col as f32 * cw;
                let bold = cell.flags.contains(Flags::BOLD);
                let fid = if bold { &font.bold } else { &font.regular };
                if cell.c.is_ascii_graphic() || cell.c == ' ' {
                    run.clear();
                    let start = col;
                    while col < self.cols {
                        let c = line[col];
                        let ascii = c.c.is_ascii_graphic() || c.c == ' ';
                        if !ascii
                            || c.fg != cell.fg
                            || c.flags.contains(Flags::BOLD) != bold
                            || c.flags.contains(Flags::WIDE_CHAR_SPACER)
                            || self.zerowidth.contains_key(&(row * self.cols + col))
                        {
                            break;
                        }
                        run.push(c.c);
                        col += 1;
                    }
                    if col == start {
                        // A combining mark on an ASCII letter: draw it alone.
                        self.paint_one(&painter, row, start, x, y, fid, cell);
                        col += 1;
                    } else if !run.trim_end().is_empty() {
                        let advance = if bold { font.advance_bold } else { font.advance };
                        let format = egui::TextFormat {
                            font_id: fid.clone(),
                            color: cell.fg,
                            extra_letter_spacing: cw - advance,
                            ..Default::default()
                        };
                        let job = egui::text::LayoutJob::single_section(run.trim_end().to_owned(), format);
                        painter.galley(Pos2::new(x, y), painter.layout_job(job), cell.fg);
                    }
                } else {
                    self.paint_one(&painter, row, col, x, y, fid, cell);
                    col += 1;
                }
            }

            // Underlines and strikeouts.
            for (col, cell) in line.iter().enumerate() {
                let x = inner.left() + col as f32 * cw;
                if cell.flags.intersects(Flags::ALL_UNDERLINES) {
                    let yy = y + ch - 1.5;
                    painter.line_segment([Pos2::new(x, yy), Pos2::new(x + cw, yy)], Stroke::new(1.0, cell.fg));
                }
                if cell.flags.contains(Flags::STRIKEOUT) {
                    let yy = y + ch * 0.5;
                    painter.line_segment([Pos2::new(x, yy), Pos2::new(x + cw, yy)], Stroke::new(1.0, cell.fg));
                }
            }
        }

        let (shape, row, col) = self.cursor;
        if row >= 0 && (row as usize) < self.lines && col < self.cols {
            let r = Rect::from_min_size(
                Pos2::new(inner.left() + col as f32 * cw, inner.top() + row as f32 * ch),
                Vec2::new(cw, ch),
            );
            let stroke = Stroke::new(1.0, theme.cursor);
            // Two physical pixels: a hairline on a big screen, still seen on a small one.
            let ppp = ui.ctx().pixels_per_point();
            let thick = (2.0_f32.max(1.5 * ppp).round()) / ppp;
            match shape {
                CursorShape::Hidden => {}
                CursorShape::Block if focused => {}
                CursorShape::Beam => {
                    painter.rect_filled(Rect::from_min_size(r.min, Vec2::new(thick, ch)), 0.0, theme.cursor);
                }
                CursorShape::Underline => {
                    let bar = Rect::from_min_size(Pos2::new(r.left(), r.bottom() - thick), Vec2::new(cw, thick));
                    painter.rect_filled(bar, 0.0, theme.cursor);
                }
                _ => {
                    painter.rect_stroke(r.shrink(0.5), 0.0, stroke, egui::StrokeKind::Inside);
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_one(&self, painter: &egui::Painter, row: usize, col: usize, x: f32, y: f32, fid: &FontId, cell: PaintCell) {
        if cell.c == ' ' && !self.zerowidth.contains_key(&(row * self.cols + col)) {
            return;
        }
        let mut s = String::new();
        s.push(cell.c);
        if let Some(zw) = self.zerowidth.get(&(row * self.cols + col)) {
            s.extend(zw);
        }
        painter.text(Pos2::new(x, y), Align2::LEFT_TOP, s, fid.clone(), cell.fg);
    }
}

fn resolve(color: Color, colors: &alacritty_terminal::term::color::Colors, theme: &Theme) -> Color32 {
    match color {
        Color::Spec(rgb) => Color32::from_rgb(rgb.r, rgb.g, rgb.b),
        Color::Indexed(i) => match colors[i as usize] {
            Some(rgb) => Color32::from_rgb(rgb.r, rgb.g, rgb.b),
            None => theme.color_at(i as usize),
        },
        Color::Named(n) => match colors[n as usize] {
            Some(rgb) => Color32::from_rgb(rgb.r, rgb.g, rgb.b),
            None => theme.named(n),
        },
    }
}

fn mouse_mods(m: Modifiers) -> u8 {
    (if m.shift { 4 } else { 0 }) + (if m.alt { 8 } else { 0 }) + (if m.ctrl { 16 } else { 0 })
}

/// The bytes a key sends, xterm style. `None` for keys that type text (they
/// arrive as `Event::Text`) or that the app keeps for itself.
fn key_bytes(key: Key, m: Modifiers, mode: TermMode) -> Option<Vec<u8>> {
    let app_cursor = mode.contains(TermMode::APP_CURSOR);
    // xterm's modifier parameter: 1 + shift + 2·alt + 4·ctrl.
    let modp = 1 + (m.shift as u8) + 2 * (m.alt as u8) + 4 * (m.ctrl as u8);
    let esc = |s: &str| -> Option<Vec<u8>> { Some(s.as_bytes().to_vec()) };
    let csi_letter = |letter: char| -> Option<Vec<u8>> {
        if modp > 1 {
            esc(&format!("\x1b[1;{modp}{letter}"))
        } else if app_cursor {
            esc(&format!("\x1bO{letter}"))
        } else {
            esc(&format!("\x1b[{letter}"))
        }
    };
    let tilde = |n: u8| -> Option<Vec<u8>> {
        if modp > 1 { esc(&format!("\x1b[{n};{modp}~")) } else { esc(&format!("\x1b[{n}~")) }
    };
    let alt_prefix = |b: &[u8]| -> Option<Vec<u8>> {
        let mut v = Vec::with_capacity(b.len() + 1);
        if m.alt {
            v.push(0x1b);
        }
        v.extend_from_slice(b);
        Some(v)
    };

    match key {
        Key::ArrowUp => csi_letter('A'),
        Key::ArrowDown => csi_letter('B'),
        Key::ArrowRight => csi_letter('C'),
        Key::ArrowLeft => csi_letter('D'),
        Key::Home => csi_letter('H'),
        Key::End => csi_letter('F'),
        Key::Insert => tilde(2),
        Key::Delete => tilde(3),
        Key::PageUp if !m.shift => tilde(5),
        Key::PageDown if !m.shift => tilde(6),
        Key::F1 => if modp > 1 { esc(&format!("\x1b[1;{modp}P")) } else { esc("\x1bOP") },
        Key::F2 => if modp > 1 { esc(&format!("\x1b[1;{modp}Q")) } else { esc("\x1bOQ") },
        Key::F3 => if modp > 1 { esc(&format!("\x1b[1;{modp}R")) } else { esc("\x1bOR") },
        Key::F4 => if modp > 1 { esc(&format!("\x1b[1;{modp}S")) } else { esc("\x1bOS") },
        Key::F5 => tilde(15),
        Key::F6 => tilde(17),
        Key::F7 => tilde(18),
        Key::F8 => tilde(19),
        Key::F9 => tilde(20),
        Key::F10 => tilde(21),
        Key::F11 => tilde(23),
        Key::F12 => tilde(24),
        // shift+enter and alt+enter: a new line in Claude Code, opencode and co.
        Key::Enter => if m.shift || m.alt { esc("\x1b\r") } else { esc("\r") },
        Key::Tab => if m.shift { esc("\x1b[Z") } else { alt_prefix(b"\t") },
        Key::Backspace => {
            if m.ctrl { alt_prefix(&[0x08]) } else { alt_prefix(&[0x7f]) }
        }
        Key::Escape => esc("\x1b"),
        Key::Space if m.ctrl => alt_prefix(&[0]),
        _ if m.ctrl && !m.shift => {
            let b = match key {
                Key::OpenBracket => 0x1b,
                Key::Backslash => 0x1c,
                Key::CloseBracket => 0x1d,
                Key::Num6 => 0x1e,
                Key::Minus | Key::Slash => 0x1f,
                Key::Num2 => 0,
                _ => {
                    let name = key.name();
                    let c = name.chars().next()?;
                    if name.len() == 1 && c.is_ascii_uppercase() {
                        c as u8 - b'A' + 1
                    } else {
                        return None;
                    }
                }
            };
            alt_prefix(&[b])
        }
        _ => None,
    }
}
