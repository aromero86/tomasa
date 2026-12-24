//! The settings window's content: appearance (theme, colours, font) and
//! shortcuts, grouped. `App` owns the window and saves what changes here.

use std::collections::HashMap;

use eframe::egui::{self, Color32, CornerRadius, FontFamily, FontId, Frame, Margin, RichText, Sense, Stroke, Vec2};

use crate::config::{self, Action, Binding, Config};
use crate::theme::{self, Theme, ThemeEntry};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Look,
    Panes,
    Keys,
}

/// What the window keeps between frames.
#[derive(Default)]
pub struct State {
    pub font_query: String,
}

const LABEL_W: f32 = 150.0;
const GAP: f32 = 12.0;

/// Underlined tabs, the active one in the accent colour.
pub fn tabs(ui: &mut egui::Ui, tab: &mut Tab) -> bool {
    let theme = Theme::get();
    let mut changed = false;
    let line_y = ui.cursor().min.y + 30.0;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 22.0;
        for (t, name) in [(Tab::Look, "Apariencia"), (Tab::Panes, "Paneles"), (Tab::Keys, "Atajos")] {
            let active = *tab == t;
            let font = FontId::proportional(14.0);
            let galley = ui.painter().layout_no_wrap(name.to_owned(), font, theme.fg);
            let (rect, resp) = ui.allocate_exact_size(Vec2::new(galley.size().x, 30.0), Sense::click());
            let color = if active || resp.hovered() { theme.fg } else { theme.muted };
            ui.painter().galley_with_override_text_color(egui::pos2(rect.left(), rect.top() + 4.0), galley, color);
            if active {
                let bar = egui::Rect::from_min_max(egui::pos2(rect.left(), line_y - 2.0), egui::pos2(rect.right(), line_y));
                ui.painter().rect_filled(bar, CornerRadius::same(1), theme.accent);
            }
            if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() && !active {
                *tab = t;
                changed = true;
            }
        }
    });
    let r = ui.max_rect();
    ui.painter().hline(r.x_range(), line_y, Stroke::new(1.0, theme.border));
    ui.add_space(4.0);
    changed
}

/// A section: a title, an optional line under it, and room around.
pub fn section(ui: &mut egui::Ui, title: &str, subtitle: Option<&str>) {
    let theme = Theme::get();
    ui.add_space(22.0);
    ui.label(RichText::new(title).size(15.0).strong().color(theme.fg));
    if let Some(s) = subtitle {
        ui.add_space(2.0);
        ui.label(RichText::new(s).size(12.0).color(theme.muted));
    }
    ui.add_space(10.0);
}

/// A labelled setting: the label in a fixed column, the control after it.
pub fn row(ui: &mut egui::Ui, label: &str, add: impl FnOnce(&mut egui::Ui)) {
    let theme = Theme::get();
    ui.horizontal(|ui| {
        ui.set_min_height(30.0);
        let (rect, _) = ui.allocate_exact_size(Vec2::new(LABEL_W, 30.0), Sense::hover());
        ui.painter().text(egui::pos2(rect.left(), rect.center().y), egui::Align2::LEFT_CENTER, label, FontId::proportional(13.0), theme.fg);
        add(ui);
    });
    ui.add_space(6.0);
}

// ------------------------------------------------------------ appearance

