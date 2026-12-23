//! The window: repos and their worktrees on the left; on the right, the
//! selected worktree's workspace, its terminals tiled as Hyprland does.
//! Every terminal keeps running when you look at another worktree.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Align, Color32, CornerRadius, FontFamily, FontId, Frame, Key, Layout, Margin, Modifiers,
    Rect, RichText, Sense, Stroke, Vec2,
};

use crate::fonts::MONO_BOLD;
use crate::git::{self, Worktree};
use crate::term::{TermFont, Terminal};
use crate::theme::Theme;
use crate::tiling::{self, Dir, Node};

const REFRESH_EVERY: Duration = Duration::from_secs(5);
/// Between panes, and around them: Hyprland's gaps_in and gaps_out.
const GAP: f32 = 5.0;
const DIGITS: [Key; 9] = [Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5, Key::Num6, Key::Num7, Key::Num8, Key::Num9];

struct Repo {
    path: PathBuf,
    worktrees: Vec<Worktree>,
    error: Option<String>,
    refreshing: bool,
    collapsed: bool,
}

impl Repo {
    fn name(&self) -> String {
        self.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
    }
}

/// A worktree's terminals and how they are tiled.
#[derive(Default)]
struct Workspace {
    /// In the order they were opened: the bar's order, and alt+1..9's.
    terms: Vec<Terminal>,
    root: Option<Node>,
    focused: Option<u64>,
    /// The focused terminal takes the whole workspace.
    zoomed: bool,
    /// Where each tile was laid out last frame.
    tiles: Vec<(u64, Rect)>,
}

impl Workspace {
    fn get(&self, id: u64) -> Option<&Terminal> {
        self.terms.iter().find(|t| t.id == id)
    }

    fn rect_of(&self, id: u64) -> Option<Rect> {
        self.tiles.iter().find(|(i, _)| *i == id).map(|(_, r)| *r)
    }

    /// Dwindle: the new terminal splits the focused one.
    fn add(&mut self, t: Terminal) {
        let id = t.id;
        match (&mut self.root, self.focused) {
            (None, _) => self.root = Some(Node::Leaf(id)),
            (Some(root), focused) => {
                let mut leaves = Vec::new();
                root.leaves(&mut leaves);
                let target = focused.filter(|f| leaves.contains(f)).or(leaves.last().copied()).unwrap_or(0);
                let axis = tiling::axis_for(self.tiles.iter().find(|(i, _)| *i == target).map(|(_, r)| *r));
                root.insert(target, id, axis);
            }
        }
        self.terms.push(t);
        self.focused = Some(id);
        self.zoomed = false;
    }

    /// Closes a terminal; the focus goes to the tile that was nearest to it.
    fn remove(&mut self, id: u64) {
        let gone = self.rect_of(id);
        self.terms.retain(|t| t.id != id);
        self.root = self.root.take().and_then(|r| r.remove(id));
        if self.focused == Some(id) {
            self.zoomed = false;
            let mut leaves = Vec::new();
            if let Some(r) = &self.root {
                r.leaves(&mut leaves);
            }
            self.focused = match gone {
                Some(g) => leaves
                    .iter()
                    .copied()
                    .min_by(|a, b| {
                        let d = |id: &u64| self.rect_of(*id).map(|r| r.center().distance(g.center())).unwrap_or(f32::MAX);
                        d(a).total_cmp(&d(b))
                    }),
                None => leaves.last().copied(),
            };
        }
    }

    fn neighbour(&self, dir: Dir) -> Option<u64> {
        tiling::neighbour(&self.tiles, self.focused?, dir)
    }
}

enum Job {
    Refreshed(PathBuf, Result<Vec<Worktree>, String>),
    Created(PathBuf, Result<PathBuf, String>),
    Removed(PathBuf, PathBuf, Result<(), String>),
}

enum Dialog {
    AddRepo { input: String, error: Option<String> },
    NewWorktree { repo: PathBuf, branch: String, error: Option<String>, busy: bool },
    RemoveWorktree { repo: PathBuf, path: PathBuf, label: String, force: bool, error: Option<String>, busy: bool },
}

