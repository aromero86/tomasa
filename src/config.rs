//! `config.toml`: theme, font, history and every shortcut. Written by the
//! settings window, editable by hand, and reloaded when it changes on disk.

use std::collections::BTreeMap;
use std::path::PathBuf;

use eframe::egui::{self, Key, Modifiers};
use serde::{Deserialize, Serialize};

use crate::theme::Palette;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// `omarchy` (follow Omarchy's current theme), a theme's name, or `custom`.
    pub theme: String,
    pub font_size: f32,
    /// A font family (`JetBrains Mono`) or a `.ttf`/`.otf` file; empty for the
    /// system's monospace.
    pub font: String,
    /// Lines of history each terminal keeps.
    pub scrollback: usize,
    /// The cursor, until a program asks for another: `bar`, `block` or
    /// `underline`.
    pub cursor: String,
    /// Pixels between panes, and around them.
    pub gap: f32,
    /// The rail narrowed to a strip of icons.
    pub sidebar_compact: bool,
    /// What `mod` stands for in the shortcuts: `ctrl+shift`, `alt`,
    /// `ctrl+alt`, or `super` (cmd, on macOS).
    pub modifier: String,
    /// Action → shortcuts, e.g. `focus_left = ["mod+left", "mod+h"]`.
    /// `mod` is ctrl+shift (cmd on macOS); `1..9` stands for every digit.
    pub keys: BTreeMap<String, Vec<String>>,
    /// The `custom` theme, in Omarchy's `colors.toml` names.
    pub custom: Palette,
}

impl Default for Config {
    fn default() -> Self {
        let theme = if crate::theme::omarchy_current().is_some() { crate::theme::OMARCHY } else { "tokyo-night" };
        let custom = crate::theme::parse_palette(crate::theme::BUILTIN[0].1);
        Self {
            theme: theme.into(),
            font_size: 14.0,
            font: String::new(),
            scrollback: 5_000,
            cursor: "bar".into(),
            gap: 5.0,
            sidebar_compact: false,
            modifier: if cfg!(target_os = "macos") { "super" } else { "ctrl+shift" }.into(),
            keys: Action::ALL.iter().map(|a| (a.id().to_owned(), a.defaults().iter().map(|s| (*s).to_owned()).collect())).collect(),
            custom,
        }
    }
}

pub fn config_dir() -> Option<PathBuf> {
    let base = if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from)
    } else if cfg!(target_os = "macos") {
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Application Support"))
    } else {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
    }?;
    let dir = base.join("tomasa");
    // Its name before it was tomasa: the user's settings and repos move over.
    let old = base.join("refiner-desktop");
    if !dir.exists() && old.is_dir() {
        let _ = std::fs::rename(&old, &dir);
    }
    Some(dir)
}

pub fn config_file() -> Option<PathBuf> {
    config_dir().map(|d| d.join("config.toml"))
}

/// Where the user's own themes go, one `colors.toml`-style file each.
pub fn themes_dir() -> Option<PathBuf> {
    config_dir().map(|d| d.join("themes"))
}

const HEADER: &str = "\
# tomasa — reloaded as soon as it is saved.
#
# theme: \"omarchy\" follows Omarchy's current theme; or the name of a theme
#   (built in, in ~/.config/omarchy/themes, or a <name>.toml in the themes
#   folder next to this file); or \"custom\", the [custom] palette below.
# keys: `mod` is ctrl+shift (cmd on macOS). Keys: a-z, 0-9, 1..9 (any digit),
#   left right up down home end pageup pagedown enter space tab escape
#   backspace delete minus plus equals comma period slash f1-f12.

";