pub fn look(ui: &mut egui::Ui, cfg: &mut Config, catalogue: &[ThemeEntry], state: &mut State) {
    let theme = Theme::get();

    section(ui, "Tema", Some("Con el formato colors.toml de Omarchy. «omarchy» sigue el tema que tengas puesto en el sistema."));
    let cols = if ui.available_width() > 640.0 { 3 } else { 2 };
    let card_w = ((ui.available_width() - GAP * (cols - 1) as f32) / cols as f32).floor();
    for chunk in catalogue.chunks(cols) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = GAP;
            for entry in chunk {
                if theme_card(ui, entry, cfg.theme == entry.name, card_w).clicked() {
                    cfg.theme = entry.name.clone();
                }
            }
        });
        ui.add_space(GAP - ui.spacing().item_spacing.y);
    }
    if let Some(dir) = config::themes_dir() {
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("¿Uno tuyo? Guarda un <nombre>.toml con el formato de Omarchy en").size(12.0).color(theme.muted));
            if ui.link(RichText::new(dir.display().to_string()).size(12.0)).on_hover_text("Copiar la ruta").clicked() {
                ui.ctx().copy_text(dir.display().to_string());
            }
        });
    }

    section(ui, "Colores", None);
    if cfg.theme == theme::CUSTOM {
        custom_colours(ui, cfg);
    } else {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(format!("Usas «{}». Para retocar sus colores, crea un tema personalizado a partir de él.", cfg.theme)).color(theme.muted));
        });
        ui.add_space(8.0);
        if ui.button(format!("Personalizar a partir de «{}»", cfg.theme)).clicked() {
            if let Some(e) = catalogue.iter().find(|e| e.name == cfg.theme) {
                cfg.custom = e.palette.clone();
            }
            cfg.theme = theme::CUSTOM.into();
        }
    }

    section(ui, "Texto", None);
    row(ui, "Fuente", |ui| font_picker(ui, cfg, state));
    row(ui, "", |ui| {
        let sample = "0O il1 {} [] => != ✓ ─│╭";
        Frame::new().fill(theme.bg).corner_radius(CornerRadius::same(6)).inner_margin(Margin::symmetric(10, 6)).show(ui, |ui| {
            ui.label(RichText::new(sample).font(FontId::new(cfg.font_size, FontFamily::Monospace)).color(theme.fg));
        });
    });
    row(ui, "Tamaño", |ui| {
        ui.spacing_mut().slider_width = 220.0;
        ui.add(egui::Slider::new(&mut cfg.font_size, 8.0..=32.0).step_by(0.5).suffix(" pt"));
    });

    ui.add_space(12.0);
}

/// A theme to pick: its name, where it comes from, and its colours on its own
/// background.
fn theme_card(ui: &mut egui::Ui, entry: &ThemeEntry, selected: bool, width: f32) -> egui::Response {
    let ui_theme = Theme::get();
    let t = Theme::from_palette(&entry.palette);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 78.0), Sense::click());
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(10), t.bg);
    let stroke = if selected {
        Stroke::new(2.0, ui_theme.accent)
    } else if resp.hovered() {
        Stroke::new(1.0, ui_theme.muted)
    } else {
        Stroke::new(1.0, ui_theme.border)
    };
    p.rect_stroke(rect, CornerRadius::same(10), stroke, egui::StrokeKind::Inside);
    let source = match &entry.source {
        theme::Source::Omarchy => "el de Omarchy ahora",
        theme::Source::Builtin => "incluido",
        theme::Source::File(path) if path.to_string_lossy().contains("omarchy") => "Omarchy",
        theme::Source::File(_) => "tuyo",
        theme::Source::Custom => "personalizado",
    };
    p.text(rect.left_top() + Vec2::new(14.0, 12.0), egui::Align2::LEFT_TOP, &entry.name, FontId::proportional(13.5), t.fg);
    p.text(rect.right_top() + Vec2::new(-14.0, 13.0), egui::Align2::RIGHT_TOP, source, FontId::proportional(10.5), t.muted);
    let dots = [t.accent, t.ansi[1], t.ansi[2], t.ansi[3], t.ansi[4], t.ansi[5], t.ansi[6], t.fg];
    let step = ((rect.width() - 28.0) / dots.len() as f32).min(24.0);
    for (i, c) in dots.iter().enumerate() {
        p.circle_filled(egui::pos2(rect.left() + 21.0 + i as f32 * step, rect.bottom() - 22.0), 7.0, *c);
    }
    if selected {
        p.circle_filled(rect.right_bottom() + Vec2::new(-20.0, -22.0), 9.0, ui_theme.accent);
        p.text(rect.right_bottom() + Vec2::new(-20.0, -22.0), egui::Align2::CENTER_CENTER, "✓", FontId::proportional(11.0), ui_theme.bg);
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn custom_colours(ui: &mut egui::Ui, cfg: &mut Config) {
    let theme = Theme::get();
    let full = theme::complete(&cfg.custom);
    let mut light = cfg.custom.get("mode").is_some_and(|m| m == "light");
    if ui.checkbox(&mut light, "Tema claro").changed() {
        cfg.custom.insert("mode".into(), if light { "light" } else { "dark" }.into());
    }
    ui.add_space(8.0);
    let cols = if ui.available_width() > 640.0 { 4 } else { 3 };
    let cell_w = ((ui.available_width() - GAP * (cols - 1) as f32) / cols as f32).floor();
    for &(title, keys) in theme::PALETTE_GROUPS {
        ui.add_space(6.0);
        ui.label(RichText::new(title).size(12.0).color(theme.muted));
        ui.add_space(4.0);
        for chunk in keys.chunks(cols) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = GAP;
                for key in chunk {
                    colour_cell(ui, cfg, &full, key, cell_w);
                }
            });
            ui.add_space(4.0);
        }
    }
}