pub struct App {
    repos: Vec<Repo>,
    selected: Option<PathBuf>,
    spaces: HashMap<PathBuf, Workspace>,
    font_size: f32,
    dialog: Option<Dialog>,
    jobs_tx: Sender<Job>,
    jobs_rx: Receiver<Job>,
    last_refresh: Instant,
    focus_terminal: bool,
    toast: Option<(String, Instant)>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, start: Option<PathBuf>) -> Self {
        crate::fonts::install(&cc.egui_ctx);
        style(&cc.egui_ctx);
        let (jobs_tx, jobs_rx) = mpsc::channel();
        let mut app = Self {
            repos: Vec::new(),
            selected: None,
            spaces: HashMap::new(),
            font_size: 14.0,
            dialog: None,
            jobs_tx,
            jobs_rx,
            last_refresh: Instant::now(),
            focus_terminal: true,
            toast: None,
        };
        for path in crate::store::load_repos() {
            app.add_repo_path(&path, false);
        }
        if let Some(path) = start {
            match git::main_worktree(&path) {
                Ok(main) => {
                    app.add_repo_path(&main, true);
                    // Start where we were launched: that worktree, if it is one.
                    app.selected = Some(git::list_worktrees(&main).ok().and_then(|l| {
                        l.into_iter().map(|w| w.path).find(|p| path.starts_with(p) && p != &main)
                    }).unwrap_or(main));
                }
                Err(_) if app.repos.is_empty() => {
                    app.dialog = Some(Dialog::AddRepo { input: String::new(), error: None });
                }
                Err(_) => {}
            }
        }
        if app.repos.is_empty() && app.dialog.is_none() {
            app.dialog = Some(Dialog::AddRepo { input: String::new(), error: None });
        }
        app.refresh_all(&cc.egui_ctx);
        app
    }

    fn add_repo_path(&mut self, path: &Path, save: bool) {
        if self.repos.iter().any(|r| r.path == path) {
            return;
        }
        // Read synchronously once, so the list is there on the first frame.
        let (worktrees, error) = match git::list_worktrees(path) {
            Ok(w) => (w, None),
            Err(e) => (Vec::new(), Some(e)),
        };
        if self.selected.is_none() {
            self.selected = worktrees.first().map(|w| w.path.clone());
        }
        self.repos.push(Repo { path: path.to_path_buf(), worktrees, error, refreshing: false, collapsed: false });
        if save {
            self.save_repos();
        }
    }

    fn save_repos(&self) {
        let paths: Vec<&Path> = self.repos.iter().map(|r| r.path.as_path()).collect();
        crate::store::save_repos(&paths);
    }

    fn refresh_all(&mut self, ctx: &egui::Context) {
        self.last_refresh = Instant::now();
        for repo in &mut self.repos {
            if repo.refreshing {
                continue;
            }
            repo.refreshing = true;
            let path = repo.path.clone();
            let tx = self.jobs_tx.clone();
            let ctx = ctx.clone();
            std::thread::spawn(move || {
                let result = git::list_worktrees(&path).map(|mut list| {
                    for w in &mut list {
                        w.changes = git::count_changes(&w.path);
                    }
                    list
                });
                let _ = tx.send(Job::Refreshed(path, result));
                ctx.request_repaint();
            });
        }
    }

    fn poll_jobs(&mut self, ctx: &egui::Context) {
        while let Ok(job) = self.jobs_rx.try_recv() {
            match job {
                Job::Refreshed(path, result) => {
                    if let Some(repo) = self.repos.iter_mut().find(|r| r.path == path) {
                        repo.refreshing = false;
                        match result {
                            Ok(list) => {
                                repo.worktrees = list;
                                repo.error = None;
                            }
                            Err(e) => repo.error = Some(e),
                        }
                    }
                    // Terminals of worktrees that are gone (removed outside) stay
                    // until closed: whatever runs in them is the user's.
                }
                Job::Created(repo, result) => match result {
                    Ok(path) => {
                        self.dialog = None;
                        self.selected = Some(path.clone());
                        self.open_terminal(ctx, &path, &repo);
                        self.refresh_all(ctx);
                    }
                    Err(e) => {
                        if let Some(Dialog::NewWorktree { error, busy, .. }) = &mut self.dialog {
                            *error = Some(e);
                            *busy = false;
                        }
                    }
                },
                Job::Removed(repo, path, result) => match result {
                    Ok(()) => {
                        self.dialog = None;
                        if self.selected.as_ref() == Some(&path) {
                            self.selected = Some(repo.clone());
                        }
                        self.refresh_all(ctx);
                    }
                    Err(e) => {
                        if let Some(Dialog::RemoveWorktree { error, busy, .. }) = &mut self.dialog {
                            *error = Some(e);
                            *busy = false;
                        }
                    }
                },
            }
        }
    }

    fn repo_of(&self, worktree: &Path) -> Option<PathBuf> {
        self.repos
            .iter()
            .find(|r| r.worktrees.iter().any(|w| w.path == worktree) || r.path == worktree)
            .map(|r| r.path.clone())
    }

    fn term_font(&self, ctx: &egui::Context) -> TermFont {
        let regular = FontId::new(self.font_size, FontFamily::Monospace);
        let bold = FontId::new(self.font_size, FontFamily::Name(MONO_BOLD.into()));
        let ppp = ctx.pixels_per_point();
        let (w, h) = ctx.fonts_mut(|f| (f.glyph_width(&regular, 'M'), f.row_height(&regular)));
        // Whole pixels: cells that land between pixels blur the text.
        let w = (w * ppp).round() / ppp;
        let h = (h * ppp).ceil() / ppp;
        TermFont { regular, bold, cell: Vec2::new(w, h) }
    }

    fn open_terminal(&mut self, ctx: &egui::Context, worktree: &Path, repo: &Path) {
        let font = self.term_font(ctx);
        let mut env = HashMap::new();
        env.insert("TERM_PROGRAM".into(), "refiner-desktop".into());
        env.insert("REFINER_ROOT_PATH".into(), repo.to_string_lossy().into_owned());
        env.insert("REFINER_WORKTREE_PATH".into(), worktree.to_string_lossy().into_owned());
        let name_of = worktree.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        env.insert("REFINER_WORKTREE_NAME".into(), name_of);
        let space = self.spaces.entry(worktree.to_path_buf()).or_default();
        let name = format!("terminal {}", space.terms.len() + 1);
        match Terminal::spawn(ctx, worktree, name, env, &font) {
            Ok(t) => {
                space.add(t);
                self.focus_terminal = true;
            }
            Err(e) => self.toast(e),
        }
    }

    fn open_terminal_here(&mut self, ctx: &egui::Context) {
        if let Some(sel) = self.selected.clone() {
            if let Some(repo) = self.repo_of(&sel) {
                self.open_terminal(ctx, &sel, &repo);
            }
        }
    }

    fn close_terminal(&mut self, worktree: &Path, id: u64) {
        if let Some(space) = self.spaces.get_mut(worktree) {
            space.remove(id);
            self.focus_terminal = true;
        }
    }

    fn space(&mut self) -> Option<&mut Workspace> {
        let sel = self.selected.as_ref()?;
        self.spaces.get_mut(sel)
    }

    fn toast(&mut self, msg: String) {
        self.toast = Some((msg, Instant::now()));
    }

    /// Every worktree in rail order, for moving through them by keyboard.
    fn flat_worktrees(&self) -> Vec<PathBuf> {
        self.repos
            .iter()
            .filter(|r| !r.collapsed)
            .flat_map(|r| r.worktrees.iter().map(|w| w.path.clone()))
            .collect()
    }

    fn step_worktree(&mut self, delta: i32) {
        let list = self.flat_worktrees();
        if list.is_empty() {
            return;
        }
        let cur = self.selected.as_ref().and_then(|s| list.iter().position(|p| p == s)).unwrap_or(0) as i32;
        let next = (cur + delta).rem_euclid(list.len() as i32) as usize;
        self.selected = Some(list[next].clone());
        self.focus_terminal = true;
    }

    fn focus_dir(&mut self, dir: Dir) {
        if let Some(space) = self.space() {
            if let Some(n) = space.neighbour(dir) {
                space.focused = Some(n);
                space.zoomed = false;
            }
        }
        self.focus_terminal = true;
    }

    fn swap_dir(&mut self, dir: Dir) {
        if let Some(space) = self.space() {
            if let (Some(f), Some(n)) = (space.focused, space.neighbour(dir)) {
                if let Some(root) = &mut space.root {
                    root.swap(f, n);
                }
            }
        }
        self.focus_terminal = true;
    }

    fn resize_dir(&mut self, dir: Dir) {
        if let Some(space) = self.space() {
            if let (Some(f), Some(root)) = (space.focused, &mut space.root) {
                let (axis, delta) = match dir {
                    Dir::Left => (tiling::Axis::Row, -0.05),
                    Dir::Right => (tiling::Axis::Row, 0.05),
                    Dir::Up => (tiling::Axis::Column, -0.05),
                    Dir::Down => (tiling::Axis::Column, 0.05),
                };
                root.resize(f, axis, delta);
            }
        }
    }

    /// The app's own keys, taken out of the input before a terminal sees it.
    /// `mod` is ctrl+shift (cmd on macOS): what a terminal app leaves free.
    fn shortcuts(&mut self, ctx: &egui::Context) {
        if self.dialog.is_some() {
            return;
        }
        let m = if cfg!(target_os = "macos") { Modifiers::MAC_CMD } else { Modifiers::CTRL | Modifiers::SHIFT };
        let m_alt = m | Modifiers::ALT;

        // Panes.
        if take_key(ctx, m, Key::Enter) || take_key(ctx, m, Key::T) {
            self.open_terminal_here(ctx);
        }
        if take_key(ctx, m, Key::W) {
            if let Some(sel) = self.selected.clone() {
                if let Some(id) = self.spaces.get(&sel).and_then(|s| s.focused) {
                    self.close_terminal(&sel, id);
                }
            }
        }
        for (dir, arrow, vim) in [
            (Dir::Left, Key::ArrowLeft, Key::H),
            (Dir::Down, Key::ArrowDown, Key::J),
            (Dir::Up, Key::ArrowUp, Key::K),
            (Dir::Right, Key::ArrowRight, Key::L),
        ] {
            if take_key(ctx, m, arrow) || take_key(ctx, m, vim) {
                self.focus_dir(dir);
            }
            if take_key(ctx, m_alt, arrow) || take_key(ctx, m_alt, vim) {
                self.swap_dir(dir);
            }
            if take_key(ctx, Modifiers::ALT | Modifiers::SHIFT, arrow) {
                self.resize_dir(dir);
            }
        }
        if take_key(ctx, m, Key::F) {
            if let Some(space) = self.space() {
                space.zoomed = !space.zoomed && space.terms.len() > 1;
            }
            self.focus_terminal = true;
        }
        if take_key(ctx, m, Key::S) {
            if let Some(space) = self.space() {
                if let (Some(f), Some(root)) = (space.focused, &mut space.root) {
                    root.toggle_split(f);
                }
            }
        }
        // alt+1..9: the nth pane of this worktree.
        for (i, k) in DIGITS.iter().enumerate() {
            if take_key(ctx, Modifiers::ALT, *k) {
                if let Some(space) = self.space() {
                    if let Some(id) = space.terms.get(i).map(|t| t.id) {
                        space.focused = Some(id);
                        space.zoomed &= true;
                    }
                }
                self.focus_terminal = true;
            }
        }

        // Worktrees: mod+1..9 like Hyprland's workspaces, mod+pgup/pgdn and alt+↑↓.
        for (i, k) in DIGITS.iter().enumerate() {
            if take_digit(ctx, m, *k) {
                if let Some(p) = self.flat_worktrees().get(i).cloned() {
                    self.selected = Some(p);
                    self.focus_terminal = true;
                }
            }
        }
        if take_key(ctx, m, Key::PageDown) || take_key(ctx, Modifiers::ALT, Key::ArrowDown) {
            self.step_worktree(1);
        }
        if take_key(ctx, m, Key::PageUp) || take_key(ctx, Modifiers::ALT, Key::ArrowUp) {
            self.step_worktree(-1);
        }
        if take_key(ctx, m, Key::N) {
            if let Some(repo) = self.selected.as_ref().and_then(|s| self.repo_of(s)) {
                self.dialog = Some(Dialog::NewWorktree { repo, branch: String::new(), error: None, busy: false });
            }
        }

        // Clipboard and font size.
        if take_key(ctx, m, Key::C) {
            if let Some(t) = self.active_terminal() {
                t.copy_selection(ctx);
            }
        }
        if take_key(ctx, m, Key::V) {
            ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaste);
        }
        if take_key(ctx, m, Key::Plus) || take_key(ctx, m, Key::Equals) {
            self.font_size = (self.font_size + 1.0).min(32.0);
        }
        if take_key(ctx, m, Key::Minus) {
            self.font_size = (self.font_size - 1.0).max(8.0);
        }
        if take_digit(ctx, m, Key::Num0) {
            self.font_size = 14.0;
        }
    }

    fn active_terminal(&self) -> Option<&Terminal> {
        let space = self.spaces.get(self.selected.as_ref()?)?;
        space.get(space.focused?)
    }

    fn worktree_has_unseen(&self, path: &Path) -> bool {
        self.spaces.get(path).is_some_and(|t| t.terms.iter().any(|t| t.unseen()))
    }

    // ---------------------------------------------------------------- UI

    fn rail(&mut self, ui: &mut egui::Ui) {
        let theme = Theme::get();
        let ctx = ui.ctx().clone();
        let mut select: Option<PathBuf> = None;
        let mut new_wt: Option<PathBuf> = None;
        let mut remove: Option<(PathBuf, PathBuf, String)> = None;
        let mut new_term: Option<(PathBuf, PathBuf)> = None;
        let mut close_repo: Option<PathBuf> = None;
        let mut toggle: Option<PathBuf> = None;

        ui.add_space(10.0);
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            for repo in &self.repos {
                // Repo header.
                ui.horizontal(|ui| {
                    ui.add_space(10.0);
                    let arrow = if repo.collapsed { "▸" } else { "▾" };
                    let header = ui.add(
                        egui::Label::new(RichText::new(format!("{arrow} {}", repo.name().to_uppercase())).size(11.0).color(theme.muted).strong())
                            .sense(Sense::click()),
                    );
                    if header.clicked() {
                        toggle = Some(repo.path.clone());
                    }
                    header.on_hover_text(repo.path.display().to_string()).context_menu(|ui| {
                        if ui.button("Nuevo worktree…").clicked() {
                            new_wt = Some(repo.path.clone());
                        }
                        if ui.button("Quitar de la lista").clicked() {
                            close_repo = Some(repo.path.clone());
                        }
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.add_space(8.0);
                        if icon_button(ui, "+", "Nuevo worktree (Ctrl+Shift+N)").clicked() {
                            new_wt = Some(repo.path.clone());
                        }
                    });
                });
                ui.add_space(2.0);
                if let Some(err) = &repo.error {
                    ui.horizontal_wrapped(|ui| {
                        ui.add_space(12.0);
                        ui.label(RichText::new(err).color(theme.danger).size(11.0));
                    });
                }
                if repo.collapsed {
                    ui.add_space(8.0);
                    continue;
                }
                for wt in &repo.worktrees {
                    let selected = self.selected.as_ref() == Some(&wt.path);
                    let n_terms = self.spaces.get(&wt.path).map(|t| t.terms.len()).unwrap_or(0);
                    let unseen = self.worktree_has_unseen(&wt.path);
                    let resp = worktree_row(ui, wt, selected, n_terms, unseen);
                    if resp.clicked() {
                        select = Some(wt.path.clone());
                    }
                    if resp.double_clicked() && n_terms == 0 {
                        new_term = Some((wt.path.clone(), repo.path.clone()));
                    }
                    resp.on_hover_text(wt.path.display().to_string()).context_menu(|ui| {
                        if ui.button("Nueva terminal").clicked() {
                            new_term = Some((wt.path.clone(), repo.path.clone()));
                        }
                        if ui.button("Copiar ruta").clicked() {
                            ui.ctx().copy_text(wt.path.display().to_string());
                        }
                        if !wt.is_main {
                            ui.separator();
                            if ui.button(RichText::new("Eliminar worktree…").color(theme.danger)).clicked() {
                                remove = Some((repo.path.clone(), wt.path.clone(), wt.label()));
                            }
                        }
                    });
                }
                ui.add_space(12.0);
            }
            ui.horizontal(|ui| {
                ui.add_space(10.0);
                if ui.add(egui::Button::new(RichText::new("+ Añadir repositorio").color(theme.muted)).frame(false)).clicked() {
                    self.dialog = Some(Dialog::AddRepo { input: String::new(), error: None });
                }
            });
        });

        if let Some(p) = toggle {
            if let Some(r) = self.repos.iter_mut().find(|r| r.path == p) {
                r.collapsed = !r.collapsed;
            }
        }
        if let Some(p) = select {
            self.selected = Some(p);
            self.focus_terminal = true;
        }
        if let Some((wt, repo)) = new_term {
            self.selected = Some(wt.clone());
            self.open_terminal(&ctx, &wt, &repo);
        }
        if let Some(repo) = new_wt {
            self.dialog = Some(Dialog::NewWorktree { repo, branch: String::new(), error: None, busy: false });
        }
        if let Some((repo, path, label)) = remove {
            self.dialog = Some(Dialog::RemoveWorktree { repo, path, label, force: false, error: None, busy: false });
        }
        if let Some(p) = close_repo {
            // Its terminals go with it.
            if let Some(r) = self.repos.iter().find(|r| r.path == p) {
                for w in &r.worktrees {
                    self.spaces.remove(&w.path);
                }
            }
            self.repos.retain(|r| r.path != p);
            if self.selected.as_ref().is_some_and(|s| self.repo_of(s).is_none()) {
                self.selected = self.flat_worktrees().into_iter().next();
            }
            self.save_repos();
        }
    }

    /// The bar over the workspace: the worktree, and a chip per pane.
    fn bar(&mut self, ui: &mut egui::Ui, worktree: &Path) {
        let theme = Theme::get();
        let ctx = ui.ctx().clone();
        let mut focus: Option<u64> = None;
        let mut close: Option<u64> = None;
        let mut add = false;
        let space = self.spaces.get(worktree);
        let label = self
            .repos
            .iter()
            .flat_map(|r| r.worktrees.iter())
            .find(|w| w.path == worktree)
            .map(|w| w.label())
            .unwrap_or_else(|| worktree.display().to_string());

        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            ui.add_space(10.0);
            ui.label(RichText::new(label).color(theme.fg).strong());
            ui.add_space(12.0);
            if let Some(space) = space {
                for t in &space.terms {
                    let active = space.focused == Some(t.id);
                    let (c, x, resp) = tab(ui, &t.title(), active, t.unseen());
                    if let Some(full) = t.full_title() {
                        resp.on_hover_text(full);
                    }
                    if c {
                        focus = Some(t.id);
                    }
                    if x {
                        close = Some(t.id);
                    }
                }
            }
            ui.add_space(4.0);
            if icon_button(ui, "+", "Nuevo panel (Ctrl+Shift+Enter)").clicked() {
                add = true;
            }
            if space.is_some_and(|s| s.zoomed) {
                ui.add_space(8.0);
                ui.label(RichText::new("ZOOM").size(10.5).color(theme.accent).strong())
                    .on_hover_text("Ctrl+Shift+F para volver al mosaico");
            }
        });

        if let Some(id) = focus {
            if let Some(space) = self.spaces.get_mut(worktree) {
                space.focused = Some(id);
            }
            self.focus_terminal = true;
        }
        if let Some(id) = close {
            self.close_terminal(worktree, id);
        }
        if add {
            if let Some(repo) = self.repo_of(worktree) {
                self.open_terminal(&ctx, worktree, &repo);
            }
        }
    }

    fn workspace(&mut self, ui: &mut egui::Ui) {
        let theme = Theme::get();
        let Some(sel) = self.selected.clone() else {
            empty(ui, "Añade un repositorio para empezar", None);
            return;
        };
        let font = self.term_font(ui.ctx());

        Frame::new().fill(theme.panel).inner_margin(Margin::symmetric(0, 6)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            self.bar(ui, &sel);
        });
        let line = ui.cursor().min.y;
        ui.painter().hline(ui.max_rect().x_range(), line, Stroke::new(1.0, theme.border));

        let take_focus = std::mem::take(&mut self.focus_terminal) && self.dialog.is_none();
        let has_terms = self.spaces.get(&sel).is_some_and(|t| !t.terms.is_empty());
        if !has_terms {
            // Nothing is on screen: every terminal is somewhere else.
            for space in self.spaces.values() {
                for t in &space.terms {
                    t.set_visible(false);
                }
            }
            if empty(ui, "Ningún panel en este worktree", Some("Nuevo panel  ·  Ctrl+Shift+Enter")) {
                self.open_terminal_here(ui.ctx());
            }
            return;
        }

        let area = ui.available_rect_before_wrap();
        ui.painter().rect_filled(area, 0.0, theme.bg);
        let outer = area.shrink(GAP);
        let space = self.spaces.get_mut(&sel).unwrap();

        let mut tiles = Vec::new();
        let mut handles = Vec::new();
        if let Some(root) = &space.root {
            root.layout(outer, GAP, &mut tiles, &mut handles, &mut Vec::new());
        }
        space.tiles = tiles.clone();
        let shown: Vec<(u64, Rect)> = match (space.zoomed, space.focused) {
            (true, Some(f)) => vec![(f, outer)],
            _ => tiles,
        };

        // What is on screen is painted and told so; the rest only flags new output.
        let on_screen: Vec<u64> = shown.iter().map(|(id, _)| *id).collect();
        for (path, sp) in &self.spaces {
            for t in &sp.terms {
                t.set_visible(path == &sel && on_screen.contains(&t.id));
            }
        }
        let space = self.spaces.get_mut(&sel).unwrap();

        let mut now_focused = None;
        let single = shown.len() == 1;
        for (id, rect) in &shown {
            let is_focused = space.focused == Some(*id);
            let Some(t) = space.terms.iter_mut().find(|t| t.id == *id) else { continue };
            let inner = rect.shrink(1.0);
            if t.show(ui, inner, &font, take_focus && is_focused) {
                now_focused = Some(*id);
            }
            // The active pane's border, as Hyprland's col.active_border.
            let color = if is_focused && !single { theme.accent } else { theme.border };
            ui.painter().rect_stroke(*rect, CornerRadius::same(6), Stroke::new(1.0, color), egui::StrokeKind::Inside);
        }
        if let Some(id) = now_focused {
            space.focused = Some(id);
        }

        // Splitters: drag the gap between two panes to resize them.
        if !space.zoomed {
            let mut drag: Option<(Vec<bool>, f32)> = None;
            for h in &handles {
                let hit = h.gap.expand(3.0);
                let id = egui::Id::unique(("splitter", &sel, &h.path));
                let resp = ui.interact(hit, id, Sense::drag());
                let cursor = match h.axis {
                    tiling::Axis::Row => egui::CursorIcon::ResizeHorizontal,
                    tiling::Axis::Column => egui::CursorIcon::ResizeVertical,
                };
                if resp.hovered() || resp.dragged() {
                    ui.ctx().set_cursor_icon(cursor);
                    ui.painter().rect_filled(h.gap.shrink(1.0), CornerRadius::same(2), theme.panel_active);
                }
                if resp.dragged() {
                    if let Some(pos) = resp.interact_pointer_pos() {
                        drag = Some((h.path.clone(), tiling::ratio_at(pos, h.area, h.axis)));
                    }
                }
            }
            if let (Some((path, ratio)), Some(root)) = (drag, &mut space.root) {
                root.set_ratio(&path, ratio);
            }
        }
    }

    fn dialogs(&mut self, ctx: &egui::Context) {
        let Some(dialog) = &mut self.dialog else { return };
        let theme = Theme::get();
        let mut close = false;
        let mut action: Option<Box<dyn FnOnce(&mut App, &egui::Context)>> = None;

        let enter = ctx.input(|i| i.key_pressed(Key::Enter));
        let frame = Frame::new()
            .fill(theme.panel)
            .stroke(Stroke::new(1.0, theme.border))
            .corner_radius(CornerRadius::same(12))
            .inner_margin(Margin::same(20));
        let modal = egui::Modal::new(egui::Id::unique("dialog")).frame(frame).show(ctx, |ui| {
            ui.set_width(420.0);
            match dialog {
                Dialog::AddRepo { input, error } => {
                    ui.label(RichText::new("Añadir repositorio").size(17.0).strong());
                    ui.add_space(6.0);
                    ui.label(RichText::new("Ruta a un repositorio git (o a cualquier carpeta dentro de él)").color(theme.muted));
                    ui.add_space(6.0);
                    let r = ui.add(egui::TextEdit::singleline(input).hint_text("~/repos/mi-proyecto").desired_width(f32::INFINITY));
                    r.request_focus();
                    if let Some(e) = error {
                        ui.label(RichText::new(e.as_str()).color(theme.danger));
                    }
                    ui.add_space(10.0);
                    let submit = enter;
                    ui.horizontal(|ui| {
                        if ui.button("Cancelar").clicked() {
                            close = true;
                        }
                        if ui.button("Añadir").clicked() || submit {
                            let path = expand_home(input.trim());
                            match git::main_worktree(&path) {
                                Ok(main) => {
                                    action = Some(Box::new(move |app, ctx| {
                                        app.add_repo_path(&main, true);
                                        app.selected = Some(main.clone());
                                        app.dialog = None;
                                        app.refresh_all(ctx);
                                    }));
                                }
                                Err(_) => *error = Some(format!("{} no es un repositorio git", path.display())),
                            }
                        }
                    });
                }
                Dialog::NewWorktree { repo, branch, error, busy } => {
                    ui.label(RichText::new("Nuevo worktree").size(17.0).strong());
                    ui.label(RichText::new("Rama nueva o existente; se crea desde la rama por defecto del remoto").color(theme.muted));
                    ui.add_space(6.0);
                    let r = ui.add_enabled(
                        !*busy,
                        egui::TextEdit::singleline(branch).hint_text("feat/mi-tarea").desired_width(f32::INFINITY),
                    );
                    if !*busy {
                        r.request_focus();
                    }
                    let b = branch.trim();
                    if !b.is_empty() {
                        let dest = git::worktree_path_for(repo, b);
                        ui.label(RichText::new(format!("→ {}", dest.display())).color(theme.muted).size(11.0));
                    }
                    if let Some(e) = error {
                        ui.label(RichText::new(e.as_str()).color(theme.danger));
                    }
                    ui.add_space(10.0);
                    let submit = enter;
                    ui.horizontal(|ui| {
                        if ui.button("Cancelar").clicked() {
                            close = true;
                        }
                        let label = if *busy { "Creando…" } else { "Crear" };
                        if ui.add_enabled(!*busy && !b.is_empty(), egui::Button::new(label)).clicked() || (submit && !b.is_empty() && !*busy) {
                            *busy = true;
                            *error = None;
                            let (repo, branch, tx, ctx) = (repo.clone(), b.to_owned(), self.jobs_tx.clone(), ctx.clone());
                            std::thread::spawn(move || {
                                let r = git::add_worktree(&repo, &branch);
                                let _ = tx.send(Job::Created(repo, r));
                                ctx.request_repaint();
                            });
                        }
                    });
                }
                Dialog::RemoveWorktree { repo, path, label, force, error, busy } => {
                    ui.label(RichText::new("Eliminar worktree").size(17.0).strong());
                    ui.add_space(6.0);
                    ui.label(format!("Se borrará la carpeta {} y se cerrarán sus terminales. La rama «{label}» se conserva.", path.display()));
                    ui.add_space(6.0);
                    ui.checkbox(force, "Forzar aunque tenga cambios sin guardar");
                    if let Some(e) = error {
                        ui.label(RichText::new(e.as_str()).color(theme.danger));
                    }
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if ui.button("Cancelar").clicked() {
                            close = true;
                        }
                        let text = if *busy { "Eliminando…" } else { "Eliminar" };
                        if ui.add_enabled(!*busy, egui::Button::new(RichText::new(text).color(theme.danger))).clicked() {
                            *busy = true;
                            *error = None;
                            let (repo, path, force, tx, ctx2) = (repo.clone(), path.clone(), *force, self.jobs_tx.clone(), ctx.clone());
                            action = Some(Box::new(move |app, _| {
                                // A process still in the folder would keep it (and on
                                // Windows, block the removal).
                                app.spaces.remove(&path);
                                std::thread::spawn(move || {
                                    let r = git::remove_worktree(&repo, &path, force);
                                    let _ = tx.send(Job::Removed(repo, path, r));
                                    ctx2.request_repaint();
                                });
                            }));
                        }
                    });
                }
            }
        });
        if modal.should_close() && !matches!(dialog, Dialog::NewWorktree { busy: true, .. } | Dialog::RemoveWorktree { busy: true, .. }) {
            close = true;
        }
        if close {
            self.dialog = None;
            self.focus_terminal = true;
        }
        if let Some(f) = action {
            f(self, ctx);
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let theme = Theme::get();
        self.poll_jobs(&ctx);
        if self.last_refresh.elapsed() >= REFRESH_EVERY {
            self.refresh_all(&ctx);
        }
        ctx.request_repaint_after(REFRESH_EVERY);

        // A shell that exits closes its pane, as in any terminal app.
        for space in self.spaces.values_mut() {
            let gone: Vec<u64> = space.terms.iter().filter(|t| t.exited()).map(|t| t.id).collect();
            for id in gone {
                space.remove(id);
                self.focus_terminal = true;
            }
        }

        self.shortcuts(&ctx);

        egui::Panel::left("rail")
            .resizable(true)
            .default_size(250.0)
            .size_range(180.0..=480.0)
            .frame(Frame::new().fill(theme.panel).stroke(Stroke::new(1.0, theme.border)))
            .show(ui, |ui| self.rail(ui));

        egui::CentralPanel::no_frame().show(ui, |ui| {
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            self.workspace(ui);
        });

        self.dialogs(&ctx);

        if let Some((msg, at)) = &self.toast {
            if at.elapsed() > Duration::from_secs(6) {
                self.toast = None;
            } else {
                let msg = msg.clone();
                egui::Area::new(egui::Id::unique("toast"))
                    .anchor(egui::Align2::RIGHT_BOTTOM, Vec2::new(-16.0, -16.0))
                    .show(&ctx, |ui| {
                        Frame::popup(ui.style()).show(ui, |ui| ui.label(RichText::new(msg).color(theme.danger)));
                    });
                ctx.request_repaint_after(Duration::from_secs(1));
            }
        }
    }
}

