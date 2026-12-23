//! How a repository makes its worktrees: where they go, what they start from,
//! what they copy from the main one, what runs in them when created and
//! before removed, and which panes they open with.
//!
//! It lives in the repo, so the team shares it, in the files refiner reads:
//! `refiner.toml` (`[worktree]`: `setup` and `archive` are refiner's; the
//! rest is this app's, and refiner ignores it) and `.worktreeinclude`.
//! Saving keeps whatever else those files hold, comments included.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const DEFAULT_LOCATION: &str = "../{repo}-{rama}";

/// A pane a new worktree opens with: a title and what to run in it (empty for
/// just the shell).
#[derive(Clone, Debug, PartialEq, Default)]
pub struct PaneSpec {
    pub title: String,
    pub command: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RepoSetup {
    /// Where a worktree goes, relative to the main one: `{repo}` and `{rama}`
    /// stand for the repo's folder name and the branch with `/` made `-`.
    pub location: String,
    /// The branch new ones start from; empty for the remote's default.
    pub base: String,
    /// Runs in a new worktree, in a pane of its own.
    pub setup: String,
    /// Runs in a worktree about to be removed.
    pub archive: String,
    /// Each worktree gets ports of its own from `$REFINER_PORT`.
    pub port: bool,
    /// The page a worktree serves, `$REFINER_PORT` standing for its port:
    /// `http://localhost:$REFINER_PORT`.
    pub url: String,
    /// The app's name for portless; when set, portless gives each worktree
    /// its URL (`https://<branch>.<name>.localhost`) instead of `url`.
    pub portless: String,
    pub panes: Vec<PaneSpec>,
    /// `.worktreeinclude`: ignored files copied from the main worktree.
    pub include: Vec<String>,
}

impl Default for RepoSetup {
    fn default() -> Self {
        Self {
            location: DEFAULT_LOCATION.into(),
            base: String::new(),
            setup: String::new(),
            archive: String::new(),
            port: false,
            url: String::new(),
            portless: String::new(),
            panes: Vec::new(),
            include: Vec::new(),
        }
    }
}

fn toml_file(main: &Path) -> PathBuf {
    main.join("refiner.toml")
}

fn include_file(main: &Path) -> PathBuf {
    main.join(".worktreeinclude")
}

impl RepoSetup {
    pub fn load(main: &Path) -> RepoSetup {
        let mut s = RepoSetup::default();
        if let Ok(text) = std::fs::read_to_string(toml_file(main)) {
            if let Ok(doc) = text.parse::<toml_edit::DocumentMut>() {
                if let Some(w) = doc.get("worktree").and_then(|w| w.as_table_like()) {
                    let str_of = |k: &str| w.get(k).and_then(|v| v.as_str()).map(str::to_owned);
                    s.setup = str_of("setup").unwrap_or_default();
                    s.archive = str_of("archive").unwrap_or_default();
                    s.base = str_of("base").unwrap_or_default();
                    s.url = str_of("url").unwrap_or_default();
                    s.portless = str_of("portless").unwrap_or_default();
                    if let Some(l) = str_of("location").filter(|l| !l.trim().is_empty()) {
                        s.location = l;
                    }
                    // As in refiner, a `[worktree]` gives ports unless told not to.
                    s.port = w.get("port").and_then(|v| v.as_bool()).unwrap_or(true);
                    if let Some(panes) = w.get("panes").and_then(|p| p.as_array_of_tables()) {
                        for t in panes.iter() {
                            let get = |k: &str| t.get(k).and_then(|v| v.as_str()).unwrap_or_default().to_owned();
                            s.panes.push(PaneSpec { title: get("title"), command: get("command") });
                        }
                    }
                }
            }
        }
        if let Ok(text) = std::fs::read_to_string(include_file(main)) {
            s.include = text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).map(str::to_owned).collect();
        }
        s
    }

