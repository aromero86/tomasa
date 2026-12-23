//! The window to set up how a repository makes its worktrees.

use std::path::PathBuf;

use eframe::egui::{self, CornerRadius, FontId, Frame, Margin, RichText, Stroke, Vec2};

use crate::theme::Theme;
use crate::worktree_setup::{PaneSpec, RepoSetup, DEFAULT_LOCATION};

pub struct State {
    pub repo: PathBuf,
    pub setup: RepoSetup,
    /// As it was on disk, to tell whether there is anything to save.
    saved: RepoSetup,
    /// Ignored files and folders of the main worktree, to tick for copying.
    ignored: Vec<String>,
    branches: Vec<String>,
    default_base: Option<String>,
    new_pattern: String,
    pub error: Option<String>,
}

impl State {
    pub fn open(repo: PathBuf) -> State {
        let setup = RepoSetup::load(&repo);
        // node_modules, target, dist… are rebuilt, not copied: keep them out
        // of the list unless the repo already copies them.
        let heavy = ["node_modules/", "target/", "dist/", "build/", ".venv/", "vendor/", ".next/", ".turbo/", ".cache/"];
        let ignored = crate::git::ignored_entries(&repo)
            .into_iter()
            .filter(|e| !heavy.contains(&e.as_str()) || setup.include.iter().any(|p| p.trim_end_matches('/') == e.trim_end_matches('/')))
            .take(40)
            .collect();
        State {
            branches: crate::git::branches(&repo),
            default_base: crate::git::default_base(&repo),
            saved: setup.clone(),
            setup,
            ignored,
            repo,
            new_pattern: String::new(),
            error: None,
        }
    }

    pub fn dirty(&self) -> bool {
        self.setup != self.saved
    }

    pub fn mark_saved(&mut self) {
        self.saved = self.setup.clone();
    }
}

pub enum Outcome {
    None,
    Save,
    Close,
}

pub fn show(ui: &mut egui::Ui, st: &mut State) -> Outcome {
    let theme = Theme::get();
    let mut out = Outcome::None;
    let repo_name = st.repo.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();

    // Header.
    Frame::new().inner_margin(Margin { right: 14, ..Default::default() }).show(ui, |ui| {
        ui.label(RichText::new(format!("Worktrees de {repo_name}")).size(20.0).strong().color(theme.fg));
        ui.add_space(2.0);
        ui.add(
            egui::Label::new(
                RichText::new("Cómo se crea cada worktree nuevo. Se guarda en el repo (refiner.toml y .worktreeinclude), así que lo comparte el equipo.")
                    .size(12.0)
                    .color(theme.muted),
            )
            .wrap(),
        );
    });
    ui.add_space(2.0);

    let h = (ui.ctx().content_rect().height() - 230.0).clamp(240.0, 620.0);
    egui::ScrollArea::vertical().max_height(h).min_scrolled_height(h).auto_shrink([false, true]).show(ui, |ui| {
        Frame::new().inner_margin(Margin { right: 14, ..Default::default() }).show(ui, |ui| {
            ui.set_width(ui.available_width());
            body(ui, st);
        });
    });

    // Footer.
    ui.add_space(10.0);
    ui.separator();
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        if let Some(e) = &st.error {
            ui.label(RichText::new(e).color(theme.danger));
        } else if st.dirty() {
            ui.label(RichText::new("Cambios sin guardar").size(12.0).color(theme.muted));
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let save = egui::Button::new(RichText::new("Guardar").color(if st.dirty() { theme.bg } else { theme.muted }))
                .fill(if st.dirty() { theme.accent } else { theme.panel_hover })
                .corner_radius(CornerRadius::same(6))
                .min_size(Vec2::new(90.0, 30.0));
            if ui.add_enabled(st.dirty(), save).clicked() {
                out = Outcome::Save;
            }
            let label = if st.dirty() { "Descartar" } else { "Cerrar" };
            if ui.add(egui::Button::new(label).min_size(Vec2::new(90.0, 30.0)).corner_radius(CornerRadius::same(6))).clicked() {
                out = Outcome::Close;
            }
        });
    });
    out
}

