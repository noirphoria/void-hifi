//! Windows Taskbar Thumbnail Toolbar (`ITaskbarList3` + DPI-aware `HIMAGELIST`)
//! AND Global Keyboard Media Keys (`SystemMediaTransportControls` + `WM_APPCOMMAND` + `VK_MEDIA_*`).
//! Provides Spotify-style taskbar preview buttons: `[⊕ / ✓]  [⏮]  [▶ / ⏸]  [⏭]`
//! and full hardware keyboard media key support even when minimized or unfocused!

use egui::Context;
#[cfg(target_os = "windows")]
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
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
}

static PENDING_TASKBAR_ACTION: AtomicU8 = AtomicU8::new(0);
#[cfg(target_os = "windows")]
static TASKBAR_BUTTON_CREATED_SIG: AtomicBool = AtomicBool::new(false);
#[cfg(target_os = "windows")]
static LAST_MEDIA_KEY_MS: AtomicU64 = AtomicU64::new(0);
#[cfg(target_os = "windows")]
static WAKE_EGUI_CTX: OnceLock<Mutex<Option<Context>>> = OnceLock::new();
#[cfg(target_os = "windows")]
static MEDIA_WATCHER_STARTED: AtomicBool = AtomicBool::new(false);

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
        _ => None,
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
    use windows::Win32::Foundation::{BOOL, HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::Graphics::Gdi::{
        CreateBitmap, CreateDIBSection, DeleteObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
        DIB_RGB_COLORS, HDC,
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
        GetAsyncKeyState, VK_MEDIA_NEXT_TRACK, VK_MEDIA_PLAY_PAUSE, VK_MEDIA_PREV_TRACK,
        VK_MEDIA_STOP,
    };
    use windows::Win32::UI::Shell::{
        DefSubclassProc, ITaskbarList3, SetWindowSubclass, TaskbarList, THBF_DISABLED,
        THBF_ENABLED, THB_BITMAP, THB_FLAGS, THB_TOOLTIP, THBN_CLICKED, THUMBBUTTON,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateIconIndirect, DestroyIcon, GetSystemMetrics, GetWindowLongPtrW, IsWindowVisible,
        RegisterWindowMessageW, SendMessageW, SetWindowLongPtrW, GWL_STYLE, HICON, ICONINFO,
        ICON_BIG, ICON_SMALL, SM_CXICON, SM_CXSMICON, SM_CYSMICON, WM_APPCOMMAND, WM_COMMAND,
        WM_SETICON, WS_MINIMIZEBOX, WS_SYSMENU,
    };

    const BTN_FAV: u32 = 1001;
    const BTN_PREV: u32 = 1002;
    const BTN_PLAY: u32 = 1003;
    const BTN_NEXT: u32 = 1004;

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
                loop {
                    for (i, &(vk, act)) in keys.iter().enumerate() {
                        let is_down = unsafe { (GetAsyncKeyState(vk) as u16 & 0x8000) != 0 };
                        if is_down && !prev_down[i] {
                            dispatch_external_action(act, true);
                        }
                        prev_down[i] = is_down;
                    }
                    std::thread::sleep(Duration::from_millis(40));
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
        taskbar: ITaskbarList3,
        hwnd: HWND,
        himl: HIMAGELIST,
        smtc: Option<SystemMediaTransportControls>,
        buttons_added: bool,
        last_retry: Instant,
        last_state: Option<(bool, bool, bool, bool)>,
        last_meta: Option<(String, String)>,
    }

    // Only accessed on the main UI thread inside `eframe::App::update`.
    unsafe impl Send for WinTaskbarInner {}

    impl WinTaskbarInner {
        pub fn try_init(frame: &eframe::Frame, ctx: &Context) -> Option<Self> {
            let handle = frame.window_handle().ok()?;
            let raw_hwnd = match handle.as_raw() {
                RawWindowHandle::Win32(h) => h.hwnd.get(),
                _ => return None,
            };
            let hwnd = HWND(raw_hwnd as *mut c_void);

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

                Some(Self {
                    taskbar,
                    hwnd,
                    himl,
                    smtc,
                    buttons_added: false,
                    last_retry: Instant::now() - Duration::from_secs(2),
                    last_state: None,
                    last_meta: None,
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
            // Update Windows SMTC Flyout metadata & playback state!
            if let Some(ref smtc) = self.smtc {
                let status = if !has_track {
                    MediaPlaybackStatus::Stopped
                } else if is_playing {
                    MediaPlaybackStatus::Playing
                } else {
                    MediaPlaybackStatus::Paused
                };
                let _ = smtc.SetPlaybackStatus(status);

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

            // If Explorer broadcast TaskbarButtonCreated, re-attach ImageList & re-add buttons!
            if TASKBAR_BUTTON_CREATED_SIG.swap(false, Ordering::AcqRel) {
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
            unsafe {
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
        frame: &eframe::Frame,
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
                self.inner = win_impl::WinTaskbarInner::try_init(frame, ctx);
            }
            if let Some(ref mut tb) = self.inner {
                tb.sync_state(has_track, is_playing, is_fav, is_ru, title, artist);
            }
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = (frame, ctx, has_track, is_playing, is_fav, is_ru, title, artist);
        }
    }
}