impl Config {
    /// The file's config, missing actions filled in with their defaults.
    pub fn load() -> (Config, Option<String>) {
        let Some(file) = config_file() else { return (Config::default(), None) };
        let text = match std::fs::read_to_string(&file) {
            Ok(t) => t,
            Err(_) => return (Config::default(), None),
        };
        match toml::from_str::<Config>(&text) {
            Ok(mut c) => {
                // Lists left as the old defaults move to the new ones.
                for (id, old) in OLD_DEFAULTS {
                    if c.keys.get(*id).is_some_and(|l| l.iter().map(String::as_str).eq(old.iter().copied())) {
                        c.keys.remove(*id);
                    }
                }
                for a in Action::ALL {
                    c.keys
                        .entry(a.id().to_owned())
                        .or_insert_with(|| a.defaults().iter().map(|s| (*s).to_owned()).collect());
                }
                c.sanitize();
                (c, None)
            }
            Err(e) => (Config::default(), Some(format!("config.toml: {}", e.message()))),
        }
    }

    /// Values typed by hand into config.toml kept to what the app can draw:
    /// a font of size 0 would make terminals of endless columns.
    fn sanitize(&mut self) {
        let fix = |v: f32, lo: f32, hi: f32, default: f32| if v.is_finite() { v.clamp(lo, hi) } else { default };
        self.font_size = fix(self.font_size, 8.0, 32.0, 14.0);
        self.gap = fix(self.gap, 0.0, 24.0, 5.0);
        self.scrollback = self.scrollback.clamp(100, 100_000);
        if !matches!(self.cursor.as_str(), "bar" | "block" | "underline") {
            self.cursor = "bar".into();
        }
    }

    pub fn save(&self) -> Result<(), String> {
        let file = config_file().ok_or("no config dir")?;
        if let Some(dir) = file.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let body = toml::to_string_pretty(self).map_err(|e| e.to_string())?;
        let tmp = file.with_extension("tmp");
        std::fs::write(&tmp, format!("{HEADER}{body}")).map_err(|e| e.to_string())?;
        std::fs::rename(tmp, file).map_err(|e| e.to_string())
    }

    pub fn bindings(&self, a: Action) -> Vec<Binding> {
        self.keys.get(a.id()).map(|v| v.iter().filter_map(|s| Binding::parse(s)).collect()).unwrap_or_default()
    }
}

/// Defaults of earlier versions, to replace where a config still has them.
const OLD_DEFAULTS: &[(&str, &[&str])] = &[
    ("move_left", &["mod+alt+left", "mod+alt+h"]),
    ("move_right", &["mod+alt+right", "mod+alt+l"]),
    ("font_bigger", &["mod+alt+plus", "mod+alt+equals", "mod+alt+bracketright"]),
    ("font_smaller", &["mod+alt+minus", "mod+alt+slash"]),
    ("font_reset", &["mod+alt+0"]),
];

// ----------------------------------------------------------- the mod key

const CTRL: u8 = 1;
const SHIFT: u8 = 2;
const ALT: u8 = 4;
const CMD: u8 = 8;

/// The choices for `mod`: the config's word and how the settings show it.
/// egui does not see the super key outside macOS, and Hyprland, GNOME or
/// Windows keep most of its combinations anyway.
pub const MODIFIERS: &[(&str, &str)] = if cfg!(target_os = "macos") {
    &[("super", "⌘"), ("ctrl+alt", "⌃⌥"), ("alt", "⌥"), ("ctrl+shift", "⌃⇧")]
} else {
    &[("ctrl+shift", "Ctrl+Shift"), ("ctrl+alt", "Ctrl+Alt"), ("alt", "Alt")]
};

static MOD: std::sync::atomic::AtomicU8 =
    std::sync::atomic::AtomicU8::new(if cfg!(target_os = "macos") { CMD } else { CTRL | SHIFT });

fn bits_of(name: &str) -> u8 {
    name.split('+').fold(0, |b, part| match part.trim() {
        "ctrl" => b | CTRL,
        "shift" => b | SHIFT,
        "alt" => b | ALT,
        "super" | "cmd" => b | CMD,
        _ => b,
    })
}

/// Makes `mod` in every shortcut stand for this (one of `MODIFIERS`).
pub fn set_modifier(name: &str) {
    let b = bits_of(name);
    if b != 0 {
        MOD.store(b, std::sync::atomic::Ordering::Relaxed);
    }
}