/// One colour of the custom theme: a swatch to click, its name and value.
fn colour_cell(ui: &mut egui::Ui, cfg: &mut Config, full: &theme::Palette, key: &str, width: f32) {
    let theme = Theme::get();
    ui.allocate_ui_with_layout(Vec2::new(width, 34.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
        ui.set_width(width);
        let mut c = full.get(key).and_then(|v| theme::parse_hex(v)).unwrap_or(Color32::GRAY);
        ui.spacing_mut().interact_size = Vec2::new(34.0, 26.0);
        if ui.color_edit_button_srgba(&mut c).changed() {
            // Pin the derived colours too, so changing one does not move the rest.
            cfg.custom = full.clone();
            cfg.custom.insert(key.to_owned(), theme::to_hex(c));
        }
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.label(RichText::new(key.replace('_', " ")).size(12.0).color(theme.fg));
            ui.label(RichText::new(theme::to_hex(c)).size(10.5).monospace().color(theme.muted));
        });
    });
}

/// The installed monospace families, with a search box; the system's by default.
fn font_picker(ui: &mut egui::Ui, cfg: &mut Config, state: &mut State) {
    let theme = Theme::get();
    let current = if cfg.font.trim().is_empty() { "Monoespaciada del sistema".to_owned() } else { cfg.font.clone() };
    egui::ComboBox::from_id_salt("font-picker")
        .selected_text(current)
        .width(320.0)
        .height(320.0)
        .show_ui(ui, |ui| {
            ui.add(egui::TextEdit::singleline(&mut state.font_query).hint_text("Buscar…").desired_width(f32::INFINITY))
                .request_focus();
            ui.add_space(4.0);
            if ui.selectable_label(cfg.font.is_empty(), "Monoespaciada del sistema").clicked() {
                cfg.font.clear();
            }
            match crate::fonts::families(ui.ctx()) {
                None => {
                    ui.label(RichText::new("Buscando fuentes…").color(theme.muted));
                }
                Some(list) => {
                    let q = state.font_query.to_lowercase();
                    for name in list.iter().filter(|n| n.to_lowercase().contains(&q)) {
                        if ui.selectable_label(&cfg.font == name, name).clicked() {
                            cfg.font = name.clone();
                        }
                    }
                }
            }
        });
}

// ---------------------------------------------------------------- panes

pub fn panes(ui: &mut egui::Ui, cfg: &mut Config) {
    let theme = Theme::get();
    section(ui, "Disposición", None);
    row(ui, "Espacio entre paneles", |ui| {
        ui.spacing_mut().slider_width = 220.0;
        ui.add(egui::Slider::new(&mut cfg.gap, 0.0..=24.0).step_by(1.0).fixed_decimals(0).suffix(" px"));
    });

    section(ui, "Terminal", None);
    row(ui, "Historial", |ui| {
        ui.add(egui::DragValue::new(&mut cfg.scrollback).range(100..=100_000).speed(100.0).suffix(" líneas"));
        ui.label(RichText::new("por terminal").size(12.0).color(theme.muted));
    });
    row(ui, "Cursor", |ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        for (id, label) in [("bar", "Barra"), ("block", "Bloque"), ("underline", "Subrayado")] {
            let on = cfg.cursor == id;
            let b = egui::Button::new(RichText::new(label).size(13.0).color(if on { theme.bg } else { theme.fg }))
                .fill(if on { theme.accent } else { theme.panel })
                .stroke(Stroke::new(1.0, if on { theme.accent } else { theme.border }))
                .corner_radius(CornerRadius::same(6))
                .min_size(Vec2::new(0.0, 28.0));
            if ui.add(b).clicked() {
                cfg.cursor = id.to_owned();
            }
        }
    });

    ui.add_space(12.0);
}

// ------------------------------------------------------------- shortcuts

