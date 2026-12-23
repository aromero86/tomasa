# Panes

Each worktree is a workspace: a strip of columns that scrolls sideways. Opening
a pane adds a column next to the focused one instead of squeezing the rest.
Each column keeps its width, and the view scrolls so the focused pane is fully
on screen. Badges at the edges (`‹2`, `1›`) count the panes out of view.

![A strip of panes that goes past the edge of the window](img/strip.webp)

A pane is a terminal (run anything: `claude`, `nvim`, `lazygit`, a server) or a
[browser](browser.md). Its title is the program running in it, unless you name
it yourself: double-click the header, or `Mod+E`.

Switching worktrees doesn't stop anything. A dot in the sidebar marks the ones
whose terminals printed something you haven't seen.

## Finding things

`Mod+Space` lists every pane in every worktree of every repo. Type to filter,
Enter to go there.

![Jumping to any pane from anywhere](img/picker.webp)

## Shortcuts

`Mod` is `Ctrl+Shift` (`Cmd` on macOS). You can make it `Ctrl+Alt` or `Alt` in
the settings. `Mod2` is Mod plus one more key: `Alt`, or `Shift` if Mod already
has `Alt`.

The app reads its shortcuts before the pane does, so they work inside any
program. Terminals can't tell `Ctrl+Shift+letter` from `Ctrl+letter`, so no
program loses a key it uses.

| Keys | Action |
|-|-|
| `Mod+Enter` / `Mod+T` | New pane, right of the focused one |
| `Mod+W` | Close the pane |
| `Mod+E` | Rename the pane |
| `Mod+←→` / `Mod+H L` | Focus the pane on the left / right |
| `Mod+Home` / `Mod+End` | Focus the first / last pane |
| `Alt+1…9` | Focus pane n |
| `Mod2+←→` | Move the column along the strip |
| `Mod+R` | Next width: ⅓ → ½ → ⅔ → full |
| `Mod+-` / `Mod++` | 10 % narrower / wider (or drag the right edge) |
| `Mod+F` | Maximize the column, and back |
| `Mod+↑↓` / `Mod+J K` / `Alt+↑↓` | Previous / next worktree |
| `Mod+1…9` | Worktree n |
| `Mod+N` | New worktree |
| `Mod+Space` / `Mod+P` | Find a pane in any worktree |
| `Mod+O` | Open the worktree's page in a browser pane |
| `Mod+B` | Compact sidebar |
| `Mod+C` / `Mod+V` | Copy the selection / paste |
| `Shift+PgUp PgDn`, wheel | Scrollback (5,000 lines per terminal) |
| `Mod2++` `Mod2+-` `Mod2+0` | Font size |
| `Mod+,` | Settings |

Every shortcut can be changed in the settings: click one and press the new
combination.
