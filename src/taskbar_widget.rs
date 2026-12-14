//! Native Windows 11 Taskbar Mini-Widget pinned cleanly next to the system tray.
//! Owned by `Shell_TrayWnd` (zero Z-order flicker), persistent GDI DIB surfaces (zero hover lag),
//! transparent borderless idle appearance, hover Apple-style transport `[Prev][Play/Pause][Next]`,
//! mouse wheel volume, click-to-restore, right-click tray menu, and fullscreen auto-hide.

#[cfg(target_os = "windows")]
mod win_widget {
    use crate::taskbar::{
        dispatch_widget_action, restore_main_window, show_tray_popup_at_cursor, TaskbarAction,
    };
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicBool, AtomicI32, AtomicIsize, AtomicU64, Ordering};
    use std::sync::{Mutex, OnceLock};
    use windows::core::{w, PCWSTR};
    use windows::Win32::Foundation::{
        COLORREF, HANDLE, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM,
    };
    use windows::Win32::Graphics::Gdi::{
        CreateCompatibleDC, CreateDIBSection, CreateFontW, DeleteDC, DeleteObject, DrawTextW,
        GetMonitorInfoW, MonitorFromWindow, SelectObject, SetBkMode, SetTextColor, AC_SRC_ALPHA,
        AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, CLIP_DEFAULT_PRECIS,
        DEFAULT_CHARSET, DEFAULT_PITCH, DIB_RGB_COLORS, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX,
        DT_SINGLELINE, DT_VCENTER, FF_SWISS, FW_SEMIBOLD, HBITMAP, HDC, HGDIOBJ, MONITORINFO,
        MONITOR_DEFAULTTONEAREST, OUT_DEFAULT_PRECIS, PROOF_QUALITY, TRANSPARENT,
    };
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, FindWindowExW,
        FindWindowW, GetCursorPos, GetForegroundWindow, GetMessageW, GetWindowRect, IsWindow,
        KillTimer, LoadCursorW, PostMessageW, PostQuitMessage, RegisterClassW, SetTimer,
        SetWindowPos, ShowWindow, TranslateMessage, UpdateLayeredWindow, HWND_TOP, IDC_HAND, MSG,
        SWP_NOACTIVATE, SWP_SHOWWINDOW, SW_HIDE, ULW_ALPHA, WM_APP, WM_CAPTURECHANGED, WM_DESTROY,
        WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_RBUTTONUP, WM_TIMER,
        WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
    };

    const WM_MOUSELEAVE_MSG: u32 = 0x02A3;
    const WM_APP_WIDGET_SYNC: u32 = WM_APP + 77;
    const WM_APP_WIDGET_QUIT: u32 = WM_APP + 78;
    const TIMER_LAYOUT_POLL: usize = 1;
    const TIMER_HOVER_ANIM: usize = 2;

    const WIDGET_W: i32 = 176;
    const WIDGET_DEFAULT_H: i32 = 34;

    #[derive(Clone, Default)]
    struct WidgetSharedState {
        enabled: bool,
        has_track: bool,
        is_playing: bool,
        title: String,
        artist: String,
    }

    struct DibSurface {
        dc: HDC,
        bm: HBITMAP,
        old_bm: HGDIOBJ,
        ptr: *mut u32,
        w: i32,
        h: i32,
    }

    impl DibSurface {
        unsafe fn new(w: i32, h: i32) -> Option<Self> {
            let dc = CreateCompatibleDC(None);
            if dc.0.is_null() {
                return None;
            }
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits_ptr: *mut c_void = std::ptr::null_mut();
            let Ok(bm) = CreateDIBSection(dc, &bmi, DIB_RGB_COLORS, &mut bits_ptr, HANDLE::default(), 0)
            else {
                let _ = DeleteDC(dc);
                return None;
            };
            if bits_ptr.is_null() {
                let _ = DeleteObject(HGDIOBJ(bm.0));
                let _ = DeleteDC(dc);
                return None;
            }
            let old_bm = SelectObject(dc, HGDIOBJ(bm.0));
            Some(Self {
                dc,
                bm,
                old_bm,
                ptr: bits_ptr as *mut u32,
                w,
                h,
            })
        }

        unsafe fn slice_mut(&mut self) -> &mut [u32] {
            std::slice::from_raw_parts_mut(self.ptr, (self.w * self.h) as usize)
        }

        unsafe fn destroy(&mut self) {
            if !self.dc.0.is_null() {
                let _ = SelectObject(self.dc, self.old_bm);
                let _ = DeleteObject(HGDIOBJ(self.bm.0));
                let _ = DeleteDC(self.dc);
                self.dc = HDC::default();
            }
        }
    }

    struct WidgetLocalState {
        hwnd: HWND,
        hovered: bool,
        hover_alpha: f32,
        hover_btn: i32, // -1 = none, 0 = prev, 1 = play/pause, 2 = next
        visible: bool,
        mouse_down: bool,
        is_dragging: bool,
        drag_start_cursor_x: i32,
        drag_start_win_x: i32,
        last_rect: RECT,
        width: i32,
        height: i32,
        font_title: HGDIOBJ,
        main_dib: Option<DibSurface>,
        text_dib: Option<DibSurface>,
    }

    static SHARED_STATE: OnceLock<Mutex<WidgetSharedState>> = OnceLock::new();
    static LAST_SYNC_HASH: AtomicU64 = AtomicU64::new(0);
    static WIDGET_HWND: AtomicIsize = AtomicIsize::new(0);
    static WORKER_STARTED: AtomicBool = AtomicBool::new(false);
    static SHUTDOWN_REQ: AtomicBool = AtomicBool::new(false);
    static CUSTOM_OFFSET_X: AtomicI32 = AtomicI32::new(i32::MIN);
    static WIDGET_X_DIRTY: AtomicBool = AtomicBool::new(false);

    pub fn set_offset_x(x: Option<i32>) {
        let v = x.unwrap_or(i32::MIN);
        let prev = CUSTOM_OFFSET_X.swap(v, Ordering::AcqRel);
        if prev != v {
            let raw = WIDGET_HWND.load(Ordering::Acquire);
            if raw != 0 {
                unsafe {
                    let _ = PostMessageW(
                        HWND(raw as *mut c_void),
                        WM_APP_WIDGET_SYNC,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            }
        }
    }

    pub fn take_saved_offset_x() -> Option<Option<i32>> {
        if WIDGET_X_DIRTY.swap(false, Ordering::AcqRel) {
            let v = CUSTOM_OFFSET_X.load(Ordering::Acquire);
            Some(if v == i32::MIN { None } else { Some(v) })
        } else {
            None
        }
    }

    thread_local! {
        static LOCAL_STATE: std::cell::RefCell<Option<WidgetLocalState>> = const { std::cell::RefCell::new(None) };
    }

    fn fnv1a_state(enabled: bool, has_track: bool, is_playing: bool, title: &str, artist: &str) -> u64 {
        let mut h: u64 = 0xcbf29ce484222325;
        for b in [enabled as u8, has_track as u8, is_playing as u8] {
            h ^= b as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
        for b in title.as_bytes().iter().chain(b"|").chain(artist.as_bytes()) {
            h ^= *b as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
        h | 1
    }

    pub fn sync(enabled: bool, has_track: bool, is_playing: bool, title: &str, artist: &str) {
        if SHUTDOWN_REQ.load(Ordering::Acquire) {
            return;
        }
        let hash = fnv1a_state(enabled, has_track, is_playing, title, artist);
        if hash == LAST_SYNC_HASH.load(Ordering::Acquire) {
            return;
        }
        LAST_SYNC_HASH.store(hash, Ordering::Release);

        let slot = SHARED_STATE.get_or_init(|| Mutex::new(WidgetSharedState::default()));
        if let Ok(mut g) = slot.lock() {
            g.enabled = enabled;
            g.has_track = has_track;
            g.is_playing = is_playing;
            g.title.clear();
            g.title.push_str(title);
            g.artist.clear();
            g.artist.push_str(artist);
        }

        if enabled && !WORKER_STARTED.swap(true, Ordering::SeqCst) {
            std::thread::Builder::new()
                .name("void-taskbar-widget".to_string())
                .spawn(run_widget_thread)
                .ok();
        } else {
            let raw = WIDGET_HWND.load(Ordering::Acquire);
            if raw != 0 {
                unsafe {
                    let _ = PostMessageW(
                        HWND(raw as *mut c_void),
                        WM_APP_WIDGET_SYNC,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            }
        }
    }

    pub fn shutdown() {
        SHUTDOWN_REQ.store(true, Ordering::Release);
        let raw = WIDGET_HWND.swap(0, Ordering::AcqRel);
        if raw != 0 {
            unsafe {
                let _ = PostMessageW(
                    HWND(raw as *mut c_void),
                    WM_APP_WIDGET_QUIT,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        }
    }

    fn run_widget_thread() {
        unsafe {
            let cls_name = w!("VoidTaskbarWidgetClass");
            let wc = WNDCLASSW {
                lpfnWndProc: Some(widget_wndproc),
                lpszClassName: cls_name,
                hCursor: LoadCursorW(None, IDC_HAND).unwrap_or_default(),
                ..Default::default()
            };
            RegisterClassW(&wc);

            let owner_tb = FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()).unwrap_or_default();
            let hwnd = match CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                cls_name,
                w!("VOID Taskbar Widget"),
                WS_POPUP,
                0,
                0,
                WIDGET_W,
                WIDGET_DEFAULT_H,
                owner_tb,
                None,
                None,
                None,
            ) {
                Ok(h) if !h.0.is_null() => h,
                _ => {
                    WORKER_STARTED.store(false, Ordering::Release);
                    return;
                }
            };

            let font_title = CreateFontW(
                -13,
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

            LOCAL_STATE.with(|cell| {
                *cell.borrow_mut() = Some(WidgetLocalState {
                    hwnd,
                    hovered: false,
                    hover_alpha: 0.0,
                    hover_btn: -1,
                    visible: false,
                    mouse_down: false,
                    is_dragging: false,
                    drag_start_cursor_x: 0,
                    drag_start_win_x: 0,
                    last_rect: RECT::default(),
                    width: WIDGET_W,
                    height: WIDGET_DEFAULT_H,
                    font_title: HGDIOBJ(font_title.0),
                    main_dib: None,
                    text_dib: None,
                });
            });

            WIDGET_HWND.store(hwnd.0 as isize, Ordering::Release);
            let _ = SetTimer(hwnd, TIMER_LAYOUT_POLL, 500, None);
            refresh_widget(true);

            let mut msg = MSG::default();
            while !SHUTDOWN_REQ.load(Ordering::Acquire)
                && GetMessageW(&mut msg, HWND::default(), 0, 0).as_bool()
            {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }

            let _ = KillTimer(hwnd, TIMER_LAYOUT_POLL);
            let _ = KillTimer(hwnd, TIMER_HOVER_ANIM);
            LOCAL_STATE.with(|cell| {
                if let Some(mut st) = cell.borrow_mut().take() {
                    if let Some(ref mut d) = st.main_dib {
                        d.destroy();
                    }
                    if let Some(ref mut d) = st.text_dib {
                        d.destroy();
                    }
                    if !st.font_title.is_invalid() {
                        let _ = DeleteObject(st.font_title);
                    }
                }
            });
            WIDGET_HWND.store(0, Ordering::Release);
            if IsWindow(hwnd).as_bool() {
                let _ = DestroyWindow(hwnd);
            }
        }
    }

    fn hit_test_button(x: i32, y: i32, w: i32, h: i32) -> i32 {
        let btn_size = 24;
        let gap = 2;
        let total_w = btn_size * 3 + gap * 2;
        let start_x = w - total_w - 6;
        let top = (h - btn_size) / 2;
        if y < top - 2 || y > top + btn_size + 2 || x < start_x {
            return -1;
        }
        let rel = x - start_x;
        let slot = btn_size + gap;
        let idx = rel / slot;
        if idx >= 0 && idx < 3 && (rel % slot) <= btn_size {
            idx
        } else {
            -1
        }
    }

    unsafe extern "system" fn widget_wndproc(
        hwnd: HWND,
        u_msg: u32,
        w_param: WPARAM,
        l_param: LPARAM,
    ) -> LRESULT {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            match u_msg {
                WM_APP_WIDGET_SYNC => {
                    refresh_widget(true);
                    LRESULT(0)
                }
                WM_TIMER if w_param.0 == TIMER_LAYOUT_POLL => {
                    refresh_widget(false);
                    LRESULT(0)
                }
                WM_TIMER if w_param.0 == TIMER_HOVER_ANIM => {
                    let mut need_draw = false;
                    let mut stop_timer = false;
                    LOCAL_STATE.with(|cell| {
                        if let Ok(mut guard) = cell.try_borrow_mut() {
                            if let Some(ref mut st) = *guard {
                                let target = if st.hovered { 1.0_f32 } else { 0.0_f32 };
                                let diff = target - st.hover_alpha;
                                if diff.abs() <= 0.025 {
                                    if (st.hover_alpha - target).abs() > 0.001 {
                                        st.hover_alpha = target;
                                        need_draw = true;
                                    }
                                    stop_timer = true;
                                } else {
                                    st.hover_alpha += diff * 0.28;
                                    need_draw = true;
                                }
                            } else {
                                stop_timer = true;
                            }
                        }
                    });
                    if stop_timer {
                        let _ = KillTimer(hwnd, TIMER_HOVER_ANIM);
                    }
                    if need_draw {
                        refresh_widget(true);
                    }
                    LRESULT(0)
                }
                WM_LBUTTONDOWN => {
                    let x = (l_param.0 & 0xFFFF) as i16 as i32;
                    let y = ((l_param.0 >> 16) & 0xFFFF) as i16 as i32;
                    let mut pt = POINT::default();
                    let _ = GetCursorPos(&mut pt);
                    let mut need_capture = false;
                    LOCAL_STATE.with(|cell| {
                        if let Ok(mut guard) = cell.try_borrow_mut() {
                            if let Some(ref mut st) = *guard {
                                if hit_test_button(x, y, st.width, st.height) == -1 {
                                    st.mouse_down = true;
                                    st.is_dragging = false;
                                    st.drag_start_cursor_x = pt.x;
                                    st.drag_start_win_x = st.last_rect.left;
                                    need_capture = true;
                                }
                            }
                        }
                    });
                    if need_capture {
                        let _ = SetCapture(hwnd);
                    }
                    LRESULT(0)
                }
                WM_MOUSEMOVE => {
                    let x = (l_param.0 & 0xFFFF) as i16 as i32;
                    let y = ((l_param.0 >> 16) & 0xFFFF) as i16 as i32;
                    let mut drag_move: Option<(i32, i32, i32, i32)> = None;
                    let mut changed = false;
                    LOCAL_STATE.with(|cell| {
                        if let Ok(mut guard) = cell.try_borrow_mut() {
                            if let Some(ref mut st) = *guard {
                                if st.mouse_down {
                                    let mut pt = POINT::default();
                                    if GetCursorPos(&mut pt).is_ok() {
                                        let dx = pt.x - st.drag_start_cursor_x;
                                        if !st.is_dragging && dx.abs() > 5 {
                                            st.is_dragging = true;
                                        }
                                        if st.is_dragging {
                                            if let Ok(tb) = FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()) {
                                                let mut tb_rect = RECT::default();
                                                if GetWindowRect(tb, &mut tb_rect).is_ok() {
                                                    let max_x = (tb_rect.right - st.width - 8).max(tb_rect.left + 8);
                                                    let new_x = (st.drag_start_win_x + dx).clamp(tb_rect.left + 8, max_x);
                                                    CUSTOM_OFFSET_X.store(new_x - tb_rect.left, Ordering::Release);
                                                    let top = st.last_rect.top;
                                                    st.last_rect.left = new_x;
                                                    st.last_rect.right = new_x + st.width;
                                                    drag_move = Some((new_x, top, st.width, st.height));
                                                }
                                            }
                                        }
                                    }
                                } else {
                                    let btn = hit_test_button(x, y, st.width, st.height);
                                    if !st.hovered || st.hover_btn != btn {
                                        let start_anim = !st.hovered;
                                        st.hovered = true;
                                        st.hover_btn = btn;
                                        changed = true;
                                        if start_anim {
                                            let _ = SetTimer(hwnd, TIMER_HOVER_ANIM, 16, None);
                                        }
                                    }
                                }
                            }
                        }
                    });
                    if let Some((nx, ny, nw, nh)) = drag_move {
                        let _ = SetWindowPos(hwnd, HWND_TOP, nx, ny, nw, nh, SWP_NOACTIVATE | SWP_SHOWWINDOW);
                        return LRESULT(0);
                    }
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    let _ = TrackMouseEvent(&mut tme);
                    if changed {
                        refresh_widget(true);
                    }
                    LRESULT(0)
                }
                WM_CAPTURECHANGED => {
                    LOCAL_STATE.with(|cell| {
                        if let Ok(mut guard) = cell.try_borrow_mut() {
                            if let Some(ref mut st) = *guard {
                                if st.is_dragging {
                                    WIDGET_X_DIRTY.store(true, Ordering::Release);
                                }
                                st.mouse_down = false;
                                st.is_dragging = false;
                            }
                        }
                    });
                    LRESULT(0)
                }
                WM_MOUSELEAVE_MSG => {
                    let mut changed = false;
                    LOCAL_STATE.with(|cell| {
                        if let Ok(mut guard) = cell.try_borrow_mut() {
                            if let Some(ref mut st) = *guard {
                                if st.hovered || st.hover_btn != -1 {
                                    st.hovered = false;
                                    st.hover_btn = -1;
                                    changed = true;
                                    let _ = SetTimer(hwnd, TIMER_HOVER_ANIM, 16, None);
                                }
                            }
                        }
                    });
                    if changed {
                        refresh_widget(true);
                    }
                    LRESULT(0)
                }
                WM_LBUTTONUP => {
                    let x = (l_param.0 & 0xFFFF) as i16 as i32;
                    let y = ((l_param.0 >> 16) & 0xFFFF) as i16 as i32;
                    let (was_dragging, btn) = LOCAL_STATE.with(|cell| {
                        if let Ok(mut guard) = cell.try_borrow_mut() {
                            if let Some(ref mut st) = *guard {
                                let wd = st.is_dragging;
                                st.mouse_down = false;
                                st.is_dragging = false;
                                let b = hit_test_button(x, y, st.width, st.height);
                                (wd, b)
                            } else {
                                (false, -1)
                            }
                        } else {
                            (false, -1)
                        }
                    });
                    let _ = ReleaseCapture();
                    if was_dragging {
                        WIDGET_X_DIRTY.store(true, Ordering::Release);
                        return LRESULT(0);
                    }
                    match btn {
                        0 => dispatch_widget_action(TaskbarAction::Prev, false),
                        1 => dispatch_widget_action(TaskbarAction::PlayPause, false),
                        2 => dispatch_widget_action(TaskbarAction::Next, false),
                        _ => restore_main_window(),
                    }
                    LRESULT(0)
                }
                WM_RBUTTONUP => {
                    show_tray_popup_at_cursor();
                    LRESULT(0)
                }
                WM_MOUSEWHEEL => {
                    let delta = ((w_param.0 >> 16) as i16) as i32;
                    if delta > 0 {
                        dispatch_widget_action(TaskbarAction::VolumeUp, false);
                    } else if delta < 0 {
                        dispatch_widget_action(TaskbarAction::VolumeDown, false);
                    }
                    LRESULT(0)
                }
                WM_APP_WIDGET_QUIT => {
                    let _ = DestroyWindow(hwnd);
                    LRESULT(0)
                }
                WM_DESTROY => {
                    PostQuitMessage(0);
                    LRESULT(0)
                }
                _ => DefWindowProcW(hwnd, u_msg, w_param, l_param),
            }
        }))
        .unwrap_or(LRESULT(0))
    }

    unsafe fn is_fullscreen_active(taskbar_hwnd: HWND, widget_hwnd: HWND) -> bool {
        let fg = GetForegroundWindow();
        if fg.0.is_null() || fg == taskbar_hwnd || fg == widget_hwnd {
            return false;
        }
        let mut fg_rect = RECT::default();
        if GetWindowRect(fg, &mut fg_rect).is_err() {
            return false;
        }
        let hmon = MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST);
        if hmon.is_invalid() {
            return false;
        }
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(hmon, &mut mi).as_bool() {
            return false;
        }
        fg_rect.left <= mi.rcMonitor.left
            && fg_rect.top <= mi.rcMonitor.top
            && fg_rect.right >= mi.rcMonitor.right
            && fg_rect.bottom >= mi.rcMonitor.bottom
    }

    unsafe fn compute_dock_rect(widget_hwnd: HWND) -> Option<RECT> {
        let tb = FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()).ok()?;
        if tb.0.is_null() || is_fullscreen_active(tb, widget_hwnd) {
            return None;
        }
        let tray = FindWindowExW(tb, HWND::default(), w!("TrayNotifyWnd"), PCWSTR::null()).ok()?;
        if tray.0.is_null() {
            return None;
        }
        let mut tb_rect = RECT::default();
        let mut tray_rect = RECT::default();
        if GetWindowRect(tb, &mut tb_rect).is_err() || GetWindowRect(tray, &mut tray_rect).is_err() {
            return None;
        }
        let tb_w = tb_rect.right - tb_rect.left;
        let tb_h = tb_rect.bottom - tb_rect.top;
        if tb_w <= tb_h || tb_h < 28 {
            return None;
        }
        let h = (tb_h - 8).clamp(28, 38);
        let w = WIDGET_W;
        let custom_off = CUSTOM_OFFSET_X.load(Ordering::Acquire);
        let x = if custom_off != i32::MIN {
            let max_x = (tb_rect.right - w - 8).max(tb_rect.left + 8);
            (tb_rect.left + custom_off).clamp(tb_rect.left + 8, max_x)
        } else {
            (tray_rect.left - w - 8).max(tb_rect.left + 8)
        };
        let y = tb_rect.top + (tb_h - h) / 2;
        Some(RECT {
            left: x,
            top: y,
            right: x + w,
            bottom: y + h,
        })
    }

    unsafe fn refresh_widget(force_redraw: bool) {
        let state = SHARED_STATE
            .get()
            .and_then(|m| m.lock().ok().map(|g| g.clone()))
            .unwrap_or_default();

        LOCAL_STATE.with(|cell| {
            let mut borrow = cell.borrow_mut();
            let Some(ref mut st) = *borrow else {
                return;
            };
            if !state.enabled || SHUTDOWN_REQ.load(Ordering::Acquire) {
                if st.visible {
                    let _ = ShowWindow(st.hwnd, SW_HIDE);
                    st.visible = false;
                }
                return;
            }
            let Some(rect) = compute_dock_rect(st.hwnd) else {
                if st.visible {
                    let _ = ShowWindow(st.hwnd, SW_HIDE);
                    st.visible = false;
                }
                return;
            };

            let rect_changed = rect.left != st.last_rect.left
                || rect.top != st.last_rect.top
                || rect.right != st.last_rect.right
                || rect.bottom != st.last_rect.bottom;

            if !st.visible || rect_changed {
                st.last_rect = rect;
                st.width = rect.right - rect.left;
                st.height = rect.bottom - rect.top;
                let _ = SetWindowPos(
                    st.hwnd,
                    HWND_TOP,
                    rect.left,
                    rect.top,
                    st.width,
                    st.height,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
                st.visible = true;
                draw_layered_surface(st, &state);
            } else if force_redraw {
                draw_layered_surface(st, &state);
            }
        });
    }

    #[inline]
    fn blend_premul(dst: &mut u32, r: u8, g: u8, b: u8, a: u8) {
        if a == 0 {
            return;
        }
        let inv = 255 - a as u32;
        let d_b = *dst & 0xFF;
        let d_g = (*dst >> 8) & 0xFF;
        let d_r = (*dst >> 16) & 0xFF;
        let d_a = (*dst >> 24) & 0xFF;

        let sr = (r as u32 * a as u32 + 127) / 255;
        let sg = (g as u32 * a as u32 + 127) / 255;
        let sb = (b as u32 * a as u32 + 127) / 255;

        let out_r = (sr + (d_r * inv + 127) / 255).min(255);
        let out_g = (sg + (d_g * inv + 127) / 255).min(255);
        let out_b = (sb + (d_b * inv + 127) / 255).min(255);
        let out_a = (a as u32 + (d_a * inv + 127) / 255).min(255);

        *dst = (out_a << 24) | (out_r << 16) | (out_g << 8) | out_b;
    }

    fn sd_round_rect(px: f32, py: f32, x0: f32, y0: f32, x1: f32, y1: f32, r: f32) -> f32 {
        let cx = (x0 + x1) * 0.5;
        let cy = (y0 + y1) * 0.5;
        let hx = (x1 - x0) * 0.5 - r;
        let hy = (y1 - y0) * 0.5 - r;
        let dx = (px - cx).abs() - hx.max(0.0);
        let dy = (py - cy).abs() - hy.max(0.0);
        let out = (dx.max(0.0).powi(2) + dy.max(0.0).powi(2)).sqrt();
        let inn = dx.max(dy).min(0.0);
        out + inn - r
    }

    fn paint_round_box(
        buf: &mut [u32],
        bw: i32,
        bh: i32,
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        r: f32,
        fill: (u8, u8, u8, u8),
    ) {
        let ix0 = (x0.floor() as i32 - 1).max(0);
        let iy0 = (y0.floor() as i32 - 1).max(0);
        let ix1 = (x1.ceil() as i32 + 1).min(bw);
        let iy1 = (y1.ceil() as i32 + 1).min(bh);
        for y in iy0..iy1 {
            for x in ix0..ix1 {
                let d = sd_round_rect(x as f32 + 0.5, y as f32 + 0.5, x0, y0, x1, y1, r);
                if d < 0.75 {
                    let cov = (0.75 - d).clamp(0.0, 1.0);
                    let a = (fill.3 as f32 * cov).round() as u8;
                    blend_premul(&mut buf[(y * bw + x) as usize], fill.0, fill.1, fill.2, a);
                }
            }
        }
    }

    fn draw_triangle(
        buf: &mut [u32],
        bw: i32,
        bh: i32,
        p0: (f32, f32),
        p1: (f32, f32),
        p2: (f32, f32),
        col: (u8, u8, u8, u8),
    ) {
        let min_x = (p0.0.min(p1.0).min(p2.0).floor() as i32 - 1).max(0);
        let max_x = (p0.0.max(p1.0).max(p2.0).ceil() as i32 + 1).min(bw);
        let min_y = (p0.1.min(p1.1).min(p2.1).floor() as i32 - 1).max(0);
        let max_y = (p0.1.max(p1.1).max(p2.1).ceil() as i32 + 1).min(bh);

        let edge = |a: (f32, f32), b: (f32, f32), p: (f32, f32)| -> f32 {
            (p.0 - a.0) * (b.1 - a.1) - (p.1 - a.1) * (b.0 - a.0)
        };
        let area = edge(p0, p1, p2);
        if area.abs() < 0.001 {
            return;
        }
        let sgn = area.signum();
        for y in min_y..max_y {
            for x in min_x..max_x {
                let mut hits = 0u32;
                for sy in 0..2 {
                    for sx in 0..2 {
                        let pt = (
                            x as f32 + 0.25 + sx as f32 * 0.5,
                            y as f32 + 0.25 + sy as f32 * 0.5,
                        );
                        if edge(p0, p1, pt) * sgn >= 0.0
                            && edge(p1, p2, pt) * sgn >= 0.0
                            && edge(p2, p0, pt) * sgn >= 0.0
                        {
                            hits += 1;
                        }
                    }
                }
                if hits > 0 {
                    let a = (col.3 as u32 * hits / 4) as u8;
                    blend_premul(&mut buf[(y * bw + x) as usize], col.0, col.1, col.2, a);
                }
            }
        }
    }

    unsafe fn ensure_surfaces(st: &mut WidgetLocalState, w: i32, h: i32) -> bool {
        let need_alloc = st
            .main_dib
            .as_ref()
            .map(|d| d.w != w || d.h != h)
            .unwrap_or(true);
        if need_alloc {
            if let Some(ref mut d) = st.main_dib {
                d.destroy();
            }
            if let Some(ref mut d) = st.text_dib {
                d.destroy();
            }
            st.main_dib = DibSurface::new(w, h);
            st.text_dib = DibSurface::new(w, h);
        }
        st.main_dib.is_some() && st.text_dib.is_some()
    }

    unsafe fn draw_layered_surface(st: &mut WidgetLocalState, state: &WidgetSharedState) {
        let w = st.width.max(40);
        let h = st.height.max(24);
        if !ensure_surfaces(st, w, h) {
            return;
        }
        let font_title = st.font_title;
        let hovered = st.hovered;
        let ha = st.hover_alpha.clamp(0.0, 1.0);
        let hover_btn = st.hover_btn;
        let last_rect = st.last_rect;
        let hwnd = st.hwnd;

        let Some(ref mut main_dib) = st.main_dib else {
            return;
        };
        let Some(ref mut text_dib) = st.text_dib else {
            return;
        };
        let main_dc = main_dib.dc;
        let text_dc = text_dib.dc;
        let buf = main_dib.slice_mut();
        buf.fill(0);

        // Pure transparent idle background (native Win11 system tray style); subtle fill glides smoothly on hover
        let bg_a = (ha * 18.0).round() as u8;
        if bg_a > 0 {
            paint_round_box(
                buf,
                w,
                h,
                0.5,
                0.5,
                w as f32 - 0.5,
                h as f32 - 0.5,
                7.0,
                (255, 255, 255, bg_a),
            );
        }

        // Left equalizer glyph
        let bar_col = if state.is_playing {
            (196, 138, 255, 245)
        } else {
            (168, 174, 192, 200)
        };
        let cy = h as f32 * 0.5;
        let bars = if state.is_playing {
            [(10.0, 5.0), (14.0, 8.0), (18.0, 5.5)]
        } else {
            [(10.0, 3.5), (14.0, 5.5), (18.0, 3.5)]
        };
        for (bx, half_h) in bars {
            paint_round_box(buf, w, h, bx, cy - half_h, bx + 2.2, cy + half_h, 1.1, bar_col);
        }

        // Single clean line title (shrinks smoothly when hover transport fades in)
        let text_right = (w as f32 - 8.0 - ha * 80.0).round() as i32;
        let title_txt = if state.has_track && !state.title.trim().is_empty() {
            state.title.trim()
        } else {
            "VOID"
        };
        if text_right > 28 {
            let mask_slice = text_dib.slice_mut();
            mask_slice.fill(0);
            let old_fn = SelectObject(text_dc, font_title);
            let _ = SetBkMode(text_dc, TRANSPARENT);
            let _ = SetTextColor(text_dc, COLORREF(0x00FFFFFF));
            let mut wtxt: Vec<u16> = title_txt.encode_utf16().collect();
            let mut rect = RECT {
                left: 26,
                top: 0,
                right: text_right,
                bottom: h,
            };
            let _ = DrawTextW(
                text_dc,
                &mut wtxt,
                &mut rect,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
            );
            let _ = SelectObject(text_dc, old_fn);

            let rx0 = 26_i32.max(0);
            let rx1 = text_right.min(w);
            for y in 0..h {
                for x in rx0..rx1 {
                    let idx = (y * w + x) as usize;
                    let px = mask_slice[idx];
                    let lum = ((px >> 16) & 0xFF).max((px >> 8) & 0xFF).max(px & 0xFF);
                    if lum > 0 {
                        let a = ((lum * 242 + 127) / 255) as u8;
                        blend_premul(&mut buf[idx], 242, 244, 250, a);
                    }
                }
            }
        }

        let glyph_a = (ha * 245.0).round() as u8;
        if glyph_a > 2 || hovered {
            let btn_size = 24.0;
            let gap = 2.0;
            let total_w = btn_size * 3.0 + gap * 2.0;
            let start_x = w as f32 - total_w - 6.0;
            let top = (h as f32 - btn_size) * 0.5;
            for idx in 0..3 {
                let bx = start_x + idx as f32 * (btn_size + gap);
                if hovered && hover_btn == idx {
                    paint_round_box(
                        buf,
                        w,
                        h,
                        bx,
                        top,
                        bx + btn_size,
                        top + btn_size,
                        5.0,
                        (255, 255, 255, (ha * 28.0).round() as u8),
                    );
                }
                let cx = bx + btn_size * 0.5;
                let cy_b = top + btn_size * 0.5;
                let glyph_col = (248, 250, 255, glyph_a.max(if hovered { 180 } else { 0 }));
                match idx {
                    0 => {
                        // Double-triangle Rewind (Apple Music style)
                        draw_triangle(
                            buf,
                            w,
                            h,
                            (cx - 5.2, cy_b),
                            (cx - 0.2, cy_b - 3.8),
                            (cx - 0.2, cy_b + 3.8),
                            glyph_col,
                        );
                        draw_triangle(
                            buf,
                            w,
                            h,
                            (cx - 0.2, cy_b),
                            (cx + 4.8, cy_b - 3.8),
                            (cx + 4.8, cy_b + 3.8),
                            glyph_col,
                        );
                    }
                    1 => {
                        if state.is_playing {
                            paint_round_box(
                                buf,
                                w,
                                h,
                                cx - 3.8,
                                cy_b - 4.8,
                                cx - 1.2,
                                cy_b + 4.8,
                                0.8,
                                glyph_col,
                            );
                            paint_round_box(
                                buf,
                                w,
                                h,
                                cx + 1.2,
                                cy_b - 4.8,
                                cx + 3.8,
                                cy_b + 4.8,
                                0.8,
                                glyph_col,
                            );
                        } else {
                            draw_triangle(
                                buf,
                                w,
                                h,
                                (cx - 3.2, cy_b - 5.0),
                                (cx + 4.8, cy_b),
                                (cx - 3.2, cy_b + 5.0),
                                glyph_col,
                            );
                        }
                    }
                    _ => {
                        // Double-triangle Forward (Apple Music style)
                        draw_triangle(
                            buf,
                            w,
                            h,
                            (cx - 4.8, cy_b - 3.8),
                            (cx + 0.2, cy_b),
                            (cx - 4.8, cy_b + 3.8),
                            glyph_col,
                        );
                        draw_triangle(
                            buf,
                            w,
                            h,
                            (cx + 0.2, cy_b - 3.8),
                            (cx + 5.2, cy_b),
                            (cx + 0.2, cy_b + 3.8),
                            glyph_col,
                        );
                    }
                }
            }
        }

        let pt_dst = POINT {
            x: last_rect.left,
            y: last_rect.top,
        };
        let sz = SIZE { cx: w, cy: h };
        let pt_src = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        let _ = UpdateLayeredWindow(
            hwnd,
            None,
            Some(&pt_dst),
            Some(&sz),
            main_dc,
            Some(&pt_src),
            COLORREF(0),
            Some(&blend),
            ULW_ALPHA,
        );
    }
}

static WIDGET_ENABLED_FLAG: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

pub fn is_taskbar_widget_enabled() -> bool {
    WIDGET_ENABLED_FLAG.load(std::sync::atomic::Ordering::Acquire)
}

pub fn sync_taskbar_widget(
    enabled: bool,
    has_track: bool,
    is_playing: bool,
    title: &str,
    artist: &str,
) {
    WIDGET_ENABLED_FLAG.store(enabled, std::sync::atomic::Ordering::Release);
    #[cfg(target_os = "windows")]
    win_widget::sync(enabled, has_track, is_playing, title, artist);
    #[cfg(not(target_os = "windows"))]
    let _ = (enabled, has_track, is_playing, title, artist);
}

pub fn shutdown_taskbar_widget() {
    #[cfg(target_os = "windows")]
    win_widget::shutdown();
}

pub fn set_taskbar_widget_offset_x(x: Option<i32>) {
    #[cfg(target_os = "windows")]
    win_widget::set_offset_x(x);
    #[cfg(not(target_os = "windows"))]
    let _ = x;
}

pub fn take_saved_taskbar_widget_offset_x() -> Option<Option<i32>> {
    #[cfg(target_os = "windows")]
    {
        win_widget::take_saved_offset_x()
    }
    #[cfg(not(target_os = "windows"))]
    {
        None
    }
}
