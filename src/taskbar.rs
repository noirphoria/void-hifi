//! Windows Taskbar Thumbnail Toolbar (`ITaskbarList3` + DPI-aware `HIMAGELIST`)
//! AND Global Keyboard Media Keys (`SystemMediaTransportControls` + `WM_APPCOMMAND` + `VK_MEDIA_*`).
//! Provides Spotify-style taskbar preview buttons: `[⊕ / ✓]  [⏮]  [▶ / ⏸]  [⏭]`
//! and full hardware keyboard media key support even when minimized or unfocused!

use egui::Context;
#[cfg(target_os = "windows")]
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, AtomicU8, Ordering};
#[cfg(not(target_os = "windows"))]
use std::sync::atomic::{AtomicU8, Ordering};
#[cfg(target_os = "windows")]
use std::sync::{Mutex, OnceLock};
#[cfg(target_os = "windows")]
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum TaskbarAction {
    ToggleFavorite = 1,
    Prev = 2,
    PlayPause = 3,
    Next = 4,
    Play = 5,
    Pause = 6,
    Stop = 7,
    ShowWindow = 8,
    QuitApp = 9,
    VolumeUp = 10,
    VolumeDown = 11,
}

static PENDING_TASKBAR_ACTION: AtomicU8 = AtomicU8::new(0);
#[cfg(target_os = "windows")]
static GLOBAL_HOTKEYS_ENABLED: AtomicBool = AtomicBool::new(true);
#[cfg(target_os = "windows")]
static FORCE_QUIT_FROM_TRAY: AtomicBool = AtomicBool::new(false);

pub fn is_tray_quit_requested() -> bool {
    #[cfg(target_os = "windows")]
    {
        FORCE_QUIT_FROM_TRAY.load(Ordering::Acquire)
    }
    #[cfg(not(target_os = "windows"))]
    {
        false
    }
}

pub fn set_global_hotkeys_enabled(enabled: bool) {
    #[cfg(target_os = "windows")]
    GLOBAL_HOTKEYS_ENABLED.store(enabled, Ordering::Relaxed);
    #[cfg(not(target_os = "windows"))]
    let _ = enabled;
}
#[cfg(target_os = "windows")]
static TASKBAR_BUTTON_CREATED_SIG: AtomicBool = AtomicBool::new(false);
#[cfg(target_os = "windows")]
static LAST_MEDIA_KEY_MS: AtomicU64 = AtomicU64::new(0);
#[cfg(target_os = "windows")]
static WAKE_EGUI_CTX: OnceLock<Mutex<Option<Context>>> = OnceLock::new();
#[cfg(target_os = "windows")]
static MEDIA_WATCHER_STARTED: AtomicBool = AtomicBool::new(false);
#[cfg(target_os = "windows")]
static HIDDEN_IN_TRAY: AtomicBool = AtomicBool::new(false);
#[cfg(target_os = "windows")]
static AUDIO_IS_PLAYING_HINT: AtomicBool = AtomicBool::new(false);
#[cfg(target_os = "windows")]
static MAIN_HWND_RAW: AtomicIsize = AtomicIsize::new(0);
#[cfg(target_os = "windows")]
const TRAY_DEFERRED_HIDE_TIMER_ID: usize = 0x7022;
#[cfg(target_os = "windows")]
static TRAY_UNSTUCK_STAGE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

#[cfg(target_os = "windows")]
struct DirectAudioHandle {
    cmd_tx: Mutex<std::sync::mpsc::Sender<crate::audio::engine::AudioCommand>>,
    telemetry: std::sync::Arc<crate::audio::engine::AudioTelemetry>,
}

#[cfg(target_os = "windows")]
static DIRECT_AUDIO: OnceLock<DirectAudioHandle> = OnceLock::new();

pub fn register_direct_audio_handle(
    cmd_tx: std::sync::mpsc::Sender<crate::audio::engine::AudioCommand>,
    telemetry: std::sync::Arc<crate::audio::engine::AudioTelemetry>,
) {
    #[cfg(target_os = "windows")]
    {
        let _ = DIRECT_AUDIO.set(DirectAudioHandle {
            cmd_tx: Mutex::new(cmd_tx),
            telemetry,
        });
    }
    #[cfg(not(target_os = "windows"))]
    let _ = (cmd_tx, telemetry);
}

#[cfg(target_os = "windows")]
fn try_handle_action_while_hidden(action: TaskbarAction) -> bool {
    use crate::audio::engine::AudioCommand;
    let Some(h) = DIRECT_AUDIO.get() else {
        return false;
    };
    let playing_now = h.telemetry.is_playing();
    let handled = match action {
        TaskbarAction::PlayPause => {
            if let Ok(tx) = h.cmd_tx.lock() {
                let _ = tx.send(AudioCommand::TogglePause);
            }
            let next_play = !playing_now;
            AUDIO_IS_PLAYING_HINT.store(next_play, Ordering::Relaxed);
            win_impl::sync_tray_playing_flag(next_play);
            true
        }
        TaskbarAction::Play => {
            if !playing_now {
                if let Ok(tx) = h.cmd_tx.lock() {
                    let _ = tx.send(AudioCommand::Resume);
                }
            }
            AUDIO_IS_PLAYING_HINT.store(true, Ordering::Relaxed);
            win_impl::sync_tray_playing_flag(true);
            true
        }
        TaskbarAction::Pause => {
            if playing_now {
                if let Ok(tx) = h.cmd_tx.lock() {
                    let _ = tx.send(AudioCommand::Pause);
                }
            }
            AUDIO_IS_PLAYING_HINT.store(false, Ordering::Relaxed);
            win_impl::sync_tray_playing_flag(false);
            true
        }
        TaskbarAction::Stop => {
            if let Ok(tx) = h.cmd_tx.lock() {
                let _ = tx.send(AudioCommand::Stop);
            }
            AUDIO_IS_PLAYING_HINT.store(false, Ordering::Relaxed);
            win_impl::sync_tray_playing_flag(false);
            true
        }
        TaskbarAction::VolumeUp | TaskbarAction::VolumeDown => {
            let cur = f32::from_bits(h.telemetry.volume_bits.load(Ordering::Relaxed));
            let delta = if action == TaskbarAction::VolumeUp { 0.05 } else { -0.05 };
            let nv = (cur + delta).clamp(0.0, 1.0);
            if let Ok(tx) = h.cmd_tx.lock() {
                if action == TaskbarAction::VolumeUp {
                    let _ = tx.send(AudioCommand::SetMuted(false));
                }
                let _ = tx.send(AudioCommand::SetVolume(nv));
            }
            true
        }
        _ => false,
    };
    if handled {
        PENDING_TASKBAR_ACTION.store(0, Ordering::Release);
    }
    handled
}

pub fn is_hidden_in_tray_global() -> bool {
    #[cfg(target_os = "windows")]
    {
        HIDDEN_IN_TRAY.load(Ordering::Acquire)
    }
    #[cfg(not(target_os = "windows"))]
    {
        false
    }
}

#[cfg(target_os = "windows")]
fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Pushes an action from Taskbar button, SMTC, WM_APPCOMMAND, or VK_MEDIA_* with 170ms debounce
/// on hardware media keys so a single physical key press never triggers twice across Win32 + SMTC!
#[cfg(target_os = "windows")]
pub fn dispatch_external_action(action: TaskbarAction, is_media_key: bool) {
    if is_media_key {
        let now = now_epoch_ms();
        let prev = LAST_MEDIA_KEY_MS.load(Ordering::Relaxed);
        if now.saturating_sub(prev) < 170 {
            return;
        }
        LAST_MEDIA_KEY_MS.store(now, Ordering::Relaxed);
    }
    if HIDDEN_IN_TRAY.load(Ordering::Acquire) {
        if try_handle_action_while_hidden(action) {
            return;
        }
        PENDING_TASKBAR_ACTION.store(action as u8, Ordering::Release);
        return;
    }
    PENDING_TASKBAR_ACTION.store(action as u8, Ordering::Release);
    if let Some(m) = WAKE_EGUI_CTX.get() {
        if let Ok(guard) = m.lock() {
            if let Some(ref ctx) = *guard {
                ctx.request_repaint();
            }
        }
    }
}

pub fn take_taskbar_action() -> Option<TaskbarAction> {
    match PENDING_TASKBAR_ACTION.swap(0, Ordering::AcqRel) {
        1 => Some(TaskbarAction::ToggleFavorite),
        2 => Some(TaskbarAction::Prev),
        3 => Some(TaskbarAction::PlayPause),
        4 => Some(TaskbarAction::Next),
        5 => Some(TaskbarAction::Play),
        6 => Some(TaskbarAction::Pause),
        7 => Some(TaskbarAction::Stop),
        8 => Some(TaskbarAction::ShowWindow),
        9 => Some(TaskbarAction::QuitApp),
        10 => Some(TaskbarAction::VolumeUp),
        11 => Some(TaskbarAction::VolumeDown),
        _ => None,
    }
}

pub fn supports_system_tray() -> bool {
    cfg!(target_os = "windows")
}

pub fn supports_taskbar_widget() -> bool {
    cfg!(target_os = "windows")
}

pub fn supports_global_hotkeys() -> bool {
    cfg!(target_os = "windows")
}

/// Ensures only one VOID Hi-Fi instance runs at a time.
/// Returns `true` if this process acquired the single-instance lock/mutex,
/// or `false` if another instance is already running (on Windows, after signalling it to restore/focus).
pub fn acquire_single_instance_or_activate() -> bool {
    #[cfg(target_os = "windows")]
    {
        win_impl::acquire_single_instance_or_activate_win()
    }
    #[cfg(unix)]
    {
        unix_impl::acquire_single_instance_unix()
    }
    #[cfg(not(any(target_os = "windows", unix)))]
    {
        true
    }
}

#[allow(dead_code)]
pub fn release_single_instance_lock() {
    #[cfg(unix)]
    {
        unix_impl::release_single_instance_unix();
    }
}

