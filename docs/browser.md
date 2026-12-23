# Browser panes

`Mod+O` opens the worktree's page in a pane, as one more column: it moves,
resizes and closes like a terminal. The header has back and reload. Double-click
it (or `Mod+E`) to type another address; a bare `3000` means
`http://localhost:3000`.

![lazygit next to the page its branch serves](img/hero.webp)

With no page set for the repo, it opens a blank page with the address to type.
App shortcuts keep working while the page has the focus.

## How it's drawn

Pages are rendered by Chromium (CEF) off screen, and tomasa paints them into
the pane like any other image. It works the same on Wayland, X11 and macOS, and
dialogs draw on top of it.

Chromium doesn't ship with tomasa. The first time you open a page, the pane
offers to download it (a few hundred MB, into `~/.cache/egui_webview/cef`).
With no pages open it costs nothing; with one, about 400 MB across its
processes.

## Each worktree's page

Set the repo's page in its setup (the gear in the sidebar):

- **With ports**: `http://localhost:$REFINER_PORT`. Each worktree gets its own
  port, so `feat/checkout` and `fix/cart-total` can both run their server.
- **With [portless](#portless)**: a named URL per worktree.

The sidebar marks the worktrees whose server is up.

## portless

[portless](https://portless.sh) gives each dev server a name instead of a port:
`https://acme-store.localhost`. In a worktree it puts the branch in front,
`https://checkout.acme-store.localhost`, so every worktree has its own URL and
nobody has to remember numbers.

Turn on "portless" in the repo's setup and give the name. tomasa asks portless
for each worktree's URL and which ones are running. Start the server with:

```bash
portless run --name acme-store
```

The "+ servidor" button in the panes list adds that pane for you. The short
form, `portless acme-store bun run dev`, doesn't add the branch.
