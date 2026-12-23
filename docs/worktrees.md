# Worktrees

A [git worktree](https://git-scm.com/docs/git-worktree) is a second (third,
fourth…) checkout of the same repo in its own folder, on its own branch. You
can have `main`, `feat/checkout` and `fix/cart-total` open side by side,
each with its own files, server and terminals, without stashing or switching.

tomasa makes them, sets them up and cleans them up.

## Making one

`Mod+N` (or the `+` next to a repo) asks for a branch name. A new name starts
a new branch; an existing one is checked out. Before you press Enter, the
dialog shows what will happen:

![The new worktree dialog](img/new-worktree.webp)

Then tomasa:

1. creates the worktree at `../{repo}-{branch}` (configurable);
2. copies the files git ignores that you picked, such as `.env`;
3. gives it its own ports, the same ones every time;
4. runs the setup script (`bun install`, `uv sync`…) in a pane you can watch;
5. opens the repo's panes: an agent, `lazygit`, the dev server, whatever you
   listed.

![A new worktree, set up and running](img/created.webp)

## Setting up a repo

Click the gear next to the repo's name in the sidebar (or "Configurar…" in the
new worktree dialog):

![The repo setup dialog](img/setup.webp)

| Setting | What it does |
|-|-|
| **Folder** | Where new worktrees go. `{repo}` is the repo's folder name, `{branch}` the branch with `/` turned into `-`. Default: `../{repo}-{branch}` |
| **Base branch** | What new branches start from. Default: the remote's main branch |
| **Files to copy** | Ignored files to bring over from the main checkout: `.env`, `config/*.local`… |
| **Setup** | A script run in the new worktree, in a pane that stays open |
| **Panes** | The panes each new worktree opens with: a title and a command |
| **Before removing** | A script run before the folder is deleted, e.g. `docker compose down` |
| **Ports** | Ten fixed ports per worktree, starting at `$REFINER_PORT` |
| **Page** | The worktree's URL, e.g. `http://localhost:$REFINER_PORT`, or a [portless](browser.md#portless) name |

It is saved in the repo, so it travels with it and the whole team gets it:

```toml
# refiner.toml
[worktree]
setup = "bun install"
url = "http://localhost:$REFINER_PORT"
archive = "docker compose down"      # before removing
# location = "../{repo}-{branch}"
# base = "origin/main"
# port = false                       # no ports

[[worktree.panes]]
title = "claude"
command = "claude"

[[worktree.panes]]
title = "server"
command = "bun run dev --port $REFINER_PORT"
```

```gitignore
# .worktreeinclude: ignored files to copy into each new worktree
.env
config/*.local
```

[refiner](https://github.com/aromero86/refiner) reads the same files.

## What every terminal knows

Each pane starts in its worktree's folder, with:

| Variable | Value |
|-|-|
| `REFINER_ROOT_PATH` | The repo's main checkout |
| `REFINER_WORKTREE_PATH` | This worktree's folder |
| `REFINER_WORKTREE_NAME` | Its branch |
| `REFINER_PORT` | The first of its ten ports (when ports are on) |

So `bun run dev --port $REFINER_PORT` runs in every worktree at once without
port clashes, and `REFINER_PORT+1` is free for a database or a second server.
Ports start at 41000; set `REFINER_PORT_BASE` to move them.

## Removing one

Right-click the worktree in the sidebar and pick "Eliminar worktree…". tomasa runs the
"before removing" script, closes its panes and deletes the folder. The branch
is kept. If the worktree has uncommitted changes, it asks first.

## When things change behind its back

tomasa watches the repos you added. If a worktree is added or removed from the
command line, the sidebar follows. A worktree removed while it still had panes
open keeps its row, marked "ya no existe", so whatever was running there stays
reachable until you close it.