pub fn keys(ui: &mut egui::Ui, cfg: &mut Config, recording: &mut Option<(Action, Option<usize>)>) {
    let theme = Theme::get();
    section(ui, "Tecla Mod", Some("La que llevan casi todos los atajos. La app los lee antes que el panel, así que salen de cualquier programa (claude, nvim…)."));
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        for (id, label) in config::MODIFIERS {
            let on = cfg.modifier == *id;
            let b = egui::Button::new(RichText::new(*label).size(13.0).color(if on { theme.bg } else { theme.fg }))
                .fill(if on { theme.accent } else { theme.panel })
                .stroke(Stroke::new(1.0, if on { theme.accent } else { theme.border }))
                .corner_radius(CornerRadius::same(6))
                .min_size(Vec2::new(0.0, 28.0));
            if ui.add(b).clicked() {
                cfg.modifier = (*id).to_owned();
                config::set_modifier(id);
                *recording = None;
            }
        }
    });
    ui.add_space(6.0);
    let note = match cfg.modifier.as_str() {
        "alt" => "Ojo: la app se queda los Alt+letra de sus atajos, que la shell (Alt+B/F) y claude (Alt+P/T) usan.",
        "super" => "Ningún programa de terminal usa ⌘: no choca con nada.",
        "ctrl+shift" if !cfg!(target_os = "macos") => "Las terminales no distinguen Ctrl+Shift+letra de Ctrl+letra, así que ningún programa lo usa: no choca con nada.",
        _ => "",
    };
    if !note.is_empty() {
        ui.label(RichText::new(note).size(12.0).color(theme.muted));
    }
    ui.add_space(10.0);
    ui.label(RichText::new("Clic en un atajo para cambiarlo, × para quitarlo, + para añadir otro.").size(12.0).color(theme.muted));

    // Which actions each shortcut is on, to flag the ones on two.
    let mut uses: HashMap<String, Vec<Action>> = HashMap::new();
    for a in Action::ALL {
        for b in cfg.bindings(a) {
            uses.entry(b.format()).or_default().push(a);
        }
    }

    for (title, actions) in Action::GROUPS {
        section(ui, title, None);
        Frame::new()
            .fill(theme.panel_hover.gamma_multiply(0.6))
            .stroke(Stroke::new(1.0, theme.border))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::symmetric(14, 8))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                for (i, action) in actions.iter().enumerate() {
                    if i > 0 {
                        let y = ui.cursor().min.y;
                        ui.painter().hline(ui.max_rect().x_range(), y, Stroke::new(1.0, theme.border.gamma_multiply(0.6)));
                    }
                    key_row(ui, cfg, *action, recording, &uses);
                }
            });
    }
    ui.add_space(12.0);
}

fn key_row(
    ui: &mut egui::Ui,
    cfg: &mut Config,
    action: Action,
    recording: &mut Option<(Action, Option<usize>)>,
    uses: &HashMap<String, Vec<Action>>,
) {
    let theme = Theme::get();
    ui.horizontal(|ui| {
        ui.set_min_height(40.0);
        let (rect, _) = ui.allocate_exact_size(Vec2::new(250.0, 40.0), Sense::hover());
        ui.painter().text(egui::pos2(rect.left(), rect.center().y), egui::Align2::LEFT_CENTER, action.label(), FontId::proportional(13.0), theme.fg);

        let list: Vec<String> = cfg.keys.get(action.id()).cloned().unwrap_or_default();
        let defaults: Vec<String> = action.defaults().iter().map(|s| (*s).to_owned()).collect();
        // Reset sits at the far right; the chips wrap in between.
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let reset = ui.add_visible(list != defaults, egui::Button::new(RichText::new("↺").size(13.0)).frame(false));
            if reset.on_hover_text("Volver a los de por defecto").clicked() {
                cfg.keys.insert(action.id().to_owned(), defaults.clone());
                *recording = None;
            }
            let w = ui.available_width() - 8.0;
            ui.allocate_ui_with_layout(Vec2::new(w, 26.0), egui::Layout::left_to_right(egui::Align::Center).with_main_wrap(true), |ui| {
                ui.set_width(w);
                ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                ui.spacing_mut().interact_size.y = 26.0;
                let mut remove = None;
                for (i, text) in list.iter().enumerate() {
                    let rec = *recording == Some((action, Some(i)));
                    let others: Vec<&str> = Binding::parse(text)
                        .and_then(|b| uses.get(&b.format()))
                        .map(|v| v.iter().filter(|a| **a != action).map(|a| a.label()).collect())
                        .unwrap_or_default();
                    match chip(ui, text, rec, &others) {
                        Chip::Edit => *recording = Some((action, Some(i))),
                        Chip::Remove => remove = Some(i),
                        Chip::None => {}
                    }
                }
                if let Some(i) = remove {
                    if let Some(l) = cfg.keys.get_mut(action.id()) {
                        l.remove(i);
                    }
                    *recording = None;
                }
                if list.is_empty() && *recording != Some((action, None)) {
                    ui.label(RichText::new("sin atajo").size(12.0).italics().color(theme.muted));
                }
                if *recording == Some((action, None)) {
                    recording_chip(ui);
                } else {
                    let add = ui.add(egui::Button::new(RichText::new("+").size(13.0)).corner_radius(CornerRadius::same(6)).min_size(Vec2::new(26.0, 24.0)));
                    if add.on_hover_text("Añadir otro atajo").clicked() {
                        *recording = Some((action, None));
                    }
                }
            });
        });
    });
}