    /// Writes it back into `refiner.toml` and `.worktreeinclude`, leaving the
    /// rest of them as they were.
    pub fn save(&self, main: &Path) -> Result<(), String> {
        let file = toml_file(main);
        let text = std::fs::read_to_string(&file).unwrap_or_default();
        let mut doc = text.parse::<toml_edit::DocumentMut>().map_err(|e| format!("refiner.toml: {e}"))?;
        let empty = *self == RepoSetup { include: self.include.clone(), ..RepoSetup::default() };
        if empty {
            doc.remove("worktree");
        } else {
            if !doc.contains_table("worktree") {
                doc["worktree"] = toml_edit::table();
            }
            let w = doc["worktree"].as_table_mut().ok_or("refiner.toml: [worktree] no es una tabla")?;
            let mut set = |k: &str, v: &str, keep: bool| {
                if keep {
                    w[k] = toml_edit::value(v);
                } else {
                    w.remove(k);
                }
            };
            set("setup", self.setup.trim(), !self.setup.trim().is_empty());
            set("archive", self.archive.trim(), !self.archive.trim().is_empty());
            set("base", self.base.trim(), !self.base.trim().is_empty());
            set("url", self.url.trim(), !self.url.trim().is_empty());
            set("portless", self.portless.trim(), !self.portless.trim().is_empty());
            set("location", self.location.trim(), self.location.trim() != DEFAULT_LOCATION && !self.location.trim().is_empty());
            if self.port {
                w.remove("port");
            } else {
                w["port"] = toml_edit::value(false);
            }
            let panes: Vec<&PaneSpec> = self.panes.iter().filter(|p| !(p.title.trim().is_empty() && p.command.trim().is_empty())).collect();
            if panes.is_empty() {
                w.remove("panes");
            } else {
                let mut arr = toml_edit::ArrayOfTables::new();
                for p in panes {
                    let mut t = toml_edit::Table::new();
                    if !p.title.trim().is_empty() {
                        t["title"] = toml_edit::value(p.title.trim());
                    }
                    if !p.command.trim().is_empty() {
                        t["command"] = toml_edit::value(p.command.trim());
                    }
                    arr.push(t);
                }
                w.insert("panes", toml_edit::Item::ArrayOfTables(arr));
            }
        }
        let out = doc.to_string();
        if out.trim().is_empty() {
            if file.exists() {
                std::fs::remove_file(&file).map_err(|e| e.to_string())?;
            }
        } else if out != text {
            write_atomic(&file, &out)?;
        }
        self.save_include(main)
    }

    fn save_include(&self, main: &Path) -> Result<(), String> {
        let file = include_file(main);
        let text = std::fs::read_to_string(&file).unwrap_or_default();
        // Comments stay at the top; the patterns are the list as it is now.
        let comments: Vec<&str> = text.lines().filter(|l| l.trim_start().starts_with('#')).collect();
        let patterns: Vec<&str> = self.include.iter().map(|s| s.trim()).filter(|s| !s.is_empty()).collect();
        if patterns.is_empty() && comments.is_empty() {
            if file.exists() {
                std::fs::remove_file(&file).map_err(|e| e.to_string())?;
            }
            return Ok(());
        }
        let mut out = String::new();
        for l in comments.iter().chain(patterns.iter()) {
            out.push_str(l);
            out.push('\n');
        }
        if out != text { write_atomic(&file, &out) } else { Ok(()) }
    }

    /// Where a worktree for `branch` goes.
    pub fn path_for(&self, main: &Path, branch: &str) -> PathBuf {
        let slug: String = branch
            .chars()
            .map(|c| if c == '/' || c == '\\' { '-' } else { c })
            .collect::<String>()
            .trim_start_matches(['-', '.'])
            .to_owned();
        let repo = main.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let template = if self.location.trim().is_empty() { DEFAULT_LOCATION } else { self.location.trim() };
        let rel = template.replace("{repo}", &repo).replace("{rama}", &slug).replace("{branch}", &slug);
        normalize(&main.join(rel))
    }
}

/// The repo's URL for one worktree: `$REFINER_PORT` (or `${REFINER_PORT}`)
/// made its port. `None` when there is no URL, or it needs a port the
/// worktree does not have.
pub fn url_for(url: &str, port: Option<u16>) -> Option<String> {
    let url = url.trim();
    if url.is_empty() {
        return None;
    }
    if url.contains("REFINER_PORT") {
        let p = port?.to_string();
        return Some(url.replace("${REFINER_PORT}", &p).replace("$REFINER_PORT", &p));
    }
    Some(url.to_owned())
}