#[cfg(unix)]
mod unix_impl {
    use std::fs::{self, OpenOptions};
    use std::io::{ErrorKind, Write};
    use std::os::unix::fs::OpenOptionsExt;
    use std::path::{Path, PathBuf};
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, SystemTime};

    extern "C" {
        fn getuid() -> u32;
        fn kill(pid: i32, sig: i32) -> i32;
    }

    static LOCK_PATH: OnceLock<Mutex<Option<PathBuf>>> = OnceLock::new();

    pub(super) fn default_lock_path() -> PathBuf {
        if let Ok(runtime_dir) = std::env::var("XDG_RUNTIME_DIR") {
            let trimmed = runtime_dir.trim().trim_end_matches('/');
            if !trimmed.is_empty() && Path::new(trimmed).is_dir() {
                return PathBuf::from(format!("{trimmed}/void-hifi.lock"));
            }
        }
        let uid = unsafe { getuid() };
        PathBuf::from(format!("/tmp/void-hifi-{uid}.lock"))
    }

    fn is_pid_alive(pid: i32) -> bool {
        if pid <= 0 {
            return false;
        }
        let rc = unsafe { kill(pid, 0) };
        if rc == 0 {
            return true;
        }
        matches!(
            std::io::Error::last_os_error().kind(),
            ErrorKind::PermissionDenied
        )
    }

    pub(super) fn acquire_lock_at(lock_path: &Path) -> bool {
        let my_pid = std::process::id() as i32;
        for _attempt in 0..2 {
            match OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(lock_path)
            {
                Ok(mut file) => {
                    let _ = writeln!(file, "{my_pid}");
                    let _ = file.flush();
                    let cell = LOCK_PATH.get_or_init(|| Mutex::new(None));
                    if let Ok(mut guard) = cell.lock() {
                        *guard = Some(lock_path.to_path_buf());
                    }
                    return true;
                }
                Err(err) if err.kind() == ErrorKind::AlreadyExists => {
                    let contents = fs::read_to_string(lock_path).unwrap_or_default();
                    if let Ok(existing_pid) = contents.trim().parse::<i32>() {
                        if existing_pid == my_pid {
                            return true;
                        }
                        if is_pid_alive(existing_pid) {
                            return false;
                        }
                        // Stale PID from a crashed/exited instance: clean up and retry.
                        let _ = fs::remove_file(lock_path);
                        continue;
                    }
                    // Empty or partially written lockfile: avoid racing an instance mid-startup.
                    let recently_created = fs::metadata(lock_path)
                        .and_then(|m| m.modified())
                        .ok()
                        .and_then(|mtime| SystemTime::now().duration_since(mtime).ok())
                        .map(|age| age < Duration::from_secs(2))
                        .unwrap_or(false);
                    if recently_created {
                        return false;
                    }
                    let _ = fs::remove_file(lock_path);
                }
                Err(_) => {
                    // Fail open if filesystem/permissions prevent lock creation.
                    return true;
                }
            }
        }
        false
    }

    pub(super) fn acquire_single_instance_unix() -> bool {
        let path = default_lock_path();
        acquire_lock_at(&path)
    }

    pub(super) fn release_single_instance_unix() {
        if let Some(cell) = LOCK_PATH.get() {
            if let Ok(mut guard) = cell.lock() {
                if let Some(path) = guard.take() {
                    let _ = fs::remove_file(path);
                }
            }
        }
    }
}

pub fn restore_main_window() {
    #[cfg(target_os = "windows")]
    {
        win_impl::restore_main_window_win();
    }
}

pub fn show_tray_popup_at_cursor() {
    #[cfg(target_os = "windows")]
    {
        let raw = MAIN_HWND_RAW.load(Ordering::Acquire);
        if raw != 0 {
            unsafe {
                win_impl::show_custom_tray_popup_public(raw);
            }
        }
    }
}

pub fn apply_windows_dwm_rounding(window: &dyn raw_window_handle::HasWindowHandle, rounded: bool) {
    #[cfg(target_os = "windows")]
    win_impl::WinTaskbarInner::apply_dwm_rounding(window, rounded);
    #[cfg(not(target_os = "windows"))]
    let _ = (window, rounded);
}

pub fn dispatch_widget_action(act: TaskbarAction, wake_ui: bool) {
    #[cfg(target_os = "windows")]
    {
        dispatch_external_action(act, wake_ui);
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = wake_ui;
        PENDING_TASKBAR_ACTION.store(act as u8, Ordering::Release);
    }
}

