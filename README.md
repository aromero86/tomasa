# refiner-desktop

Un gestor de worktrees de git en el que cada worktree es un escritorio de
terminales al estilo de niri: columnas en una tira que se desplaza de lado.
Abrir un panel no encoge los demás; cada columna tiene su ancho, y la vista se
desplaza para que el panel con el foco se vea entero. En cada panel corre lo que quieras:
`refiner`, `claude`, `opencode`, `lazygit`, `nvim`, el servidor de desarrollo…

- **Nativo y ligero:** Rust + egui (OpenGL) + `alacritty_terminal`. Unos 70 MB
  al arrancar y unos 80 MB con cuatro paneles abiertos. Linux, macOS y Windows.
- **Los worktrees siguen vivos:** al cambiar de worktree, sus terminales siguen
  ejecutándose; un punto en la barra lateral avisa de que hay salida nueva.
- **Varios repos** en la barra lateral, guardados entre sesiones.
- **Cada panel con su título:** el programa que corre en él, o el que le pongas
  (doble clic en la cabecera, o `Mod+E`).

## Uso

```bash
cargo build --release
./target/release/refiner-desktop [ruta-a-un-repo]
```

Cada terminal recibe `REFINER_ROOT_PATH`, `REFINER_WORKTREE_PATH` y
`REFINER_WORKTREE_NAME`, las mismas variables que usa refiner.

## Atajos

`Mod` es `Ctrl+Shift` (`Cmd` en macOS), y se puede cambiar a `Ctrl+Alt` o `Alt`
en los ajustes. La app lee sus atajos antes que el panel, así que salen de
cualquier programa (claude, nvim…); y como las terminales no distinguen
`Ctrl+Shift+letra` de `Ctrl+letra`, ninguno de esos programas los echa en falta.
`Mod2` es Mod con una tecla más (`Alt`, o `Shift` si Mod ya lleva `Alt`).

| Atajo | Acción |
|-|-|
| `Mod+Enter` / `Mod+T` | Panel nuevo, a la derecha del que tiene el foco |
| `Mod+W` | Cerrar el panel |
| `Mod+←→` / `Mod+H L` | Foco al panel de al lado |
| `Mod+Inicio` / `Mod+Fin` | Foco al primer / último panel |
| `Mod2+←→` | Mover la columna por la tira |
| `Mod+E` | Renombrar el panel |
| `Mod+O` | Navegador con la página del worktree |
| `Mod+B` | Barra lateral compacta |
| `Mod+R` | Ancho siguiente: ⅓ → ½ → ⅔ → completo |
| `Mod+-` / `Mod++` | Estrechar / ensanchar un 10 % (o arrastra el borde derecho) |
| `Mod+F` | Maximizar la columna, y volver |
| `Mod+Espacio` / `Mod+P` | Buscar un panel en cualquier worktree |
| `Alt+1…9` | Ir al panel n |
| `Mod+↑↓` / `Mod+J K` / `Alt+↑↓` | Worktree anterior / siguiente |
| `Mod+1…9` | Ir al worktree n |
| `Mod+N` | Worktree nuevo |
| `Mod+C` / `Mod+V` | Copiar la selección / pegar |
| `Shift+PgUp PgDn`, rueda | Historial (5.000 líneas por terminal) |
| `Mod2++` `Mod2+-` `Mod2+0` | Tamaño de letra |
| `Mod+,` | Ajustes |

## Las terminales sobreviven a la ventana

En Linux y macOS las shells no viven en la ventana sino en un proceso aparte,
`refiner-desktop --server`, que la app arranca sola. Cerrar la app (o que se
cuelgue) no para lo que corre en sus paneles: un claude a medias, un servidor,
unos tests. Al abrirla de nuevo, cada panel vuelve a su worktree con su
pantalla y su historial, incluido lo que salió mientras estaba cerrada.