/// Where to knock to tell whether the server behind `url` is up: its host
/// and port, for local addresses only.
pub fn local_addr(url: &str) -> Option<std::net::SocketAddr> {
    let rest = url.split_once("://").map(|(_, r)| r).unwrap_or(url);
    let host_port = rest.split(['/', '?', '#']).next()?;
    let (host, port) = match host_port.rsplit_once(':') {
        Some((h, p)) => (h, p.parse::<u16>().ok()?),
        None => (host_port, if url.starts_with("https") { 443 } else { 80 }),
    };
    let ip = match host {
        "localhost" | "127.0.0.1" | "0.0.0.0" | "[::1]" => std::net::Ipv4Addr::LOCALHOST,
        _ => return None,
    };
    Some(std::net::SocketAddr::from((ip, port)))
}

/// Opens a URL the way the system likes: on Omarchy as a web app, in its own
/// window that Hyprland tiles; elsewhere in the default browser.
pub fn open_url(url: &str) -> Result<(), String> {
    let mut cmd = if cfg!(target_os = "macos") {
        let mut c = std::process::Command::new("open");
        c.arg(url);
        c
    } else if cfg!(windows) {
        let mut c = std::process::Command::new("cmd");
        c.args(["/C", "start", "", url]);
        c
    } else if which("omarchy-launch-webapp") {
        let mut c = std::process::Command::new("omarchy-launch-webapp");
        c.arg(url);
        c
    } else {
        let mut c = std::process::Command::new("xdg-open");
        c.arg(url);
        c
    };
    cmd.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    cmd.spawn().map(|_| ()).map_err(|e| e.to_string())
}

pub fn which(bin: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|paths| std::env::split_paths(&paths).any(|d| d.join(bin).is_file()))
}

fn write_atomic(file: &Path, text: &str) -> Result<(), String> {
    let tmp = file.with_extension("tmp-refiner");
    std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, file).map_err(|e| e.to_string())
}

/// `a/b/../c` → `a/c`, without touching the disk (the path does not exist yet).
fn normalize(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            std::path::Component::ParentDir => {
                out.pop();
            }
            std::path::Component::CurDir => {}
            c => out.push(c),
        }
    }
    out
}

/// Copies into `to` the files of `from` that `.worktreeinclude`'s patterns
/// name and git ignores. Returns what it copied.
pub fn copy_included(from: &Path, to: &Path, patterns: &[String]) -> Vec<String> {
    if patterns.is_empty() {
        return Vec::new();
    }
    let Ok(listed) = crate::git::ignored_files(from) else { return Vec::new() };
    let mut copied = Vec::new();
    for rel in listed {
        if !patterns.iter().any(|p| matches_pattern(p, &rel)) {
            continue;
        }
        let (src, dst) = (from.join(&rel), to.join(&rel));
        if src.is_file() && !dst.exists() {
            if let Some(parent) = dst.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            if std::fs::copy(&src, &dst).is_ok() {
                copied.push(rel);
            }
        }
    }
    copied
}

/// A gitignore-like pattern against a path relative to the repo: `*` within a
/// name, `**` across folders, a leading `/` anchors it, and a pattern without
/// `/` matches a name at any depth.
pub fn matches_pattern(pattern: &str, path: &str) -> bool {
    let p = pattern.trim().trim_end_matches('/');
    if p.is_empty() || p.starts_with('#') {
        return false;
    }
    if let Some(anchored) = p.strip_prefix('/') {
        return glob(anchored, path) || path.starts_with(&format!("{anchored}/"));
    }
    if p.contains('/') {
        return glob(p, path) || path.starts_with(&format!("{p}/"));
    }
    // A bare name: any component, or anything under a folder of that name.
    let parts: Vec<&str> = path.split('/').collect();
    parts.iter().any(|c| glob(p, c))
}

