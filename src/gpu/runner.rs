use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use egui::{ColorImage, ViewportBuilder, ViewportCommand, ViewportEvent, ViewportId, ViewportInfo};
use egui_wgpu::ScreenDescriptor;
use egui_winit::winit;
use egui_winit::ActionRequested;
use winit::application::ApplicationHandler;
use winit::event::{DeviceEvent, DeviceId, StartCause, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::window::{Window, WindowId};

use crate::app::VoidHiFiApp;
use crate::gpu::compositor::GpuCompositor;
use crate::gpu::scene::GpuSceneFrame;

#[derive(Debug, Clone)]
enum UserEvent {
    RepaintRequest(Duration),
}

struct AppRunnerState {
    window: Arc<Window>,
    egui_ctx: egui::Context,
    egui_state: egui_winit::State,
    viewport_info: ViewportInfo,
    compositor: GpuCompositor,
    app: VoidHiFiApp,

    ui_dirty: bool,
    vsync_continuous: bool,
    startup_frames: u8,
    focused: bool,
    occluded: bool,
    was_minimized_or_tray: bool,
    last_maximized_or_fs: Option<bool>,
    last_scene: GpuSceneFrame,

    last_frame_at: Instant,
    last_ui_run_at: Instant,
    next_ui_clock_at: Instant,
    next_redraw_at: Option<Instant>,
    repaint_scheduled_at: Arc<AtomicBool>,
    pending_screenshots: Vec<egui::UserData>,
}

struct VoidRunner {
    proxy: EventLoopProxy<UserEvent>,
    screenshot_dir: Option<PathBuf>,
    state: Option<AppRunnerState>,
    run_error: Option<String>,
}

impl VoidRunner {
    fn new(proxy: EventLoopProxy<UserEvent>, screenshot_dir: Option<PathBuf>) -> Self {
        Self {
            proxy,
            screenshot_dir,
            state: None,
            run_error: None,
        }
    }

    fn init_state(&mut self, event_loop: &ActiveEventLoop) -> Result<(), String> {
        let egui_ctx = egui::Context::default();
        let icon_rgba = crate::ui::icons::generate_void_v_icon_rgba(64);
        let app_icon = Arc::new(egui::IconData {
            rgba: icon_rgba,
            width: 64,
            height: 64,
        });

        #[cfg(target_os = "macos")]
        let viewport_builder = ViewportBuilder::default()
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
        let viewport_builder = ViewportBuilder::default()
            .with_title("VOID")
            .with_icon(app_icon)
            .with_decorations(false)
            .with_transparent(false)
            .with_inner_size([1120.0, 700.0])
            .with_min_inner_size([310.0, 330.0]);

        let window = egui_winit::create_window(&egui_ctx, event_loop, &viewport_builder)
            .map_err(|e| format!("Failed to create winit window: {e}"))?;
        let window = Arc::new(window);

        let mut egui_state = egui_winit::State::new(
            egui_ctx.clone(),
            ViewportId::ROOT,
            event_loop,
            Some(window.scale_factor() as f32),
            None,
            None,
        );
        let mut viewport_info = ViewportInfo::default();
        egui_winit::update_viewport_info(&mut viewport_info, &egui_ctx, &window, true);
        let _ = &mut egui_state;

        crate::taskbar::apply_windows_dwm_rounding(window.as_ref(), true);

        let phys = window.inner_size();
        let ppp = egui_winit::pixels_per_point(&egui_ctx, &window);
        let compositor = GpuCompositor::new(window.clone(), phys.width, phys.height, ppp)?;

        let app = VoidHiFiApp::new_with_mode(&egui_ctx, self.screenshot_dir.take());

        let proxy = self.proxy.clone();
        let repaint_scheduled_at = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&repaint_scheduled_at);
        egui_ctx.set_request_repaint_callback(move |info| {
            if info.delay.is_zero() {
                flag.store(true, Ordering::Release);
            }
            let _ = proxy.send_event(UserEvent::RepaintRequest(info.delay));
        });

        let now = Instant::now();
        self.state = Some(AppRunnerState {
            window,
            egui_ctx,
            egui_state,
            viewport_info,
            compositor,
            app,
            ui_dirty: true,
            vsync_continuous: false,
            startup_frames: 0,
            focused: true,
            occluded: false,
            was_minimized_or_tray: false,
            last_maximized_or_fs: Some(false),
            last_scene: GpuSceneFrame::default(),
            last_frame_at: now,
            last_ui_run_at: now,
            next_ui_clock_at: now + Duration::from_secs(1),
            next_redraw_at: Some(now),
            repaint_scheduled_at,
            pending_screenshots: Vec::new(),
        });

        if let Some(ref st) = self.state {
            st.window.request_redraw();
        }
        Ok(())
    }

    fn render_and_schedule(state: &mut AppRunnerState, event_loop: &ActiveEventLoop) {
        state.vsync_continuous = false;
        let now = Instant::now();
        let dt = now
            .saturating_duration_since(state.last_frame_at)
            .as_secs_f32()
            .clamp(0.001, 0.05);
        state.last_frame_at = now;

        let is_minimized = state.window.is_minimized().unwrap_or(false);
        let is_visible = state.window.is_visible().unwrap_or(true);
        let is_hidden_tray = state.app.is_hidden_in_tray_fast();
        let is_occluded = state.occluded || state.app.is_window_occluded_fast();
        let is_screenshot_mode = state.app.is_screenshot_mode();

        let expanded_now = state.window.is_maximized() || state.window.fullscreen().is_some();
        if state.last_maximized_or_fs != Some(expanded_now) {
            state.last_maximized_or_fs = Some(expanded_now);
            crate::taskbar::apply_windows_dwm_rounding(state.window.as_ref(), !expanded_now);
            state.ui_dirty = true;
        }

        if state.startup_frames < 3 {
            state.startup_frames += 1;
            state.ui_dirty = true;
        }
        if state.repaint_scheduled_at.swap(false, Ordering::AcqRel) {
            state.ui_dirty = true;
        }
        if is_screenshot_mode || !state.compositor.has_ui_layer() {
            state.ui_dirty = true;
        }
        if now >= state.next_ui_clock_at {
            if state.app.audio_telemetry().is_playing()
                || is_minimized
                || !is_visible
                || is_hidden_tray
                || state.last_scene.wants_fast_ui_repaint
            {
                state.ui_dirty = true;
            }
            state.next_ui_clock_at = now + Duration::from_secs(1);
        }

        // Low-power background heartbeat when hidden / minimized / occluded
        if (is_minimized || !is_visible || is_hidden_tray) && !is_screenshot_mode {
            if !state.was_minimized_or_tray {
                state.was_minimized_or_tray = true;
                state.compositor.release_transient_targets();
                crate::reclaim_allocator_memory(true);
            }
            if state.ui_dirty {
                state.ui_dirty = false;
                state.last_ui_run_at = now;
                let had_close_event = state
                    .viewport_info
                    .events
                    .iter()
                    .any(|e| matches!(e, ViewportEvent::Close));
                egui_winit::update_viewport_info(
                    &mut state.viewport_info,
                    &state.egui_ctx,
                    &state.window,
                    false,
                );
                let mut raw_input = state.egui_state.take_egui_input(&state.window);
                raw_input
                    .viewports
                    .insert(ViewportId::ROOT, state.viewport_info.clone());
                let app = &mut state.app;
                let win = &state.window;
                let mut scene_out = None;
                let full_output = state.egui_ctx.run(raw_input, |ctx| {
                    scene_out = Some(app.update(ctx, win.as_ref(), true, is_occluded));
                });
                state.compositor.apply_textures_delta(&full_output.textures_delta);
                state.viewport_info.events.clear();
                let mut cancel_close = false;
                let mut actions_requested = Default::default();
                if let Some(vp) = full_output.viewport_output.get(&ViewportId::ROOT) {
                    for cmd in &vp.commands {
                        if matches!(cmd, ViewportCommand::CancelClose) {
                            cancel_close = true;
                        }
                    }
                    egui_winit::process_viewport_commands(
                        &state.egui_ctx,
                        &mut state.viewport_info,
                        vp.commands.clone(),
                        &state.window,
                        &mut actions_requested,
                    );
                }
                state
                    .egui_state
                    .handle_platform_output(&state.window, full_output.platform_output);
                if had_close_event && !cancel_close {
                    event_loop.exit();
                    return;
                }
                if state
                    .viewport_info
                    .events
                    .iter()
                    .any(|e| matches!(e, ViewportEvent::Close))
                    && !cancel_close
                {
                    state.ui_dirty = true;
                    state.window.request_redraw();
                }
                if let Some(scene) = scene_out {
                    state.last_scene = scene;
                }
            }
            state.next_redraw_at = Some(now + Duration::from_millis(500));
            return;
        }

        state.was_minimized_or_tray = false;

        let mut want_capture = !state.pending_screenshots.is_empty();
        let mut capture_user_data = state.pending_screenshots.drain(..).collect::<Vec<_>>();

        // Run egui pass ONLY when UI is dirty (Layer Split!)
        if state.ui_dirty
            || state.last_scene.wants_fast_ui_repaint
            || (state.last_scene.is_karaoke_active && state.app.audio_telemetry().is_playing())
        {
            state.ui_dirty = false;
            state.last_ui_run_at = now;

            let had_close_event = state
                .viewport_info
                .events
                .iter()
                .any(|e| matches!(e, ViewportEvent::Close));

            egui_winit::update_viewport_info(
                &mut state.viewport_info,
                &state.egui_ctx,
                &state.window,
                false,
            );
            let mut raw_input = state.egui_state.take_egui_input(&state.window);
            raw_input
                .viewports
                .insert(ViewportId::ROOT, state.viewport_info.clone());

            let mut scene_out: Option<GpuSceneFrame> = None;
            let app = &mut state.app;
            let win = &state.window;
            let full_output = state.egui_ctx.run(raw_input, |ctx| {
                scene_out = Some(app.update(ctx, win.as_ref(), false, is_occluded));
            });

            state.viewport_info.events.clear();

            let mut cancel_close = false;
            let mut actions_requested = Default::default();
            if let Some(vp) = full_output.viewport_output.get(&ViewportId::ROOT) {
                for cmd in &vp.commands {
                    if matches!(cmd, ViewportCommand::CancelClose) {
                        cancel_close = true;
                    }
                }
                egui_winit::process_viewport_commands(
                    &state.egui_ctx,
                    &mut state.viewport_info,
                    vp.commands.clone(),
                    &state.window,
                    &mut actions_requested,
                );
            }

            if had_close_event && !cancel_close {
                event_loop.exit();
                return;
            }
            if state
                .viewport_info
                .events
                .iter()
                .any(|e| matches!(e, ViewportEvent::Close))
                && !cancel_close
            {
                state.ui_dirty = true;
                state.window.request_redraw();
            }

            for action in actions_requested {
                match action {
                    ActionRequested::Screenshot(ud) => {
                        want_capture = true;
                        capture_user_data.push(ud);
                    }
                    ActionRequested::Cut => state
                        .egui_state
                        .egui_input_mut()
                        .events
                        .push(egui::Event::Cut),
                    ActionRequested::Copy => state
                        .egui_state
                        .egui_input_mut()
                        .events
                        .push(egui::Event::Copy),
                    ActionRequested::Paste => {}
                }
            }

            let ppp = full_output.pixels_per_point;
            let clipped_primitives = state
                .egui_ctx
                .tessellate(full_output.shapes, ppp);

            state
                .egui_state
                .handle_platform_output(&state.window, full_output.platform_output);

            let phys = state.window.inner_size();
            if phys.width > 0 && phys.height > 0 {
                state.compositor.resize(phys.width, phys.height, ppp);
                let screen_desc = ScreenDescriptor {
                    size_in_pixels: state.compositor.size_px(),
                    pixels_per_point: ppp,
                };
                state.compositor.update_ui_layer(
                    &full_output.textures_delta,
                    &clipped_primitives,
                    &screen_desc,
                );
            }

            if let Some(scene) = scene_out {
                state.last_scene = scene.clone();
                state.compositor.sync_scene_from_app(scene);
                if state.app.take_pending_gpu_reclaim() {
                    state.compositor.poll_reclaim();
                }
            }
        }

        // Skip GPU render entirely if occluded and not taking screenshots
        if is_occluded && !is_screenshot_mode && !want_capture {
            state.next_redraw_at = Some(now + Duration::from_millis(500));
            return;
        }

        // Advance GPU live state (wave phase, playhead glide, Diffuse spring physics, Starfield)
        state.compositor.step_live_state(
            dt,
            state.app.shared_spectrum(),
            state.app.audio_telemetry(),
        );

        match state.compositor.render_frame(want_capture) {
            Ok(Some((w, h, rgba))) => {
                if !capture_user_data.is_empty() {
                    let img = Arc::new(ColorImage::from_rgba_unmultiplied(
                        [w as usize, h as usize],
                        &rgba,
                    ));
                    for ud in capture_user_data {
                        state
                            .egui_state
                            .egui_input_mut()
                            .events
                            .push(egui::Event::Screenshot {
                                viewport_id: ViewportId::ROOT,
                                user_data: ud,
                                image: Arc::clone(&img),
                            });
                    }
                    state.ui_dirty = true;
                    state.window.request_redraw();
                    return;
                }
            }
            Ok(None) => {}
            Err(wgpu::SurfaceError::Lost | wgpu::SurfaceError::Outdated) => {
                let phys = state.window.inner_size();
                let ppp = egui_winit::pixels_per_point(&state.egui_ctx, &state.window);
                state.compositor.resize(phys.width, phys.height, ppp);
                state.ui_dirty = true;
            }
            Err(wgpu::SurfaceError::Timeout) => {}
            Err(wgpu::SurfaceError::OutOfMemory) => {
                event_loop.exit();
                return;
            }
            Err(_) => {}
        }

        // Adaptive FPS scheduler
        let is_playing = state.app.audio_telemetry().is_playing();
        let has_live_gpu_bg = matches!(
            state.last_scene.bg_mode,
            crate::gpu::scene::BackgroundGpuMode::DiffuseFluid
                | crate::gpu::scene::BackgroundGpuMode::DiffuseSpicy
        );
        let has_live_cover_border = !state.last_scene.cover_borders.is_empty();
        let active_anim = is_playing
            || state.last_scene.wants_fast_ui_repaint
            || state.last_scene.starfield.enabled
            || (state.focused && (has_live_cover_border || has_live_gpu_bg));

        let target_interval = if is_screenshot_mode {
            Some(Duration::from_millis(1))
        } else if !active_anim {
            None
        } else if !state.focused {
            Some(Duration::from_millis(50)) // 20 FPS unfocused (e.g. 2nd monitor)
        } else if state.last_scene.is_karaoke_active || state.last_scene.wants_fast_ui_repaint {
            if state.compositor.is_vsync_fifo() {
                state.vsync_continuous = true;
                None
            } else {
                Some(Duration::from_secs_f64(
                    1.0 / monitor_refresh_hz(&state.window),
                ))
            }
        } else if is_playing {
            Some(Duration::from_millis(25)) // 40 FPS calm GPU visualizer / Diffuse
        } else {
            Some(Duration::from_millis(33)) // 30 FPS idle live cover / cover border shimmer
        };

        state.next_redraw_at = target_interval.map(|iv| now + iv);
    }
}