fn mod_bits() -> u8 {
    MOD.load(std::sync::atomic::Ordering::Relaxed)
}

/// `mod2`: mod and one key more, for the second layer (moving a pane rather
/// than the focus).
fn mod2(m: u8) -> u8 {
    if m & ALT == 0 { m | ALT } else { m | SHIFT }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Action {
    NewPane,
    ClosePane,
    RenamePane,
    FocusLeft,
    FocusRight,
    FocusFirst,
    FocusLast,
    FocusPaneN,
    MoveLeft,
    MoveRight,
    CycleWidth,
    Narrower,
    Wider,
    Maximize,
    Picker,
    NextWorktree,
    PrevWorktree,
    WorktreeN,
    NewWorktree,
    Copy,
    Paste,
    FontBigger,
    FontSmaller,
    FontReset,
    Settings,
    ToggleSidebar,
    OpenBrowser,
}

impl Action {
    pub const ALL: [Action; 27] = [
        Action::NewPane,
        Action::RenamePane,
        Action::ClosePane,
        Action::FocusLeft,
        Action::FocusRight,
        Action::FocusFirst,
        Action::FocusLast,
        Action::FocusPaneN,
        Action::MoveLeft,
        Action::MoveRight,
        Action::CycleWidth,
        Action::Narrower,
        Action::Wider,
        Action::Maximize,
        Action::Picker,
        Action::NextWorktree,
        Action::PrevWorktree,
        Action::WorktreeN,
        Action::NewWorktree,
        Action::Copy,
        Action::Paste,
        Action::FontBigger,
        Action::FontSmaller,
        Action::FontReset,
        Action::Settings,
        Action::ToggleSidebar,
        Action::OpenBrowser,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Action::NewPane => "new_pane",
            Action::RenamePane => "rename_pane",
            Action::ClosePane => "close_pane",
            Action::FocusLeft => "focus_left",
            Action::FocusRight => "focus_right",
            Action::FocusFirst => "focus_first",
            Action::FocusLast => "focus_last",
            Action::FocusPaneN => "focus_pane_n",
            Action::MoveLeft => "move_left",
            Action::MoveRight => "move_right",
            Action::CycleWidth => "cycle_width",
            Action::Narrower => "narrower",
            Action::Wider => "wider",
            Action::Maximize => "maximize",
            Action::Picker => "picker",
            Action::NextWorktree => "next_worktree",
            Action::PrevWorktree => "prev_worktree",
            Action::WorktreeN => "worktree_n",
            Action::NewWorktree => "new_worktree",
            Action::Copy => "copy",
            Action::Paste => "paste",
            Action::FontBigger => "font_bigger",
            Action::FontSmaller => "font_smaller",
            Action::FontReset => "font_reset",
            Action::Settings => "settings",
            Action::ToggleSidebar => "toggle_sidebar",
            Action::OpenBrowser => "open_browser",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Action::NewPane => "Panel nuevo",
            Action::RenamePane => "Renombrar el panel",
            Action::ClosePane => "Cerrar el panel",
            Action::FocusLeft => "Foco al panel de la izquierda",
            Action::FocusRight => "Foco al panel de la derecha",
            Action::FocusFirst => "Foco al primer panel",
            Action::FocusLast => "Foco al último panel",
            Action::FocusPaneN => "Ir al panel n",
            Action::MoveLeft => "Mover el panel a la izquierda",
            Action::MoveRight => "Mover el panel a la derecha",
            Action::CycleWidth => "Ancho siguiente (⅓ ½ ⅔ completo)",
            Action::Narrower => "Estrechar",
            Action::Wider => "Ensanchar",
            Action::Maximize => "Maximizar el panel",
            Action::Picker => "Buscar un panel",
            Action::NextWorktree => "Worktree siguiente",
            Action::PrevWorktree => "Worktree anterior",
            Action::WorktreeN => "Ir al worktree n",
            Action::NewWorktree => "Worktree nuevo",
            Action::Copy => "Copiar la selección",
            Action::Paste => "Pegar",
            Action::FontBigger => "Letra más grande",
            Action::FontSmaller => "Letra más pequeña",
            Action::FontReset => "Letra al tamaño por defecto",
            Action::Settings => "Ajustes",
            Action::ToggleSidebar => "Barra lateral compacta",
            Action::OpenBrowser => "Navegador con la página del worktree",
        }
    }

    pub fn defaults(self) -> &'static [&'static str] {
        // With shift held a layout turns `-` and `+` into other keys: on a
        // Spanish keyboard they arrive as the US keys in their place, / and ].
        match self {
            Action::NewPane => &["mod+enter", "mod+t"],
            Action::RenamePane => &["mod+e"],
            Action::ClosePane => &["mod+w"],
            Action::FocusLeft => &["mod+left", "mod+h"],
            Action::FocusRight => &["mod+right", "mod+l"],
            Action::FocusFirst => &["mod+home"],
            Action::FocusLast => &["mod+end"],
            Action::FocusPaneN => &["alt+1..9"],
            Action::MoveLeft => &["mod2+left", "mod2+h"],
            Action::MoveRight => &["mod2+right", "mod2+l"],
            Action::CycleWidth => &["mod+r"],
            Action::Narrower => &["mod+minus", "mod+slash"],
            Action::Wider => &["mod+plus", "mod+equals", "mod+bracketright"],
            Action::Maximize => &["mod+f"],
            Action::Picker => &["mod+space", "mod+p"],
            Action::NextWorktree => &["mod+down", "mod+j", "mod+pagedown", "alt+down"],
            Action::PrevWorktree => &["mod+up", "mod+k", "mod+pageup", "alt+up"],
            Action::WorktreeN => &["mod+1..9"],
            Action::NewWorktree => &["mod+n"],
            Action::Copy => &["mod+c"],
            Action::Paste => &["mod+v"],
            Action::FontBigger => &["mod2+plus", "mod2+equals", "mod2+bracketright"],
            Action::FontSmaller => &["mod2+minus", "mod2+slash"],
            Action::FontReset => &["mod2+0"],
            Action::Settings => &["mod+comma"],
            Action::ToggleSidebar => &["mod+b"],
            Action::OpenBrowser => &["mod+o"],
        }
    }

    /// The groups the settings show the shortcuts in.
    pub const GROUPS: [(&'static str, &'static [Action]); 7] = [
        ("Paneles", &[Action::NewPane, Action::ClosePane, Action::RenamePane, Action::Picker]),
        ("Moverse entre paneles", &[Action::FocusLeft, Action::FocusRight, Action::FocusFirst, Action::FocusLast, Action::FocusPaneN]),
        ("Colocar y dimensionar", &[Action::MoveLeft, Action::MoveRight, Action::CycleWidth, Action::Narrower, Action::Wider, Action::Maximize]),
        ("Worktrees", &[Action::PrevWorktree, Action::NextWorktree, Action::WorktreeN, Action::NewWorktree, Action::OpenBrowser]),
        ("Portapapeles", &[Action::Copy, Action::Paste]),
        ("Tamaño de letra", &[Action::FontBigger, Action::FontSmaller, Action::FontReset]),
        ("Aplicación", &[Action::Settings, Action::ToggleSidebar]),
    ];

    /// Actions whose shortcut stands for nine: `1..9`.
    pub fn takes_digit(self) -> bool {
        matches!(self, Action::FocusPaneN | Action::WorktreeN)
    }
}

