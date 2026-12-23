//! Colours for the UI and the terminals' 256-colour palette.

use std::sync::OnceLock;

use alacritty_terminal::vte::ansi::NamedColor;
use eframe::egui::Color32;

pub struct Theme {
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

const fn hex(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

static THEME: OnceLock<Theme> = OnceLock::new();

impl Theme {
    pub fn get() -> &'static Theme {
        THEME.get_or_init(|| Theme {
            bg: hex(0x111113),
            fg: hex(0xd6d6da),
            cursor: hex(0xe8b45a),
            selection: hex(0x3a3d4a),
            panel: hex(0x18181b),
            panel_hover: hex(0x222226),
            panel_active: hex(0x2a2a30),
            border: hex(0x26262b),
            muted: hex(0x7c7c86),
            accent: hex(0xe8b45a),
            danger: hex(0xe06c6c),
            ansi: [
                hex(0x1f1f23), hex(0xe06c6c), hex(0x8cc570), hex(0xe8b45a),
                hex(0x6fa8e8), hex(0xc38be0), hex(0x5ec4c4), hex(0xc8c8cc),
                hex(0x55555e), hex(0xf08a8a), hex(0xa8dc8c), hex(0xf2cc80),
                hex(0x94c0f0), hex(0xd8a8f0), hex(0x80dcdc), hex(0xf4f4f6),
            ],
        })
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
