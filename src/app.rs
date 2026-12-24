//! The window: repos and their worktrees on the left; on the right, the
//! selected worktree's panes, laid out as niri does: columns on a strip that
//! scrolls sideways. Every pane keeps running when you look elsewhere.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Align, Color32, CornerRadius, FontFamily, FontId, Frame, Key, Layout, Margin, Modifiers,
    Rect, RichText, Sense, Stroke, Vec2,
};

use crate::browser::Browser;
use crate::config::{self, Action, Binding, Config};
use crate::fonts::MONO_BOLD;
use crate::git::{self, Worktree};
use crate::term::{TermFont, Terminal};
use crate::theme::{self, Theme, ThemeEntry};
use crate::repo_dialog;
use crate::settings;
use crate::worktree_setup::RepoSetup;
use crate::strip::Strip;

const REFRESH_EVERY: Duration = Duration::from_secs(5);
/// The strip over each pane with its title.
const HEADER: f32 = 24.0;
/// The rail's width when narrowed to icons.
const RAIL_COMPACT: f32 = 52.0;
/// How often config.toml and Omarchy's theme are checked for changes.
const WATCH_EVERY: Duration = Duration::from_secs(1);

struct Repo {
    path: PathBuf,
    worktrees: Vec<Worktree>,
    error: Option<String>,
    refreshing: bool,
    collapsed: bool,
    /// Each worktree's page, and whether its server answered last time.
    pages: HashMap<PathBuf, (String, bool)>,
}

impl Repo {
    fn name(&self) -> String {
        self.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
    }
}

/// A worktree's panes and their columns.
#[derive(Default)]
struct Workspace {
    terms: Vec<Terminal>,
    browsers: Vec<Browser>,
    strip: Strip,
}

impl Workspace {
    fn get(&self, id: u64) -> Option<&Terminal> {
        self.terms.iter().find(|t| t.id == id)
    }

    fn focused(&self) -> Option<u64> {
        self.strip.focused
    }

    fn add(&mut self, t: Terminal) {
        self.strip.insert(t.id);
        self.terms.push(t);
    }

    fn add_browser(&mut self, b: Browser) {
        self.strip.insert(b.id);
        self.browsers.push(b);
    }

    fn browser(&self, id: u64) -> Option<&Browser> {
        self.browsers.iter().find(|b| b.id == id)
    }

    /// Closes a pane: a terminal's shell ends with it.
    fn remove(&mut self, id: u64) {
        if let Some(t) = self.terms.iter().find(|t| t.id == id) {
            t.kill();
        }
        self.terms.retain(|t| t.id != id);
        self.browsers.retain(|b| b.id != id);
        self.strip.remove(id);
    }

    fn len(&self) -> usize {
        self.strip.columns.len()
    }

    /// Each pane's id and title, in the order of their columns.
    fn titles(&self) -> Vec<(u64, String)> {
        self.strip
            .columns
            .iter()
            .filter_map(|c| match self.get(c.id) {
                Some(t) => Some((c.id, t.display_title())),
                None => self.browser(c.id).map(|b| (c.id, format!("🌐 {}", b.display_title()))),
            })
            .collect()
    }
}

enum Job {
    /// A repo's worktrees, and each one's page with whether its server answers.
    Refreshed(PathBuf, Result<Vec<Worktree>, String>, HashMap<PathBuf, (String, bool)>),
    /// The repo, the branch, and the new worktree's folder.
    Created(PathBuf, String, Result<PathBuf, String>),
    /// A worktree about to be removed: its panes close first.
    Closing(PathBuf),
    Removed(PathBuf, PathBuf, Result<(), String>),
}

enum Dialog {
    AddRepo { input: String, error: Option<String> },
    NewWorktree { repo: PathBuf, branch: String, error: Option<String>, busy: bool, setup: Box<RepoSetup> },
    /// How the repo makes its worktrees.
    RepoSetup(Box<repo_dialog::State>),
    RemoveWorktree { repo: PathBuf, path: PathBuf, label: String, force: bool, error: Option<String>, busy: bool },
    /// Taking a repo off the list while it has panes open: they would close.
    ForgetRepo { repo: PathBuf, panes: usize },
    /// Jump to any pane of any worktree by typing part of its name.
    Picker { query: String, selected: usize },
    /// The shortcut being recorded: its action, and which of its shortcuts it
    /// replaces (`None` adds one).
    Settings { tab: settings::Tab, recording: Option<(Action, Option<usize>)> },
}

/// An entry of the picker: a pane, or a worktree with none.
struct Pick {
    worktree: PathBuf,
    pane: Option<u64>,
    label: String,
    detail: String,
}

