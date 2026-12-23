//! Colours, from palettes in Omarchy's `colors.toml` format: the theme that
//! follows Omarchy's current one, the built-in ones, the user's, and a custom
//! one edited in the settings. The UI and the terminals' 256-colour palette
//! are both derived from it, the terminals the way Omarchy themes alacritty.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use alacritty_terminal::vte::ansi::NamedColor;
use eframe::egui::Color32;

/// A palette as Omarchy writes it: names to `#rrggbb`, plus `mode`.
pub type Palette = BTreeMap<String, String>;

/// The colour names a palette has, grouped as the settings show them.
pub const PALETTE_GROUPS: &[(&str, &[&str])] = &[
    ("Base", &["accent", "background", "foreground", "selection", "muted"]),
    ("Fondos", &["dark_background", "darker_background", "lighter_background"]),
    ("Texto", &["dark_foreground", "light_foreground", "bright_foreground"]),
    ("Colores", &["red", "green", "yellow", "orange", "blue", "magenta", "cyan", "brown"]),
    ("Brillantes", &["bright_red", "bright_green", "bright_yellow", "bright_blue", "bright_magenta", "bright_cyan"]),
];

pub const BUILTIN: &[(&str, &str)] = &[
    ("tokyo-night", include_str!("../themes/tokyo-night.toml")),
    ("catppuccin", include_str!("../themes/catppuccin.toml")),
    ("gruvbox", include_str!("../themes/gruvbox.toml")),
    ("kanagawa", include_str!("../themes/kanagawa.toml")),
    ("everforest", include_str!("../themes/everforest.toml")),
    ("nord", include_str!("../themes/nord.toml")),
    ("matte-black", include_str!("../themes/matte-black.toml")),
    ("catppuccin-latte", include_str!("../themes/catppuccin-latte.toml")),
    ("rose-pine", include_str!("../themes/rose-pine.toml")),
    ("flexoki-light", include_str!("../themes/flexoki-light.toml")),
];

/// The theme name that follows Omarchy's current theme.
pub const OMARCHY: &str = "omarchy";
pub const CUSTOM: &str = "custom";

pub struct Theme {
    pub dark: bool,
    pub bg: Color32,
    pub fg: Color32,
    pub cursor: Color32,
    pub selection: Color32,
    /// The rails around the terminals.
    pub panel: Color32,
    pub panel_hover: Color32,
    pub panel_active: Color32,
    pub border: Color32,
    pub muted: Color32,
    pub accent: Color32,
    pub danger: Color32,
    pub ansi: [Color32; 16],
}

static THEME: RwLock<Option<Arc<Theme>>> = RwLock::new(None);

pub fn parse_hex(s: &str) -> Option<Color32> {
    let h = s.trim().trim_start_matches('#');
    if h.len() != 6 {
        return None;
    }
    let v = u32::from_str_radix(h, 16).ok()?;
    Some(Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8))
}

pub fn to_hex(c: Color32) -> String {
    format!("#{:02x}{:02x}{:02x}", c.r(), c.g(), c.b())
}

/// The palette with every colour the settings show: the ones `p` leaves out
/// are derived from those it has, as the theme draws them.
pub fn complete(p: &Palette) -> Palette {
    let dark = p.get("mode").map(|m| m != "light").unwrap_or(true);
    let c = |k: &str| p.get(k).and_then(|v| parse_hex(v));
    let bg = c("background").unwrap_or(if dark { Color32::from_rgb(0x1a, 0x1b, 0x26) } else { Color32::from_rgb(0xf5, 0xf5, 0xf5) });
    let fg = c("foreground").unwrap_or(if dark { Color32::from_rgb(0xd0, 0xd0, 0xd0) } else { Color32::from_rgb(0x30, 0x30, 0x30) });
    let accent = c("accent").or(c("blue")).unwrap_or(fg);
    let dark_bg = c("dark_background").unwrap_or(mix(bg, Color32::BLACK, if dark { 0.25 } else { 0.04 }));
    let red = c("red").unwrap_or(Color32::from_rgb(0xe0, 0x6c, 0x75));
    let green = c("green").unwrap_or(Color32::from_rgb(0x98, 0xc3, 0x79));
    let yellow = c("yellow").unwrap_or(Color32::from_rgb(0xe5, 0xc0, 0x7b));
    let blue = c("blue").unwrap_or(accent);
    let magenta = c("magenta").unwrap_or(Color32::from_rgb(0xc6, 0x78, 0xdd));
    let cyan = c("cyan").unwrap_or(Color32::from_rgb(0x56, 0xb6, 0xc2));
    let orange = c("orange").unwrap_or(mix(red, yellow, 0.5));
    let bright_fg = c("bright_foreground").unwrap_or(fg);
    let toward = if dark { Color32::WHITE } else { Color32::BLACK };
    let b = |k: &str, base: Color32| c(k).unwrap_or(mix(base, toward, 0.15));
    let values = [
        ("accent", accent),
        ("background", bg),
        ("foreground", fg),
        ("selection", c("selection").unwrap_or(mix(bg, accent, 0.3))),
        ("muted", c("muted").unwrap_or(mix(bg, fg, 0.35))),
        ("dark_background", dark_bg),
        ("darker_background", c("darker_background").unwrap_or(mix(dark_bg, Color32::BLACK, 0.2))),
        ("lighter_background", c("lighter_background").unwrap_or(mix(bg, fg, 0.08))),
        ("dark_foreground", c("dark_foreground").unwrap_or(mix(fg, bg, 0.4))),
        ("light_foreground", c("light_foreground").unwrap_or(mix(fg, bright_fg, 0.5))),
        ("bright_foreground", bright_fg),
        ("red", red),
        ("green", green),
        ("yellow", yellow),
        ("orange", orange),
        ("blue", blue),
        ("magenta", magenta),
        ("cyan", cyan),
        ("brown", c("brown").unwrap_or(mix(orange, bg, 0.35))),
        ("bright_red", b("bright_red", red)),
        ("bright_green", b("bright_green", green)),
        ("bright_yellow", b("bright_yellow", yellow)),
        ("bright_blue", b("bright_blue", blue)),
        ("bright_magenta", b("bright_magenta", magenta)),
        ("bright_cyan", b("bright_cyan", cyan)),
    ];
    let mut out: Palette = values.iter().map(|(k, v)| ((*k).to_owned(), to_hex(*v))).collect();
    out.insert("mode".into(), if dark { "dark" } else { "light" }.into());
    out
}

fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgb(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()))
}

/// Reads a `colors.toml`: only `key = "value"` lines matter.
pub fn parse_palette(text: &str) -> Palette {
    let mut p = Palette::new();
    // `#` starts a comment but also every colour, so values are read up to
    // their closing quote rather than up to the first `#`.
    for line in text.lines() {
        let l = line.trim();
        if l.starts_with('#') || l.starts_with('[') {
            continue;
        }
        if let Some((k, v)) = l.split_once('=') {
            let v = v.trim();
            if let Some(v) = v.strip_prefix('"').and_then(|v| v.split_once('"')).map(|(v, _)| v) {
                p.insert(k.trim().to_owned(), v.to_owned());
            }
        }
    }
    p
}

impl Theme {
    pub fn get() -> Arc<Theme> {
        if let Some(t) = THEME.read().unwrap().as_ref() {
            return t.clone();
        }
        let t = Arc::new(Theme::from_palette(&parse_palette(BUILTIN[0].1)));
        *THEME.write().unwrap() = Some(t.clone());
        t
    }

    pub fn set(theme: Theme) {
        *THEME.write().unwrap() = Some(Arc::new(theme));
    }

    /// Every colour from the palette, those missing derived from the rest.
    pub fn from_palette(p: &Palette) -> Theme {
        let full = complete(p);
        let dark = full["mode"] != "light";
        let c = |k: &str| parse_hex(&full[k]).unwrap_or(Color32::GRAY);
        let (bg, fg, dark_bg, lighter_bg, red) = (c("background"), c("foreground"), c("dark_background"), c("lighter_background"), c("red"));
        Theme {
            dark,
            bg,
            fg,
            cursor: c("bright_foreground"),
            selection: c("selection"),
            panel: dark_bg,
            panel_hover: mix(dark_bg, lighter_bg, 0.6),
            panel_active: lighter_bg,
            border: mix(dark_bg, lighter_bg, 0.9),
            // Text that steps back, readable on both rails and terminals.
            muted: mix(c("dark_foreground"), c("muted"), 0.25),
            accent: c("accent"),
            danger: red,
            // As Omarchy themes alacritty: black is the background, bright
            // black the muted colour.
            ansi: [
                bg, red, c("green"), c("yellow"), c("blue"), c("magenta"), c("cyan"), fg,
                c("muted"), c("bright_red"), c("bright_green"), c("bright_yellow"),
                c("bright_blue"), c("bright_magenta"), c("bright_cyan"), c("bright_foreground"),
            ],
        }
    }

    /// Entry `i` of the xterm 256-colour palette.
    pub fn color_at(&self, i: usize) -> Color32 {
        match i {
            0..=15 => self.ansi[i],
            16..=231 => {
                let i = i - 16;
                let level = |v: usize| if v == 0 { 0 } else { (55 + v * 40) as u8 };
                Color32::from_rgb(level(i / 36), level((i / 6) % 6), level(i % 6))
            }
            232..=255 => {
                let v = (8 + (i - 232) * 10) as u8;
                Color32::from_rgb(v, v, v)
            }
            256 => self.fg,
            257 => self.bg,
            258 => self.cursor,
            _ => self.fg,
        }
    }

