//! Git through its CLI: the user's own git, config and credentials, and no
//! library state kept in memory between calls.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Worktree {
    pub path: PathBuf,
    /// Short branch name; `None` when HEAD is detached.
    pub branch: Option<String>,
    pub is_main: bool,
    /// Lines `git status --porcelain` shows; `None` until counted.
    pub changes: Option<usize>,
}

impl Worktree {
    pub fn label(&self) -> String {
        match &self.branch {
            Some(b) => b.clone(),
            None => format!("({})", self.dir_name()),
        }
    }

    pub fn dir_name(&self) -> String {
        self.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
    }
}

fn git(cwd: &Path, args: &[&str]) -> Result<String, String> {
    let mut cmd = Command::new("git");
    cmd.args(args).current_dir(cwd).stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NO_WINDOW: no console flashing up for each git call.
        cmd.creation_flags(0x0800_0000);
    }
    let out = cmd.output().map_err(|e| format!("git: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_owned();
        Err(if err.is_empty() { format!("git {} failed", args.join(" ")) } else { err })
    }
}

/// The main worktree of the repo `cwd` is in, wherever inside it `cwd` is,
/// even inside a linked worktree.
pub fn main_worktree(cwd: &Path) -> Result<PathBuf, String> {
    let common = git(cwd, &["rev-parse", "--path-format=absolute", "--git-common-dir"])?;
    let common = PathBuf::from(common.trim());
    // `<main>/.git` for an ordinary repo; a bare repo has no main checkout.
    if common.file_name().is_some_and(|n| n == ".git") {
        Ok(common.parent().map(Path::to_path_buf).unwrap_or(common))
    } else {
        let top = git(cwd, &["rev-parse", "--show-toplevel"])?;
        Ok(PathBuf::from(top.trim()))
    }
}

pub fn list_worktrees(repo: &Path) -> Result<Vec<Worktree>, String> {
    let out = git(repo, &["worktree", "list", "--porcelain"])?;
    let mut list = Vec::new();
    let mut cur: Option<Worktree> = None;
    for line in out.lines() {
        if let Some(p) = line.strip_prefix("worktree ") {
            if let Some(w) = cur.take() {
                list.push(w);
            }
            cur = Some(Worktree {
                path: PathBuf::from(p),
                branch: None,
                is_main: list.is_empty(),
                changes: None,
            });
        } else if let Some(b) = line.strip_prefix("branch ") {
            if let Some(w) = cur.as_mut() {
                w.branch = Some(b.strip_prefix("refs/heads/").unwrap_or(b).to_owned());
            }
        } else if line == "bare" {
            cur = None;
        } else if line.starts_with("prunable") {
            // Its directory is gone: nothing to open a terminal in.
            cur = None;
        }
    }
    if let Some(w) = cur {
        list.push(w);
    }
    Ok(list)
}

pub fn count_changes(path: &Path) -> Option<usize> {
    let out = git(path, &["status", "--porcelain", "--untracked-files=normal"]).ok()?;
    Some(out.lines().filter(|l| !l.is_empty()).count())
}

/// Where a new worktree for `branch` goes: next to the main one, named after
/// it and the branch (`app` + `feat/x` → `../app-feat-x`), as refiner does.
pub fn worktree_path_for(main: &Path, branch: &str) -> PathBuf {
    let slug: String = branch
        .chars()
        .map(|c| if c == '/' || c == '\\' { '-' } else { c })
        .collect::<String>()
        .trim_start_matches(['-', '.'])
        .to_owned();
    let name = main.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    main.parent().unwrap_or(main).join(format!("{name}-{slug}"))
}

/// What a new branch starts from: the remote's default branch when there is
/// one (`origin/main`), so it does not inherit whatever is checked out.
fn default_base(repo: &Path) -> Option<String> {
    let r = git(repo, &["symbolic-ref", "--quiet", "--short", "refs/remotes/origin/HEAD"]).ok()?;
    let r = r.trim();
    (!r.is_empty()).then(|| r.to_owned())
}

/// Creates a worktree on `branch`: checked out if the branch exists, created
/// from the default base otherwise. `--no-track`, or `git pull` on the feature
/// branch would pull the base into it.
pub fn add_worktree(repo: &Path, branch: &str) -> Result<PathBuf, String> {
    let branch = branch.trim();
    git(repo, &["check-ref-format", "--branch", branch]).map_err(|_| format!("«{branch}» no es un nombre de rama válido"))?;
    let path = worktree_path_for(repo, branch);
    if path.exists() {
        return Err(format!("{} ya existe", path.display()));
    }
    let p = path.to_string_lossy().into_owned();
    let exists = git(repo, &["show-ref", "--verify", "--quiet", &format!("refs/heads/{branch}")]).is_ok();
    if exists {
        git(repo, &["worktree", "add", "--", &p, branch])?;
    } else {
        let base = default_base(repo);
        let mut args = vec!["worktree", "add", "--no-track", "-b", branch, "--", &p];
        if let Some(b) = base.as_deref() {
            args.push(b);
        }
        git(repo, &args)?;
    }
    Ok(path)
}

/// Removes a linked worktree. Without `force`, git refuses one with changes,
/// and that refusal is what the user sees.
pub fn remove_worktree(repo: &Path, path: &Path, force: bool) -> Result<(), String> {
    let p = path.to_string_lossy().into_owned();
    let mut args = vec!["worktree", "remove"];
    if force {
        args.push("--force");
    }
    args.extend(["--", &p]);
    git(repo, &args).map(|_| ())
}