const LABEL_W: f32 = 140.0;

/// The look of every field here: a frame, darker than the card, that lights up
/// with the accent when it has the focus.
fn style_fields(ui: &mut egui::Ui) {
    let theme = Theme::get();
    let v = ui.visuals_mut();
    v.extreme_bg_color = theme.bg;
    v.text_edit_bg_color = Some(theme.bg);
    v.widgets.inactive.bg_stroke = Stroke::new(1.0, theme.border);
    v.widgets.hovered.bg_stroke = Stroke::new(1.0, theme.muted);
    v.selection.stroke = Stroke::new(1.0, theme.accent);
    for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
        w.corner_radius = CornerRadius::same(6);
    }
    ui.spacing_mut().interact_size.y = 30.0;
    ui.spacing_mut().button_padding = Vec2::new(12.0, 6.0);
}

fn text<'a>(s: &'a mut String, hint: &str) -> egui::TextEdit<'a> {
    egui::TextEdit::singleline(s).hint_text(hint).margin(Margin::symmetric(10, 7)).desired_width(f32::INFINITY)
}

fn mono<'a>(s: &'a mut String, hint: &str) -> egui::TextEdit<'a> {
    text(s, hint).font(FontId::monospace(12.5))
}

/// A section: its title over a card with its rows.
fn card(ui: &mut egui::Ui, title: &str, add: impl FnOnce(&mut egui::Ui)) {
    let theme = Theme::get();
    ui.add_space(18.0);
    ui.label(RichText::new(title).size(14.5).strong().color(theme.fg));
    ui.add_space(8.0);
    Frame::new()
        .fill(theme.panel_hover.gamma_multiply(0.5))
        .stroke(Stroke::new(1.0, theme.border))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(16, 14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 6.0;
            add(ui);
        });
}

/// A row of a card: the label on the left, the control (and any help under
/// it) in the column on the right, as wide as the card lets it.
fn field(ui: &mut egui::Ui, label: &str, add: impl FnOnce(&mut egui::Ui)) {
    let theme = Theme::get();
    ui.horizontal_top(|ui| {
        let (rect, _) = ui.allocate_exact_size(Vec2::new(LABEL_W, 30.0), egui::Sense::hover());
        ui.painter().text(egui::pos2(rect.left(), rect.center().y), egui::Align2::LEFT_CENTER, label, FontId::proportional(13.0), theme.fg);
        ui.vertical(|ui| {
            ui.set_width(ui.available_width());
            add(ui);
        });
    });
    ui.add_space(8.0);
}

fn help(ui: &mut egui::Ui, s: &str) {
    let theme = Theme::get();
    ui.add(egui::Label::new(RichText::new(s).size(11.5).color(theme.muted)).wrap());
}