/// A shortcut: modifiers and a key, or any digit 1-9.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Binding {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    /// Cmd on macOS, the super/logo key elsewhere.
    pub cmd: bool,
    pub key: Option<Key>,
}

const KEY_NAMES: &[(&str, Key)] = &[
    ("left", Key::ArrowLeft),
    ("right", Key::ArrowRight),
    ("up", Key::ArrowUp),
    ("down", Key::ArrowDown),
    ("home", Key::Home),
    ("end", Key::End),
    ("pageup", Key::PageUp),
    ("pagedown", Key::PageDown),
    ("enter", Key::Enter),
    ("space", Key::Space),
    ("tab", Key::Tab),
    ("escape", Key::Escape),
    ("backspace", Key::Backspace),
    ("delete", Key::Delete),
    ("insert", Key::Insert),
    ("minus", Key::Minus),
    ("plus", Key::Plus),
    ("equals", Key::Equals),
    ("comma", Key::Comma),
    ("period", Key::Period),
    ("slash", Key::Slash),
    ("backslash", Key::Backslash),
    ("semicolon", Key::Semicolon),
    ("quote", Key::Quote),
    ("backtick", Key::Backtick),
    ("bracketleft", Key::OpenBracket),
    ("bracketright", Key::CloseBracket),
];

