//! Fonts: a monospace for the terminals (the one picked in the settings, or
//! the system's) and the system's UI font for the rest, read from disk once. Glyphs neither has (symbols, CJK, emoji) come
//! from eframe's system font fallback, loaded only when a glyph needs them.

use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use eframe::egui::{self, FontData, FontDefinitions, FontFamily};

pub const MONO_BOLD: &str = "mono-bold";

struct Found {
    path: PathBuf,
    index: u32,
}

#[cfg(all(unix, not(target_os = "macos")))]
fn fc_match(pattern: &str) -> Option<Found> {
    let out = std::process::Command::new("fc-match")
        .args(["-f", "%{file}\n%{index}", pattern])
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let mut lines = text.lines();
    let path = PathBuf::from(lines.next()?.trim());
    let index = lines.next().and_then(|i| i.trim().parse().ok()).unwrap_or(0);
    path.is_file().then_some(Found { path, index })
}

fn first_file(candidates: &[(&str, u32)]) -> Option<Found> {
    candidates
        .iter()
        .map(|(p, i)| Found { path: PathBuf::from(p), index: *i })
        .find(|f| f.path.is_file())
}

/// The settings' font: a family name, or the path to a font file.
fn custom_face(custom: &str, bold: bool) -> Option<Found> {
    let custom = custom.trim();
    if custom.is_empty() {
        return None;
    }
    let path = PathBuf::from(shellexpand_home(custom));
    if path.is_file() {
        return (!bold).then_some(Found { path, index: 0 });
    }
    let mut db = fontdb::Database::new();
    db.load_system_fonts();
    let query = fontdb::Query {
        families: &[fontdb::Family::Name(custom)],
        weight: if bold { fontdb::Weight::BOLD } else { fontdb::Weight::NORMAL },
        stretch: fontdb::Stretch::Normal,
        style: fontdb::Style::Normal,
    };
    let face = db.face(db.query(&query)?)?;
    // Without a bold face the query hands back the regular one: let the
    // regular face be drawn for bold rather than load it twice.
    if bold && face.weight.0 < 600 {
        return None;
    }
    match &face.source {
        fontdb::Source::File(path) => Some(Found { path: path.clone(), index: face.index }),
        _ => None,
    }
}

/// The monospace families installed, for the settings to pick from. Read
/// once, on a thread of its own, the first time the settings ask.
pub fn families(ctx: &egui::Context) -> Option<&'static [String]> {
    static LIST: OnceLock<Vec<String>> = OnceLock::new();
    static STARTED: std::sync::Once = std::sync::Once::new();
    if let Some(l) = LIST.get() {
        return Some(l);
    }
    let ctx = ctx.clone();
    STARTED.call_once(move || {
        std::thread::spawn(move || {
            let mut db = fontdb::Database::new();
            db.load_system_fonts();
            let mut names: Vec<String> = db
                .faces()
                .filter_map(|f| {
                    let name = f.families.first()?.0.clone();
                    // Nerd Fonts' non-"Mono" variants are not flagged monospaced,
                    // but still are for a terminal.
                    let lower = name.to_lowercase();
                    let mono = f.monospaced || ["mono", "code", "consol", "courier", "menlo", "terminal"].iter().any(|w| lower.contains(w));
                    mono.then_some(name)
                })
                .collect();
            names.sort_by_key(|n| n.to_lowercase());
            names.dedup();
            let _ = LIST.set(names);
            ctx.request_repaint();
        });
    });
    None
}

fn mono(bold: bool, custom: &str) -> Option<Found> {
    if !custom.trim().is_empty() {
        return custom_face(custom, bold);
    }
    if let Some(p) = std::env::var_os(if bold { "REFINER_FONT_BOLD" } else { "REFINER_FONT" }) {
        let path = PathBuf::from(p);
        if path.is_file() {
            return Some(Found { path, index: 0 });
        }
    }
    #[cfg(target_os = "macos")]
    {
        first_file(&[("/System/Library/Fonts/Menlo.ttc", if bold { 1 } else { 0 })])
    }
    #[cfg(windows)]
    {
        if bold {
            first_file(&[(r"C:\Windows\Fonts\CascadiaMono.ttf", 0), (r"C:\Windows\Fonts\consolab.ttf", 0)])
        } else {
            first_file(&[(r"C:\Windows\Fonts\CascadiaMono.ttf", 0), (r"C:\Windows\Fonts\consola.ttf", 0)])
        }
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let _ = first_file;
        fc_match(if bold { "monospace:bold" } else { "monospace" })
    }
}

fn ui_font() -> Option<Found> {
    #[cfg(target_os = "macos")]
    {
        first_file(&[("/System/Library/Fonts/SFNS.ttf", 0), ("/System/Library/Fonts/Helvetica.ttc", 0)])
    }
    #[cfg(windows)]
    {
        first_file(&[(r"C:\Windows\Fonts\segoeui.ttf", 0)])
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        fc_match("sans-serif")
    }
}

fn load(f: &Found) -> Option<FontData> {
    let bytes = std::fs::read(&f.path).ok()?;
    let mut data = FontData::from_owned(bytes);
    data.index = f.index;
    Some(data)
}

fn shellexpand_home(s: &str) -> String {
    match (s.strip_prefix("~/"), std::env::var("HOME")) {
        (Some(rest), Ok(home)) => format!("{home}/{rest}"),
        _ => s.to_owned(),
    }
}

/// Installs the fonts; `custom` is the settings' font (a family or a file),
/// empty for the system's monospace.
pub fn install(ctx: &egui::Context, custom: &str) {
    let mut defs = FontDefinitions::default();
    let default_mono = defs.families.get(&FontFamily::Monospace).cloned().unwrap_or_default();

    let regular = mono(false, custom).and_then(|f| load(&f));
    let bold_found = mono(true, custom);
    // fc-match falls back to the regular file when there is no bold face.
    let bold = bold_found.and_then(|f| load(&f));

    if let Some(data) = regular {
        defs.font_data.insert("mono".into(), Arc::new(data));
        defs.families.entry(FontFamily::Monospace).or_default().insert(0, "mono".into());
    }
    let mut bold_family = default_mono.clone();
    match bold {
        Some(data) => {
            defs.font_data.insert(MONO_BOLD.into(), Arc::new(data));
            bold_family.insert(0, MONO_BOLD.into());
        }
        None => bold_family = defs.families[&FontFamily::Monospace].clone(),
    }
    defs.families.insert(FontFamily::Name(MONO_BOLD.into()), bold_family);

    if let Some(data) = ui_font().and_then(|f| load(&f)) {
        defs.font_data.insert("ui".into(), Arc::new(data));
        defs.families.entry(FontFamily::Proportional).or_default().insert(0, "ui".into());
    }
    ctx.set_fonts(defs);
}