fn body(ui: &mut egui::Ui, st: &mut State) {
    style_fields(ui);
    let example = "feat/ejemplo";

    card(ui, "Dónde y desde dónde", |ui| {
        field(ui, "Carpeta", |ui| {
            ui.add(mono(&mut st.setup.location, DEFAULT_LOCATION));
            let p = st.setup.path_for(&st.repo, example);
            help(ui, &format!("{{repo}} es la carpeta del repo y {{rama}} la rama, con las / cambiadas por -. Con «{example}»: {}", crate::app::shown(&p)));
        });
        field(ui, "Rama de partida", |ui| {
            let auto = match &st.default_base {
                Some(b) => format!("La principal del remoto ({b})"),
                None => "La rama actual".to_owned(),
            };
            let shown = if st.setup.base.is_empty() { auto.clone() } else { st.setup.base.clone() };
            let w = ui.available_width();
            egui::ComboBox::from_id_salt("base-branch").selected_text(shown).width(w).height(300.0).show_ui(ui, |ui| {
                ui.selectable_value(&mut st.setup.base, String::new(), auto);
                ui.separator();
                for b in &st.branches {
                    ui.selectable_value(&mut st.setup.base, b.clone(), b);
                }
            });
            help(ui, "Solo para ramas nuevas: una que ya existe se abre tal cual.");
        });
    });

    card(ui, "Archivos que se copian del principal", |ui| {
        field(ui, "Ignorados por git", |ui| {
            if st.ignored.is_empty() {
                help(ui, "El worktree principal no tiene ninguno.");
            }
            let mut toggle: Option<(String, bool)> = None;
            let cols = 2;
            let w = ((ui.available_width() - 12.0) / cols as f32).floor();
            for chunk in st.ignored.chunks(cols) {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 12.0;
                    for entry in chunk {
                        let pattern = entry.trim_end_matches('/');
                        let mut on = st.setup.include.iter().any(|p| p.trim_start_matches('/').trim_end_matches('/') == pattern);
                        ui.allocate_ui_with_layout(Vec2::new(w, 26.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            ui.set_width(w);
                            if ui.checkbox(&mut on, RichText::new(entry).monospace().size(12.5)).changed() {
                                toggle = Some((pattern.to_owned(), on));
                            }
                        });
                    }
                });
            }
            if let Some((pattern, on)) = toggle {
                if on {
                    st.setup.include.push(pattern);
                } else {
                    st.setup.include.retain(|p| p.trim_start_matches('/').trim_end_matches('/') != pattern);
                }
            }
            help(ui, "Los que un worktree nuevo necesita y git no trae, como el .env.");
        });
        field(ui, "Otros patrones", |ui| {
            let extra: Vec<String> = st
                .setup
                .include
                .iter()
                .filter(|p| !st.ignored.iter().any(|e| e.trim_end_matches('/') == p.trim_start_matches('/').trim_end_matches('/')))
                .cloned()
                .collect();
            if !extra.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    for p in &extra {
                        let chip = egui::Button::new(RichText::new(format!("{p}   ×")).monospace().size(12.0)).corner_radius(CornerRadius::same(6));
                        if ui.add(chip).on_hover_text("Quitar").clicked() {
                            st.setup.include.retain(|x| x != p);
                        }
                    }
                });
            }
            ui.horizontal(|ui| {
                let w = ui.available_width() - 90.0;
                let r = ui.add(mono(&mut st.new_pattern, "config/*.local").desired_width(w));
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if (ui.add(egui::Button::new("Añadir").min_size(Vec2::new(80.0, 30.0))).clicked() || enter) && !st.new_pattern.trim().is_empty() {
                    st.setup.include.push(st.new_pattern.trim().to_owned());
                    st.new_pattern.clear();
                    r.request_focus();
                }
            });
        });
    });

    card(ui, "Al crearlo", |ui| {
        field(ui, "Preparar", |ui| {
            ui.add(
                egui::TextEdit::multiline(&mut st.setup.setup)
                    .hint_text("bun install")
                    .font(FontId::monospace(12.5))
                    .margin(Margin::symmetric(10, 7))
                    .desired_rows(2)
                    .desired_width(f32::INFINITY),
            );
            help(ui, "Corre en un panel propio, que se queda abierto para que veas cómo va.");
        });
        let portless = st.setup.portless.clone();
        field(ui, "Paneles", |ui| panes(ui, &mut st.setup.panes, &portless));
    });

    card(ui, "Al borrarlo", |ui| {
        field(ui, "Antes de borrar", |ui| {
            ui.add(mono(&mut st.setup.archive, "docker compose down"));
            help(ui, "Corre en el worktree justo antes de eliminarlo.");
        });
    });

    card(ui, "Navegador", |ui| {
        crate::portless::look_up(ui.ctx());
        let mut on = !st.setup.portless.trim().is_empty();
        field(ui, "portless", |ui| {
            ui.add_space(4.0);
            if ui.checkbox(&mut on, "Una URL con nombre para cada worktree").changed() {
                st.setup.portless = if on { crate::portless::default_name(&st.repo) } else { String::new() };
            }
            match crate::portless::known_installed() {
                Some(false) => help(ui, "No encuentro portless: npm i -g portless (necesita Node 24)."),
                None => help(ui, "Buscando portless…"),
                Some(true) => help(ui, "Sin puertos: cada worktree queda en https://<rama>.<nombre>.localhost."),
            }
        });
        if on {
            field(ui, "Nombre", |ui| {
                ui.add(mono(&mut st.setup.portless, "myapp"));
                let name = st.setup.portless.trim();
                help(ui, &format!(
                    "Arranca el servidor con «portless run --name {name}» (el script dev del package.json; o detrás, otro comando): el botón «+ servidor» de Paneles lo añade. La forma corta «portless {name} …» no pone la rama delante. La barra lateral marca los worktrees con él en marcha, y Mod+O abre su página."
                ));
            });
        } else {
            field(ui, "URL", |ui| {
                ui.add(mono(&mut st.setup.url, "http://localhost:$REFINER_PORT"));
                help(ui, "La página de cada worktree: $REFINER_PORT se cambia por su puerto. La barra lateral marca los que tienen el servidor en marcha, y Mod+O la abre.");
            });
        }
    });

    // portless hands out the ports itself.
    if !st.setup.portless.trim().is_empty() {
        ui.add_space(12.0);
        return;
    }
    card(ui, "Puertos", |ui| {
        field(ui, "Puerto propio", |ui| {
            ui.add_space(4.0);
            ui.checkbox(&mut st.setup.port, "Diez puertos para cada worktree, a partir de $REFINER_PORT");
            help(ui, "Siempre los mismos para ese worktree: «bun run dev --port $REFINER_PORT» levanta varios a la vez sin choques.");
        });
    });
    ui.add_space(12.0);
}