// ---------------------------------------------------------------- widgets

fn worktree_row(ui: &mut egui::Ui, wt: &Worktree, selected: bool, n_terms: usize, unseen: bool) -> egui::Response {
    let theme = Theme::get();
    let width = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 40.0), Sense::click());
    let rect = rect.shrink2(Vec2::new(6.0, 1.0));
    let fill = if selected {
        theme.panel_active
    } else if resp.hovered() {
        theme.panel_hover
    } else {
        Color32::TRANSPARENT
    };
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(6), fill);
    if selected {
        p.rect_filled(
            egui::Rect::from_min_size(rect.min + Vec2::new(0.0, 8.0), Vec2::new(2.0, rect.height() - 16.0)),
            CornerRadius::same(1),
            theme.accent,
        );
    }
    let x = rect.left() + 14.0;
    let name_color = if selected { theme.fg } else { theme.fg.gamma_multiply(0.85) };
    let title = if wt.is_main { format!("{}  ·  principal", wt.label()) } else { wt.label() };
    p.text(
        egui::pos2(x, rect.top() + 7.0),
        egui::Align2::LEFT_TOP,
        elide(&title, ((rect.width() - 70.0) / 7.0) as usize),
        FontId::proportional(13.5),
        name_color,
    );
    let mut sub = wt.dir_name();
    if let Some(n) = wt.changes {
        if n > 0 {
            sub = format!("{sub}  ·  {n} cambios");
        }
    }
    p.text(
        egui::pos2(x, rect.top() + 23.0),
        egui::Align2::LEFT_TOP,
        elide(&sub, ((rect.width() - 50.0) / 6.0) as usize),
        FontId::proportional(11.0),
        theme.muted,
    );
    // Right side: how many terminals, and a dot when one printed something
    // while you were elsewhere.
    let mut rx = rect.right() - 10.0;
    if n_terms > 0 {
        let g = p.text(
            egui::pos2(rx, rect.center().y),
            egui::Align2::RIGHT_CENTER,
            format!("{n_terms}"),
            FontId::monospace(11.0),
            theme.muted,
        );
        rx = g.left() - 6.0;
        p.text(egui::pos2(rx, rect.center().y), egui::Align2::RIGHT_CENTER, "▣", FontId::proportional(11.0), theme.muted);
        rx -= 16.0;
    }
    if unseen && !selected {
        p.circle_filled(egui::pos2(rx, rect.center().y), 3.5, theme.accent);
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A tab; returns (clicked, close clicked, its response).
fn tab(ui: &mut egui::Ui, title: &str, active: bool, unseen: bool) -> (bool, bool, egui::Response) {
    let theme = Theme::get();
    let title = elide(title, 28);
    let font = FontId::proportional(12.5);
    let text_w = ui.fonts_mut(|f| f.layout_no_wrap(title.clone(), font.clone(), theme.fg).size().x);
    let size = Vec2::new(text_w + 48.0, 28.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let close_rect = egui::Rect::from_center_size(egui::pos2(rect.right() - 14.0, rect.center().y), Vec2::splat(16.0));
    let pointer = ui.input(|i| i.pointer.interact_pos());
    let over_close = pointer.is_some_and(|p| close_rect.contains(p)) && resp.hovered();
    let p = ui.painter();
    let fill = if active {
        theme.bg
    } else if resp.hovered() {
        theme.panel_hover
    } else {
        Color32::TRANSPARENT
    };
    p.rect_filled(rect, CornerRadius::same(6), fill);
    if unseen && !active {
        p.circle_filled(egui::pos2(rect.left() + 10.0, rect.center().y), 3.0, theme.accent);
    }
    p.text(
        egui::pos2(rect.left() + 18.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        title,
        font,
        if active { theme.fg } else { theme.muted },
    );
    if resp.hovered() || active {
        if over_close {
            p.rect_filled(close_rect, CornerRadius::same(4), theme.panel_active);
        }
        p.text(close_rect.center(), egui::Align2::CENTER_CENTER, "×", FontId::proportional(14.0), theme.muted);
    }
    let clicked = resp.clicked();
    let middle = resp.middle_clicked();
    (clicked && !over_close, (clicked && over_close) || middle, resp)
}

fn icon_button(ui: &mut egui::Ui, icon: &str, hint: &str) -> egui::Response {
    let theme = Theme::get();
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(24.0), Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(rect, CornerRadius::same(5), theme.panel_active);
    }
    ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, icon, FontId::proportional(16.0), theme.muted);
    resp.on_hover_text(hint)
}

/// A centred message, with an optional button; true when it is clicked.
fn empty(ui: &mut egui::Ui, msg: &str, button: Option<&str>) -> bool {
    let theme = Theme::get();
    let mut clicked = false;
    ui.painter().rect_filled(ui.available_rect_before_wrap(), 0.0, theme.bg);
    ui.with_layout(Layout::top_down(Align::Center), |ui| {
        ui.add_space((ui.available_height() / 2.0 - 40.0).max(0.0));
        ui.label(RichText::new(msg).color(theme.muted).size(14.0));
        if let Some(b) = button {
            ui.add_space(12.0);
            clicked = ui.button(RichText::new(b).size(13.0)).clicked();
        }
    });
    clicked
}

fn elide(s: &str, max: usize) -> String {
    let max = max.max(4);
    if s.chars().count() <= max {
        s.to_owned()
    } else {
        let mut out: String = s.chars().take(max - 1).collect();
        out.push('…');
        out
    }
}

fn expand_home(s: &str) -> PathBuf {
    if let Some(rest) = s.strip_prefix("~") {
        if let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
            return PathBuf::from(home).join(rest.trim_start_matches(['/', '\\']));
        }
    }
    PathBuf::from(s)
}

