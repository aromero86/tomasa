# Persistent terminals

Close tomasa, or let it crash, and whatever runs in its panes keeps running: a
half-done `claude` session, a dev server, a test suite. Open it again and every
pane is back in its worktree, with its screen and scrollback, including
whatever was printed while the window was closed.

No tmux needed, and nothing to set up.

## How

On Linux and macOS the shells don't live in the window. They live in a small
background process, `tomasa --server`, that the window starts the first time.
The window talks to it over a private socket in `$XDG_RUNTIME_DIR`.

The server keeps the last 2 MB of each terminal's output. When the window
comes back, it replays that output to rebuild the screen and the history, then
goes on with the live stream. While replaying, it doesn't answer the questions
programs ask the terminal (cursor position, colors), so nothing stray gets
typed into your shell.

## What stops what

| You… | The shell |
|-|-|
| switch worktrees | keeps running |
| close the window | keeps running |
| close a pane (`Mod+W`) | ends |
| remove the worktree | ends |

The server exits by itself about 20 seconds after it has no terminals and no
windows.

## Limits

- Column widths and the focused pane are not restored yet. The order is.
- Browser panes are not restored: they aren't processes of the server.
- New shells inherit the environment of the window that started the server. If
  you change your environment, it takes effect once the server has exited.
- On Windows, and if the server can't start, terminals live in the window and
  end with it.
