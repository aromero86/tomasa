# Settings and themes

`Mod+,` (or "Ajustes" at the bottom of the sidebar) opens the settings: theme,
font, gap between panes, scrollback, cursor shape (bar, block or underline),
the Mod key, and every shortcut grouped by what it does. Click a shortcut and press the new combination; × removes it.

Programs can still change the cursor while they run, as nvim does in insert
mode; the setting is the shape they go back to.

They're saved in `config.toml`:

| System | Folder |
|-|-|
| Linux | `~/.config/tomasa/` |
| macOS | `~/Library/Application Support/tomasa/` |
| Windows | `%APPDATA%\tomasa\` |

You can edit it by hand: tomasa reloads it as soon as it's saved. If the file
doesn't parse, tomasa leaves it alone, says so, and keeps your last good
settings.

## Themes

Themes use [Omarchy](https://github.com/basecamp/omarchy)'s `colors.toml`
format (`accent`, `background`, `foreground`, the ANSI colors…):

- `omarchy` follows your current Omarchy theme, live;
- ten built in: tokyo-night, catppuccin, gruvbox, kanagawa, everforest, nord,
  matte-black, rose-pine, catppuccin-latte and flexoki-light,
  plus the themes you have installed in Omarchy;
- your own: a `<name>.toml` in the `themes/` folder next to `config.toml`;
- `custom`, edited color by color in the settings.

## Font

Pick any installed monospace font from the list. The default is the system's
(`fc-match monospace`, Menlo, Cascadia). The `REFINER_FONT` and
`REFINER_FONT_BOLD` variables point at font files directly.