pub struct App {
    repos: Vec<Repo>,
    selected: Option<PathBuf>,
    spaces: HashMap<PathBuf, Workspace>,
    config: Config,
    /// What the theme and the fonts were last built from.
    applied_font: Option<String>,
    config_mtime: Option<std::time::SystemTime>,
    omarchy_mtime: Option<std::time::SystemTime>,
    /// Set by the watcher thread when a watched file changed.
    files_changed: std::sync::Arc<std::sync::atomic::AtomicBool>,
    catalogue: Vec<ThemeEntry>,
    settings_state: settings::State,
    dialog: Option<Dialog>,
    jobs_tx: Sender<Job>,
    jobs_rx: Receiver<Job>,
    last_refresh: Instant,
    focus_terminal: bool,
    /// The pane whose title is being edited, and the text so far (for a
    /// browser, its address).
    renaming: Option<(u64, String)>,
    /// A short message at the bottom, and when it appeared.
    toast: Option<(String, Instant)>,
    /// The terminals' server, where the shells outlive the window; `None`
    /// where there is none (they then live in the window).
    link: Option<std::sync::Arc<crate::link::Link>>,
    /// config.toml has an error: what the app runs with are the defaults, and
    /// saving them would wipe the user's file. Kept until it parses again.
    config_broken: Option<String>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, start: Option<PathBuf>) -> Self {
        let (config, config_error) = Config::load();
        let (jobs_tx, jobs_rx) = mpsc::channel();
        let mut app = Self {
            repos: Vec::new(),
            selected: None,
            spaces: HashMap::new(),
            config,
            applied_font: None,
            config_mtime: mtime(config::config_file()),
            omarchy_mtime: mtime(theme::omarchy_current()),
            files_changed: spawn_watcher(&cc.egui_ctx),
            catalogue: Vec::new(),
            settings_state: settings::State::default(),
            dialog: None,
            jobs_tx,
            jobs_rx,
            last_refresh: Instant::now(),
            focus_terminal: true,
            renaming: None,
            toast: None,
            config_broken: None,
            link: None,
        };
        app.apply_config(&cc.egui_ctx);
        if let Some(e) = config_error {
            app.toast(e.clone());
            app.config_broken = Some(e);
        }
        for path in crate::store::load_repos() {
            app.add_repo_path(&path, false);
        }
        // The terminals of the last window, still running in the server.
        if let Some((link, sessions)) = crate::link::Link::connect() {
            app.link = Some(link);
            app.restore(&cc.egui_ctx, &sessions);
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

    /// Puts the server's terminals back in their worktrees, in the order they
    /// were opened. A worktree's repo off the list comes back on it; a
    /// worktree gone keeps a row while it has panes, as when it goes later.
    fn restore(&mut self, ctx: &egui::Context, sessions: &[crate::server::SessionInfo]) {
        let Some(link) = self.link.clone() else { return };
        let font = self.term_font(ctx);
        for info in sessions {
            let t = Terminal::attach(ctx, &link, info, &font, self.config.scrollback);
            let Some(worktree) = t.worktree() else {
                // Not one of ours to place: leave it running, unseen.
                link.forget(info.id);
                continue;
            };
            let repo = info.meta.get("repo").and_then(|v| v.as_str()).map(PathBuf::from);
            if self.repo_of(&worktree).is_none() {
                if let Some(repo) = &repo {
                    if !self.repos.iter().any(|r| &r.path == repo) {
                        self.add_repo_path(repo, true);
                    }
                    if let Some(r) = self.repos.iter_mut().find(|r| &r.path == repo) {
                        if !r.worktrees.iter().any(|w| w.path == worktree) {
                            r.worktrees.push(Worktree { path: worktree.clone(), branch: None, is_main: false, changes: None, gone: true });
                        }
                    }
                }
            }
            self.spaces.entry(worktree).or_default().add(t);
        }
        for space in self.spaces.values_mut() {
            space.strip.focus_edge(false);
        }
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
        self.repos.push(Repo { path: path.to_path_buf(), worktrees, error, refreshing: false, collapsed: false, pages: HashMap::new() });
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
                if result.is_ok() {
                    crate::worktree_setup::prune_ports(&path);
                }
                let pages = match &result {
                    Ok(list) => pages_of(&path, list),
                    Err(_) => HashMap::new(),
                };
                let _ = tx.send(Job::Refreshed(path, result, pages));
                ctx.request_repaint();
            });
        }
    }

    fn poll_jobs(&mut self, ctx: &egui::Context) {
        while let Ok(job) = self.jobs_rx.try_recv() {
            match job {
                Job::Refreshed(path, result, pages) => {
                    let spaces = &mut self.spaces;
                    if let Some(repo) = self.repos.iter_mut().find(|r| r.path == path) {
                        repo.refreshing = false;
                        repo.pages = pages;
                        match result {
                            Ok(mut list) => {
                                // A worktree removed outside (or its folder deleted)
                                // keeps its row while it has panes: whatever runs in
                                // them is the user's, and they must stay reachable.
                                for old in &repo.worktrees {
                                    if list.iter().any(|w| w.path == old.path) {
                                        continue;
                                    }
                                    if spaces.get(&old.path).is_some_and(|s| s.len() > 0) {
                                        list.push(Worktree { gone: true, changes: None, ..old.clone() });
                                    } else {
                                        spaces.remove(&old.path);
                                    }
                                }
                                repo.worktrees = list;
                                repo.error = None;
                            }
                            Err(e) => repo.error = Some(e),
                        }
                    }
                    // The worktree on screen went away with nothing open in it. (Its
                    // folder still there means a refresh older than the worktree.)
                    if self.selected.as_ref().is_some_and(|s| self.repo_of(s).is_none() && !s.is_dir()) {
                        self.selected = self.flat_worktrees().into_iter().next();
                    }
                }
                Job::Created(repo, branch, result) => match result {
                    Ok(path) => {
                        if matches!(self.dialog, Some(Dialog::NewWorktree { .. })) {
                            self.dialog = None;
                        }
                        // In the rail at once: a refresh that lands before this
                        // repo's own (another repo's, say) must not take the
                        // selection away from a worktree it has not heard of.
                        if let Some(r) = self.repos.iter_mut().find(|r| r.path == repo) {
                            if !r.worktrees.iter().any(|w| w.path == path) {
                                let w = Worktree { path: path.clone(), branch: Some(branch), is_main: false, changes: None, gone: false };
                                r.worktrees.push(w);
                            }
                        }
                        self.selected = Some(path.clone());
                        self.open_initial_panes(ctx, &path, &repo);
                        self.refresh_all(ctx);
                    }
                    Err(e) => {
                        if let Some(Dialog::NewWorktree { error, busy, .. }) = &mut self.dialog {
                            *error = Some(e);
                            *busy = false;
                        } else {
                            self.toast(format!("No se pudo crear el worktree: {e}"));
                        }
                    }
                },
                Job::Closing(path) => {
                    // A process still in the folder would keep it (and on
                    // Windows, block the removal).
                    self.close_space(&path);
                }
                Job::Removed(repo, path, result) => match result {
                    Ok(()) => {
                        if matches!(self.dialog, Some(Dialog::RemoveWorktree { .. })) {
                            self.dialog = None;
                        }
                        if self.selected.as_ref() == Some(&path) {
                            self.selected = Some(repo.clone());
                        }
                        self.refresh_all(ctx);
                    }
                    Err(e) => {
                        if let Some(Dialog::RemoveWorktree { error, busy, .. }) = &mut self.dialog {
                            *error = Some(e);
                            *busy = false;
                        } else {
                            self.toast(format!("No se pudo eliminar {}: {e}", path.display()));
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
        let regular = FontId::new(self.config.font_size, FontFamily::Monospace);
        let bold = FontId::new(self.config.font_size, FontFamily::Name(MONO_BOLD.into()));
        let ppp = ctx.pixels_per_point();
        // What a long run of text really advances per letter, as laid out.
        let sample = "M".repeat(100);
        let (advance, advance_bold, h) = ctx.fonts_mut(|f| {
            let a = f.layout_no_wrap(sample.clone(), regular.clone(), Color32::WHITE).size().x / 100.0;
            let b = f.layout_no_wrap(sample.clone(), bold.clone(), Color32::WHITE).size().x / 100.0;
            (a, b, f.row_height(&regular))
        });
        // Whole pixels: cells that land between pixels blur the text.
        let w = (advance * ppp).round().max(1.0) / ppp;
        let h = (h * ppp).ceil() / ppp;
        TermFont { regular, bold, cell: Vec2::new(w, h), advance, advance_bold }
    }

    fn open_terminal(&mut self, ctx: &egui::Context, worktree: &Path, repo: &Path) {
        let setup = RepoSetup::load(repo);
        self.open_pane(ctx, worktree, repo, &setup, None, None);
    }

    /// A pane in `worktree`, with a title of its own and a command typed into
    /// its shell (which stays when the command ends), if given.
    fn open_pane(&mut self, ctx: &egui::Context, worktree: &Path, repo: &Path, setup: &RepoSetup, title: Option<String>, command: Option<String>) {
        let font = self.term_font(ctx);
        let env = pane_env(repo, worktree, setup);
        let space = self.spaces.entry(worktree.to_path_buf()).or_default();
        let name = format!("terminal {}", space.len() + 1);
        let meta = serde_json::json!({
            "worktree": worktree.to_string_lossy(),
            "repo": repo.to_string_lossy(),
            "name": name,
        });
        match Terminal::spawn(ctx, self.link.as_ref(), worktree, name, env, &font, self.config.scrollback, meta) {
            Ok(mut t) => {
                t.set_custom_title(title.filter(|s| !s.trim().is_empty()));
                if let Some(cmd) = command.filter(|c| !c.trim().is_empty()) {
                    t.type_when_ready(&cmd);
                }
                space.add(t);
                self.focus_terminal = true;
            }
            Err(e) => self.toast(e),
        }
    }

    /// What a worktree just created opens with: its setup, in a pane of its
    /// own, then the repo's panes; a plain terminal when the repo says nothing.
    fn open_initial_panes(&mut self, ctx: &egui::Context, worktree: &Path, repo: &Path) {
        let setup = RepoSetup::load(repo);
        let mut opened = false;
        if !setup.setup.trim().is_empty() {
            self.open_pane(ctx, worktree, repo, &setup, Some("preparar".into()), Some(setup.setup.clone()));
            opened = true;
        }
        for p in setup.panes.clone() {
            let title = if p.title.trim().is_empty() { None } else { Some(p.title.clone()) };
            self.open_pane(ctx, worktree, repo, &setup, title, Some(p.command.clone()));
            opened = true;
        }
        if !opened {
            self.open_pane(ctx, worktree, repo, &setup, None, None);
        }
        // The focus on the first pane: the setup, while it runs.
        if let Some(space) = self.spaces.get_mut(worktree) {
            space.strip.focus_edge(false);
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

    /// Closes every pane of a worktree, ending its shells.
    fn close_space(&mut self, path: &Path) {
        if let Some(space) = self.spaces.remove(path) {
            for t in &space.terms {
                t.kill();
            }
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

    /// Runs `f` on the selected worktree's strip and brings the pane with
    /// the focus to the keyboard.
    fn with_strip(&mut self, f: impl FnOnce(&mut Strip)) {
        if let Some(space) = self.space() {
            f(&mut space.strip);
        }
        self.focus_terminal = true;
    }

    fn picks(&self) -> Vec<Pick> {
        let mut out = Vec::new();
        for repo in &self.repos {
            for wt in &repo.worktrees {
                let detail = format!("{} · {}", repo.name(), wt.dir_name());
                match self.spaces.get(&wt.path).filter(|s| s.len() > 0) {
                    Some(space) => {
                        for (id, title) in space.titles() {
                            out.push(Pick {
                                worktree: wt.path.clone(),
                                pane: Some(id),
                                label: format!("{}  ›  {}", wt.label(), title),
                                detail: detail.clone(),
                            });
                        }
                    }
                    None => out.push(Pick {
                        worktree: wt.path.clone(),
                        pane: None,
                        label: format!("{}  ›  (sin paneles)", wt.label()),
                        detail,
                    }),
                }
            }
        }
        out
    }

    /// Builds the theme and the fonts from the config.
    fn apply_config(&mut self, ctx: &egui::Context) {
        config::set_modifier(&self.config.modifier);
        crate::term::set_cursor_style(&self.config.cursor);
        for space in self.spaces.values() {
            for t in &space.terms {
                t.set_options(self.config.scrollback);
            }
        }
        let dir = config::themes_dir();
        let palette = theme::resolve(&self.config.theme, dir.as_deref(), &self.config.custom);
        Theme::set(Theme::from_palette(&palette));
        style(ctx);
        if self.applied_font.as_deref() != Some(self.config.font.as_str()) {
            crate::fonts::install(ctx, &self.config.font);
            self.applied_font = Some(self.config.font.clone());
        }
    }

    fn save_config(&mut self, ctx: &egui::Context) {
        self.persist_config();
        self.apply_config(ctx);
    }

    /// Writes config.toml, unless the user's own has an error: then the
    /// change holds until the app closes, and the file is left as it is.
    fn persist_config(&mut self) {
        if let Some(e) = &self.config_broken {
            self.toast(format!("{e} · No se guarda nada hasta que lo arregles"));
            return;
        }
        if let Err(e) = self.config.save() {
            self.toast(format!("No se pudo guardar config.toml: {e}"));
        }
        // Our own write is not a change to reload.
        self.config_mtime = mtime(config::config_file());
    }

    /// Reloads config.toml when edited by hand, and the theme when Omarchy
    /// switches to another one.
    fn watch(&mut self, ctx: &egui::Context) {
        if !self.files_changed.swap(false, std::sync::atomic::Ordering::Relaxed) {
            return;
        }
        let m = mtime(config::config_file());
        if m != self.config_mtime {
            self.config_mtime = m;
            let (config, error) = Config::load();
            match error {
                Some(e) => {
                    self.toast(e.clone());
                    self.config_broken = Some(e);
                }
                None => {
                    self.config_broken = None;
                    self.config = config;
                    self.apply_config(ctx);
                }
            }
        }
        let m = mtime(theme::omarchy_current());
        if m != self.omarchy_mtime {
            self.omarchy_mtime = m;
            if self.config.theme == theme::OMARCHY {
                self.apply_config(ctx);
            }
        }
    }

    /// Whether one of the action's shortcuts was pressed this frame (the
    /// digit, 1-9, for those that take one). Takes it out of the input.
    fn pressed(&self, ctx: &egui::Context, action: Action) -> Option<usize> {
        self.config.bindings(action).iter().find_map(|b| b.take(ctx))
    }

    /// The app's own keys, taken out of the input before a terminal sees it.
    fn shortcuts(&mut self, ctx: &egui::Context) {
        if self.dialog.is_some() {
            return;
        }
        // Panes, niri style: columns on a strip.
        if self.pressed(ctx, Action::NewPane).is_some() {
            self.open_terminal_here(ctx);
        }
        if self.pressed(ctx, Action::ClosePane).is_some() {
            if let Some(sel) = self.selected.clone() {
                if let Some(id) = self.spaces.get(&sel).and_then(|s| s.focused()) {
                    self.close_terminal(&sel, id);
                }
            }
        }
        let strip_ops: [(Action, fn(&mut Strip)); 9] = [
            (Action::FocusLeft, |s| s.focus_step(-1)),
            (Action::FocusRight, |s| s.focus_step(1)),
            (Action::FocusFirst, |s| s.focus_edge(false)),
            (Action::FocusLast, |s| s.focus_edge(true)),
            (Action::MoveLeft, |s| s.move_focused(-1)),
            (Action::MoveRight, |s| s.move_focused(1)),
            (Action::CycleWidth, Strip::cycle_width),
            (Action::Maximize, Strip::toggle_maximize),
            (Action::Narrower, |s| s.grow(-0.1)),
        ];
        for (action, op) in strip_ops {
            if self.pressed(ctx, action).is_some() {
                self.with_strip(op);
            }
        }
        if self.pressed(ctx, Action::Wider).is_some() {
            self.with_strip(|s| s.grow(0.1));
        }
        if let Some(n) = self.pressed(ctx, Action::FocusPaneN) {
            self.with_strip(|s| {
                if let Some(c) = s.columns.get(n - 1) {
                    s.focused = Some(c.id);
                }
            });
        }
        if self.pressed(ctx, Action::Picker).is_some() {
            let active = self.active_terminal().map(|t| t.id);
            let selected = self
                .picks()
                .iter()
                .position(|p| Some(&p.worktree) == self.selected.as_ref() && p.pane.is_some() && p.pane == active)
                .unwrap_or(0);
            self.dialog = Some(Dialog::Picker { query: String::new(), selected });
            return;
        }
        if self.pressed(ctx, Action::Settings).is_some() {
            self.open_settings();
            return;
        }
        if self.pressed(ctx, Action::OpenBrowser).is_some() {
            self.open_browser_here();
        }
        if self.pressed(ctx, Action::ToggleSidebar).is_some() {
            self.toggle_sidebar();
        }
        if self.pressed(ctx, Action::RenamePane).is_some() {
            if let Some(t) = self.active_terminal() {
                self.renaming = Some((t.id, t.custom_title.clone().unwrap_or_default()));
            } else if let Some(b) = self.active_browser() {
                self.renaming = Some((b.id, b.current_url()));
            }
        }

        // Worktrees, like niri's workspaces.
        if let Some(n) = self.pressed(ctx, Action::WorktreeN) {
            if let Some(p) = self.flat_worktrees().get(n - 1).cloned() {
                self.selected = Some(p);
                self.focus_terminal = true;
            }
        }
        if self.pressed(ctx, Action::NextWorktree).is_some() {
            self.step_worktree(1);
        }
        if self.pressed(ctx, Action::PrevWorktree).is_some() {
            self.step_worktree(-1);
        }
        if self.pressed(ctx, Action::NewWorktree).is_some() {
            if let Some(repo) = self.selected.as_ref().and_then(|s| self.repo_of(s)) {
                self.dialog = Some(new_worktree_dialog(repo));
            }
        }

        // Clipboard and font size.
        if self.pressed(ctx, Action::Copy).is_some() {
            if let Some(t) = self.active_terminal() {
                t.copy_selection(ctx);
            }
        }
        if self.pressed(ctx, Action::Paste).is_some() {
            ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaste);
        }
        let size = self.config.font_size;
        if self.pressed(ctx, Action::FontBigger).is_some() {
            self.config.font_size = (size + 1.0).min(32.0);
        }
        if self.pressed(ctx, Action::FontSmaller).is_some() {
            self.config.font_size = (size - 1.0).max(8.0);
        }
        if self.pressed(ctx, Action::FontReset).is_some() {
            self.config.font_size = 14.0;
        }
        if self.config.font_size != size {
            self.save_config(ctx);
        }
    }

    /// The first shortcut of an action, as the UI shows it.
    fn shortcut_hint(&self, action: Action) -> String {
        self.config.bindings(action).first().map(Binding::pretty).unwrap_or_default()
    }

    fn open_settings(&mut self) {
        self.catalogue = theme::catalogue(config::themes_dir().as_deref(), &self.config.custom);
        self.dialog = Some(Dialog::Settings { tab: settings::Tab::Look, recording: None });
    }

    fn active_browser(&self) -> Option<&Browser> {
        let space = self.spaces.get(self.selected.as_ref()?)?;
        space.browser(space.focused()?)
    }

    fn active_terminal(&self) -> Option<&Terminal> {
        let space = self.spaces.get(self.selected.as_ref()?)?;
        space.get(space.focused()?)
    }

    fn worktree_has_unseen(&self, path: &Path) -> bool {
        self.spaces.get(path).is_some_and(|t| t.terms.iter().any(|t| t.unseen()))
    }

    // ---------------------------------------------------------------- UI

    /// Opens the worktree's page, giving it its port first if it needs one.
    fn open_page(&mut self, worktree: &Path) {
        if let Some(url) = self.page_url(worktree, true) {
            if let Err(e) = crate::worktree_setup::open_url(&url) {
                self.toast(format!("No se pudo abrir {url}: {e}"));
            }
        }
    }

    /// The worktree's page, giving it its port first if it needs one.
    /// `complain` says why there is none.
    fn page_url(&mut self, worktree: &Path, complain: bool) -> Option<String> {
        let repo = self.repo_of(worktree)?;
        let setup = RepoSetup::load(&repo);
        let name = setup.portless.trim();
        if !name.is_empty() {
            let url = crate::portless::url(name, worktree);
            if url.is_none() && complain {
                let why = if crate::portless::installed() { "portless no dio su URL" } else { "no encuentro portless (npm i -g portless)" };
                self.toast(format!("Sin página: {why}"));
            }
            return url;
        }
        if setup.url.trim().is_empty() {
            if complain {
                self.toast("Este repo no tiene URL: ponla en «Configurar worktrees…»".into());
            }
            return None;
        }
        let port = if setup.port { crate::worktree_setup::port_for(&repo, worktree) } else { None };
        let url = crate::worktree_setup::url_for(&setup.url, port);
        if url.is_none() && complain {
            self.toast("La URL usa $REFINER_PORT, pero el repo no da puertos a sus worktrees".into());
        }
        url
    }

    /// A browser pane in the selected worktree, on its page; with no page,
    /// on a blank one with the address being typed.
    fn open_browser_here(&mut self) {
        let Some(sel) = self.selected.clone() else { return };
        let url = self.page_url(&sel, false);
        let id = crate::term::next_id();
        let b = Browser::new(id, url.clone().unwrap_or_else(|| "about:blank".into()));
        self.spaces.entry(sel).or_default().add_browser(b);
        if url.is_none() {
            self.renaming = Some((id, String::new()));
        }
        self.focus_terminal = true;
    }

    fn toggle_sidebar(&mut self) {
        self.config.sidebar_compact = !self.config.sidebar_compact;
        self.persist_config();
    }

    /// The rail as a strip of icons: one per worktree, grouped by repo.
    fn rail_compact(&mut self, ui: &mut egui::Ui) {
        let theme = Theme::get();
        let mut select: Option<PathBuf> = None;
        let mut expand = false;
        let mut settings = false;

        egui::Panel::bottom("rail-compact-footer")
            .show_separator_line(false)
            .frame(Frame::new().inner_margin(Margin::symmetric(0, 8)))
            .show(ui, |ui| {
                let r = ui.max_rect();
                ui.painter().hline(r.x_range(), r.top() - 8.0, Stroke::new(1.0, theme.border));
                ui.vertical_centered(|ui| {
                    settings = gear_button(ui, &format!("Ajustes ({})", self.shortcut_hint(Action::Settings))).clicked();
                });
            });

        ui.add_space(8.0);
        ui.vertical_centered(|ui| {
            expand = icon_button(ui, "»", &format!("Expandir la barra ({})", self.shortcut_hint(Action::ToggleSidebar))).clicked();
        });
        ui.add_space(6.0);
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            for (i, repo) in self.repos.iter().enumerate() {
                if i > 0 {
                    let y = ui.cursor().min.y + 5.0;
                    ui.painter().hline(egui::Rangef::new(ui.max_rect().left() + 14.0, ui.max_rect().right() - 14.0), y, Stroke::new(1.0, theme.border));
                    ui.add_space(11.0);
                }
                for wt in &repo.worktrees {
                    let selected = self.selected.as_ref() == Some(&wt.path);
                    let unseen = self.worktree_has_unseen(&wt.path);
                    let n = self.spaces.get(&wt.path).map(|s| s.len()).unwrap_or(0);
                    ui.vertical_centered(|ui| {
                        let up = repo.pages.get(&wt.path).is_some_and(|(_, up)| *up);
                        let r = worktree_icon(ui, wt, selected, unseen, n > 0, up);
                        let mut tip = format!("{}  ·  {}", repo.name(), wt.label());
                        if n > 0 {
                            tip.push_str(&format!("\n{n} paneles"));
                        }
                        if wt.gone {
                            tip.push_str("\nYa no existe: se eliminó fuera de la app");
                        }
                        if r.on_hover_text(tip).clicked() {
                            select = Some(wt.path.clone());
                        }
                    });
                    ui.add_space(4.0);
                }
            }
        });
        if let Some(p) = select {
            self.selected = Some(p);
            self.focus_terminal = true;
        }
        if expand {
            self.toggle_sidebar();
        }
        if settings {
            self.open_settings();
        }
    }

    fn rail(&mut self, ui: &mut egui::Ui) {
        let theme = Theme::get();
        let ctx = ui.ctx().clone();
        let mut select: Option<PathBuf> = None;
        let mut new_wt: Option<PathBuf> = None;
        let mut remove: Option<(PathBuf, PathBuf, String)> = None;
        let mut new_term: Option<(PathBuf, PathBuf)> = None;
        let mut close_repo: Option<PathBuf> = None;
        let mut forget: Option<PathBuf> = None;
        let mut toggle: Option<PathBuf> = None;
        let mut configure: Option<PathBuf> = None;
        let mut open_page: Option<(PathBuf, bool)> = None;
        let hint_new_wt = self.shortcut_hint(Action::NewWorktree);

        // The footer first, so the list below takes what is left above it.
        let mut settings = false;
        egui::Panel::bottom("rail-footer")
            .show_separator_line(false)
            .frame(Frame::new().inner_margin(Margin::symmetric(6, 8)))
            .show(ui, |ui| {
                // Only a line over it, not a box.
                let r = ui.max_rect();
                ui.painter().hline(r.x_range(), r.top() - 8.0, Stroke::new(1.0, theme.border));
                settings = footer_button(ui, "Ajustes", &self.shortcut_hint(Action::Settings)).clicked();
            });
        if settings {
            self.open_settings();
        }

        // The rail's own heading, with the button to add a repository.
        let mut add_repo = false;
        let mut compact = false;
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.add_space(14.0);
            ui.label(RichText::new("REPOSITORIOS").size(10.5).color(theme.muted));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(8.0);
                if icon_button(ui, "«", &format!("Compactar la barra ({})", self.shortcut_hint(Action::ToggleSidebar))).clicked() {
                    compact = true;
                }
                add_repo = icon_button(ui, "+", "Añadir repositorio").clicked();
            });
        });
        ui.add_space(4.0);
        if compact {
            self.toggle_sidebar();
        }
        if add_repo {
            self.dialog = Some(Dialog::AddRepo { input: String::new(), error: None });
        }
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            for repo in &self.repos {
                // Repo header.
                ui.horizontal(|ui| {
                    ui.add_space(6.0);
                    let header = repo_header(ui, &repo.name(), repo.collapsed);
                    if header.clicked() {
                        toggle = Some(repo.path.clone());
                    }
                    header.on_hover_text(shown(&repo.path)).context_menu(|ui| {
                        if ui.button("Nuevo worktree…").clicked() {
                            new_wt = Some(repo.path.clone());
                        }
                        if ui.button("Configurar worktrees…").clicked() {
                            configure = Some(repo.path.clone());
                        }
                        if ui.button("Quitar de la lista").clicked() {
                            close_repo = Some(repo.path.clone());
                        }
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.add_space(8.0);
                        if icon_button(ui, "+", &format!("Nuevo worktree ({})", hint_new_wt)).clicked() {
                            new_wt = Some(repo.path.clone());
                        }
                        if gear_button(ui, "Cómo se crean sus worktrees").clicked() {
                            configure = Some(repo.path.clone());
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
                    let n_terms = self.spaces.get(&wt.path).map(|t| t.len()).unwrap_or(0);
                    let unseen = self.worktree_has_unseen(&wt.path);
                    let page = repo.pages.get(&wt.path);
                    let up = page.is_some_and(|(_, up)| *up);
                    let resp = worktree_row(ui, wt, selected, n_terms, unseen, up);
                    if resp.clicked() {
                        select = Some(wt.path.clone());
                    }
                    if resp.double_clicked() && n_terms == 0 && !wt.gone {
                        new_term = Some((wt.path.clone(), repo.path.clone()));
                    }
                    let hover = if wt.gone {
                        format!("{}\nEl worktree se eliminó fuera de la app; sus paneles siguen abiertos.", shown(&wt.path))
                    } else {
                        shown(&wt.path)
                    };
                    if wt.gone {
                        resp.on_hover_text(hover).context_menu(|ui| {
                            if ui.button("Cerrar sus paneles").clicked() {
                                forget = Some(wt.path.clone());
                            }
                        });
                        continue;
                    }
                    resp.on_hover_text(hover).context_menu(|ui| {
                        if ui.button("Nueva terminal").clicked() {
                            new_term = Some((wt.path.clone(), repo.path.clone()));
                        }
                        if let Some((url, up)) = page {
                            let off = if *up { "" } else { "  (no responde)" };
                            if ui.button(format!("Abrir la página en un panel{off}")).on_hover_text(url.as_str()).clicked() {
                                open_page = Some((wt.path.clone(), true));
                            }
                            if ui.button(format!("Abrir la página fuera{off}")).on_hover_text(url.as_str()).clicked() {
                                open_page = Some((wt.path.clone(), false));
                            }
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
            if self.repos.is_empty() {
                ui.horizontal(|ui| {
                    ui.add_space(14.0);
                    ui.label(RichText::new("Añade uno con +").size(12.0).color(theme.muted));
                });
            }
        });

        if let Some((wt, inside)) = open_page {
            if inside {
                self.selected = Some(wt);
                self.open_browser_here();
            } else {
                self.open_page(&wt);
            }
        }
        if let Some(repo) = configure {
            self.dialog = Some(Dialog::RepoSetup(Box::new(repo_dialog::State::open(repo))));
        }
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
            self.dialog = Some(new_worktree_dialog(repo));
        }
        if let Some((repo, path, label)) = remove {
            self.dialog = Some(Dialog::RemoveWorktree { repo, path, label, force: false, error: None, busy: false });
        }
        if let Some(p) = forget {
            self.close_space(&p);
            for r in &mut self.repos {
                r.worktrees.retain(|w| w.path != p);
            }
            if self.selected.as_ref() == Some(&p) {
                self.selected = self.flat_worktrees().into_iter().next();
            }
        }
        if let Some(p) = close_repo {
            let panes = self.repo_panes(&p);
            if panes > 0 {
                self.dialog = Some(Dialog::ForgetRepo { repo: p, panes });
            } else {
                self.forget_repo(&p);
            }
        }
    }

    /// How many panes are open in the repo's worktrees.
    fn repo_panes(&self, repo: &Path) -> usize {
        self.repos
            .iter()
            .find(|r| r.path == repo)
            .map(|r| r.worktrees.iter().filter_map(|w| self.spaces.get(&w.path)).map(|s| s.len()).sum())
            .unwrap_or(0)
    }

    /// Takes the repo off the list; its panes close with it.
    fn forget_repo(&mut self, p: &Path) {
        if let Some(r) = self.repos.iter().find(|r| r.path == p) {
            let paths: Vec<PathBuf> = r.worktrees.iter().map(|w| w.path.clone()).collect();
            for p in paths {
                self.close_space(&p);
            }
        }
        self.repos.retain(|r| r.path != p);
        if self.selected.as_ref().is_some_and(|s| self.repo_of(s).is_none()) {
            self.selected = self.flat_worktrees().into_iter().next();
        }
        self.save_repos();
    }

    fn workspace(&mut self, ui: &mut egui::Ui) {
        let theme = Theme::get();
        let Some(sel) = self.selected.clone() else {
            empty(ui, "Añade un repositorio para empezar", None);
            return;
        };
        let font = self.term_font(ui.ctx());

        let gap = self.config.gap;
        let take_focus = std::mem::take(&mut self.focus_terminal) && self.dialog.is_none();
        let has_terms = self.spaces.get(&sel).is_some_and(|t| t.len() > 0);
        if !has_terms {
            // Nothing is on screen: every terminal is somewhere else.
            for space in self.spaces.values_mut() {
                for t in &space.terms {
                    t.set_visible(false);
                }
            }
            let hint = format!("Nuevo panel  ·  {}", self.shortcut_hint(Action::NewPane));
            if empty(ui, "Ningún panel en este worktree", Some(&hint)) {
                self.open_terminal_here(ui.ctx());
            }
            return;
        }

        let area = ui.available_rect_before_wrap();
        ui.painter().rect_filled(area, 0.0, theme.bg);
        let view = area.shrink(gap);
        let space = self.spaces.get_mut(&sel).unwrap();

        // The view scrolls to keep the focused column in full sight, animated;
        // widths never animate, or every program would redraw at each step.
        space.strip.follow_focus(view.width(), gap);
        let scroll = ui.ctx().animate_value_with_time(egui::Id::unique(("scroll", &sel)), space.strip.scroll, 0.18);
        let tiles = space.strip.layout(view, gap, scroll);

        // What is (even partly) on screen is painted and told so; the rest only
        // flags new output.
        let on_screen: Vec<u64> = tiles.iter().filter(|(_, r)| r.intersects(area)).map(|(id, _)| *id).collect();
        for (path, sp) in &mut self.spaces {
            for t in &sp.terms {
                t.set_visible(path == &sel && on_screen.contains(&t.id));
            }
        }

        ui.shrink_clip_rect(area);
        let mut now_focused = None;
        let mut close: Option<u64> = None;
        let renaming = &mut self.renaming;
        let mut rename_done = false;
        let space = self.spaces.get_mut(&sel).unwrap();
        for (id, rect) in tiles.iter() {
            if !on_screen.contains(id) {
                continue;
            }
            let is_focused = space.focused() == Some(*id);
            let header = Rect::from_min_size(rect.min, Vec2::new(rect.width(), HEADER));
            let body = Rect::from_min_max(egui::pos2(rect.left(), header.bottom()), rect.max);
            let editing = renaming.as_ref().is_some_and(|(r, _)| r == id);
            let edit_text = renaming.as_mut().filter(|(r, _)| r == id).map(|(_, text)| text);
            if let Some(b) = space.browsers.iter_mut().find(|b| b.id == *id) {
                if b.show(ui, body.shrink(2.0), take_focus && is_focused && !editing) {
                    now_focused = Some(*id);
                }
                match pane_header(ui, header, &PaneInfo::of_browser(b), is_focused, edit_text) {
                    HeaderAction::None => {}
                    HeaderAction::Focus => now_focused = Some(*id),
                    HeaderAction::Close => close = Some(*id),
                    HeaderAction::Rename => *renaming = Some((*id, b.current_url())),
                    HeaderAction::Reload => b.reload(),
                    HeaderAction::Back => b.back(),
                    HeaderAction::Renamed(url) => {
                        if let Some(url) = url {
                            b.load(with_scheme(&url));
                        }
                        rename_done = true;
                    }
                }
            } else {
                let Some(t) = space.terms.iter_mut().find(|t| t.id == *id) else { continue };
                if t.show(ui, body.shrink(2.0), &font, take_focus && is_focused && !editing) {
                    now_focused = Some(*id);
                }
                match pane_header(ui, header, &PaneInfo::of_terminal(t), is_focused, edit_text) {
                    HeaderAction::None | HeaderAction::Reload | HeaderAction::Back => {}
                    HeaderAction::Focus => now_focused = Some(*id),
                    HeaderAction::Close => close = Some(*id),
                    HeaderAction::Rename => *renaming = Some((*id, t.custom_title.clone().unwrap_or_default())),
                    HeaderAction::Renamed(title) => {
                        t.set_custom_title(title);
                        rename_done = true;
                    }
                }
            }
            // The focused column's border, as niri's focus ring.
            let color = if is_focused { theme.accent } else { theme.border };
            ui.painter().rect_stroke(*rect, CornerRadius::same(4), Stroke::new(2.0, color), egui::StrokeKind::Inside);
        }
        if rename_done {
            *renaming = None;
            self.focus_terminal = true;
        }
        if let Some(id) = now_focused {
            space.strip.focused = Some(id);
        }
        if let Some(id) = close {
            self.close_terminal(&sel, id);
            return;
        }
        let space = self.spaces.get_mut(&sel).unwrap();

        // Drag a column's right edge to make it wider or narrower.
        let mut resize: Option<(u64, f32)> = None;
        for (id, rect) in tiles.iter().filter(|(id, _)| on_screen.contains(id)) {
            let edge = Rect::from_min_max(egui::pos2(rect.right() - 2.0, rect.top()), egui::pos2(rect.right() + gap + 2.0, rect.bottom()));
            let resp = ui.interact(edge, egui::Id::unique(("edge", *id)), Sense::drag());
            if resp.hovered() || resp.dragged() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                ui.painter().rect_filled(
                    Rect::from_center_size(egui::pos2(rect.right() + gap / 2.0, rect.center().y), Vec2::new(2.0, 48.0)),
                    CornerRadius::same(1),
                    theme.muted,
                );
            }
            if resp.dragged() {
                if let Some(pos) = resp.interact_pointer_pos() {
                    let px = pos.x - rect.left();
                    resize = Some((*id, (px + gap) / (view.width() + gap)));
                }
            }
        }
        if let Some((id, w)) = resize {
            space.strip.set_width(id, w);
            space.strip.focused = Some(id);
        }

        // How many columns are out of sight on each side.
        let left = tiles.iter().filter(|(_, r)| r.right() <= area.left() + 1.0).count();
        let right = tiles.iter().filter(|(_, r)| r.left() >= area.right() - 1.0).count();
        for (n, at_left) in [(left, true), (right, false)] {
            if n == 0 {
                continue;
            }
            let text = if at_left { format!("‹ {n}") } else { format!("{n} ›") };
            let pos = if at_left { egui::pos2(area.left() + 8.0, area.bottom() - 10.0) } else { egui::pos2(area.right() - 8.0, area.bottom() - 10.0) };
            let align = if at_left { egui::Align2::LEFT_BOTTOM } else { egui::Align2::RIGHT_BOTTOM };
            let g = ui.painter().layout_no_wrap(text, FontId::proportional(12.0), theme.bg);
            let r = align.anchor_size(pos, g.size()).expand2(Vec2::new(7.0, 3.0));
            ui.painter().rect_filled(r, CornerRadius::same(8), theme.accent);
            ui.painter().galley(r.min + Vec2::new(7.0, 3.0), g, theme.bg);
        }
    }

    fn settings(&mut self, ctx: &egui::Context) {
        let Some(Dialog::Settings { mut tab, mut recording }) = self.dialog.take() else { return };
        let theme = Theme::get();
        let mut cfg = self.config.clone();
        let mut open = true;

        // Recording a shortcut: the next key with its modifiers; Esc cancels.
        if let Some((action, slot)) = recording {
            let got = ctx.input_mut(|i| {
                let mut got = None;
                i.events.retain(|e| match e {
                    egui::Event::Key { key, pressed: true, modifiers, .. } => {
                        if got.is_none() {
                            got = Some((*key, *modifiers));
                        }
                        false
                    }
                    egui::Event::Key { .. } | egui::Event::Text(_) => false,
                    _ => true,
                });
                got
            });
            if let Some((key, m)) = got {
                if key == Key::Escape && !m.any() {
                    recording = None;
                } else {
                    let digit = [Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5, Key::Num6, Key::Num7, Key::Num8, Key::Num9].contains(&key);
                    let b = Binding {
                        ctrl: m.ctrl,
                        shift: m.shift,
                        alt: m.alt,
                        cmd: m.mac_cmd,
                        key: if digit && action.takes_digit() { None } else { Some(key) },
                    };
                    let list = cfg.keys.entry(action.id().to_owned()).or_default();
                    match slot {
                        Some(i) if i < list.len() => list[i] = b.format(),
                        _ => list.push(b.format()),
                    }
                    recording = None;
                }
            }
        }

        // The scroll bar gets a gutter of its own on the right, so the
        // content sits as far from both edges.
        const BAR: i8 = 14;
        let frame = Frame::new()
            .fill(theme.panel)
            .stroke(Stroke::new(1.0, theme.border))
            .corner_radius(CornerRadius::same(14))
            .inner_margin(Margin { left: 28, right: 28 - BAR, top: 22, bottom: 18 });
        let modal = egui::Modal::new(egui::Id::unique("settings")).frame(frame).show(ctx, |ui| {
            let width = (ui.ctx().content_rect().width() - 120.0).clamp(560.0, 820.0);
            ui.set_width(width);
            let inset = Frame::new().inner_margin(Margin { right: BAR, ..Default::default() });
            inset.show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Ajustes").size(20.0).strong().color(theme.fg));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let close = ui.add(egui::Button::new(RichText::new("✕").size(14.0)).frame(false));
                        if close.on_hover_text("Cerrar (Esc)").clicked() {
                            open = false;
                        }
                        ui.add_space(8.0);
                        if let Some(f) = config::config_file() {
                            let link = ui.add(egui::Button::new(RichText::new("Abrir config.toml").size(12.0).color(theme.muted)).frame(false));
                            if link.on_hover_text(format!("{}\n(clic: copiar la ruta)", f.display())).clicked() {
                                ui.ctx().copy_text(f.display().to_string());
                                self.toast = Some(("Ruta de config.toml copiada".into(), Instant::now()));
                            }
                        }
                    });
                });
                ui.add_space(10.0);
                if settings::tabs(ui, &mut tab) {
                    recording = None;
                }
            });
            let h = (ui.ctx().content_rect().height() - 200.0).clamp(240.0, 680.0);
            egui::ScrollArea::vertical().max_height(h).min_scrolled_height(h).auto_shrink([false, true]).show(ui, |ui| {
                inset.show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    match tab {
                        settings::Tab::Look => settings::look(ui, &mut cfg, &self.catalogue, &mut self.settings_state),
                        settings::Tab::Keys => settings::keys(ui, &mut cfg, &mut recording),
                        settings::Tab::Panes => settings::panes(ui, &mut cfg),
                    }
                });
            });
        });
        if modal.should_close() && recording.is_none() {
            open = false;
        }
        if cfg != self.config {
            let rebuild = cfg.custom != self.config.custom;
            self.config = cfg;
            self.save_config(ctx);
            if rebuild {
                self.catalogue = theme::catalogue(config::themes_dir().as_deref(), &self.config.custom);
            }
        }
        if open {
            self.dialog = Some(Dialog::Settings { tab, recording });
        } else {
            self.focus_terminal = true;
        }
    }

    fn repo_setup(&mut self, ctx: &egui::Context) {
        let Some(Dialog::RepoSetup(mut st)) = self.dialog.take() else { return };
        let theme = Theme::get();
        let frame = Frame::new()
            .fill(theme.panel)
            .stroke(Stroke::new(1.0, theme.border))
            .corner_radius(CornerRadius::same(14))
            .inner_margin(Margin { left: 28, right: 14, top: 22, bottom: 18 });
        let mut outcome = repo_dialog::Outcome::None;
        let modal = egui::Modal::new(egui::Id::unique("repo-setup")).frame(frame).show(ctx, |ui| {
            ui.set_width((ui.ctx().content_rect().width() - 120.0).clamp(560.0, 820.0));
            outcome = repo_dialog::show(ui, &mut st);
        });
        let mut open = true;
        match outcome {
            repo_dialog::Outcome::Save => match st.setup.save(&st.repo) {
                Ok(()) => {
                    st.mark_saved();
                    open = false;
                }
                Err(e) => st.error = Some(e),
            },
            repo_dialog::Outcome::Close => open = false,
            repo_dialog::Outcome::None => {}
        }
        // Esc or a click outside closes it only with nothing to lose.
        if modal.should_close() && !st.dirty() {
            open = false;
        }
        if open {
            self.dialog = Some(Dialog::RepoSetup(st));
        } else {
            self.focus_terminal = true;
        }
    }

    fn dialogs(&mut self, ctx: &egui::Context) {
        if matches!(self.dialog, Some(Dialog::RepoSetup(_))) {
            self.repo_setup(ctx);
            return;
        }
        if matches!(self.dialog, Some(Dialog::Settings { .. })) {
            self.settings(ctx);
            return;
        }
        let mut picks = matches!(self.dialog, Some(Dialog::Picker { .. })).then(|| self.picks());
        let Some(dialog) = &mut self.dialog else { return };
        let theme = Theme::get();
        let mut close = false;
        let mut action: Option<Box<dyn FnOnce(&mut App, &egui::Context)>> = None;

        let enter = ctx.input(|i| i.key_pressed(Key::Enter));
        // Taken before the text field sees them, which would move its cursor.
        let up = ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::ArrowUp));
        let down = ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::ArrowDown));
        let frame = Frame::new()
            .fill(theme.panel)
            .stroke(Stroke::new(1.0, theme.border))
            .corner_radius(CornerRadius::same(12))
            .inner_margin(Margin::same(20));
        let modal = egui::Modal::new(egui::Id::unique("dialog")).frame(frame).show(ctx, |ui| {
            ui.set_width(420.0);
            match dialog {
                Dialog::Picker { query, selected } => {
                    ui.set_width(560.0);
                    let r = ui.add(
                        egui::TextEdit::singleline(query)
                            .hint_text("Buscar panel o worktree…")
                            .desired_width(f32::INFINITY)
                            .font(FontId::proportional(15.0)),
                    );
                    r.request_focus();
                    let words: Vec<String> = query.to_lowercase().split_whitespace().map(str::to_owned).collect();
                    let picks: Vec<Pick> = picks
                        .take()
                        .unwrap_or_default()
                        .into_iter()
                        .filter(|p| {
                            let hay = format!("{} {}", p.label, p.detail).to_lowercase();
                            words.iter().all(|w| hay.contains(w))
                        })
                        .collect();
                    if *selected >= picks.len() {
                        *selected = picks.len().saturating_sub(1);
                    }
                    if down {
                        *selected = (*selected + 1).min(picks.len().saturating_sub(1));
                    }
                    if up {
                        *selected = selected.saturating_sub(1);
                    }
                    ui.add_space(8.0);
                    egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                        for (i, p) in picks.iter().enumerate() {
                            let active = i == *selected;
                            let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 38.0), Sense::click());
                            if active || resp.hovered() {
                                ui.painter().rect_filled(rect, CornerRadius::same(6), if active { theme.panel_active } else { theme.panel_hover });
                            }
                            if active {
                                resp.scroll_to_me(None);
                            }
                            ui.painter().text(rect.left_top() + Vec2::new(10.0, 4.0), egui::Align2::LEFT_TOP, &p.label, FontId::proportional(13.5), theme.fg);
                            ui.painter().text(rect.left_top() + Vec2::new(10.0, 21.0), egui::Align2::LEFT_TOP, &p.detail, FontId::proportional(11.0), theme.muted);
                            if resp.clicked() || (active && enter) {
                                let (wt, pane) = (p.worktree.clone(), p.pane);
                                action = Some(Box::new(move |app, _| {
                                    app.selected = Some(wt.clone());
                                    if let (Some(id), Some(space)) = (pane, app.spaces.get_mut(&wt)) {
                                        space.strip.focused = Some(id);
                                    }
                                    app.dialog = None;
                                    app.focus_terminal = true;
                                }));
                            }
                        }
                        if picks.is_empty() {
                            ui.label(RichText::new("Nada coincide").color(theme.muted));
                        }
                    });
                }
                Dialog::Settings { .. } | Dialog::RepoSetup(_) => {}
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
                Dialog::NewWorktree { repo, branch, error, busy, setup } => {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Nuevo worktree").size(17.0).strong());
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.link(RichText::new("Configurar…").size(12.0)).on_hover_text("Cómo se crean los worktrees de este repo").clicked() {
                                let repo = repo.clone();
                                action = Some(Box::new(move |app, _| {
                                    app.dialog = Some(Dialog::RepoSetup(Box::new(repo_dialog::State::open(repo))));
                                }));
                            }
                        });
                    });
                    ui.label(RichText::new("Una rama nueva o una que ya exista").color(theme.muted));
                    ui.add_space(6.0);
                    let r = ui.add_enabled(
                        !*busy,
                        egui::TextEdit::singleline(branch).hint_text("feat/mi-tarea").desired_width(f32::INFINITY),
                    );
                    if !*busy {
                        r.request_focus();
                    }
                    let b = branch.trim();
                    ui.add_space(6.0);
                    // What will happen, as the repo is set up.
                    let dest = setup.path_for(repo, if b.is_empty() { "<rama>" } else { b });
                    let base = if setup.base.is_empty() { "la principal del remoto".to_owned() } else { setup.base.clone() };
                    let mut lines = vec![("En", shown(&dest)), ("Desde", base)];
                    if !setup.include.is_empty() {
                        lines.push(("Copia", setup.include.join(", ")));
                    }
                    if !setup.setup.trim().is_empty() {
                        lines.push(("Prepara", setup.setup.lines().next().unwrap_or_default().to_owned()));
                    }
                    let panes: Vec<String> = setup.panes.iter().map(|p| if p.title.trim().is_empty() { p.command.clone() } else { p.title.clone() }).filter(|s| !s.is_empty()).collect();
                    if !panes.is_empty() {
                        lines.push(("Abre", panes.join(", ")));
                    }
                    egui::Grid::new("new-wt-summary").num_columns(2).spacing([12.0, 3.0]).show(ui, |ui| {
                        for (k, v) in lines {
                            ui.label(RichText::new(k).size(11.5).color(theme.muted));
                            ui.label(RichText::new(v).size(11.5).monospace().color(theme.fg.gamma_multiply(0.85)));
                            ui.end_row();
                        }
                    });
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
                            let (repo, branch, tx, ctx, setup) = (repo.clone(), b.to_owned(), self.jobs_tx.clone(), ctx.clone(), (**setup).clone());
                            std::thread::spawn(move || {
                                let path = setup.path_for(&repo, &branch);
                                let r = git::add_worktree(&repo, &branch, &path, &setup.base).map(|()| {
                                    crate::worktree_setup::copy_included(&repo, &path, &setup.include);
                                    path
                                });
                                let _ = tx.send(Job::Created(repo, branch, r));
                                ctx.request_repaint();
                            });
                        }
                    });
                }
                Dialog::ForgetRepo { repo, panes } => {
                    let name = repo.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    ui.label(RichText::new("Quitar de la lista").size(17.0).strong());
                    ui.add_space(6.0);
                    ui.label(format!(
                        "«{name}» tiene {panes} {} abiertos, que se cerrarán con lo que corra en ellos. La carpeta no se toca.",
                        if *panes == 1 { "panel" } else { "paneles" }
                    ));
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if ui.button("Cancelar").clicked() {
                            close = true;
                        }
                        if ui.button(RichText::new("Quitar y cerrarlos").color(theme.danger)).clicked() {
                            let repo = repo.clone();
                            close = true;
                            action = Some(Box::new(move |app, _| app.forget_repo(&repo)));
                        }
                    });
                }
                Dialog::RemoveWorktree { repo, path, label, force, error, busy } => {
                    ui.label(RichText::new("Eliminar worktree").size(17.0).strong());
                    ui.add_space(6.0);
                    ui.label(format!("Se borrará la carpeta {} y se cerrarán sus terminales. La rama «{label}» se conserva.", shown(path)));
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
                            action = Some(Box::new(move |_, _| {
                                std::thread::spawn(move || {
                                    // Git refuses a worktree with changes unless forced:
                                    // ask first, so that its panes (a claude midway,
                                    // a server) are not closed for nothing.
                                    if !force && git::count_changes(&path).is_some_and(|n| n > 0) {
                                        let e = "Tiene cambios sin guardar: marca «Forzar» para eliminarlo igualmente".to_owned();
                                        let _ = tx.send(Job::Removed(repo, path, Err(e)));
                                        ctx2.request_repaint();
                                        return;
                                    }
                                    let _ = tx.send(Job::Closing(path.clone()));
                                    ctx2.request_repaint();
                                    // A moment for the shells to end.
                                    std::thread::sleep(Duration::from_millis(400));
                                    // The repo's archive script, before the folder goes.
                                    let setup = RepoSetup::load(&repo);
                                    if !setup.archive.trim().is_empty() {
                                        let env: Vec<(String, String)> = pane_env(&repo, &path, &setup).into_iter().collect();
                                        let _ = crate::worktree_setup::run_script(&setup.archive, &path, &env);
                                    }
                                    let r = git::remove_worktree(&repo, &path, force);
                                    if r.is_ok() {
                                        crate::worktree_setup::release_port(&repo, &path);
                                    }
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
    /// After the pass, the pages learn where they went.
    fn output_hook(&mut self, ctx: &egui::Context, output: &mut egui::FullOutput) {
        for space in self.spaces.values_mut() {
            for b in &mut space.browsers {
                b.place(ctx, output);
            }
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let theme = Theme::get();
        self.poll_jobs(&ctx);
        self.watch(&ctx);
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
        // Its own id when compact, so the wide one keeps the width it had.
        let compact = self.config.sidebar_compact;
        let panel = if compact {
            egui::Panel::left("rail-compact").resizable(false).exact_size(RAIL_COMPACT)
        } else {
            egui::Panel::left("rail").resizable(true).default_size(250.0).size_range(180.0..=480.0)
        };
        panel.show_separator_line(false).frame(Frame::new().fill(theme.panel)).show(ui, |ui| {
            // A line on its right edge only, where it meets the panes.
            let r = ui.max_rect();
            ui.painter().vline(r.right() - 0.5, r.y_range(), Stroke::new(1.0, theme.border));
            if compact { self.rail_compact(ui) } else { self.rail(ui) }
        });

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

fn worktree_row(ui: &mut egui::Ui, wt: &Worktree, selected: bool, n_terms: usize, unseen: bool, server_up: bool) -> egui::Response {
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
    p.rect_filled(rect, CornerRadius::same(3), fill);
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
    if wt.gone {
        sub = format!("{sub}  ·  ya no existe");
    }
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
        if wt.gone { theme.danger } else { theme.muted },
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
    if server_up {
        // Its server answers: a small green globe-ish ring.
        let c = egui::pos2(rx, rect.center().y);
        p.circle_stroke(c, 4.5, Stroke::new(1.5, theme.ansi[2]));
        p.circle_filled(c, 1.8, theme.ansi[2]);
        rx -= 14.0;
    }
    if unseen && !selected {
        p.circle_filled(egui::pos2(rx, rect.center().y), 3.5, theme.accent);
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A tab; returns (clicked, close clicked, its response).
enum HeaderAction {
    None,
    Focus,
    Close,
    Rename,
    Reload,
    Back,
    /// The title typed in: `None` to go back to the program's.
    Renamed(Option<String>),
}

/// The strip over a pane: its title (double-click to rename) and a close
/// button. `editing` holds the text while it is being renamed.
/// What a pane's header shows, whatever the pane is.
struct PaneInfo {
    id: u64,
    title: String,
    /// The title it would have without the one typed in (the hint while
    /// renaming), and the whole of it for the tooltip.
    own_title: String,
    full_title: Option<String>,
    custom: Option<String>,
    unseen: bool,
    /// A browser: back and reload buttons, and the address is what is edited.
    browser: bool,
}

impl PaneInfo {
    fn of_terminal(t: &Terminal) -> PaneInfo {
        PaneInfo {
            id: t.id,
            title: t.display_title(),
            own_title: t.title(),
            full_title: t.full_title(),
            custom: t.custom_title.clone(),
            unseen: t.unseen(),
            browser: false,
        }
    }

    fn of_browser(b: &Browser) -> PaneInfo {
        PaneInfo {
            id: b.id,
            title: b.display_title(),
            own_title: "dirección (localhost:3000, ejemplo.com…)".into(),
            full_title: Some(b.current_url()),
            custom: None,
            unseen: false,
            browser: true,
        }
    }
}

fn pane_header(ui: &mut egui::Ui, rect: Rect, t: &PaneInfo, focused: bool, editing: Option<&mut String>) -> HeaderAction {
    let theme = Theme::get();
    let p = ui.painter().clone();
    let fill = if focused { theme.panel_active } else { theme.panel };
    p.rect_filled(rect, CornerRadius { nw: 4, ne: 4, sw: 0, se: 0 }, fill);
    p.hline(rect.x_range(), rect.bottom() - 0.5, Stroke::new(1.0, theme.border));

    let close_rect = Rect::from_center_size(egui::pos2(rect.right() - 14.0, rect.center().y), Vec2::splat(18.0));
    let text_rect = Rect::from_min_max(egui::pos2(rect.left() + 10.0, rect.top()), egui::pos2(close_rect.left() - 6.0, rect.bottom()));

    if let Some(text) = editing {
        // Typed where the title was, at its size, underlined in the accent.
        let field = Rect::from_min_max(egui::pos2(text_rect.left(), rect.center().y - 9.0), egui::pos2(text_rect.right(), rect.center().y + 9.0));
        p.hline(field.x_range(), field.bottom() + 1.0, Stroke::new(1.5, theme.accent));
        let edit = egui::TextEdit::singleline(text)
            .font(FontId::proportional(12.5))
            .text_color(theme.fg)
            .hint_text(t.own_title.as_str())
            .frame(egui::Frame::NONE)
            .margin(Margin::ZERO)
            .align(egui::Align2::LEFT_CENTER)
            .min_size(field.size());
        let r = ui.put(field, edit);
        if !r.has_focus() && !r.lost_focus() {
            r.request_focus();
        }
        if r.lost_focus() {
            let escaped = ui.input(|i| i.key_pressed(Key::Escape));
            let value = text.trim().to_owned();
            return if escaped {
                if t.browser { HeaderAction::Renamed(None) } else { HeaderAction::Renamed(t.custom.clone()) }
            } else if t.browser && value.is_empty() {
                HeaderAction::Renamed(None)
            } else {
                HeaderAction::Renamed((!value.is_empty()).then_some(value))
            };
        }
        return HeaderAction::None;
    }

    let resp = ui.interact(rect, egui::Id::unique(("pane-header", t.id)), Sense::click());
    let hover = ui.input(|i| i.pointer.hover_pos()).filter(|_| resp.hovered());
    let over = |r: Rect| hover.is_some_and(|q| r.contains(q));
    let over_close = over(close_rect);
    // A browser's back and reload, left of the close button.
    let reload_rect = close_rect.translate(Vec2::new(-22.0, 0.0));
    let back_rect = reload_rect.translate(Vec2::new(-22.0, 0.0));
    let text_right = if t.browser { back_rect.left() - 6.0 } else { text_rect.right() };
    let mut x = text_rect.left();
    if t.browser {
        globe(&p, egui::pos2(x + 5.0, rect.center().y), if focused { theme.accent } else { theme.muted });
        x += 16.0;
    }
    if t.unseen && !focused {
        p.circle_filled(egui::pos2(x + 3.0, rect.center().y), 3.0, theme.accent);
        x += 12.0;
    }
    let title = &t.title;
    let color = if focused { theme.fg } else { theme.muted };
    let max = ((text_right - x) / 6.5).max(4.0) as usize;
    p.text(egui::pos2(x, rect.center().y), egui::Align2::LEFT_CENTER, elide(title, max), FontId::proportional(12.5), color);
    let mut buttons = vec![(close_rect, "×", theme.danger)];
    if t.browser {
        buttons.push((reload_rect, "⟳", theme.accent));
        buttons.push((back_rect, "←", theme.accent));
    }
    if resp.hovered() || focused || t.browser {
        for (r, label, hot) in &buttons {
            if over(*r) {
                p.rect_filled(*r, CornerRadius::same(3), hot.gamma_multiply(0.2));
            }
            let c = if over(*r) { *hot } else { theme.muted };
            if *label == "⟳" {
                reload_icon(&p, r.center(), c);
            } else {
                p.text(r.center(), egui::Align2::CENTER_CENTER, *label, FontId::proportional(14.0), c);
            }
        }
    }
    let action = if t.browser { "Doble clic: cambiar la dirección" } else { "Doble clic: renombrar" };
    let hint = match &t.full_title {
        Some(full) if full != title => format!("{full}\n{action}"),
        _ => action.to_owned(),
    };
    let resp = resp.on_hover_text(hint);
    if t.browser && resp.clicked() && over(reload_rect) {
        HeaderAction::Reload
    } else if t.browser && resp.clicked() && over(back_rect) {
        HeaderAction::Back
    } else if resp.double_clicked() {
        HeaderAction::Rename
    } else if resp.middle_clicked() || (resp.clicked() && over_close) {
        HeaderAction::Close
    } else if resp.clicked() {
        HeaderAction::Focus
    } else {
        HeaderAction::None
    }
}

/// An address as typed: a bare port is a local server, local addresses go
/// with `http://` (servers in development rarely have https), others with
/// `https://`.
fn with_scheme(url: &str) -> String {
    let url = url.trim().trim_start_matches(':');
    if url.contains("://") || url.starts_with("about:") {
        url.to_owned()
    } else if !url.is_empty() && url.chars().all(|c| c.is_ascii_digit()) {
        format!("http://localhost:{url}")
    } else if is_local_host(url) {
        format!("http://{url}")
    } else {
        format!("https://{url}")
    }
}

/// Whether the address is this machine: `localhost`, `127.…`, `0.0.0.0`, or
/// a name under `.localhost` (portless), where servers rarely have https.
fn is_local_host(url: &str) -> bool {
    let host = url.split(['/', '?', '#']).next().unwrap_or(url);
    let host = host.rsplit_once(':').map(|(h, _)| h).unwrap_or(host);
    host == "localhost" || host.ends_with(".localhost") || host.starts_with("127.") || host == "0.0.0.0"
}

/// A circular arrow: reload (fonts rarely have ⟳).
fn reload_icon(p: &egui::Painter, c: egui::Pos2, color: Color32) {
    let r = 4.5;
    let pts: Vec<egui::Pos2> = (0..=20)
        .map(|i| {
            let a = -1.2 + i as f32 / 20.0 * 4.9;
            c + Vec2::new(a.cos(), a.sin()) * r
        })
        .collect();
    let end = pts[0];
    p.add(egui::Shape::line(pts, Stroke::new(1.3, color)));
    // The arrowhead at the start of the arc, pointing on round.
    let tip = end + Vec2::new(2.6, -0.4);
    p.add(egui::Shape::convex_polygon(vec![tip, end + Vec2::new(-1.0, -2.6), end + Vec2::new(-0.6, 1.4)], color, Stroke::NONE));
}

/// A small globe: a browser pane.
fn globe(p: &egui::Painter, c: egui::Pos2, color: Color32) {
    let s = Stroke::new(1.2, color);
    p.circle_stroke(c, 5.0, s);
    p.hline((c.x - 5.0)..=(c.x + 5.0), c.y, s);
    p.add(egui::Shape::ellipse_stroke(c, Vec2::new(2.2, 5.0), s));
}

/// A repository's heading in the rail: a chevron that says whether it is
/// open, and its name.
fn repo_header(ui: &mut egui::Ui, name: &str, collapsed: bool) -> egui::Response {
    let theme = Theme::get();
    let text = name.to_uppercase();
    let font = FontId::proportional(11.5);
    let w = ui.painter().layout_no_wrap(text.clone(), font.clone(), theme.fg).size().x;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w + 30.0, 24.0), Sense::click());
    let p = ui.painter();
    if resp.hovered() {
        p.rect_filled(rect, CornerRadius::same(3), theme.panel_hover);
    }
    let color = if resp.hovered() { theme.fg } else { theme.fg.gamma_multiply(0.7) };
    let c = egui::pos2(rect.left() + 12.0, rect.center().y);
    let pts = if collapsed {
        vec![c + Vec2::new(-2.5, -4.5), c + Vec2::new(3.5, 0.0), c + Vec2::new(-2.5, 4.5)]
    } else {
        vec![c + Vec2::new(-4.5, -2.5), c + Vec2::new(4.5, -2.5), c + Vec2::new(0.0, 3.5)]
    };
    p.add(egui::Shape::convex_polygon(pts, color, Stroke::NONE));
    p.text(egui::pos2(rect.left() + 24.0, rect.center().y), egui::Align2::LEFT_CENTER, text, font, color);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A gear, drawn rather than taken from a font, where it would come as a
/// colour emoji.
fn paint_gear(p: &egui::Painter, c: egui::Pos2, color: Color32) {
    paint_gear_sized(p, c, color, 1.0);
}

fn paint_gear_sized(p: &egui::Painter, c: egui::Pos2, color: Color32, k: f32) {
    for i in 0..8 {
        let a = i as f32 * std::f32::consts::TAU / 8.0;
        let d = Vec2::new(a.cos(), a.sin());
        p.line_segment([c + d * 4.5 * k, c + d * 7.0 * k], Stroke::new(2.2 * k, color));
    }
    p.circle_stroke(c, 4.6 * k, Stroke::new(1.6 * k, color));
}

/// A full-width row at the foot of the rail: a gear, a label, its shortcut.
fn footer_button(ui: &mut egui::Ui, label: &str, shortcut: &str) -> egui::Response {
    let theme = Theme::get();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 30.0), Sense::click());
    let p = ui.painter();
    if resp.hovered() {
        p.rect_filled(rect, CornerRadius::same(6), theme.panel_hover);
    }
    let color = if resp.hovered() { theme.fg } else { theme.muted };
    paint_gear(p, egui::pos2(rect.left() + 18.0, rect.center().y), color);
    p.text(egui::pos2(rect.left() + 34.0, rect.center().y), egui::Align2::LEFT_CENTER, label, FontId::proportional(13.0), color);
    p.text(egui::pos2(rect.right() - 10.0, rect.center().y), egui::Align2::RIGHT_CENTER, shortcut, FontId::proportional(10.5), theme.muted);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Each worktree's page, as the repo's URL with its port, and whether a
/// server answers there. Run off the UI thread: it knocks on local ports.
fn pages_of(repo: &Path, list: &[Worktree]) -> HashMap<PathBuf, (String, bool)> {
    let setup = RepoSetup::load(repo);
    let name = setup.portless.trim();
    if !name.is_empty() {
        // portless names them, and knows which are running.
        let active = crate::portless::active_hosts();
        return list
            .iter()
            .filter_map(|w| {
                let url = crate::portless::url(name, &w.path)?;
                let up = active.contains(crate::portless::host_of(&url));
                Some((w.path.clone(), (url, up)))
            })
            .collect();
    }
    if setup.url.trim().is_empty() {
        return HashMap::new();
    }
    list.iter()
        .filter_map(|w| {
            let port = crate::worktree_setup::held_port(repo, &w.path);
            let url = crate::worktree_setup::url_for(&setup.url, port)?;
            let up = crate::worktree_setup::local_addr(&url)
                .is_some_and(|a| std::net::TcpStream::connect_timeout(&a, Duration::from_millis(150)).is_ok());
            Some((w.path.clone(), (url, up)))
        })
        .collect()
}

fn new_worktree_dialog(repo: PathBuf) -> Dialog {
    let setup = Box::new(RepoSetup::load(&repo));
    Dialog::NewWorktree { repo, branch: String::new(), error: None, busy: false, setup }
}

/// What every pane of a worktree finds in its environment.
fn pane_env(repo: &Path, worktree: &Path, setup: &RepoSetup) -> HashMap<String, String> {
    let mut env = HashMap::new();
    env.insert("TERM_PROGRAM".into(), "tomasa".into());
    env.insert("REFINER_ROOT_PATH".into(), repo.to_string_lossy().into_owned());
    env.insert("REFINER_WORKTREE_PATH".into(), worktree.to_string_lossy().into_owned());
    let name = worktree.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    env.insert("REFINER_WORKTREE_NAME".into(), name);
    if setup.port {
        if let Some(port) = crate::worktree_setup::port_for(repo, worktree) {
            env.insert("REFINER_PORT".into(), port.to_string());
        }
    }
    env
}

/// Two letters for a worktree: the initials of its branch's last part
/// (`feat/nueva-tarea` → NT), or its first two letters (`master` → MA).
fn initials(label: &str) -> String {
    let last = label.rsplit('/').next().unwrap_or(label);
    let words: Vec<&str> = last.split(['-', '_', ' ', '.']).filter(|w| !w.is_empty()).collect();
    let s: String = if words.len() >= 2 {
        words.iter().take(2).filter_map(|w| w.chars().next()).collect()
    } else {
        last.chars().take(2).collect()
    };
    s.to_uppercase()
}

/// A worktree in the compact rail: its initials in a square, filled when
/// selected, a dot when one of its panes printed while you were elsewhere.
fn worktree_icon(ui: &mut egui::Ui, wt: &Worktree, selected: bool, unseen: bool, has_panes: bool, server_up: bool) -> egui::Response {
    let theme = Theme::get();
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(36.0), Sense::click());
    let p = ui.painter();
    let fill = if selected {
        theme.panel_active
    } else if resp.hovered() {
        theme.panel_hover
    } else {
        Color32::TRANSPARENT
    };
    p.rect_filled(rect, CornerRadius::same(4), fill);
    if !selected {
        p.rect_stroke(rect, CornerRadius::same(4), Stroke::new(1.0, theme.border), egui::StrokeKind::Inside);
    }
    let color = if selected { theme.fg } else if has_panes { theme.fg.gamma_multiply(0.85) } else { theme.muted };
    p.text(rect.center(), egui::Align2::CENTER_CENTER, initials(&wt.label()), FontId::proportional(12.5), color);
    if wt.is_main {
        // The main worktree: a short bar under its letters.
        p.hline(egui::Rangef::new(rect.center().x - 5.0, rect.center().x + 5.0), rect.bottom() - 6.0, Stroke::new(1.5, theme.muted));
    }
    if unseen && !selected {
        p.circle_filled(rect.right_top() + Vec2::new(-5.0, 5.0), 3.5, theme.accent);
    }
    if server_up {
        p.circle_filled(rect.right_bottom() + Vec2::new(-5.0, -5.0), 3.0, theme.ansi[2]);
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A small gear button, drawn.
fn gear_button(ui: &mut egui::Ui, hint: &str) -> egui::Response {
    let theme = Theme::get();
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(24.0), Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(rect, CornerRadius::same(3), theme.panel_active);
    }
    let c = if resp.hovered() { theme.fg } else { theme.muted };
    paint_gear_sized(ui.painter(), rect.center(), c, 0.72);
    resp.on_hover_text(hint)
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

/// A path to show: under the home folder it starts with ~.
pub fn shown(path: &Path) -> String {
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from);
    match home.as_deref().and_then(|h| path.strip_prefix(h).ok()) {
        Some(rest) if rest.as_os_str().is_empty() => "~".into(),
        Some(rest) => format!("~{}{}", std::path::MAIN_SEPARATOR, rest.display()),
        None => path.display().to_string(),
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

/// A thread that looks at config.toml and Omarchy's theme once a second and
/// wakes the UI only when one changed, so an idle window stays idle.
fn spawn_watcher(ctx: &egui::Context) -> std::sync::Arc<std::sync::atomic::AtomicBool> {
    let flag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (f, ctx) = (flag.clone(), ctx.clone());
    std::thread::spawn(move || {
        let stamp = || (mtime(config::config_file()), mtime(theme::omarchy_current()));
        let mut last = stamp();
        loop {
            std::thread::sleep(WATCH_EVERY);
            let now = stamp();
            if now != last {
                last = now;
                f.store(true, std::sync::atomic::Ordering::Relaxed);
                ctx.request_repaint();
            }
        }
    });
    flag
}

fn mtime(path: Option<PathBuf>) -> Option<std::time::SystemTime> {
    std::fs::metadata(path?).and_then(|m| m.modified()).ok()
}

fn style(ctx: &egui::Context) {
    let theme = Theme::get();
    ctx.set_visuals(if theme.dark { egui::Visuals::dark() } else { egui::Visuals::light() });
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

#[cfg(test)]
mod tests {
    use super::with_scheme;

    #[test]
    fn addresses_get_the_scheme_they_need() {
        assert_eq!(with_scheme("3000"), "http://localhost:3000");
        assert_eq!(with_scheme(":5173"), "http://localhost:5173");
        assert_eq!(with_scheme("localhost:8080/x"), "http://localhost:8080/x");
        assert_eq!(with_scheme("example.com"), "https://example.com");
        assert_eq!(with_scheme("http://a.test"), "http://a.test");
        assert_eq!(with_scheme("contablio.localhost:1355"), "http://contablio.localhost:1355");
        assert_eq!(with_scheme("127.0.0.1:4000"), "http://127.0.0.1:4000");
    }
}