/// The panes a new worktree opens with: title and command, reordered with the
/// arrows.
fn panes(ui: &mut egui::Ui, list: &mut Vec<PaneSpec>, portless: &str) {
    let theme = Theme::get();
    let mut remove = None;
    let mut swap = None;
    let n = list.len();
    if n == 0 {
        ui.add_space(6.0);
        help(ui, "Ninguno: se abre una terminal.");
        ui.add_space(4.0);
    }
    for (i, p) in list.iter_mut().enumerate() {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            ui.add_sized([130.0, 30.0], text(&mut p.title, "título"));
            let w = ui.available_width() - 3.0 * 26.0 - 3.0 * 6.0;
            ui.add_sized([w, 30.0], mono(&mut p.command, "comando (vacío: la shell)"));
            let icon = |s: &str| egui::Button::new(RichText::new(s).size(13.0)).frame(false).min_size(Vec2::new(26.0, 30.0));
            if ui.add_enabled(i > 0, icon("↑")).on_hover_text("Subir").clicked() {
                swap = Some((i, i - 1));
            }
            if ui.add_enabled(i + 1 < n, icon("↓")).on_hover_text("Bajar").clicked() {
                swap = Some((i, i + 1));
            }
            let x = egui::Button::new(RichText::new("×").size(15.0).color(theme.danger)).frame(false).min_size(Vec2::new(26.0, 30.0));
            if ui.add(x).on_hover_text("Quitar").clicked() {
                remove = Some(i);
            }
        });
    }
    if let Some((a, b)) = swap {
        list.swap(a, b);
    }
    if let Some(i) = remove {
        list.remove(i);
    }
    ui.add_space(2.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let add = |s: &str| egui::Button::new(RichText::new(s).size(12.5)).corner_radius(CornerRadius::same(6)).min_size(Vec2::new(0.0, 28.0));
        if ui.add(add("+ Panel")).clicked() {
            list.push(PaneSpec::default());
        }
        // With portless, the server: `portless run` alone runs the package's
        // `dev` script, with the branch in front of the name.
        let server = (!portless.trim().is_empty()).then(|| format!("portless run --name {}", portless.trim()));
        let quick = [("servidor", server), ("claude", Some("claude".into())), ("lazygit", Some("lazygit".into())), ("refiner", Some("refiner".into()))];
        for (title, cmd) in quick {
            let Some(cmd) = cmd else { continue };
            if !list.iter().any(|p| p.command == cmd) && ui.add(add(&format!("+ {title}"))).clicked() {
                list.push(PaneSpec { title: title.into(), command: cmd });
            }
        }
    });
}
