# refiner-desktop

Un gestor de worktrees de git en el que cada worktree es un escritorio de
terminales en mosaico, al estilo de Hyprland. En cada panel corre lo que quieras:
`refiner`, `claude`, `opencode`, `lazygit`, `nvim`, el servidor de desarrollo…

- **Nativo y ligero:** Rust + egui (OpenGL) + `alacritty_terminal`. Unos 70 MB
  al arrancar y unos 80 MB con cuatro paneles abiertos. Linux, macOS y Windows.
- **Los worktrees siguen vivos:** al cambiar de worktree, sus terminales siguen
  ejecutándose; un punto en la barra lateral avisa de que hay salida nueva.
- **Varios repos** en la barra lateral, guardados entre sesiones.

## Uso

```bash
cargo build --release
./target/release/refiner-desktop [ruta-a-un-repo]
```

Cada terminal recibe `REFINER_ROOT_PATH`, `REFINER_WORKTREE_PATH` y
`REFINER_WORKTREE_NAME`, las mismas variables que usa refiner.

## Atajos

`Mod` es `Ctrl+Shift` (`Cmd` en macOS): las combinaciones que las apps de
terminal dejan libres.

| Atajo | Acción |
|-|-|
| `Mod+Enter` / `Mod+T` | Panel nuevo (divide el panel con el foco) |
| `Mod+W` | Cerrar el panel |
| `Mod+←↓↑→` / `Mod+H J K L` | Mover el foco |
| `Mod+Alt+←↓↑→` | Intercambiar con el panel vecino |
| `Alt+Shift+←↓↑→` | Redimensionar (o arrastra el hueco entre paneles) |
| `Mod+F` | Zoom del panel |
| `Mod+S` | Alternar la dirección del split |
| `Alt+1…9` | Ir al panel n |
| `Mod+1…9` | Ir al worktree n |
| `Alt+↑↓` / `Mod+PgUp PgDn` | Worktree anterior / siguiente |
| `Mod+N` | Worktree nuevo |
| `Mod+C` / `Mod+V` | Copiar la selección / pegar |
| `Shift+PgUp PgDn`, rueda | Historial (5.000 líneas por terminal) |
| `Mod++` `Mod+-` `Mod+0` | Tamaño de letra |

Fuente: la monoespaciada del sistema (`fc-match monospace`, Menlo, Cascadia);
se puede cambiar con `REFINER_FONT=/ruta/a/fuente.ttf`.