fn glob(p: &str, s: &str) -> bool {
    fn go(p: &[u8], s: &[u8]) -> bool {
        match (p.first(), s.first()) {
            (None, None) => true,
            (Some(b'*'), _) => {
                let double = p.get(1) == Some(&b'*');
                let rest = if double { &p[2..] } else { &p[1..] };
                let rest = if double && rest.first() == Some(&b'/') { &rest[1..] } else { rest };
                (0..=s.len()).any(|i| (double || !s[..i].contains(&b'/')) && go(rest, &s[i..]))
            }
            (Some(b'?'), Some(c)) if *c != b'/' => go(&p[1..], &s[1..]),
            (Some(a), Some(b)) if a == b => go(&p[1..], &s[1..]),
            _ => false,
        }
    }
    go(p.as_bytes(), s.as_bytes())
}

// ---------------------------------------------------------------- ports

pub const PORT_SPAN: u16 = 10;
const DEFAULT_PORT_BASE: u16 = 41000;

/// Where refiner keeps which worktree holds which ports: shared with it, so
/// the two never hand out the same.
fn ports_file(main: &Path) -> Option<PathBuf> {
    crate::git::common_dir(main).map(|d| d.join("refiner").join("ports.json"))
}

fn read_ports(file: &Path) -> BTreeMap<String, u16> {
    std::fs::read_to_string(file).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

fn port_base() -> u16 {
    std::env::var("REFINER_PORT_BASE")
        .ok()
        .and_then(|v| v.parse::<u16>().ok())
        .filter(|n| *n > 0 && *n < u16::MAX - PORT_SPAN)
        .unwrap_or(DEFAULT_PORT_BASE)
}

/// The first of the worktree's ports, given it the first time: the lowest
/// block nobody holds.
pub fn port_for(main: &Path, worktree: &Path) -> Option<u16> {
    let file = ports_file(main)?;
    let mut ports = read_ports(&file);
    let key = worktree.to_string_lossy().into_owned();
    if let Some(p) = ports.get(&key) {
        return Some(*p);
    }
    let taken: std::collections::HashSet<u16> = ports.values().copied().collect();
    let mut port = port_base();
    while taken.contains(&port) {
        port = port.checked_add(PORT_SPAN)?;
    }
    ports.insert(key, port);
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(text) = serde_json::to_string_pretty(&ports) {
        let _ = write_atomic(&file, &(text + "\n"));
    }
    Some(port)
}

/// The worktree's port if it has one, without giving it one.
pub fn held_port(main: &Path, worktree: &Path) -> Option<u16> {
    read_ports(&ports_file(main)?).get(&worktree.to_string_lossy().into_owned()).copied()
}

/// Frees the ports of worktrees whose folder is gone (removed outside the
/// app, or by hand), so their blocks are handed out again.
pub fn prune_ports(main: &Path) {
    let Some(file) = ports_file(main) else { return };
    let mut ports = read_ports(&file);
    let before = ports.len();
    ports.retain(|path, _| Path::new(path).exists());
    if ports.len() != before {
        if let Ok(text) = serde_json::to_string_pretty(&ports) {
            let _ = write_atomic(&file, &(text + "\n"));
        }
    }
}

pub fn release_port(main: &Path, worktree: &Path) {
    let Some(file) = ports_file(main) else { return };
    let mut ports = read_ports(&file);
    if ports.remove(&worktree.to_string_lossy().into_owned()).is_some() {
        if let Ok(text) = serde_json::to_string_pretty(&ports) {
            let _ = write_atomic(&file, &(text + "\n"));
        }
    }
}

/// How long the archive script may take before it is stopped.
const SCRIPT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(120);

/// Runs a script of the repo's (`archive`) in `dir` and waits for it.
pub fn run_script(script: &str, dir: &Path, env: &[(String, String)]) -> Result<(), String> {
    let mut cmd = if cfg!(windows) {
        let mut c = std::process::Command::new("cmd");
        c.args(["/C", script]);
        c
    } else {
        let mut c = std::process::Command::new("sh");
        c.args(["-c", script]);
        c
    };
    use std::io::Read;
    use std::process::Stdio;
    cmd.current_dir(dir).envs(env.iter().map(|(k, v)| (k, v))).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| e.to_string())?;
    // Read as it comes, or a chatty script would fill the pipe and stall.
    let mut stderr = child.stderr.take();
    let reader = std::thread::spawn(move || {
        let mut s = String::new();
        if let Some(e) = stderr.as_mut() {
            let _ = e.read_to_string(&mut s);
        }
        s
    });
    // A script that never ends (waiting on a question, a server it started
    // in the foreground) must not hold the removal forever.
    let deadline = std::time::Instant::now() + SCRIPT_TIMEOUT;
    let status = loop {
        match child.try_wait().map_err(|e| e.to_string())? {
            Some(status) => break status,
            None if std::time::Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("no terminó en {} s y se detuvo", SCRIPT_TIMEOUT.as_secs()));
            }
            None => std::thread::sleep(std::time::Duration::from_millis(50)),
        }
    };
    let err = reader.join().unwrap_or_default();
    if status.success() {
        Ok(())
    } else {
        Err(err.lines().last().unwrap_or("falló").to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patterns_match_as_gitignore_does() {
        assert!(matches_pattern(".env", ".env"));
        assert!(matches_pattern(".env", "apps/web/.env"));
        assert!(matches_pattern("/.env", ".env"));
        assert!(!matches_pattern("/.env", "apps/.env"));
        assert!(matches_pattern("*.local", "config/db.local"));
        assert!(matches_pattern("config/", "config/a.json"));
        assert!(matches_pattern("apps/**/.env", "apps/web/x/.env"));
        assert!(!matches_pattern(".env", ".envrc"));
    }

    #[cfg(unix)]
    #[test]
    fn scripts_run_in_the_worktree_with_its_env() {
        let dir = std::env::temp_dir().join(format!("refiner-script-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let env = vec![("REFINER_PORT".to_owned(), "41000".to_owned())];
        run_script("echo $REFINER_PORT > out", &dir, &env).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("out")).unwrap().trim(), "41000");
        assert!(run_script("exit 3", &dir, &env).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn urls_take_the_worktree_port() {
        assert_eq!(url_for("http://localhost:$REFINER_PORT/app", Some(41010)).as_deref(), Some("http://localhost:41010/app"));
        assert_eq!(url_for("http://localhost:${REFINER_PORT}", Some(41000)).as_deref(), Some("http://localhost:41000"));
        assert_eq!(url_for("http://localhost:$REFINER_PORT", None), None);
        assert_eq!(url_for("https://staging.example.com", None).as_deref(), Some("https://staging.example.com"));
        assert_eq!(local_addr("http://localhost:41010/app"), Some(([127, 0, 0, 1], 41010).into()));
        assert_eq!(local_addr("https://example.com/"), None);
    }

    #[test]
    fn locations_use_the_template() {
        let s = RepoSetup::default();
        assert_eq!(s.path_for(Path::new("/src/app"), "feat/x"), PathBuf::from("/src/app-feat-x"));
        let s = RepoSetup { location: "../worktrees/{rama}".into(), ..RepoSetup::default() };
        assert_eq!(s.path_for(Path::new("/src/app"), "feat/x"), PathBuf::from("/src/worktrees/feat-x"));
    }

    #[test]
    fn saving_keeps_the_rest_of_refiner_toml() {
        let dir = std::env::temp_dir().join(format!("refiner-setup-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("refiner.toml"), "# mine\n[other]\nkeep = 1\n\n[worktree]\nsetup = \"old\"\n").unwrap();
        let s = RepoSetup {
            setup: "bun install".into(),
            panes: vec![PaneSpec { title: "claude".into(), command: "claude".into() }],
            include: vec![".env".into()],
            port: true,
            ..RepoSetup::default()
        };
        s.save(&dir).unwrap();
        let text = std::fs::read_to_string(dir.join("refiner.toml")).unwrap();
        assert!(text.contains("# mine") && text.contains("keep = 1"), "{text}");
        assert_eq!(RepoSetup::load(&dir), s);
        assert_eq!(std::fs::read_to_string(dir.join(".worktreeinclude")).unwrap(), ".env\n");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