fn monitor_refresh_hz(window: &Window) -> f64 {
    window
        .current_monitor()
        .and_then(|m| m.refresh_rate_millihertz())
        .map(|mhz| (mhz as f64 / 1000.0).clamp(30.0, 360.0))
        .unwrap_or(60.0)
}

impl ApplicationHandler<UserEvent> for VoidRunner {
    fn new_events(&mut self, event_loop: &ActiveEventLoop, cause: StartCause) {
        let _ = cause;
        if let Some(ref mut st) = self.state {
            if let Some(deadline) = st.next_redraw_at {
                if Instant::now() >= deadline {
                    st.next_redraw_at = None;
                    st.window.request_redraw();
                }
            }
        }
        let _ = event_loop;
    }

    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.state.is_none() {
            if let Err(err) = self.init_state(event_loop) {
                self.run_error = Some(err);
                event_loop.exit();
            }
        }
    }

    fn user_event(&mut self, _event_loop: &ActiveEventLoop, event: UserEvent) {
        if let Some(ref mut st) = self.state {
            match event {
                UserEvent::RepaintRequest(delay) => {
                    if delay.is_zero() {
                        st.ui_dirty = true;
                        st.next_redraw_at = None;
                        st.window.request_redraw();
                    } else {
                        st.ui_dirty = true;
                        let target = Instant::now() + delay;
                        if st
                            .next_redraw_at
                            .map(|prev| target < prev)
                            .unwrap_or(true)
                        {
                            st.next_redraw_at = Some(target);
                        }
                    }
                }
            }
        }
    }

    fn device_event(
        &mut self,
        _event_loop: &ActiveEventLoop,
        _device_id: DeviceId,
        _event: DeviceEvent,
    ) {
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        let Some(ref mut st) = self.state else {
            return;
        };

        let resp = st.egui_state.on_window_event(&st.window, &event);
        if resp.repaint {
            st.ui_dirty = true;
        }

        match event {
            WindowEvent::CloseRequested => {
                st.viewport_info.events.push(ViewportEvent::Close);
                st.ui_dirty = true;
                st.window.request_redraw();
            }
            WindowEvent::Resized(new_size) => {
                let ppp = egui_winit::pixels_per_point(&st.egui_ctx, &st.window);
                st.compositor.resize(new_size.width, new_size.height, ppp);
                st.ui_dirty = true;
                st.window.request_redraw();
            }
            WindowEvent::ScaleFactorChanged { .. } => {
                let phys = st.window.inner_size();
                let ppp = egui_winit::pixels_per_point(&st.egui_ctx, &st.window);
                st.compositor.resize(phys.width, phys.height, ppp);
                st.ui_dirty = true;
                st.window.request_redraw();
            }
            WindowEvent::Focused(f) => {
                st.focused = f;
                st.ui_dirty = true;
                st.window.request_redraw();
            }
            WindowEvent::Occluded(occ) => {
                st.occluded = occ;
                if !occ {
                    st.ui_dirty = true;
                    st.window.request_redraw();
                }
            }
            WindowEvent::CursorMoved { .. } => {
                st.ui_dirty = true;
                if st.next_redraw_at.is_none() {
                    st.next_redraw_at = Some(Instant::now() + Duration::from_millis(8));
                }
            }
            WindowEvent::MouseInput { .. }
            | WindowEvent::MouseWheel { .. }
            | WindowEvent::KeyboardInput { .. }
            | WindowEvent::DroppedFile(_)
            | WindowEvent::HoveredFile(_) => {
                st.ui_dirty = true;
                st.next_redraw_at = None;
                st.window.request_redraw();
            }
            WindowEvent::RedrawRequested => {
                Self::render_and_schedule(st, event_loop);
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if let Some(ref mut st) = self.state {
            if st.vsync_continuous {
                st.vsync_continuous = false;
                st.window.request_redraw();
                event_loop.set_control_flow(ControlFlow::Wait);
            } else if let Some(deadline) = st.next_redraw_at {
                let now = Instant::now();
                if now >= deadline {
                    st.next_redraw_at = None;
                    st.window.request_redraw();
                    event_loop.set_control_flow(ControlFlow::Wait);
                } else {
                    event_loop.set_control_flow(ControlFlow::WaitUntil(deadline));
                }
            } else {
                event_loop.set_control_flow(ControlFlow::Wait);
            }
        }
    }

    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        if let Some(ref mut st) = self.state {
            st.app.on_exit();
        }
    }
}

pub fn run_void_app(screenshot_dir: Option<PathBuf>) -> Result<(), String> {
    let event_loop = EventLoop::<UserEvent>::with_user_event()
        .build()
        .map_err(|e| format!("Failed to create winit event loop: {e}"))?;
    let proxy = event_loop.create_proxy();
    let mut runner = VoidRunner::new(proxy, screenshot_dir);
    event_loop
        .run_app(&mut runner)
        .map_err(|e| format!("Event loop failed: {e}"))?;
    if let Some(err) = runner.run_error {
        return Err(err);
    }
    Ok(())
}