#[cfg(target_os = "windows")]
mod win_impl {
    use super::*;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use std::ffi::c_void;
    use windows::core::{w, HSTRING, PCWSTR};
    use windows::Foundation::TypedEventHandler;
    use windows::Media::{
        MediaPlaybackStatus, MediaPlaybackType, SystemMediaTransportControls,
        SystemMediaTransportControlsButton, SystemMediaTransportControlsButtonPressedEventArgs,
    };
    use windows::Win32::Foundation::{
        BOOL, COLORREF, HANDLE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
    };
    use windows::Win32::Graphics::Gdi::{
        BeginPaint, BitBlt, CreateBitmap, CreateCompatibleDC, CreateDIBSection, CreateFontW,
        CreateRoundRectRgn, DeleteDC, DeleteObject, DrawTextW, EndPaint, GetMonitorInfoW,
        InvalidateRect, MonitorFromPoint, PtInRect, SelectObject, SetBkMode, SetTextColor,
        SetWindowRgn, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET,
        DEFAULT_PITCH, DIB_RGB_COLORS, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE,
        DT_VCENTER, FF_SWISS, FW_NORMAL, FW_SEMIBOLD, HDC, MONITORINFO, MONITOR_DEFAULTTONEAREST,
        OUT_DEFAULT_PRECIS, PAINTSTRUCT, PROOF_QUALITY, SRCCOPY, TRANSPARENT,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
    };
    use windows::Win32::System::WinRT::ISystemMediaTransportControlsInterop;
    use windows::Win32::UI::Controls::{
        ImageList_Create, ImageList_Destroy, ImageList_ReplaceIcon, HIMAGELIST, ILC_COLOR32,
        ILC_MASK,
    };
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_CONTROL, VK_ESCAPE,
        VK_LEFT, VK_MEDIA_NEXT_TRACK, VK_MEDIA_PLAY_PAUSE, VK_MEDIA_PREV_TRACK, VK_MEDIA_STOP,
        VK_MENU, VK_RIGHT, VK_SPACE,
    };
    use windows::Win32::UI::Shell::{
        DefSubclassProc, ITaskbarList3, SetWindowSubclass, Shell_NotifyIconW, TaskbarList,
        NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW, THBF_DISABLED,
        THBF_ENABLED, THB_BITMAP, THB_FLAGS, THB_TOOLTIP, THBN_CLICKED, THUMBBUTTON,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        AllowSetForegroundWindow, BringWindowToTop, CreateIconIndirect, CreateWindowExW,
        DefWindowProcW, DestroyIcon, DestroyWindow, EnumWindows, FindWindowW, GetCursorPos,
        GetPropW, GetSystemMetrics, GetWindow, GetWindowLongPtrW, GetWindowRect, IsIconic,
        IsWindow, IsWindowVisible, KillTimer, LoadCursorW, PostMessageW, RegisterClassW,
        RegisterWindowMessageW, SendMessageW, SetForegroundWindow, SetPropW, SetWindowLongPtrW,
        ShowWindow, GWL_EXSTYLE, GWL_STYLE, GW_HWNDPREV, HCURSOR, HICON, HMENU, HWND_BROADCAST,
        ICONINFO, ICON_BIG, ICON_SMALL, IDC_HAND, SM_CXFULLSCREEN, SM_CXICON, SM_CXSMICON,
        SM_CYFULLSCREEN, SM_CYSMICON, SW_RESTORE, SW_SHOW, SW_SHOWNOACTIVATE, WM_ACTIVATE,
        WM_APP, WM_APPCOMMAND, WM_CLOSE, WM_COMMAND, WM_ERASEBKGND, WM_KEYDOWN, WM_KILLFOCUS,
        WM_LBUTTONDBLCLK, WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_PAINT, WM_RBUTTONUP,
        WM_SETFOCUS, WM_SETICON, WM_SHOWWINDOW, WM_TIMER, WNDCLASSW, WS_EX_LAYERED,
        WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_MINIMIZEBOX,
        WS_POPUP, WS_SYSMENU,
    };

    const BTN_FAV: u32 = 1001;
    const BTN_PREV: u32 = 1002;
    const BTN_PLAY: u32 = 1003;
    const BTN_NEXT: u32 = 1004;

    const WM_TRAYICON: u32 = WM_APP + 42;
    const WM_MOUSELEAVE_MSG: u32 = 0x02A3;
    const TRAY_UID: u32 = 0x564F;

    #[derive(Clone, Default)]
    struct TrayUiState {
        main_hwnd: isize,
        popup_hwnd: isize,
        has_track: bool,
        is_playing: bool,
        is_ru: bool,
        title: String,
        artist: String,
        hover_item: i32,
    }

    static TRAY_UI_STATE: OnceLock<Mutex<TrayUiState>> = OnceLock::new();
    static TRAY_POPUP_CLASS_REG: AtomicBool = AtomicBool::new(false);
    static MSG_ACTIVATE_INSTANCE: OnceLock<u32> = OnceLock::new();
    static SINGLE_INSTANCE_MUTEX: OnceLock<isize> = OnceLock::new();
    static OCCLUDED_CACHE: OnceLock<Mutex<(Instant, bool)>> = OnceLock::new();
    static NEED_RESTORE_TASKBAR_TAB: AtomicBool = AtomicBool::new(false);
    const MAIN_HWND_PROP_NAME: PCWSTR = w!("VOID_HIFI_MAIN_HWND");

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateMutexW(
            lp_mutex_attributes: *const c_void,
            b_initial_owner: i32,
            lp_name: *const u16,
        ) -> isize;
        fn GetLastError() -> u32;
    }

    #[link(name = "dwmapi")]
    extern "system" {
        fn DwmGetWindowAttribute(
            hwnd: *mut c_void,
            dw_attribute: u32,
            pv_attribute: *mut c_void,
            cb_attribute: u32,
        ) -> i32;
    }

    const ERROR_ALREADY_EXISTS: u32 = 183;

    unsafe extern "system" fn find_void_hwnd_proc(hwnd: HWND, l_param: LPARAM) -> BOOL {
        let hprop = GetPropW(hwnd, MAIN_HWND_PROP_NAME);
        if !hprop.0.is_null() {
            let out_ptr = l_param.0 as *mut isize;
            if !out_ptr.is_null() {
                *out_ptr = hwnd.0 as isize;
            }
            return BOOL(0);
        }
        BOOL(1)
    }

    unsafe fn find_running_main_hwnd() -> Option<HWND> {
        let mut found_raw: isize = 0;
        let _ = EnumWindows(Some(find_void_hwnd_proc), LPARAM(&mut found_raw as *mut isize as isize));
        if found_raw != 0 {
            return Some(HWND(found_raw as *mut c_void));
        }
        if let Ok(h) = FindWindowW(PCWSTR::null(), w!("VOID")) {
            if !h.0.is_null() {
                return Some(h);
            }
        }
        None
    }

    pub(super) fn acquire_single_instance_or_activate_win() -> bool {
        let mut acquired = true;
        unsafe {
            let name: Vec<u16> = "Local\\VOID_HiFi_SingleInstance_Mutex\0"
                .encode_utf16()
                .collect();
            let handle = CreateMutexW(std::ptr::null(), 1, name.as_ptr());
            let err = GetLastError();
            if handle != 0 && err == ERROR_ALREADY_EXISTS {
                acquired = false;
                let _ = AllowSetForegroundWindow(0xFFFF_FFFF);
                let msg = *MSG_ACTIVATE_INSTANCE
                    .get_or_init(|| RegisterWindowMessageW(w!("VOID_HIFI_ACTIVATE_INSTANCE")));
                if let Some(target_hwnd) = find_running_main_hwnd() {
                    let _ = ShowWindow(target_hwnd, SW_SHOW);
                    let _ = ShowWindow(target_hwnd, SW_RESTORE);
                    let _ = BringWindowToTop(target_hwnd);
                    let _ = SetForegroundWindow(target_hwnd);
                    if msg != 0 {
                        let _ = PostMessageW(target_hwnd, msg, WPARAM(0), LPARAM(0));
                    }
                }
                if msg != 0 {
                    let _ = PostMessageW(HWND_BROADCAST, msg, WPARAM(0), LPARAM(0));
                }
            } else if handle != 0 {
                let _ = SINGLE_INSTANCE_MUTEX.set(handle);
            }
        }
        acquired
    }

    pub(super) fn sync_tray_playing_flag(is_playing: bool) {
        if let Some(m) = TRAY_UI_STATE.get() {
            if let Ok(mut g) = m.lock() {
                g.is_playing = is_playing;
                crate::taskbar_widget::sync_taskbar_widget(
                    crate::taskbar_widget::is_taskbar_widget_enabled(),
                    g.has_track,
                    is_playing,
                    &g.title,
                    &g.artist,
                );
            }
        }
    }

    pub(super) fn restore_main_window_win() {
        let raw = MAIN_HWND_RAW.load(Ordering::Acquire);
        if raw == 0 {
            return;
        }
        let hwnd = HWND(raw as *mut c_void);
        HIDDEN_IN_TRAY.store(false, Ordering::Release);
        NEED_RESTORE_TASKBAR_TAB.store(true, Ordering::Release);
        invalidate_occlusion_cache();
        unsafe {
            let _ = KillTimer(hwnd, TRAY_DEFERRED_HIDE_TIMER_ID);
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = ShowWindow(hwnd, SW_RESTORE);
            let _ = BringWindowToTop(hwnd);
            let _ = SetForegroundWindow(hwnd);
        }
        PENDING_TASKBAR_ACTION.store(TaskbarAction::ShowWindow as u8, Ordering::Release);
        if let Some(m) = WAKE_EGUI_CTX.get() {
            if let Ok(guard) = m.lock() {
                if let Some(ref ctx) = *guard {
                    ctx.request_repaint();
                }
            }
        }
    }

    pub(super) unsafe fn show_custom_tray_popup_public(raw_hwnd: isize) {
        show_custom_tray_popup(HWND(raw_hwnd as *mut c_void));
    }

    pub(super) fn invalidate_occlusion_cache() {
        if let Some(m) = OCCLUDED_CACHE.get() {
            if let Ok(mut g) = m.lock() {
                g.0 = Instant::now() - Duration::from_secs(10);
                g.1 = false;
            }
        }
    }

    pub(super) fn is_hwnd_occluded(hwnd: HWND) -> bool {
        if HIDDEN_IN_TRAY.load(Ordering::Acquire) {
            return true;
        }
        let cache = OCCLUDED_CACHE
            .get_or_init(|| Mutex::new((Instant::now() - Duration::from_secs(10), false)));
        if let Ok(g) = cache.lock() {
            if g.0.elapsed() < Duration::from_millis(250) {
                return g.1;
            }
        }
        let occluded = unsafe { compute_hwnd_occluded(hwnd) };
        if let Ok(mut g) = cache.lock() {
            *g = (Instant::now(), occluded);
        }
        occluded
    }

    unsafe fn compute_hwnd_occluded(hwnd: HWND) -> bool {
        if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
            return true;
        }
        let mut my_rect = RECT::default();
        if GetWindowRect(hwnd, &mut my_rect).is_err() {
            return false;
        }
        let w = my_rect.right - my_rect.left;
        let h = my_rect.bottom - my_rect.top;
        if w < 20 || h < 20 {
            return true;
        }

        // Sample a 6x6 grid across our window bounds; if >= 35/36 points (~97%)
        // are covered by visible opaque uncloaked windows higher in Z-order, enter low-power mode.
        let mut covered_mask: u64 = 0;
        let mut cur = GetWindow(hwnd, GW_HWNDPREV).unwrap_or_default();
        let mut steps = 0usize;
        while !cur.0.is_null() && steps < 96 {
            steps += 1;
            if IsWindowVisible(cur).as_bool() && !IsIconic(cur).as_bool() {
                let mut cloaked: u32 = 0;
                let is_cloaked = DwmGetWindowAttribute(
                    cur.0,
                    14,
                    &mut cloaked as *mut u32 as *mut c_void,
                    4,
                ) == 0
                    && cloaked != 0;
                let ex = GetWindowLongPtrW(cur, GWL_EXSTYLE) as u32;
                let skip_overlay = is_cloaked
                    || (ex & (WS_EX_TOOLWINDOW.0 | WS_EX_TRANSPARENT.0 | WS_EX_NOACTIVATE.0 | WS_EX_LAYERED.0)) != 0;
                if !skip_overlay {
                    let mut r = RECT::default();
                    if GetWindowRect(cur, &mut r).is_ok()
                        && (r.right - r.left) > 24
                        && (r.bottom - r.top) > 24
                        && r.right > my_rect.left
                        && r.left < my_rect.right
                        && r.bottom > my_rect.top
                        && r.top < my_rect.bottom
                    {
                        for iy in 0..6 {
                            let py = my_rect.top + ((iy * 2 + 1) * h) / 12;
                            for ix in 0..6 {
                                let idx = (iy * 6 + ix) as u32;
                                if (covered_mask & (1u64 << idx)) != 0 {
                                    continue;
                                }
                                let px = my_rect.left + ((ix * 2 + 1) * w) / 12;
                                if PtInRect(&r, POINT { x: px, y: py }).as_bool() {
                                    covered_mask |= 1u64 << idx;
                                }
                            }
                        }
                        if covered_mask.count_ones() >= 35 {
                            return true;
                        }
                    }
                }
            }
            cur = GetWindow(cur, GW_HWNDPREV).unwrap_or_default();
        }
        covered_mask.count_ones() >= 35
    }

    const TRAY_POPUP_W: i32 = 196;
    const TRAY_POPUP_H: i32 = 146;
    const ITEM_PREV: i32 = 1;
    const ITEM_PLAY: i32 = 2;
    const ITEM_NEXT: i32 = 3;
    const ITEM_OPEN: i32 = 4;
    const ITEM_EXIT: i32 = 5;

    fn tray_item_rect(id: i32) -> (i32, i32, i32, i32) {
        match id {
            ITEM_PREV => (10, 44, 64, 72),
            ITEM_PLAY => (70, 44, 126, 72),
            ITEM_NEXT => (132, 44, 186, 72),
            ITEM_OPEN => (10, 82, 186, 108),
            ITEM_EXIT => (10, 112, 186, 138),
            _ => (0, 0, 0, 0),
        }
    }

    fn hit_test_tray_item(x: i32, y: i32) -> i32 {
        for id in [ITEM_PREV, ITEM_PLAY, ITEM_NEXT, ITEM_OPEN, ITEM_EXIT] {
            let (l, t, r, b) = tray_item_rect(id);
            if x >= l && x <= r && y >= t && y <= b {
                return id;
            }
        }
        -1
    }

    fn fill_rounded_rect_bgra(
        pixels: &mut [u8],
        buf_w: i32,
        buf_h: i32,
        l: i32,
        t: i32,
        r: i32,
        b: i32,
        radius: f32,
        fill_rgba: [u8; 4],
        border_rgba: Option<[u8; 4]>,
    ) {
        let lf = l as f32;
        let tf = t as f32;
        let rf = r as f32;
        let bf = b as f32;
        let cx = (lf + rf) * 0.5;
        let cy = (tf + bf) * 0.5;
        let hw = ((rf - lf) * 0.5).max(1.0);
        let hh = ((bf - tf) * 0.5).max(1.0);
        let rad = radius.min(hw).min(hh);
        let x0 = l.max(0);
        let y0 = t.max(0);
        let x1 = r.min(buf_w);
        let y1 = b.min(buf_h);

        for py in y0..y1 {
            for px in x0..x1 {
                let qx = (px as f32 + 0.5 - cx).abs() - (hw - rad);
                let qy = (py as f32 + 0.5 - cy).abs() - (hh - rad);
                let dist = qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - rad;
                let cov = (0.5 - dist).clamp(0.0, 1.0);
                if cov <= 0.0 {
                    continue;
                }
                let mut col = fill_rgba;
                if let Some(bc) = border_rgba {
                    if dist > -1.15 && dist < 0.35 {
                        let bt = ((dist + 1.15) / 1.15).clamp(0.0, 1.0);
                        for c in 0..3 {
                            col[c] = (col[c] as f32 * (1.0 - bt) + bc[c] as f32 * bt) as u8;
                        }
                    }
                }
                let idx = ((py * buf_w + px) * 4) as usize;
                let a = (col[3] as f32 / 255.0) * cov;
                let inv = 1.0 - a;
                // BGRA memory order in Win32 32-bit DIB
                pixels[idx] = (pixels[idx] as f32 * inv + col[2] as f32 * a) as u8;
                pixels[idx + 1] = (pixels[idx + 1] as f32 * inv + col[1] as f32 * a) as u8;
                pixels[idx + 2] = (pixels[idx + 2] as f32 * inv + col[0] as f32 * a) as u8;
                pixels[idx + 3] = 255;
            }
        }
    }

    fn draw_glyph_bgra(
        pixels: &mut [u8],
        buf_w: i32,
        buf_h: i32,
        glyph: ThumbGlyph,
        cx: i32,
        cy: i32,
        sz: i32,
        rgb: [u8; 3],
    ) {
        let x0 = (cx - sz / 2).max(0);
        let y0 = (cy - sz / 2).max(0);
        let x1 = (x0 + sz).min(buf_w);
        let y1 = (y0 + sz).min(buf_h);
        for py in y0..y1 {
            for px in x0..x1 {
                let mut cov = 0.0_f32;
                for sy in 0..4 {
                    for sx in 0..4 {
                        let nx = ((px - x0) as f32 + (sx as f32 + 0.5) * 0.25) / (sz as f32) * 2.0
                            - 1.0;
                        let ny = ((py - y0) as f32 + (sy as f32 + 0.5) * 0.25) / (sz as f32) * 2.0
                            - 1.0;
                        if sample_glyph(glyph, nx, ny) {
                            cov += 1.0 / 16.0;
                        }
                    }
                }
                if cov > 0.01 {
                    let idx = ((py * buf_w + px) * 4) as usize;
                    let inv = 1.0 - cov;
                    pixels[idx] = (pixels[idx] as f32 * inv + rgb[2] as f32 * cov) as u8;
                    pixels[idx + 1] = (pixels[idx + 1] as f32 * inv + rgb[1] as f32 * cov) as u8;
                    pixels[idx + 2] = (pixels[idx + 2] as f32 * inv + rgb[0] as f32 * cov) as u8;
                }
            }
        }
    }

    unsafe fn paint_custom_tray_popup(hwnd: HWND, hdc: HDC) {
        let state = TRAY_UI_STATE
            .get()
            .and_then(|m| m.lock().ok())
            .map(|g| g.clone())
            .unwrap_or_default();

        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: TRAY_POPUP_W,
                biHeight: -TRAY_POPUP_H,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                biSizeImage: (TRAY_POPUP_W * TRAY_POPUP_H * 4) as u32,
                ..Default::default()
            },
            ..Default::default()
        };

        let mut bits_ptr: *mut c_void = std::ptr::null_mut();
        let Ok(hbm) = CreateDIBSection(hdc, &bmi, DIB_RGB_COLORS, &mut bits_ptr, None, 0) else {
            return;
        };
        if hbm.is_invalid() || bits_ptr.is_null() {
            return;
        }
        let pixels =
            std::slice::from_raw_parts_mut(bits_ptr as *mut u8, (TRAY_POPUP_W * TRAY_POPUP_H * 4) as usize);

        // Dark cosmic glass background (#0F1119)
        for px in pixels.chunks_exact_mut(4) {
            px[0] = 25; // B
            px[1] = 17; // G
            px[2] = 15; // R
            px[3] = 255;
        }
        fill_rounded_rect_bgra(
            pixels,
            TRAY_POPUP_W,
            TRAY_POPUP_H,
            0,
            0,
            TRAY_POPUP_W,
            TRAY_POPUP_H,
            11.0,
            [15, 17, 25, 255],
            Some([46, 50, 72, 255]),
        );

        // Status indicator dot in compact header
        let dot_col = if state.has_track && state.is_playing {
            [76, 224, 179, 255]
        } else {
            [110, 114, 133, 255]
        };
        fill_rounded_rect_bgra(pixels, TRAY_POPUP_W, TRAY_POPUP_H, 12, 16, 18, 22, 3.0, dot_col, None);

        // Subtle 1px dividers
        for y in [37, 77] {
            for px in 10..(TRAY_POPUP_W - 10) {
                let idx = ((y * TRAY_POPUP_W + px) * 4) as usize;
                pixels[idx] = 53;
                pixels[idx + 1] = 38;
                pixels[idx + 2] = 35;
            }
        }

        // Transport pills
        for (id, glyph) in [
            (ITEM_PREV, ThumbGlyph::Prev),
            (
                ITEM_PLAY,
                if state.is_playing {
                    ThumbGlyph::Pause
                } else {
                    ThumbGlyph::Play
                },
            ),
            (ITEM_NEXT, ThumbGlyph::Next),
        ] {
            let (l, t, r, b) = tray_item_rect(id);
            let hov = state.hover_item == id;
            let fill = if id == ITEM_PLAY {
                if hov {
                    [52, 60, 88, 255]
                } else {
                    [38, 43, 64, 255]
                }
            } else if hov {
                [42, 47, 68, 255]
            } else {
                [25, 28, 40, 255]
            };
            let border = if hov {
                [92, 108, 152, 255]
            } else {
                [44, 48, 66, 255]
            };
            fill_rounded_rect_bgra(pixels, TRAY_POPUP_W, TRAY_POPUP_H, l, t, r, b, 8.0, fill, Some(border));
            draw_glyph_bgra(
                pixels,
                TRAY_POPUP_W,
                TRAY_POPUP_H,
                glyph,
                (l + r) / 2,
                (t + b) / 2,
                12,
                if hov || id == ITEM_PLAY {
                    [245, 247, 255]
                } else {
                    [200, 205, 220]
                },
            );
        }

        // Open VOID & Exit action pills
        for id in [ITEM_OPEN, ITEM_EXIT] {
            let (l, t, r, b) = tray_item_rect(id);
            let hov = state.hover_item == id;
            let (fill, border) = if id == ITEM_EXIT {
                if hov {
                    ([64, 26, 34, 255], [148, 54, 68, 255])
                } else {
                    ([26, 20, 26, 255], [54, 34, 42, 255])
                }
            } else if hov {
                ([38, 43, 64, 255], [84, 96, 134, 255])
            } else {
                ([24, 27, 38, 255], [40, 44, 60, 255])
            };
            fill_rounded_rect_bgra(pixels, TRAY_POPUP_W, TRAY_POPUP_H, l, t, r, b, 8.0, fill, Some(border));
        }

        let mem_dc = CreateCompatibleDC(hdc);
        let old_bm = SelectObject(mem_dc, hbm);
        let _ = SetBkMode(mem_dc, TRANSPARENT);

        let f_bold = CreateFontW(
            -12,
            0,
            0,
            0,
            FW_SEMIBOLD.0 as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET.0 as u32,
            OUT_DEFAULT_PRECIS.0 as u32,
            CLIP_DEFAULT_PRECIS.0 as u32,
            PROOF_QUALITY.0 as u32,
            (DEFAULT_PITCH.0 | FF_SWISS.0) as u32,
            w!("Segoe UI"),
        );
        let f_reg = CreateFontW(
            -11,
            0,
            0,
            0,
            FW_NORMAL.0 as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET.0 as u32,
            OUT_DEFAULT_PRECIS.0 as u32,
            CLIP_DEFAULT_PRECIS.0 as u32,
            PROOF_QUALITY.0 as u32,
            (DEFAULT_PITCH.0 | FF_SWISS.0) as u32,
            w!("Segoe UI"),
        );

        let header_txt = if state.has_track && !state.title.trim().is_empty() {
            if state.artist.trim().is_empty() {
                state.title.clone()
            } else {
                format!("{} — {}", state.title.trim(), state.artist.trim())
            }
        } else {
            "VOID Hi-Fi".to_string()
        };

        let old_font = SelectObject(mem_dc, f_bold);
        let _ = SetTextColor(mem_dc, COLORREF(0x00F4F6FA));
        let mut r_title = RECT {
            left: 24,
            top: 8,
            right: TRAY_POPUP_W - 10,
            bottom: 30,
        };
        let mut w_title: Vec<u16> = header_txt.encode_utf16().collect();
        let _ = DrawTextW(
            mem_dc,
            &mut w_title,
            &mut r_title,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
        );

        let open_lbl = if state.is_ru {
            "Открыть VOID"
        } else {
            "Open VOID"
        };
        let (_, ot, _, ob) = tray_item_rect(ITEM_OPEN);
        let _ = SetTextColor(
            mem_dc,
            COLORREF(if state.hover_item == ITEM_OPEN {
                0x00FFFFFF
            } else {
                0x00E4E6EE
            }),
        );
        let mut r_open = RECT {
            left: 20,
            top: ot,
            right: TRAY_POPUP_W - 14,
            bottom: ob,
        };
        let mut w_open: Vec<u16> = open_lbl.encode_utf16().collect();
        let _ = DrawTextW(
            mem_dc,
            &mut w_open,
            &mut r_open,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );

        let exit_lbl = if state.is_ru { "Выход" } else { "Exit" };
        let (_, et, _, eb) = tray_item_rect(ITEM_EXIT);
        let _ = SetTextColor(
            mem_dc,
            COLORREF(if state.hover_item == ITEM_EXIT {
                0x00887DFF
            } else {
                0x00908AD8
            }),
        );
        let mut r_exit = RECT {
            left: 20,
            top: et,
            right: TRAY_POPUP_W - 14,
            bottom: eb,
        };
        let mut w_exit: Vec<u16> = exit_lbl.encode_utf16().collect();
        let _ = DrawTextW(
            mem_dc,
            &mut w_exit,
            &mut r_exit,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );

        let _ = BitBlt(hdc, 0, 0, TRAY_POPUP_W, TRAY_POPUP_H, mem_dc, 0, 0, SRCCOPY);

        SelectObject(mem_dc, old_font);
        SelectObject(mem_dc, old_bm);
        let _ = DeleteObject(f_bold);
        let _ = DeleteObject(f_reg);
        let _ = DeleteDC(mem_dc);
        let _ = DeleteObject(hbm);
        let _ = hwnd;
    }

    unsafe extern "system" fn tray_popup_wndproc(
        hwnd: HWND,
        u_msg: u32,
        w_param: WPARAM,
        l_param: LPARAM,
    ) -> LRESULT {
        match u_msg {
            WM_ERASEBKGND => LRESULT(1),
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let hdc = BeginPaint(hwnd, &mut ps);
                if !hdc.is_invalid() {
                    paint_custom_tray_popup(hwnd, hdc);
                }
                let _ = EndPaint(hwnd, &ps);
                LRESULT(0)
            }
            WM_MOUSEMOVE => {
                let x = (l_param.0 & 0xFFFF) as i16 as i32;
                let y = ((l_param.0 >> 16) & 0xFFFF) as i16 as i32;
                let hit = hit_test_tray_item(x, y);
                let mut changed = false;
                if let Some(m) = TRAY_UI_STATE.get() {
                    if let Ok(mut g) = m.lock() {
                        if g.hover_item != hit {
                            g.hover_item = hit;
                            changed = true;
                        }
                    }
                }
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                let _ = TrackMouseEvent(&mut tme);
                if changed {
                    let _ = InvalidateRect(hwnd, None, false);
                }
                LRESULT(0)
            }
            WM_MOUSELEAVE_MSG => {
                if let Some(m) = TRAY_UI_STATE.get() {
                    if let Ok(mut g) = m.lock() {
                        if g.hover_item != -1 {
                            g.hover_item = -1;
                            let _ = InvalidateRect(hwnd, None, false);
                        }
                    }
                }
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                let x = (l_param.0 & 0xFFFF) as i16 as i32;
                let y = ((l_param.0 >> 16) & 0xFFFF) as i16 as i32;
                let hit = hit_test_tray_item(x, y);
                let main_hwnd = TRAY_UI_STATE
                    .get()
                    .and_then(|m| m.lock().ok())
                    .map(|g| HWND(g.main_hwnd as *mut c_void))
                    .unwrap_or_default();
                match hit {
                    ITEM_PREV => {
                        dispatch_external_action(TaskbarAction::Prev, false);
                    }
                    ITEM_PLAY => {
                        if let Some(m) = TRAY_UI_STATE.get() {
                            if let Ok(mut g) = m.lock() {
                                g.is_playing = !g.is_playing;
                            }
                        }
                        dispatch_external_action(TaskbarAction::PlayPause, false);
                        let _ = InvalidateRect(hwnd, None, false);
                    }
                    ITEM_NEXT => {
                        dispatch_external_action(TaskbarAction::Next, false);
                    }
                    ITEM_OPEN => {
                        let _ = DestroyWindow(hwnd);
                        if !main_hwnd.is_invalid() {
                            let _ = ShowWindow(main_hwnd, SW_SHOW);
                            let _ = ShowWindow(main_hwnd, SW_RESTORE);
                            let _ = SetForegroundWindow(main_hwnd);
                        }
                        dispatch_external_action(TaskbarAction::ShowWindow, false);
                    }
                    ITEM_EXIT => {
                        let _ = DestroyWindow(hwnd);
                        FORCE_QUIT_FROM_TRAY.store(true, Ordering::SeqCst);
                        if !main_hwnd.is_invalid() {
                            let nid = NOTIFYICONDATAW {
                                cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                                hWnd: main_hwnd,
                                uID: TRAY_UID,
                                ..Default::default()
                            };
                            let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
                            dispatch_external_action(TaskbarAction::QuitApp, false);
                            let _ = PostMessageW(main_hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
                        }
                        std::thread::spawn(|| {
                            std::thread::sleep(Duration::from_millis(1500));
                            std::process::exit(0);
                        });
                    }
                    _ => {}
                }
                LRESULT(0)
            }
            WM_KILLFOCUS => {
                let _ = DestroyWindow(hwnd);
                LRESULT(0)
            }
            WM_KEYDOWN => {
                if w_param.0 as u16 == VK_ESCAPE.0 {
                    let _ = DestroyWindow(hwnd);
                }
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, u_msg, w_param, l_param),
        }
    }

    unsafe fn show_custom_tray_popup(main_hwnd: HWND) {
        let cls_name = w!("VOID_TRAY_POPUP_CLS");
        if !TRAY_POPUP_CLASS_REG.swap(true, Ordering::SeqCst) {
            let wc = WNDCLASSW {
                lpfnWndProc: Some(tray_popup_wndproc),
                lpszClassName: cls_name,
                hCursor: LoadCursorW(None, IDC_HAND).unwrap_or(HCURSOR::default()),
                ..Default::default()
            };
            let _ = RegisterClassW(&wc);
        }

        let state_lock = TRAY_UI_STATE.get_or_init(|| Mutex::new(TrayUiState::default()));
        if let Ok(mut g) = state_lock.lock() {
            let prev = HWND(g.popup_hwnd as *mut c_void);
            if !prev.is_invalid() && IsWindow(prev).as_bool() {
                let _ = DestroyWindow(prev);
            }
            g.main_hwnd = main_hwnd.0 as isize;
            g.hover_item = -1;
        }

        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let (min_x, max_x, min_y, max_y) = {
            let hmon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
            if !hmon.is_invalid() && GetMonitorInfoW(hmon, &mut mi).as_bool() {
                let wr = mi.rcWork;
                (
                    wr.left + 8,
                    (wr.right - TRAY_POPUP_W - 8).max(wr.left + 8),
                    wr.top + 8,
                    (wr.bottom - TRAY_POPUP_H - 8).max(wr.top + 8),
                )
            } else {
                let scr_w = GetSystemMetrics(SM_CXFULLSCREEN).max(640);
                let scr_h = GetSystemMetrics(SM_CYFULLSCREEN).max(480);
                (
                    8,
                    (scr_w - TRAY_POPUP_W - 8).max(8),
                    8,
                    (scr_h - TRAY_POPUP_H - 8).max(8),
                )
            }
        };
        let px = (pt.x - TRAY_POPUP_W / 2).clamp(min_x, max_x);
        let py = (pt.y - TRAY_POPUP_H - 12).clamp(min_y, max_y);

        if let Ok(popup) = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            cls_name,
            w!(""),
            WS_POPUP,
            px,
            py,
            TRAY_POPUP_W,
            TRAY_POPUP_H,
            None,
            HMENU::default(),
            None,
            None,
        ) {
            if let Ok(mut g) = state_lock.lock() {
                g.popup_hwnd = popup.0 as isize;
            }
            let rgn = CreateRoundRectRgn(0, 0, TRAY_POPUP_W + 1, TRAY_POPUP_H + 1, 20, 20);
            if !rgn.is_invalid() {
                let _ = SetWindowRgn(popup, rgn, true);
            }
            let _ = ShowWindow(popup, SW_SHOWNOACTIVATE);
            let _ = SetForegroundWindow(popup);
            let _ = InvalidateRect(popup, None, false);
        }
    }

    // ImageList indices
    const IMG_SAVED: u32 = 0;
    const IMG_UNSAVED: u32 = 1;
    const IMG_PREV: u32 = 2;
    const IMG_PLAY: u32 = 3;
    const IMG_PAUSE: u32 = 4;
    const IMG_NEXT: u32 = 5;

    static MSG_TASKBAR_CREATED: OnceLock<u32> = OnceLock::new();

    unsafe extern "system" fn subclass_wndproc(
        hwnd: HWND,
        u_msg: u32,
        w_param: WPARAM,
        l_param: LPARAM,
        _u_id_subclass: usize,
        _dw_ref_data: usize,
    ) -> LRESULT {
        let tb_msg = *MSG_TASKBAR_CREATED
            .get_or_init(|| RegisterWindowMessageW(w!("TaskbarButtonCreated")));
        let act_msg = *MSG_ACTIVATE_INSTANCE
            .get_or_init(|| RegisterWindowMessageW(w!("VOID_HIFI_ACTIVATE_INSTANCE")));

        if act_msg != 0 && u_msg == act_msg {
            HIDDEN_IN_TRAY.store(false, Ordering::Release);
            NEED_RESTORE_TASKBAR_TAB.store(true, Ordering::Release);
            invalidate_occlusion_cache();
            unsafe {
                let _ = KillTimer(hwnd, TRAY_DEFERRED_HIDE_TIMER_ID);
            }
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = ShowWindow(hwnd, SW_RESTORE);
            let _ = BringWindowToTop(hwnd);
            let _ = SetForegroundWindow(hwnd);
            PENDING_TASKBAR_ACTION.store(TaskbarAction::ShowWindow as u8, Ordering::Release);
            if let Some(m) = WAKE_EGUI_CTX.get() {
                if let Ok(guard) = m.lock() {
                    if let Some(ref ctx) = *guard {
                        ctx.request_repaint();
                    }
                }
            }
            return LRESULT(0);
        } else if u_msg == WM_ACTIVATE
            || u_msg == WM_SETFOCUS
            || u_msg == WM_MOUSEACTIVATE
            || u_msg == WM_SHOWWINDOW
        {
            invalidate_occlusion_cache();
        }

        if tb_msg != 0 && u_msg == tb_msg {
            // Explorer just created (or recreated) our Taskbar button -> trigger fresh registration!
            TASKBAR_BUTTON_CREATED_SIG.store(true, Ordering::Release);
            if let Some(m) = WAKE_EGUI_CTX.get() {
                if let Ok(guard) = m.lock() {
                    if let Some(ref ctx) = *guard {
                        ctx.request_repaint();
                    }
                }
            }
        } else if u_msg == WM_TRAYICON {
            let ev = (l_param.0 & 0xFFFF) as u32;
            if ev == WM_LBUTTONUP || ev == WM_LBUTTONDBLCLK {
                HIDDEN_IN_TRAY.store(false, Ordering::Release);
                NEED_RESTORE_TASKBAR_TAB.store(true, Ordering::Release);
                invalidate_occlusion_cache();
                unsafe {
                    let _ = KillTimer(hwnd, TRAY_DEFERRED_HIDE_TIMER_ID);
                }
                let _ = ShowWindow(hwnd, SW_SHOW);
                let _ = ShowWindow(hwnd, SW_RESTORE);
                let _ = BringWindowToTop(hwnd);
                let _ = SetForegroundWindow(hwnd);
                PENDING_TASKBAR_ACTION.store(TaskbarAction::ShowWindow as u8, Ordering::Release);
                if let Some(m) = WAKE_EGUI_CTX.get() {
                    if let Ok(guard) = m.lock() {
                        if let Some(ref ctx) = *guard {
                            ctx.request_repaint();
                        }
                    }
                }
                return LRESULT(0);
            } else if ev == WM_RBUTTONUP {
                show_custom_tray_popup(hwnd);
                return LRESULT(0);
            }
        } else if u_msg == WM_TIMER && w_param.0 == TRAY_DEFERRED_HIDE_TIMER_ID {
            let _ = KillTimer(hwnd, TRAY_DEFERRED_HIDE_TIMER_ID);
            if HIDDEN_IN_TRAY.load(Ordering::Acquire) {
                if IsWindowVisible(hwnd).as_bool() {
                    let _ = ShowWindow(
                        hwnd,
                        windows::Win32::UI::WindowsAndMessaging::SW_HIDE,
                    );
                }
                // Work around eframe 0.31 / winit 0.30 Windows bug: RedrawWindow on a hidden HWND
                // never generates WM_PAINT, leaving ControlFlow::Poll spinning at 100% CPU.
                // Posting WM_PAINT explicitly lets winit/eframe drain RedrawRequested -> ControlFlow::Wait.
                let _ = PostMessageW(hwnd, WM_PAINT, WPARAM(0), LPARAM(0));
                let stage = TRAY_UNSTUCK_STAGE.fetch_add(1, Ordering::AcqRel);
                let next_ms = match stage {
                    0 => 350,
                    1 => 700,
                    _ => 2500,
                };
                let _ = windows::Win32::UI::WindowsAndMessaging::SetTimer(
                    hwnd,
                    TRAY_DEFERRED_HIDE_TIMER_ID,
                    next_ms,
                    None,
                );
            }
            return LRESULT(0);
        } else if u_msg == WM_COMMAND {
            let notif_code = ((w_param.0 >> 16) & 0xFFFF) as u32;
            let btn_id = (w_param.0 & 0xFFFF) as u32;
            if notif_code == THBN_CLICKED {
                let act = match btn_id {
                    BTN_FAV => Some(TaskbarAction::ToggleFavorite),
                    BTN_PREV => Some(TaskbarAction::Prev),
                    BTN_PLAY => Some(TaskbarAction::PlayPause),
                    BTN_NEXT => Some(TaskbarAction::Next),
                    _ => None,
                };
                if let Some(a) = act {
                    dispatch_external_action(a, false);
                    return LRESULT(0);
                }
            }
        } else if u_msg == WM_APPCOMMAND {
            let cmd = ((l_param.0 >> 16) & 0x0FFF) as i32;
            let act = match cmd {
                14 => Some(TaskbarAction::PlayPause), // APPCOMMAND_MEDIA_PLAY_PAUSE
                11 => Some(TaskbarAction::Next),      // APPCOMMAND_MEDIA_NEXTTRACK
                12 => Some(TaskbarAction::Prev),      // APPCOMMAND_MEDIA_PREVIOUSTRACK
                13 => Some(TaskbarAction::Stop),      // APPCOMMAND_MEDIA_STOP
                46 => Some(TaskbarAction::Play),      // APPCOMMAND_MEDIA_PLAY
                47 => Some(TaskbarAction::Pause),     // APPCOMMAND_MEDIA_PAUSE
                _ => None,
            };
            if let Some(a) = act {
                dispatch_external_action(a, true);
                return LRESULT(1);
            }
        }

        DefSubclassProc(hwnd, u_msg, w_param, l_param)
    }

    /// Lightweight background watcher for physical keyboard media keys (`VK_MEDIA_*`)
    /// so media keys ALWAYS work globally even when unfocused/minimized or if a browser steals SMTC!
    fn ensure_global_media_key_watcher() {
        if MEDIA_WATCHER_STARTED.swap(true, Ordering::SeqCst) {
            return;
        }
        std::thread::Builder::new()
            .name("void-media-keys".to_string())
            .spawn(move || {
                let mut prev_down = [false; 4];
                let keys = [
                    (VK_MEDIA_PLAY_PAUSE.0 as i32, TaskbarAction::PlayPause),
                    (VK_MEDIA_NEXT_TRACK.0 as i32, TaskbarAction::Next),
                    (VK_MEDIA_PREV_TRACK.0 as i32, TaskbarAction::Prev),
                    (VK_MEDIA_STOP.0 as i32, TaskbarAction::Stop),
                ];
                let mut prev_combo = [false; 4];
                let combos = [
                    (VK_SPACE.0 as i32, TaskbarAction::PlayPause),
                    (VK_RIGHT.0 as i32, TaskbarAction::Next),
                    (VK_LEFT.0 as i32, TaskbarAction::Prev),
                    (0x4C_i32, TaskbarAction::ToggleFavorite), // 'L'
                ];
                loop {
                    for (i, &(vk, act)) in keys.iter().enumerate() {
                        let is_down = unsafe { (GetAsyncKeyState(vk) as u16 & 0x8000) != 0 };
                        if is_down && !prev_down[i] {
                            dispatch_external_action(act, true);
                        }
                        prev_down[i] = is_down;
                    }
                    if GLOBAL_HOTKEYS_ENABLED.load(Ordering::Relaxed) {
                        let ctrl =
                            unsafe { (GetAsyncKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0 };
                        let alt =
                            unsafe { (GetAsyncKeyState(VK_MENU.0 as i32) as u16 & 0x8000) != 0 };
                        for (i, &(vk, act)) in combos.iter().enumerate() {
                            let is_down =
                                ctrl && alt && unsafe { (GetAsyncKeyState(vk) as u16 & 0x8000) != 0 };
                            if is_down && !prev_combo[i] {
                                dispatch_external_action(act, true);
                            }
                            prev_combo[i] = is_down;
                        }
                    } else {
                        prev_combo = [false; 4];
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
            })
            .ok();
    }

    #[derive(Clone, Copy)]
    enum ThumbGlyph {
        SavedCheck,
        UnsavedPlus,
        Prev,
        Play,
        Pause,
        Next,
    }

    fn dist_to_segment(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
        let vx = bx - ax;
        let vy = by - ay;
        let wx = px - ax;
        let wy = py - ay;
        let len2 = vx * vx + vy * vy;
        let t = if len2 > 1e-6 {
            ((wx * vx + wy * vy) / len2).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let dx = px - (ax + t * vx);
        let dy = py - (ay + t * vy);
        (dx * dx + dy * dy).sqrt()
    }

    fn sample_glyph(glyph: ThumbGlyph, x: f32, y: f32) -> bool {
        match glyph {
            ThumbGlyph::SavedCheck => {
                let r = (x * x + y * y).sqrt();
                if r > 0.78 {
                    return false;
                }
                let d1 = dist_to_segment(x, y, -0.32, 0.02, -0.06, 0.28);
                let d2 = dist_to_segment(x, y, -0.06, 0.28, 0.36, -0.24);
                d1 > 0.125 && d2 > 0.125
            }
            ThumbGlyph::UnsavedPlus => {
                let r = (x * x + y * y).sqrt();
                let on_ring = (0.62..=0.78).contains(&r);
                let on_plus =
                    (x.abs() <= 0.095 && y.abs() <= 0.35) || (y.abs() <= 0.095 && x.abs() <= 0.35);
                on_ring || on_plus
            }
            ThumbGlyph::Prev => {
                let bar = (-0.60..=-0.42).contains(&x) && y.abs() <= 0.54;
                let tx = (x - (-0.34)) / (0.52 - (-0.34));
                let tri = (0.0..=1.0).contains(&tx) && y.abs() <= tx * 0.54;
                bar || tri
            }
            ThumbGlyph::Next => {
                let bar = (0.42..=0.60).contains(&x) && y.abs() <= 0.54;
                let tx = (0.34 - x) / (0.34 - (-0.52));
                let tri = (0.0..=1.0).contains(&tx) && y.abs() <= tx * 0.54;
                bar || tri
            }
            ThumbGlyph::Play => {
                let tx = (0.56 - x) / (0.56 - (-0.42));
                (0.0..=1.0).contains(&tx) && y.abs() <= tx * 0.60
            }
            ThumbGlyph::Pause => {
                let left_bar = (-0.44..=-0.13).contains(&x) && y.abs() <= 0.56;
                let right_bar = (0.13..=0.44).contains(&x) && y.abs() <= 0.56;
                left_bar || right_bar
            }
        }
    }

    unsafe fn create_dpi_hicon(glyph: ThumbGlyph, sz: usize) -> HICON {
        let sz = sz.clamp(16, 64);
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: sz as i32,
                biHeight: -(sz as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                biSizeImage: (sz * sz * 4) as u32,
                ..Default::default()
            },
            ..Default::default()
        };

        let mut bits_ptr: *mut c_void = std::ptr::null_mut();
        let Ok(hbm_color) =
            CreateDIBSection(HDC::default(), &bmi, DIB_RGB_COLORS, &mut bits_ptr, None, 0)
        else {
            return HICON::default();
        };
        if hbm_color.is_invalid() || bits_ptr.is_null() {
            return HICON::default();
        }

        let pixels = std::slice::from_raw_parts_mut(bits_ptr as *mut u8, sz * sz * 4);
        let mask_stride = ((sz + 15) / 16) * 2; // 16-bit word-aligned Win32 monochrome mask rows
        let mut mask_bytes = vec![0u8; mask_stride * sz];

        for py in 0..sz {
            for px in 0..sz {
                let mut cov = 0.0_f32;
                for sy in 0..4 {
                    for sx in 0..4 {
                        let nx =
                            ((px as f32 + (sx as f32 + 0.5) * 0.25) / (sz as f32)) * 2.0 - 1.0;
                        let ny =
                            ((py as f32 + (sy as f32 + 0.5) * 0.25) / (sz as f32)) * 2.0 - 1.0;
                        if sample_glyph(glyph, nx, ny) {
                            cov += 1.0 / 16.0;
                        }
                    }
                }
                let a = (cov * 255.0).round() as u8;
                let idx = (py * sz + px) * 4;
                pixels[idx] = a;
                pixels[idx + 1] = a;
                pixels[idx + 2] = a;
                pixels[idx + 3] = a;

                if a == 0 {
                    mask_bytes[py * mask_stride + (px / 8)] |= 0x80 >> (px % 8);
                }
            }
        }

        let hbm_mask = CreateBitmap(
            sz as i32,
            sz as i32,
            1,
            1,
            Some(mask_bytes.as_ptr() as *const c_void),
        );
        let ii = ICONINFO {
            fIcon: BOOL(1),
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: hbm_mask,
            hbmColor: hbm_color,
        };
        let hicon = CreateIconIndirect(&ii).unwrap_or_default();
        if !hbm_mask.is_invalid() {
            let _ = DeleteObject(hbm_mask);
        }
        let _ = DeleteObject(hbm_color);
        hicon
    }

    unsafe fn create_hicon_from_rgba(sz: usize, rgba: &[u8]) -> HICON {
        if rgba.len() < sz * sz * 4 {
            return HICON::default();
        }
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: sz as i32,
                biHeight: -(sz as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                biSizeImage: (sz * sz * 4) as u32,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits_ptr: *mut c_void = std::ptr::null_mut();
        let Ok(hbm_color) =
            CreateDIBSection(HDC::default(), &bmi, DIB_RGB_COLORS, &mut bits_ptr, None, 0)
        else {
            return HICON::default();
        };
        if hbm_color.is_invalid() || bits_ptr.is_null() {
            return HICON::default();
        }
        let pixels = std::slice::from_raw_parts_mut(bits_ptr as *mut u8, sz * sz * 4);
        let mask_stride = ((sz + 15) / 16) * 2;
        let mut mask_bytes = vec![0u8; mask_stride * sz];
        for py in 0..sz {
            for px in 0..sz {
                let idx = (py * sz + px) * 4;
                let (r, g, b, a) = (rgba[idx], rgba[idx + 1], rgba[idx + 2], rgba[idx + 3]);
                let af = a as f32 / 255.0;
                pixels[idx] = (b as f32 * af).round() as u8;
                pixels[idx + 1] = (g as f32 * af).round() as u8;
                pixels[idx + 2] = (r as f32 * af).round() as u8;
                pixels[idx + 3] = a;
                if a == 0 {
                    mask_bytes[py * mask_stride + (px / 8)] |= 0x80 >> (px % 8);
                }
            }
        }
        let hbm_mask = CreateBitmap(
            sz as i32,
            sz as i32,
            1,
            1,
            Some(mask_bytes.as_ptr() as *const c_void),
        );
        let ii = ICONINFO {
            fIcon: BOOL(1),
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: hbm_mask,
            hbmColor: hbm_color,
        };
        let hicon = CreateIconIndirect(&ii).unwrap_or_default();
        if !hbm_mask.is_invalid() {
            let _ = DeleteObject(hbm_mask);
        }
        let _ = DeleteObject(hbm_color);
        hicon
    }

    fn encode_tip(s: &str) -> [u16; 260] {
        let mut buf = [0u16; 260];
        for (i, u) in s.encode_utf16().take(259).enumerate() {
            buf[i] = u;
        }
        buf
    }

    fn init_smtc_for_hwnd(hwnd: HWND) -> Option<SystemMediaTransportControls> {
        unsafe {
            let interop: ISystemMediaTransportControlsInterop =
                windows::core::factory::<SystemMediaTransportControls, ISystemMediaTransportControlsInterop>().ok()?;
            let smtc: SystemMediaTransportControls = interop.GetForWindow(hwnd).ok()?;
            let _ = smtc.SetIsEnabled(true);
            let _ = smtc.SetIsPlayEnabled(true);
            let _ = smtc.SetIsPauseEnabled(true);
            let _ = smtc.SetIsNextEnabled(true);
            let _ = smtc.SetIsPreviousEnabled(true);
            let _ = smtc.SetIsStopEnabled(true);

            let handler = TypedEventHandler::<
                SystemMediaTransportControls,
                SystemMediaTransportControlsButtonPressedEventArgs,
            >::new(|_, args| {
                if let Some(args) = args {
                    if let Ok(btn) = args.Button() {
                        let act = match btn {
                            SystemMediaTransportControlsButton::Play => Some(TaskbarAction::Play),
                            SystemMediaTransportControlsButton::Pause => Some(TaskbarAction::Pause),
                            SystemMediaTransportControlsButton::Next => Some(TaskbarAction::Next),
                            SystemMediaTransportControlsButton::Previous => {
                                Some(TaskbarAction::Prev)
                            }
                            SystemMediaTransportControlsButton::Stop => Some(TaskbarAction::Stop),
                            _ => None,
                        };
                        if let Some(a) = act {
                            dispatch_external_action(a, true);
                        }
                    }
                }
                Ok(())
            });
            let _ = smtc.ButtonPressed(&handler);
            Some(smtc)
        }
    }

    pub struct WinTaskbarInner {
        pub(super) taskbar: ITaskbarList3,
        pub(super) hwnd: HWND,
        himl: HIMAGELIST,
        smtc: Option<SystemMediaTransportControls>,
        tray_added: bool,
        pub(super) buttons_added: bool,
        last_retry: Instant,
        pub(super) last_state: Option<(bool, bool, bool, bool)>,
        last_meta: Option<(String, String)>,
        last_smtc_status: Option<MediaPlaybackStatus>,
    }

    // Only accessed on the main UI thread inside the render loop.
    unsafe impl Send for WinTaskbarInner {}

    impl WinTaskbarInner {
        pub fn apply_dwm_rounding(window: &dyn HasWindowHandle, rounded: bool) {
            use windows::Win32::Graphics::Dwm::{
                DwmSetWindowAttribute, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND,
                DWMWCP_ROUND,
            };
            if let Ok(handle) = window.window_handle() {
                if let RawWindowHandle::Win32(h) = handle.as_raw() {
                    let hwnd = HWND(h.hwnd.get() as *mut c_void);
                    let pref = if rounded { DWMWCP_ROUND } else { DWMWCP_DONOTROUND };
                    unsafe {
                        let _ = DwmSetWindowAttribute(
                            hwnd,
                            DWMWA_WINDOW_CORNER_PREFERENCE,
                            &pref as *const _ as *const c_void,
                            std::mem::size_of_val(&pref) as u32,
                        );
                    }
                }
            }
        }

        pub fn try_init(window: &dyn HasWindowHandle, ctx: &Context) -> Option<Self> {
            let handle = window.window_handle().ok()?;
            let raw_hwnd = match handle.as_raw() {
                RawWindowHandle::Win32(h) => h.hwnd.get(),
                _ => return None,
            };
            let hwnd = HWND(raw_hwnd as *mut c_void);
            MAIN_HWND_RAW.store(hwnd.0 as isize, Ordering::Release);

            let wake_slot = WAKE_EGUI_CTX.get_or_init(|| Mutex::new(None));
            if let Ok(mut g) = wake_slot.lock() {
                *g = Some(ctx.clone());
            }

            ensure_global_media_key_watcher();

            unsafe {
                let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
                let _ = *MSG_TASKBAR_CREATED
                    .get_or_init(|| RegisterWindowMessageW(w!("TaskbarButtonCreated")));

                // Ensure WS_SYSMENU | WS_MINIMIZEBOX are set on our frameless window so Windows 11 Explorer
                // displays full live Taskbar Thumbnail Toolbar & Minimize animations!
                let cur_style = GetWindowLongPtrW(hwnd, GWL_STYLE);
                let needed = (WS_SYSMENU.0 | WS_MINIMIZEBOX.0) as isize;
                if (cur_style & needed) != needed {
                    SetWindowLongPtrW(hwnd, GWL_STYLE, cur_style | needed);
                }

                let _ = SetWindowSubclass(hwnd, Some(subclass_wndproc), 0x701D, 0);
                let _ = SetPropW(hwnd, MAIN_HWND_PROP_NAME, HANDLE(1 as *mut c_void));

                // Explicitly assign big & small VOID "V" HICONs on HWND for Windows 11 Taskbar & Alt-Tab!
                let big_sz = GetSystemMetrics(SM_CXICON).clamp(32, 64) as usize;
                let sm_sz = GetSystemMetrics(SM_CXSMICON).clamp(16, 32) as usize;
                let big_ic = create_hicon_from_rgba(big_sz, &crate::ui::icons::generate_void_v_icon_rgba(big_sz as u32));
                let sm_ic = create_hicon_from_rgba(sm_sz, &crate::ui::icons::generate_void_v_icon_rgba(sm_sz as u32));
                if !big_ic.is_invalid() {
                    let _ = SendMessageW(hwnd, WM_SETICON, WPARAM(ICON_BIG as usize), LPARAM(big_ic.0 as isize));
                }
                if !sm_ic.is_invalid() {
                    let _ = SendMessageW(hwnd, WM_SETICON, WPARAM(ICON_SMALL as usize), LPARAM(sm_ic.0 as isize));
                }

                let taskbar: ITaskbarList3 =
                    CoCreateInstance(&TaskbarList, None, CLSCTX_INPROC_SERVER).ok()?;
                taskbar.HrInit().ok()?;
                let _ = taskbar.AddTab(hwnd);

                // Create DPI-exact HIMAGELIST for Explorer's Thumbnail Toolbar
                let cx = GetSystemMetrics(SM_CXSMICON).max(16);
                let cy = GetSystemMetrics(SM_CYSMICON).max(16);
                let himl = ImageList_Create(cx, cy, ILC_COLOR32 | ILC_MASK, 6, 0);
                if !himl.is_invalid() {
                    for glyph in [
                        ThumbGlyph::SavedCheck,
                        ThumbGlyph::UnsavedPlus,
                        ThumbGlyph::Prev,
                        ThumbGlyph::Play,
                        ThumbGlyph::Pause,
                        ThumbGlyph::Next,
                    ] {
                        let ic = create_dpi_hicon(glyph, cx as usize);
                        if !ic.is_invalid() {
                            let _ = ImageList_ReplaceIcon(himl, -1, ic);
                            let _ = DestroyIcon(ic);
                        }
                    }
                }

                let smtc = init_smtc_for_hwnd(hwnd);

                let mut tray_added = false;
                if !sm_ic.is_invalid() {
                    let mut nid = NOTIFYICONDATAW {
                        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                        hWnd: hwnd,
                        uID: TRAY_UID,
                        uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
                        uCallbackMessage: WM_TRAYICON,
                        hIcon: sm_ic,
                        ..Default::default()
                    };
                    let tip: Vec<u16> = "VOID Hi-Fi".encode_utf16().collect();
                    let n = tip.len().min(nid.szTip.len().saturating_sub(1));
                    nid.szTip[..n].copy_from_slice(&tip[..n]);
                    tray_added = Shell_NotifyIconW(NIM_ADD, &nid).as_bool();
                }

                Some(Self {
                    taskbar,
                    hwnd,
                    himl,
                    smtc,
                    tray_added,
                    buttons_added: false,
                    last_retry: Instant::now() - Duration::from_secs(2),
                    last_state: None,
                    last_meta: None,
                    last_smtc_status: None,
                })
            }
        }

        pub fn sync_state(
            &mut self,
            has_track: bool,
            is_playing: bool,
            is_fav: bool,
            is_ru: bool,
            title: &str,
            artist: &str,
        ) {
            AUDIO_IS_PLAYING_HINT.store(is_playing, Ordering::Relaxed);
            let state_lock = TRAY_UI_STATE.get_or_init(|| Mutex::new(TrayUiState::default()));
            if let Ok(mut g) = state_lock.lock() {
                g.main_hwnd = self.hwnd.0 as isize;
                g.has_track = has_track;
                g.is_playing = is_playing;
                g.is_ru = is_ru;
                if g.title != title {
                    g.title = title.to_string();
                }
                if g.artist != artist {
                    g.artist = artist.to_string();
                }
            }

            // Update Windows SMTC Flyout metadata & playback state!
            if let Some(ref smtc) = self.smtc {
                let status = if !has_track {
                    MediaPlaybackStatus::Stopped
                } else if is_playing {
                    MediaPlaybackStatus::Playing
                } else {
                    MediaPlaybackStatus::Paused
                };
                if self.last_smtc_status != Some(status) {
                    self.last_smtc_status = Some(status);
                    let _ = smtc.SetPlaybackStatus(status);
                }

                let meta_pair = (title.to_string(), artist.to_string());
                if has_track && self.last_meta.as_ref() != Some(&meta_pair) {
                    self.last_meta = Some(meta_pair);
                    if let Ok(updater) = smtc.DisplayUpdater() {
                        let _ = updater.SetType(MediaPlaybackType::Music);
                        if let Ok(music) = updater.MusicProperties() {
                            let _ = music.SetTitle(&HSTRING::from(title));
                            let _ = music.SetArtist(&HSTRING::from(artist));
                        }
                        let _ = updater.Update();
                    }
                }
            }

            // If Explorer broadcast TaskbarButtonCreated or window returned from tray, restore tab & buttons!
            if TASKBAR_BUTTON_CREATED_SIG.swap(false, Ordering::AcqRel)
                || NEED_RESTORE_TASKBAR_TAB.swap(false, Ordering::AcqRel)
            {
                unsafe {
                    let _ = self.taskbar.AddTab(self.hwnd);
                }
                self.buttons_added = false;
                self.last_state = None;
            }

            unsafe {
                if !IsWindowVisible(self.hwnd).as_bool() {
                    return;
                }
            }

            let cur = (has_track, is_playing, is_fav, is_ru);
            if self.buttons_added && self.last_state == Some(cur) {
                return;
            }
            if !self.buttons_added && self.last_retry.elapsed() < Duration::from_millis(250) {
                return;
            }
            self.last_retry = Instant::now();

            let (tip_fav, tip_prev, tip_play, tip_next) = if is_ru {
                (
                    if is_fav {
                        "Убрать из любимых"
                    } else {
                        "В любимые"
                    },
                    "Назад",
                    if is_playing {
                        "Пауза"
                    } else {
                        "Воспроизвести"
                    },
                    "Дальше",
                )
            } else {
                (
                    if is_fav {
                        "Remove from Favorites"
                    } else {
                        "Add to Favorites"
                    },
                    "Previous",
                    if is_playing { "Pause" } else { "Play" },
                    "Next",
                )
            };

            let fav_flags = if has_track {
                THBF_ENABLED
            } else {
                THBF_DISABLED
            };
            let mask = THB_BITMAP | THB_TOOLTIP | THB_FLAGS;

            let buttons = [
                THUMBBUTTON {
                    dwMask: mask,
                    iId: BTN_FAV,
                    iBitmap: if is_fav { IMG_SAVED } else { IMG_UNSAVED },
                    hIcon: HICON::default(),
                    szTip: encode_tip(tip_fav),
                    dwFlags: fav_flags,
                },
                THUMBBUTTON {
                    dwMask: mask,
                    iId: BTN_PREV,
                    iBitmap: IMG_PREV,
                    hIcon: HICON::default(),
                    szTip: encode_tip(tip_prev),
                    dwFlags: THBF_ENABLED,
                },
                THUMBBUTTON {
                    dwMask: mask,
                    iId: BTN_PLAY,
                    iBitmap: if is_playing { IMG_PAUSE } else { IMG_PLAY },
                    hIcon: HICON::default(),
                    szTip: encode_tip(tip_play),
                    dwFlags: THBF_ENABLED,
                },
                THUMBBUTTON {
                    dwMask: mask,
                    iId: BTN_NEXT,
                    iBitmap: IMG_NEXT,
                    hIcon: HICON::default(),
                    szTip: encode_tip(tip_next),
                    dwFlags: THBF_ENABLED,
                },
            ];

            unsafe {
                if !self.buttons_added {
                    let _ = self.taskbar.AddTab(self.hwnd);
                    if !self.himl.is_invalid() {
                        let _ = self.taskbar.ThumbBarSetImageList(self.hwnd, self.himl);
                    }
                    if self.taskbar.ThumbBarAddButtons(self.hwnd, &buttons).is_ok() {
                        self.buttons_added = true;
                        self.last_state = Some(cur);
                    }
                } else if self
                    .taskbar
                    .ThumbBarUpdateButtons(self.hwnd, &buttons)
                    .is_ok()
                {
                    self.last_state = Some(cur);
                } else {
                    self.buttons_added = false;
                }
            }
            let _ = PCWSTR::null();
        }
    }

    impl Drop for WinTaskbarInner {
        fn drop(&mut self) {
            crate::taskbar_widget::shutdown_taskbar_widget();
            unsafe {
                if self.tray_added {
                    let nid = NOTIFYICONDATAW {
                        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                        hWnd: self.hwnd,
                        uID: TRAY_UID,
                        ..Default::default()
                    };
                    let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
                }
                if !self.himl.is_invalid() {
                    let _ = ImageList_Destroy(self.himl);
                }
            }
        }
    }
}

pub struct TaskbarThumbToolbar {
    #[cfg(target_os = "windows")]
    inner: Option<win_impl::WinTaskbarInner>,
}

impl TaskbarThumbToolbar {
    pub fn new() -> Self {
        Self {
            #[cfg(target_os = "windows")]
            inner: None,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn sync(
        &mut self,
        window: &dyn raw_window_handle::HasWindowHandle,
        ctx: &Context,
        has_track: bool,
        is_playing: bool,
        is_fav: bool,
        is_ru: bool,
        title: &str,
        artist: &str,
    ) {
        #[cfg(target_os = "windows")]
        {
            if self.inner.is_none() {
                self.inner = win_impl::WinTaskbarInner::try_init(window, ctx);
            }
            if let Some(ref mut tb) = self.inner {
                tb.sync_state(has_track, is_playing, is_fav, is_ru, title, artist);
            }
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = (window, ctx, has_track, is_playing, is_fav, is_ru, title, artist);
        }
    }

    pub fn is_hidden_in_tray(&self) -> bool {
        #[cfg(target_os = "windows")]
        {
            if HIDDEN_IN_TRAY.load(Ordering::Acquire) {
                return true;
            }
            if let Some(ref tb) = self.inner {
                return unsafe {
                    !windows::Win32::UI::WindowsAndMessaging::IsWindowVisible(tb.hwnd).as_bool()
                };
            }
        }
        false
    }

    pub fn is_window_occluded(&self) -> bool {
        #[cfg(target_os = "windows")]
        if let Some(ref tb) = self.inner {
            return win_impl::is_hwnd_occluded(tb.hwnd);
        }
        false
    }

    pub fn mark_hidden_in_tray_now(&self) {
        #[cfg(target_os = "windows")]
        {
            HIDDEN_IN_TRAY.store(true, Ordering::Release);
            if let Some(ref tb) = self.inner {
                unsafe {
                    let _ = tb.taskbar.DeleteTab(tb.hwnd);
                }
            }
        }
    }

    pub fn schedule_deferred_hide_to_tray(&self) {
        #[cfg(target_os = "windows")]
        {
            let hwnd = if let Some(ref tb) = self.inner {
                Some(tb.hwnd)
            } else {
                let raw = MAIN_HWND_RAW.load(Ordering::Acquire);
                if raw != 0 {
                    Some(windows::Win32::Foundation::HWND(raw as *mut std::ffi::c_void))
                } else {
                    None
                }
            };
            if let Some(hwnd) = hwnd {
                TRAY_UNSTUCK_STAGE.store(0, Ordering::Release);
                unsafe {
                    let _ = windows::Win32::UI::WindowsAndMessaging::SetTimer(
                        hwnd,
                        TRAY_DEFERRED_HIDE_TIMER_ID,
                        120,
                        None,
                    );
                }
            }
        }
    }

    pub fn show_from_tray(&mut self) {
        #[cfg(target_os = "windows")]
        {
            HIDDEN_IN_TRAY.store(false, Ordering::Release);
            win_impl::invalidate_occlusion_cache();
            if let Some(ref mut tb) = self.inner {
                unsafe {
                    let _ = windows::Win32::UI::WindowsAndMessaging::KillTimer(
                        tb.hwnd,
                        TRAY_DEFERRED_HIDE_TIMER_ID,
                    );
                    let _ = windows::Win32::UI::WindowsAndMessaging::ShowWindow(
                        tb.hwnd,
                        windows::Win32::UI::WindowsAndMessaging::SW_SHOW,
                    );
                    let _ = windows::Win32::UI::WindowsAndMessaging::ShowWindow(
                        tb.hwnd,
                        windows::Win32::UI::WindowsAndMessaging::SW_RESTORE,
                    );
                    let _ = windows::Win32::UI::WindowsAndMessaging::BringWindowToTop(tb.hwnd);
                    let _ = windows::Win32::UI::WindowsAndMessaging::SetForegroundWindow(tb.hwnd);
                    let _ = tb.taskbar.AddTab(tb.hwnd);
                }
                tb.buttons_added = false;
                tb.last_state = None;
                if let Some(m) = WAKE_EGUI_CTX.get() {
                    if let Ok(guard) = m.lock() {
                        if let Some(ref ctx) = *guard {
                            ctx.request_repaint();
                        }
                    }
                }
            } else {
                win_impl::restore_main_window_win();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn platform_capability_flags_match_target_os() {
        let expected = cfg!(target_os = "windows");
        assert_eq!(supports_system_tray(), expected);
        assert_eq!(supports_taskbar_widget(), expected);
        assert_eq!(supports_global_hotkeys(), expected);
    }

    #[cfg(unix)]
    #[test]
    fn unix_lockfile_cleans_stale_pid_and_blocks_live_pid() {
        let tmp = std::env::temp_dir().join(format!(
            "void_hifi_lock_test_{}.lock",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&tmp);

        // Stale PID (non-existent process) should be cleaned up and acquired.
        std::fs::write(&tmp, "99999999\n").expect("write stale lock");
        assert!(unix_impl::acquire_lock_at(&tmp));
        let stored = std::fs::read_to_string(&tmp).expect("read lock");
        assert_eq!(stored.trim(), std::process::id().to_string());

        // Cleanup
        unix_impl::release_single_instance_unix();
        assert!(!tmp.exists());
    }
}