pub fn key_name(key: Key) -> String {
    if let Some((n, _)) = KEY_NAMES.iter().find(|(_, k)| *k == key) {
        return (*n).to_owned();
    }
    key.name().to_lowercase()
}

fn key_from_name(name: &str) -> Option<Key> {
    if let Some((_, k)) = KEY_NAMES.iter().find(|(n, _)| *n == name) {
        return Some(*k);
    }
    // Letters, digits and f1-f12 by egui's own names.
    Key::from_name(&name.to_uppercase()).or_else(|| Key::from_name(name))
}

impl Binding {
    /// `mod+left`, `mod2+h`, `ctrl+shift+t`, `alt+1..9`.
    pub fn parse(s: &str) -> Option<Binding> {
        Self::parse_with(s, mod_bits())
    }

    fn parse_with(s: &str, m: u8) -> Option<Binding> {
        let mut bits = 0;
        let parts: Vec<String> = s.split('+').map(|p| p.trim().to_lowercase()).collect();
        let (last, mods) = parts.split_last()?;
        for part in mods {
            bits |= match part.as_str() {
                "mod" => m,
                "mod2" => mod2(m),
                "ctrl" | "control" => CTRL,
                "shift" => SHIFT,
                "alt" | "option" => ALT,
                "cmd" | "super" | "meta" => CMD,
                "" => 0,
                _ => return None,
            };
        }
        let key = if last == "1..9" { None } else { Some(key_from_name(last)?) };
        Some(Binding { ctrl: bits & CTRL != 0, shift: bits & SHIFT != 0, alt: bits & ALT != 0, cmd: bits & CMD != 0, key })
    }

    fn bits(&self) -> u8 {
        (self.ctrl as u8 * CTRL) | (self.shift as u8 * SHIFT) | (self.alt as u8 * ALT) | (self.cmd as u8 * CMD)
    }

    /// Back to the config's spelling, with `mod` where it applies.
    pub fn format(&self) -> String {
        self.format_with(mod_bits())
    }

    fn format_with(&self, m: u8) -> String {
        let mut parts: Vec<&str> = Vec::new();
        let mut rest = self.bits();
        if rest & m == m {
            parts.push("mod");
            rest &= !m;
        }
        for (bit, name) in [(CTRL, "ctrl"), (SHIFT, "shift"), (ALT, "alt"), (CMD, "super")] {
            if rest & bit != 0 {
                parts.push(name);
            }
        }
        let key = self.key.map(key_name).unwrap_or_else(|| "1..9".into());
        parts.push(&key);
        parts.join("+")
    }

    /// How the settings show it: `Ctrl+Shift+←`.
    pub fn pretty(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if self.ctrl {
            parts.push("Ctrl".into());
        }
        if self.shift {
            parts.push("Shift".into());
        }
        if self.alt {
            parts.push(if cfg!(target_os = "macos") { "⌥".into() } else { "Alt".into() });
        }
        if self.cmd {
            parts.push(if cfg!(target_os = "macos") { "⌘".into() } else { "Super".into() });
        }
        parts.push(match self.key {
            None => "1…9".into(),
            Some(Key::ArrowLeft) => "←".into(),
            Some(Key::ArrowRight) => "→".into(),
            Some(Key::ArrowUp) => "↑".into(),
            Some(Key::ArrowDown) => "↓".into(),
            Some(Key::CloseBracket) => "]".into(),
            Some(Key::OpenBracket) => "[".into(),
            Some(k) => k.symbol_or_name().to_owned(),
        });
        parts.join("+")
    }