Cerrar un panel sí termina su shell. El servidor se va solo unos segundos
después de quedarse sin terminales y sin ventanas. Si no puede arrancar (y en
Windows), las terminales viven en la ventana, como antes.

## Cómo se crea cada worktree

Cada repo se configura por separado: el engranaje junto a su nombre en la barra
lateral (o «Configurar…» en el diálogo de worktree nuevo) abre una ventana con:

- **Dónde:** una plantilla, `../{repo}-{rama}` por defecto, con la ruta que sale;
- **Desde qué rama** salen las nuevas (por defecto, la principal del remoto);
- **Qué archivos copiar** del principal: los ignorados por git, a marcar (`.env`…);
- **Preparar:** lo que se ejecuta al crearlo, en un panel que se queda abierto;
- **Paneles:** los que abre (título y comando: `claude`, `lazygit`…);
- **Antes de borrarlo:** p. ej. `docker compose down`;
- **Un puerto propio** para cada worktree, en `$REFINER_PORT`;
- **La URL** de cada worktree (`http://localhost:$REFINER_PORT`): la barra lateral
  marca los que tienen el servidor en marcha, y `Mod+O` la abre en un panel
  navegador (ver abajo);
- **O [portless](https://portless.sh):** en vez de puertos, una URL con nombre
  para cada worktree, `https://<rama>.<nombre>.localhost`. La app le pregunta a
  portless la de cada uno y cuáles están en marcha. El servidor se arranca con
  `portless run --name <nombre>` (el botón «+ servidor» de Paneles lo añade);
  la forma corta `portless <nombre> …` no pone la rama delante.

Se guarda en el repo, en `refiner.toml` (`[worktree]`) y `.worktreeinclude`, los
mismos archivos que lee [refiner](../refiner), así que lo comparte el equipo y
funciona igual en las dos apps; los puertos también se reparten en común.

## Paneles navegador

`Mod+O` abre la página del worktree en un panel, como una columna más: se mueve,
se ensancha y se cierra igual que las terminales. Su cabecera tiene atrás y
recargar, y con doble clic (o `Mod+E`) se escribe otra dirección (`3000` es
`http://localhost:3000`). Sin URL en el repo, abre una página en blanco con la
dirección por escribir. Los atajos de la app funcionan también con el foco en la
página.

La página la dibuja Chromium (CEF) fuera de pantalla y la app la pinta en el
panel como una imagen más, así que funciona igual en Wayland, X11, macOS y
Windows, y los diálogos se ven por encima. Chromium no viene con la app: la
primera vez que abres una página, el panel ofrece descargarlo (unos cientos de
MB, a `~/.cache/egui_webview/cef`). Sin páginas abiertas no gasta nada; con una,
unos 400 MB entre todos sus procesos.

## Ajustes, atajos y temas

`Mod+,` (o el botón de abajo en la barra lateral) abre los ajustes: el tema, la fuente, el espacio entre paneles, el historial, la tecla Mod y todos los atajos
agrupados por función (clic en uno y pulsa la combinación nueva; × lo quita). Se guardan en
`~/.config/refiner-desktop/config.toml` (en macOS, `~/Library/Application Support`;
en Windows, `%APPDATA%`), que también se puede editar a mano: la app lo recarga al
guardarlo.

Los temas usan el formato `colors.toml` de [Omarchy](https://github.com/basecamp/omarchy)
(`accent`, `background`, `foreground`, `dark_background`, los ANSI…):

- `omarchy` sigue en vivo el tema que tengas puesto en Omarchy;
- diez temas incluidos (tokyo-night, catppuccin, gruvbox, kanagawa, everforest,
  nord, matte-black y tres claros), y los que tengas instalados en Omarchy;
- los tuyos: un `<nombre>.toml` en `~/.config/refiner-desktop/themes/`;
- `custom`, editable color a color desde los ajustes.

La fuente se elige de una lista con las monoespaciadas instaladas; por defecto, la del sistema (`fc-match monospace`,
Menlo, Cascadia).
