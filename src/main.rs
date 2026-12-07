#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

mod app;
mod audio;
mod config;
mod discord_rpc;
mod error_log;
mod gpu;
mod i18n;
mod lyrics;
mod models;
mod scanner;
mod stats;
mod streaming;
mod taskbar;
mod taskbar_widget;
mod ui;
mod updater;

use std::path::PathBuf;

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

#[cfg(target_os = "windows")]
fn harden_windows_dll_search_order() {
    use windows::core::w;
    use windows::Win32::System::LibraryLoader::{
        LoadLibraryExW, SetDefaultDllDirectories, LOAD_LIBRARY_SEARCH_SYSTEM32,
    };
    // Prevent proxy/injector DLLs sitting next to the exe (e.g. OptiScaler d3d12.dll / dxgi.dll
    // on Desktop) from hijacking wgpu's GPU initialization.
    unsafe {
        let _ = SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32);
        let _ = LoadLibraryExW(w!("dxgi.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32);
        let _ = LoadLibraryExW(w!("d3d12.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32);
        let _ = LoadLibraryExW(w!("vulkan-1.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32);
    }
}

fn main() {
    #[cfg(target_os = "windows")]
    harden_windows_dll_search_order();
    error_log::install_panic_hook();
    let screenshot_dir = parse_screenshot_dir();
    if screenshot_dir.is_some() {
        config::disable_disk_writes();
    } else if !taskbar::acquire_single_instance_or_activate() {
        return;
    }
    if let Err(err) = gpu::runner::run_void_app(screenshot_dir) {
        error_log::record("main.runner", &err);
    }
}
