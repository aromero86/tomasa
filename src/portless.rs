//! portless (https://portless.sh) gives each app a stable name instead of a
//! port, and each git worktree its own subdomain: `https://fix-ui.myapp.localhost`.
//! A repo that uses it says its app's name; the app then asks portless for
//! each worktree's URL, rather than copying its naming rules, and for which
//! of them are running.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// How long a worktree's URL is trusted before asking again (the proxy's
/// port or HTTPS may change).
const URL_TTL: Duration = Duration::from_secs(60);

/// Where `portless` is. Launched from the desktop, the app may not have the
/// PATH of the user's shell (Node through mise, nvm…): then it is looked
/// up through the login shell, once.
static FOUND: OnceLock<Option<PathBuf>> = OnceLock::new();

/// Whether portless is there, if already looked up; without waiting.
pub fn known_installed() -> Option<bool> {
    FOUND.get().map(Option::is_some)
}

/// Looks portless up in the background, for `known_installed`.
pub fn look_up(ctx: &eframe::egui::Context) {
    if FOUND.get().is_none() {
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            program();
            ctx.request_repaint();
        });
    }
}

fn program() -> Option<&'static PathBuf> {
    FOUND
        .get_or_init(|| {
            let name = if cfg!(windows) { "portless.cmd" } else { "portless" };
            if let Some(paths) = std::env::var_os("PATH") {
                if let Some(p) = std::env::split_paths(&paths).map(|d| d.join(name)).find(|p| p.is_file()) {
                    return Some(p);
                }
            }
            #[cfg(unix)]
            {
                let shell = std::env::var("SHELL").unwrap_or_else(|_| "sh".into());
                let out = Command::new(shell)
                    .args(["-lic", "command -v portless"])
                    .stdin(Stdio::null())
                    .stderr(Stdio::null())
                    .output()
                    .ok()?;
                let line = String::from_utf8_lossy(&out.stdout).lines().map(str::trim).rfind(|l| l.starts_with('/'))?.to_owned();
                let p = PathBuf::from(line);
                return p.is_file().then_some(p);
            }
            #[allow(unreachable_code)]
            None
        })
        .as_ref()
}

pub fn installed() -> bool {
    program().is_some()
}

/// Runs portless in `cwd` and returns what it printed, if it worked. Its
/// folder goes first in PATH: `node` is usually next to it.
fn run(cwd: &Path, args: &[&str]) -> Option<String> {
    let prog = program()?;
    let mut cmd = Command::new(prog);
    cmd.args(args).current_dir(cwd).stdin(Stdio::null()).stderr(Stdio::null());
    if let Some(dir) = prog.parent() {
        let mut paths = vec![dir.to_path_buf()];
        if let Some(p) = std::env::var_os("PATH") {
            paths.extend(std::env::split_paths(&p));
        }
        if let Ok(joined) = std::env::join_paths(paths) {
            cmd.env("PATH", joined);
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let out = cmd.output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The URL portless gives `name` in `worktree` (with its branch as a
/// subdomain when it is a linked one).
pub fn url(name: &str, worktree: &Path) -> Option<String> {
    type Cache = Mutex<HashMap<(String, PathBuf), (Instant, String)>>;
    static CACHE: OnceLock<Cache> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    let key = (name.to_owned(), worktree.to_path_buf());
    if let Some((at, url)) = cache.lock().ok()?.get(&key) {
        if at.elapsed() < URL_TTL {
            return Some(url.clone());
        }
    }
    let json = run(worktree, &["get", name, "--json"])?;
    let v: serde_json::Value = serde_json::from_str(json.trim()).ok()?;
    let url = v.get("url")?.as_str()?.to_owned();
    cache.lock().ok()?.insert(key, (Instant::now(), url.clone()));
    Some(url)
}

/// The hostnames with an app running behind them right now.
pub fn active_hosts() -> HashSet<String> {
    let home = std::env::temp_dir();
    let Some(json) = run(&home, &["list", "--json"]) else { return HashSet::new() };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(json.trim()) else { return HashSet::new() };
    v.get("routes")
        .and_then(|r| r.as_array())
        .map(|routes| routes.iter().filter_map(|r| r.get("hostname")?.as_str().map(str::to_owned)).collect())
        .unwrap_or_default()
}

/// The host of a URL: `https://fix-ui.app.localhost:1355/x` → `fix-ui.app.localhost`.
pub fn host_of(url: &str) -> &str {
    let rest = url.split_once("://").map(|(_, r)| r).unwrap_or(url);
    let host = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    host.rsplit_once(':').map(|(h, _)| h).unwrap_or(host)
}

/// The name portless itself would give the repo's app: its package.json
/// name, or the folder's, made fit for a hostname.
pub fn default_name(main: &Path) -> String {
    let from_pkg = std::fs::read_to_string(main.join("package.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| v.get("name")?.as_str().map(sanitize))
        .filter(|n| !n.is_empty());
    from_pkg.unwrap_or_else(|| sanitize(&main.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()))
}

/// As portless makes a name fit for a hostname.
fn sanitize(name: &str) -> String {
    let mut out = String::new();
    for c in name.to_lowercase().chars() {
        let c = if c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' { c } else { '-' };
        if !(c == '-' && out.ends_with('-')) {
            out.push(c);
        }
    }
    out.trim_matches('-').to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_hosts_as_portless_makes_them() {
        assert_eq!(sanitize("@acme/Web App"), "acme-web-app");
        assert_eq!(sanitize("--x__y--"), "x-y");
        assert_eq!(host_of("https://fix-ui.app.localhost/a?b"), "fix-ui.app.localhost");
        assert_eq!(host_of("http://app.localhost:1355"), "app.localhost");
    }
}
