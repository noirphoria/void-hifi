#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod audio;
mod config;
mod discord_rpc;
mod error_log;
mod i18n;
mod lyrics;
mod models;
mod scanner;
mod stats;
mod streaming;
mod taskbar;
mod ui;
mod updater;

use app::VoidHiFiApp;
use egui::{IconData, ViewportBuilder};
use std::path::PathBuf;
use std::sync::Arc;

fn parse_screenshot_dir() -> Option<PathBuf> {
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--capture-screenshots" {
            let dir = args
                .next()
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("docs/screenshots"));
            return Some(dir);
        }
    }
    None
}

fn main() -> eframe::Result<()> {
    error_log::install_panic_hook();
    let screenshot_dir = parse_screenshot_dir();
    let icon_rgba = ui::icons::generate_void_v_icon_rgba(64);
    let app_icon = Arc::new(IconData {
        rgba: icon_rgba,
        width: 64,
        height: 64,
    });

    #[cfg(target_os = "macos")]
    let viewport = ViewportBuilder::default()
        .with_title("VOID")
        .with_icon(app_icon)
        .with_decorations(true)
        .with_transparent(false)
        .with_fullsize_content_view(true)
        .with_title_shown(false)
        .with_titlebar_shown(false)
        .with_titlebar_buttons_shown(true)
        .with_inner_size([1120.0, 700.0])
        .with_min_inner_size([310.0, 330.0]);

    #[cfg(not(target_os = "macos"))]
    let viewport = ViewportBuilder::default()
        .with_title("VOID")
        .with_icon(app_icon)
        .with_decorations(false)
        .with_transparent(true)
        .with_inner_size([1120.0, 700.0])
        .with_min_inner_size([310.0, 330.0]);

    let native_options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    eframe::run_native(
        "VOID",
        native_options,
        Box::new(move |cc| Ok(Box::new(VoidHiFiApp::new_with_mode(cc, screenshot_dir)))),
    )
}