    fn mods_match(&self, m: Modifiers) -> bool {
        m.ctrl == self.ctrl && m.shift == self.shift && m.alt == self.alt && m.mac_cmd == (self.cmd && cfg!(target_os = "macos"))
    }

    /// Takes this shortcut's key presses out of the frame's input. For `1..9`,
    /// returns which digit (1-based); otherwise 1 when pressed.
    pub fn take(&self, ctx: &egui::Context) -> Option<usize> {
        const DIGITS: [Key; 9] = [Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5, Key::Num6, Key::Num7, Key::Num8, Key::Num9];
        ctx.input_mut(|i| {
            let mut hit = None;
            i.events.retain(|e| {
                let egui::Event::Key { key, physical_key, pressed, modifiers, .. } = e else { return true };
                if !self.mods_match(*modifiers) {
                    return true;
                }
                // The key by name, or by its place when shift made the layout
                // send something else (`!` for 1, `;` for `,` on some layouts).
                let is = |want: Key| *key == want || (*physical_key == Some(want) && !is_letter(*key));
                let matched = match self.key {
                    Some(want) => is(want).then_some(1),
                    None => DIGITS.iter().position(|d| is(*d)).map(|n| n + 1),
                };
                match matched {
                    Some(n) => {
                        if *pressed {
                            hit = Some(n);
                        }
                        false
                    }
                    None => true,
                }
            });
            hit
        })
    }
}

fn is_letter(k: Key) -> bool {
    let n = k.name();
    n.len() == 1 && n.chars().all(|c| c.is_ascii_alphabetic())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bindings_round_trip() {
        let m = CTRL | SHIFT;
        for s in ["mod+left", "mod+alt+h", "alt+1..9", "ctrl+t", "mod+bracketright", "mod+f5", "shift+pageup"] {
            let b = Binding::parse_with(s, m).unwrap_or_else(|| panic!("{s}"));
            assert_eq!(b.format_with(m), s, "{s}");
        }
        assert!(Binding::parse_with("mod+nonsense", m).is_none());
        assert!(Binding::parse_with("hyper+a", m).is_none());
    }

    #[test]
    fn mod_follows_the_chosen_key() {
        let alt = Binding::parse_with("mod+h", ALT).unwrap();
        assert!(alt.alt && !alt.ctrl && !alt.shift);
        // mod2 adds a key mod does not have.
        let moved = Binding::parse_with("mod2+h", ALT).unwrap();
        assert!(moved.alt && moved.shift && !moved.ctrl);
        assert_eq!(moved.format_with(ALT), "mod+shift+h");
        let moved = Binding::parse_with("mod2+h", CTRL | SHIFT).unwrap();
        assert!(moved.alt && moved.ctrl && moved.shift);
    }

    #[test]
    fn defaults_do_not_collide() {
        for m in [CTRL | SHIFT, CTRL | ALT, CMD] {
            let mut seen = std::collections::HashMap::new();
            for a in Action::ALL {
                for s in a.defaults() {
                    let f = Binding::parse_with(s, m).unwrap().format_with(m);
                    if let Some(other) = seen.insert(f.clone(), a) {
                        assert_eq!(other, a, "{f} with mod {m}");
                    }
                }
            }
        }
    }

    #[test]
    fn every_action_is_in_one_group() {
        for a in Action::ALL {
            let n = Action::GROUPS.iter().filter(|(_, g)| g.contains(&a)).count();
            assert_eq!(n, 1, "{a:?}");
        }
    }

    #[test]
    fn config_round_trips_through_toml() {
        let c = Config::default();
        let text = toml::to_string_pretty(&c).unwrap();
        let back: Config = toml::from_str(&text).unwrap();
        assert_eq!(back, c);
    }
}
