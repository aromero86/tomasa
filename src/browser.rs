//! A browser pane: Chromium (CEF, through egui_webview) renders the page off
//! screen, and egui paints it as a texture in the pane's body. So the page is
//! one more thing egui draws: dialogs go over it, it scrolls with its column,
//! and the keyboard reaches it through egui, after the app's shortcuts. It
//! works the same on Wayland, X11, macOS and Windows.
//!
//! CEF is not in the app: it is downloaded the first time a page is opened
//! (a few hundred MB, into the cache folder), and starts with the first page.

use eframe::egui::{self, Rect, UiBuilder};
use egui_webview::{Url, WebViewInstance, WebViewSource};

pub struct Browser {
    pub id: u64,
    /// The page it opened with, or was last sent to from its header.
    pub url: String,
    pub custom_title: Option<String>,
    view: Option<WebViewInstance>,
    /// Why there is no page, when there is none and CEF is there.
    problem: Option<String>,
}

impl Browser {
    pub fn new(id: u64, url: String) -> Browser {
        Browser { id, url, custom_title: None, view: None, problem: None }
    }

    /// The page's address, short: what the header shows.
    pub fn title(&self) -> String {
        let url = self.current_url();
        let short = url.split("://").nth(1).unwrap_or(&url).trim_end_matches('/');
        if short.is_empty() { url } else { short.to_owned() }
    }

    pub fn display_title(&self) -> String {
        self.custom_title.clone().unwrap_or_else(|| self.title())
    }

    /// Paints the page over `rect`, creating it the first time (or offering
    /// to download CEF). `take_focus` gives it the keyboard. Returns whether
    /// it has the keyboard, or was clicked.
    pub fn show(&mut self, ui: &mut egui::Ui, rect: Rect, take_focus: bool) -> bool {
        if self.view.is_none() && self.problem.is_none() && egui_webview::cef_status().is_installed() {
            match parse(&self.url) {
                Some(url) => match WebViewInstance::new_cef(ui.ctx(), egui::Id::unique(("browser", self.id)), &WebViewSource::Url(url)) {
                    Ok(v) => self.view = Some(v),
                    Err(e) => self.problem = Some(e.to_string()),
                },
                None => self.problem = Some(format!("Dirección no válida: {}", self.url)),
            }
        }
        let mut focused = false;
        ui.scope_builder(UiBuilder::new().max_rect(rect), |ui| {
            ui.set_clip_rect(rect.intersect(ui.clip_rect()));
            match (&mut self.view, &self.problem) {
                (Some(view), _) => {
                    let r = view.ui(ui, rect.size());
                    if take_focus {
                        r.response.request_focus();
                    }
                    focused = r.response.has_focus() || r.response.clicked();
                }
                (None, Some(problem)) => {
                    ui.centered_and_justified(|ui| ui.label(problem.as_str()));
                }
                (None, None) => {
                    // CEF is not on this machine yet: what it is, and the button.
                    ui.add_space((rect.height() / 2.0 - 60.0).max(8.0));
                    ui.vertical_centered(|ui| {
                        ui.label("Las páginas se ven con Chromium, que se descarga una vez.");
                        ui.add_space(8.0);
                        egui_webview::cef_install_ui(ui);
                    });
                }
            }
        });
        focused
    }

    /// After egui's pass, from the app's output hook.
    pub fn place(&mut self, ctx: &egui::Context, output: &egui::FullOutput) {
        if let Some(v) = &mut self.view {
            v.place(ctx, &output.platform_output.embedded_views);
        }
    }

    pub fn load(&mut self, url: String) {
        self.url = url;
        self.problem = None;
        if let (Some(v), Some(url)) = (&mut self.view, parse(&self.url)) {
            v.load_url(url);
        }
    }

    pub fn reload(&mut self) {
        if let Some(v) = &mut self.view {
            v.reload();
        }
    }

    pub fn back(&mut self) {
        if let Some(v) = &mut self.view {
            v.back();
        }
    }

    /// The address the page is at now (it may have navigated).
    pub fn current_url(&self) -> String {
        use egui_webview::PageStatus;
        match self.view.as_ref().map(|v| v.status()) {
            Some(PageStatus::Loading { url } | PageStatus::Loaded { url } | PageStatus::LoadFailed { url, .. }) => url.to_string(),
            _ => self.url.clone(),
        }
    }
}

fn parse(url: &str) -> Option<Url> {
    Url::parse(url).ok()
}