/// Like `take_key`, for digits: by their place on the keyboard, since with
/// shift held the layout makes them `!`, `"`, `·`…
fn take_digit(ctx: &egui::Context, mods: Modifiers, key: Key) -> bool {
    ctx.input_mut(|i| {
        let mut hit = false;
        i.events.retain(|e| match e {
            egui::Event::Key { key: k, physical_key, pressed, modifiers, .. }
                if (*k == key || *physical_key == Some(key))
                    && modifiers.ctrl == mods.ctrl
                    && modifiers.shift == mods.shift
                    && modifiers.alt == mods.alt
                    && modifiers.mac_cmd == mods.mac_cmd =>
            {
                hit |= *pressed;
                false
            }
            _ => true,
        });
        hit
    })
}

/// Takes a key press with exactly these modifiers out of this frame's input.
fn take_key(ctx: &egui::Context, mods: Modifiers, key: Key) -> bool {
    ctx.input_mut(|i| {
        let mut hit = false;
        i.events.retain(|e| match e {
            egui::Event::Key { key: k, pressed, modifiers, .. }
                if *k == key
                    && modifiers.ctrl == mods.ctrl
                    && modifiers.shift == mods.shift
                    && modifiers.alt == mods.alt
                    && modifiers.mac_cmd == mods.mac_cmd =>
            {
                hit |= *pressed;
                false
            }
            _ => true,
        });
        hit
    })
}

fn style(ctx: &egui::Context) {
    let theme = Theme::get();
    ctx.set_visuals(egui::Visuals::dark());
    ctx.global_style_mut(|s| {
        let v = &mut s.visuals;
        v.panel_fill = theme.panel;
        v.window_fill = theme.panel;
        v.extreme_bg_color = theme.bg;
        v.window_stroke = Stroke::new(1.0, theme.border);
        v.window_corner_radius = CornerRadius::same(10);
        v.menu_corner_radius = CornerRadius::same(8);
        v.selection.bg_fill = theme.selection;
        v.override_text_color = Some(theme.fg);
        for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.noninteractive] {
            w.corner_radius = CornerRadius::same(6);
        }
        v.widgets.inactive.weak_bg_fill = theme.panel_hover;
        v.widgets.hovered.weak_bg_fill = theme.panel_active;
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, theme.border);
        s.spacing.button_padding = Vec2::new(10.0, 5.0);
        s.spacing.item_spacing = Vec2::new(8.0, 6.0);
    });
}