    pub fn named(&self, n: NamedColor) -> Color32 {
        let i = n as usize;
        match n {
            NamedColor::Foreground | NamedColor::BrightForeground => self.fg,
            NamedColor::Background => self.bg,
            NamedColor::Cursor => self.cursor,
            NamedColor::DimForeground => self.fg.gamma_multiply(0.66),
            _ if i < 16 => self.ansi[i],
            // The dim colours follow Cursor: DimBlack..DimWhite.
            _ if (259..267).contains(&i) => self.ansi[i - 259].gamma_multiply(0.66),
            _ => self.fg,
        }
    }
}

/// Where a theme the user can pick comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    Omarchy,
    Builtin,
    /// A `colors.toml` on disk: Omarchy's themes or our themes folder.
    File(PathBuf),
    Custom,
}

#[derive(Clone, Debug)]
pub struct ThemeEntry {
    pub name: String,
    pub source: Source,
    pub palette: Palette,
}

/// The `colors.toml` of Omarchy's current theme, when this is an Omarchy system.
pub fn omarchy_current() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    let p = PathBuf::from(home).join(".local/state/omarchy/current/theme/colors.toml");
    p.is_file().then_some(p)
}

fn palettes_in(dir: &Path, nested: bool) -> Vec<(String, PathBuf)> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut out: Vec<(String, PathBuf)> = rd
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            if nested {
                let file = path.join("colors.toml");
                file.is_file().then(|| (e.file_name().to_string_lossy().into_owned(), file))
            } else {
                let stem = path.file_stem()?.to_string_lossy().into_owned();
                (path.extension().is_some_and(|x| x == "toml")).then(|| (stem, path.clone()))
            }
        })
        .collect();
    out.sort();
    out
}

/// Every theme to pick from: Omarchy's current one, ours, Omarchy's installed
/// and the user's, and the custom one. A name appears once, the first time.
pub fn catalogue(themes_dir: Option<&Path>, custom: &Palette) -> Vec<ThemeEntry> {
    let mut out: Vec<ThemeEntry> = Vec::new();
    let push = |out: &mut Vec<ThemeEntry>, name: String, source: Source, palette: Palette| {
        if !out.iter().any(|e| e.name == name) {
            out.push(ThemeEntry { name, source, palette });
        }
    };
    if let Some(p) = omarchy_current() {
        push(&mut out, OMARCHY.into(), Source::Omarchy, parse_palette(&std::fs::read_to_string(p).unwrap_or_default()));
    }
    for (name, text) in BUILTIN {
        push(&mut out, (*name).into(), Source::Builtin, parse_palette(text));
    }
    let mut files = Vec::new();
    if let Some(d) = themes_dir {
        files.extend(palettes_in(d, false));
    }
    if let Some(home) = std::env::var_os("HOME") {
        let home = PathBuf::from(home);
        files.extend(palettes_in(&home.join(".config/omarchy/themes"), true));
    }
    files.extend(palettes_in(Path::new("/usr/share/omarchy/themes"), true));
    for (name, path) in files {
        let palette = parse_palette(&std::fs::read_to_string(&path).unwrap_or_default());
        push(&mut out, name, Source::File(path), palette);
    }
    push(&mut out, CUSTOM.into(), Source::Custom, custom.clone());
    out
}

/// The palette for a theme name; falls back to the first built-in.
pub fn resolve(name: &str, themes_dir: Option<&Path>, custom: &Palette) -> Palette {
    if name == CUSTOM {
        return custom.clone();
    }
    catalogue(themes_dir, custom)
        .into_iter()
        .find(|e| e.name == name)
        .map(|e| e.palette)
        .unwrap_or_else(|| parse_palette(BUILTIN[0].1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_an_omarchy_palette() {
        let p = parse_palette("mode = \"dark\"\n# a comment\naccent = \"#7aa2f7\" # trailing\n");
        assert_eq!(p.get("accent").map(String::as_str), Some("#7aa2f7"));
        assert_eq!(p.get("mode").map(String::as_str), Some("dark"));
        let t = Theme::from_palette(&p);
        assert_eq!(t.accent, Color32::from_rgb(0x7a, 0xa2, 0xf7));
        assert!(t.dark);
    }

    #[test]
    fn complete_fills_every_colour_the_settings_show() {
        let full = complete(&Palette::new());
        for (_, keys) in PALETTE_GROUPS {
            for k in *keys {
                assert!(full.contains_key(*k), "{k}");
            }
        }
    }

    #[test]
    fn every_builtin_has_the_core_colours() {
        for (name, text) in BUILTIN {
            let p = parse_palette(text);
            for k in ["background", "foreground", "accent", "red", "bright_blue"] {
                assert!(p.contains_key(k), "{name} has no {k}");
            }
        }
    }
}
