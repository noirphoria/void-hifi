#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

extern "C" {
    fn mi_collect(force: bool);
}

/// Forces `mimalloc` to return unused heap segments to the OS (Windows/Linux/macOS),
/// preventing RAM from climbing monotonically over long listening sessions.
/// When `trim_working_set` is true on Windows (e.g. minimized to tray or periodic track GC),
/// also asks the OS to trim cold working-set pages.
pub fn reclaim_allocator_memory(trim_working_set: bool) {
    unsafe {
        mi_collect(true);
    }
    #[cfg(target_os = "windows")]
    if trim_working_set {
        extern "system" {
            fn GetCurrentProcess() -> isize;
            fn SetProcessWorkingSetSize(
                h_process: isize,
                dw_minimum_working_set_size: usize,
                dw_maximum_working_set_size: usize,
            ) -> i32;
        }
        unsafe {
            let proc = GetCurrentProcess();
            let _ = SetProcessWorkingSetSize(proc, usize::MAX, usize::MAX);
        }
    }
    #[cfg(not(target_os = "windows"))]
    let _ = trim_working_set;
}

mod app;
mod audio;
mod config;
mod discord_rpc;
mod error_log;
mod gpu;
mod http;
mod i18n;
mod lyrics;
mod models;
mod scanner;
mod scrobble;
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

#[cfg(test)]
mod tests {
    #[test]
    fn reclaim_allocator_memory_executes_safely_after_large_drop() {
        let mut buf: Vec<u8> = vec![0xA5; 8 * 1024 * 1024];
        buf[0] = 0x5A;
        drop(buf);
        super::reclaim_allocator_memory(false);
    }
}
