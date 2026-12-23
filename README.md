# tomasa

**Worktrees on autopilot.** tomasa creates a git worktree per task, sets it up
the way your repo needs, and gives each one its own row of terminals. Hop
between repos and branches with a keystroke; everything you left running keeps
running.

![tomasa: a worktree with lazygit and its dev server's page side by side](docs/img/hero.webp)

## Why

Working on three things at once with git worktrees is great until you do the
chores by hand: `git worktree add`, copy `.env`, `bun install`, pick a free
port, open a terminal for the server, another for git, another for the agent…
then do it again for the next branch, and remember which terminal belongs to
which.

tomasa does the chores and keeps the terminals where they belong:

- **New worktree, ready to work.** Type a branch name. tomasa makes the
  worktree, copies the ignored files you choose (`.env`…), runs your setup
  script and opens the panes the repo asks for: `claude`, `lazygit`, the dev
  server. [How it works →](docs/worktrees.md)
- **One workspace per worktree.** Each worktree has its own strip of panes:
  columns that scroll sideways, like [niri](https://github.com/YaLTeR/niri).
  Opening a pane never squeezes the others. [Panes and shortcuts →](docs/panes.md)
- **Move around without thinking.** All your repos and worktrees in one
  sidebar. `Mod+↑↓` to the next worktree, `Mod+Space` to jump to any pane in
  any repo. A dot tells you which ones printed something while you were away.
- **Nothing stops when you look away.** Switch worktrees, or close the window:
  shells, servers and agents keep going, and come back with their scrollback.
  [Persistent terminals →](docs/persistent-terminals.md)
- **Its own port and page per worktree.** Every worktree gets fixed ports in
  `$REFINER_PORT`, or a named URL through [portless](https://portless.sh).
  `Mod+O` opens the page in a pane, drawn by Chromium.
  [Browser panes →](docs/browser.md)
- **Light.** Native Rust, about 40 MB of memory with a few terminals.

![Creating a worktree: one name in, a ready workspace out](docs/img/created.webp)

## Install

```bash
curl -fsSL https://raw.githubusercontent.com/aromero86/tomasa/master/install.sh | sh
```

It installs `tomasa` into `~/.local/bin` and, on Linux, adds it to your app
launcher. It downloads a ready-made build for Linux (x86_64, arm64) and macOS
(Apple silicon); anywhere else it builds it with cargo, which needs
[Rust](https://rustup.rs) and git. Run the same line again to update.

Then open it on a repo:

```bash
tomasa ~/code/my-project
```

Add more repos from the sidebar (`+`). tomasa remembers them.

<details>
<summary>Other ways</summary>

- **From a clone:** `git clone https://github.com/aromero86/tomasa && cd tomasa && sh install.sh`
  builds and installs that checkout.
- **Just build it:** `cargo build --release`, then run `./target/release/tomasa`.
- **Options:** `sh install.sh --source` builds instead of downloading;
  `--uninstall` removes it (your settings stay); `TOMASA_BIN_DIR` picks another
  folder; `TOMASA_VERSION=v0.1.0` a given release.

</details>

It runs on Linux (Wayland and X11) and macOS. Windows builds with cargo, but its
terminals don't outlive the window yet.

The interface is in Spanish for now.

## First steps

| Keys | |
|-|-|
| `Mod+N` | New worktree |
| `Mod+Enter` | New pane next to the focused one |
| `Mod+←→` | Focus the pane on the left / right |
| `Mod+↑↓` | Previous / next worktree |
| `Mod+Space` | Find a pane in any worktree |
| `Mod+O` | Open the worktree's page |
| `Mod+,` | Settings |

`Mod` is `Ctrl+Shift` (`Cmd` on macOS). Shortcuts work even while a program
like `claude` or `nvim` has the focus. [All shortcuts →](docs/panes.md#shortcuts)

To set up how a repo's worktrees are made, click the gear next to its name.
The setup is saved in the repo (`refiner.toml`), so your team gets it too.

## Docs

- [Worktrees: how each one is made](docs/worktrees.md)
- [Panes and shortcuts](docs/panes.md)
- [Browser panes and portless](docs/browser.md)
- [Persistent terminals](docs/persistent-terminals.md)
- [Settings and themes](docs/configuration.md)

tomasa shares its repo setup format with [refiner](https://github.com/aromero86/refiner),
a terminal UI for the same workflow.
