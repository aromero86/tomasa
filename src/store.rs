//! The list of repos the rail shows, one path per line in the config dir.

use std::path::{Path, PathBuf};

fn repos_file() -> Option<PathBuf> {
    crate::config::config_dir().map(|d| d.join("repos"))
}

pub fn load_repos() -> Vec<PathBuf> {
    let Some(file) = repos_file() else { return Vec::new() };
    std::fs::read_to_string(file)
        .unwrap_or_default()
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        // Even those not there now (a disk not mounted): the rail says so,
        // and the next save does not forget them.
        .map(PathBuf::from)
        .collect()
}

pub fn save_repos(paths: &[&Path]) {
    let Some(file) = repos_file() else { return };
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let text: String = paths.iter().map(|p| format!("{}\n", p.display())).collect();
    let tmp = file.with_extension("tmp");
    if std::fs::write(&tmp, text).is_ok() {
        let _ = std::fs::rename(tmp, file);
    }
}
