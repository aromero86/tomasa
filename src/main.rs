// No console window behind the app on Windows.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod browser;
mod link;
mod portless;
mod server;
mod config;
mod fonts;
mod git;
mod repo_dialog;
mod settings;
mod store;
mod term;
mod theme;
mod worktree_setup;
mod strip;

use std::path::PathBuf;

fn main() -> eframe::Result {
    // The terminals' server: a process of its own, with nothing of the window.
    #[cfg(unix)]
    if std::env::args_os().nth(1).is_some_and(|a| a == "--server") {
        server::run();
        return Ok(());
    }

    // First of all: Chromium runs its helper processes (renderer, GPU…) from
    // this same executable, and in one of those this hands the process over
    // to CEF and never returns. In the app it only gets ready: CEF starts
    // with the first page.
    // Chromium's own log (a failed TLS handshake of some ad on a page…)
    // would fill the terminal the app was started from: only what kills it.
    let _runtime = egui_webview::Runtime::with_cef_options(egui_webview::CefInitOptions {
        log_severity: egui_webview::CefLogSeverity::Fatal,
        ..Default::default()
    });

    // TERM and COLORTERM for every shell we start.
    alacritty_terminal::tty::setup_env();

    let start = std::env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .or_else(|| std::env::current_dir().ok())
        .and_then(|p| p.canonicalize().ok());

    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("refiner")
            .with_app_id("refiner-desktop")
            .with_inner_size([1280.0, 800.0])
            .with_min_inner_size([640.0, 400.0]),
        // ctrl+c, ctrl+v and ctrl+x belong to the programs in the terminals.
        clipboard_shortcuts: false,
        ..Default::default()
    };
    eframe::run_native("refiner", options, Box::new(|cc| Ok(Box::new(app::App::new(cc, start)))))
}
