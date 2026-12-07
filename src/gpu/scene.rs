use std::sync::Arc;

use egui::Rect;

use crate::ui::diffuse::CoverPalette;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BackgroundGpuMode {
    SolidShell,
    LibraryGlow {
        primary: [f32; 3],
        secondary: [f32; 3],
        tertiary: [f32; 3],
    },
    DiffuseFluid,
    DiffuseSpicy,
    CustomWallpaper,
}

impl Default for BackgroundGpuMode {
    fn default() -> Self {
        Self::SolidShell
    }
}

#[derive(Clone)]
pub struct DiffuseGpuState {
    pub palette: CoverPalette,
    pub target_palette: CoverPalette,
    pub lock_default_palette: bool,
    pub time: f32,
    pub scale: f32,
    pub bass: f32,
    pub rms: f32,
    pub bounce: f32,
    pub speed_min: f32,
    pub speed_max: f32,
    pub live_beats_enabled: bool,
    pub live_beats_strength: f32,
    pub fluted: bool,
    pub perf: bool,
    pub brightness: f32,
    pub saturation: f32,
    pub warp_strength: f32,
    pub vignette: f32,
    pub has_cover: bool,
    pub spicy_cover_rgba: Option<(usize, usize, Arc<Vec<u8>>, u64)>,
    pub custom_bg_rgba: Option<(usize, usize, Arc<Vec<u8>>, u64)>,
    pub custom_bg_dim: f32,
}

impl Default for DiffuseGpuState {
    fn default() -> Self {
        let def = CoverPalette::default();
        Self {
            palette: def,
            target_palette: def,
            lock_default_palette: false,
            time: 0.0,
            scale: 2.2,
            bass: 0.0,
            rms: 0.0,
            bounce: 0.0,
            speed_min: 0.25,
            speed_max: 0.90,
            live_beats_enabled: true,
            live_beats_strength: 1.0,
            fluted: false,
            perf: false,
            brightness: 1.0,
            saturation: 1.0,
            warp_strength: 1.0,
            vignette: 0.28,
            has_cover: false,
            spicy_cover_rgba: None,
            custom_bg_rgba: None,
            custom_bg_dim: 0.45,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct StarfieldGpuState {
    pub enabled: bool,
    pub intensity: f32,
    pub pointer_norm: [f32; 2],
    pub accent_rgb: [f32; 3],
}

#[derive(Clone, Copy, Debug)]
pub struct MotionBlurGpuState {
    pub enabled: bool,
    pub amount: f32,
    pub stage_rect: Rect,
    pub velocity_dp: [f32; 2],
}

impl Default for MotionBlurGpuState {
    fn default() -> Self {
        Self {
            enabled: false,
            amount: 0.0,
            stage_rect: Rect::NOTHING,
            velocity_dp: [0.0, 0.0],
        }
    }
}

impl Default for StarfieldGpuState {
    fn default() -> Self {
        Self {
            enabled: false,
            intensity: 0.5,
            pointer_norm: [0.5, 0.5],
            accent_rgb: [0.45, 0.40, 0.98],
        }
    }
}

#[derive(Clone, Debug)]
pub struct VisualizerGpuSlot {
    pub bar_rect: Rect,
    pub clip_rect: Rect,
    pub style_id: u32,
    pub visualizer_enabled: bool,
    pub seek_enabled: bool,
    pub height: f32,
    pub sensitivity: f32,
    pub progress: f32,
    pub accent_rgba: [f32; 4],
    pub unplayed_rgb: [f32; 3],
    pub line_thickness: f32,
    pub hover_t: f32,
    pub show_seek_dot: bool,
    pub compact: bool,
    pub bloom_strength: f32,
    pub is_dragging: bool,
    pub duration_secs: f64,
    pub drag_preview_secs: Option<f64>,
}

#[derive(Clone, Copy, Debug)]
pub struct CoverBorderGpuSlot {
    pub rect: Rect,
    pub clip_rect: Rect,
    pub corner_radius: f32,
    pub primary_rgb: [f32; 3],
    pub secondary_rgb: [f32; 3],
    pub tertiary_rgb: [f32; 3],
    pub accent_rgb: [f32; 3],
    pub bloom_strength: f32,
}

#[derive(Clone)]
pub struct GpuSceneFrame {
    pub bg_mode: BackgroundGpuMode,
    pub shell_rect: Rect,
    pub shell_rounding: f32,
    pub diffuse: DiffuseGpuState,
    pub starfield: StarfieldGpuState,
    pub motion_blur: MotionBlurGpuState,
    pub visualizers: Vec<VisualizerGpuSlot>,
    pub cover_borders: Vec<CoverBorderGpuSlot>,
    pub suppress_gpu_overlays: bool,
    pub wants_fast_ui_repaint: bool,
    pub is_karaoke_active: bool,
    pub is_playing: bool,
    pub is_expanded_win: bool,
}

impl Default for GpuSceneFrame {
    fn default() -> Self {
        Self {
            bg_mode: BackgroundGpuMode::SolidShell,
            shell_rect: Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1240.0, 820.0)),
            shell_rounding: 0.0,
            diffuse: DiffuseGpuState::default(),
            starfield: StarfieldGpuState::default(),
            motion_blur: MotionBlurGpuState::default(),
            visualizers: Vec::new(),
            cover_borders: Vec::new(),
            suppress_gpu_overlays: false,
            wants_fast_ui_repaint: false,
            is_karaoke_active: false,
            is_playing: false,
            is_expanded_win: false,
        }
    }
}