enum Chip {
    None,
    Edit,
    Remove,
}

/// A shortcut as a key cap: click to change it, × to take it away. Outlined
/// in red when another action has it too.
fn chip(ui: &mut egui::Ui, text: &str, recording: bool, others: &[&str]) -> Chip {
    if recording {
        recording_chip(ui);
        return Chip::None;
    }
    let theme = Theme::get();
    let label = Binding::parse(text).map(|b| b.pretty()).unwrap_or_else(|| format!("⚠ {text}"));
    let font = FontId::monospace(12.0);
    let galley = ui.painter().layout_no_wrap(label, font, theme.fg);
    let size = Vec2::new(galley.size().x + 36.0, 26.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let x_rect = egui::Rect::from_center_size(egui::pos2(rect.right() - 12.0, rect.center().y), Vec2::splat(16.0));
    let over_x = resp.hovered() && ui.input(|i| i.pointer.hover_pos()).is_some_and(|p| x_rect.contains(p));
    let p = ui.painter();
    let fill = if resp.hovered() && !over_x { theme.panel_active } else { theme.panel };
    let conflict = !others.is_empty();
    let stroke = if conflict { Stroke::new(1.0, theme.danger) } else { Stroke::new(1.0, theme.border) };
    p.rect_filled(rect, CornerRadius::same(6), fill);
    p.rect_stroke(rect, CornerRadius::same(6), stroke, egui::StrokeKind::Inside);
    p.galley(egui::pos2(rect.left() + 10.0, rect.center().y - galley.size().y / 2.0), galley, theme.fg);
    if over_x {
        p.rect_filled(x_rect, CornerRadius::same(4), theme.danger.gamma_multiply(0.25));
    }
    p.text(x_rect.center(), egui::Align2::CENTER_CENTER, "×", FontId::proportional(14.0), if over_x { theme.danger } else { theme.muted });
    let hint = if conflict { format!("También en: {}", others.join(", ")) } else { "Clic: cambiar".to_owned() };
    let resp = resp.on_hover_text(hint).on_hover_cursor(egui::CursorIcon::PointingHand);
    if resp.clicked() {
        if over_x { Chip::Remove } else { Chip::Edit }
    } else {
        Chip::None
    }
}

fn recording_chip(ui: &mut egui::Ui) {
    let theme = Theme::get();
    // What is held right now, so it is plain the keys arrive.
    let m = ui.input(|i| i.modifiers);
    let mut held: Vec<&str> = Vec::new();
    if m.ctrl {
        held.push("Ctrl");
    }
    if m.shift {
        held.push("Shift");
    }
    if m.alt {
        held.push(if cfg!(target_os = "macos") { "⌥" } else { "Alt" });
    }
    if m.mac_cmd {
        held.push("⌘");
    }
    let text = if held.is_empty() { "Pulsa la combinación…  Esc cancela".to_owned() } else { format!("{}+…", held.join("+")) };
    Frame::new()
        .fill(theme.selection)
        .stroke(Stroke::new(1.0, theme.accent))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(10, 4))
        .show(ui, |ui| {
            ui.label(RichText::new(text).monospace().size(12.0).color(theme.fg));
        });
}
