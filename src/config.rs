use crate::audio::eq::{EqPreset, EQ_BANDS};
use crate::audio::spatial::OutputAcousticMode;
use crate::i18n::{FontChoice, Language};
use crate::models::{
    LibraryViewMode, Playlist, RepeatMode, SidebarTabEntry, SidebarTabId, SmartPlaylistEntry,
    SmartPlaylistKind, SortField, Track,
};
use crate::streaming::providers::{QobuzConfig, TidalConfig, YandexMusicConfig};
use crate::streaming::spotify::SpotifyConfig;
use crate::streaming::ytmusic::YtMusicAuthMode;
use crate::ui::diffuse::{DefaultFluidPalette, DiffuseGraphicsMode};
use crate::ui::visualizer::VisualizerStyle;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::Duration;

const MAX_LYRICS_OFFSETS_STORED: usize = 2_000;
const LYRICS_OFFSET_MIN_MS: i32 = -30_000;
const LYRICS_OFFSET_MAX_MS: i32 = 30_000;

#[cfg(unix)]
fn enforce_owner_only_permissions(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
}

#[cfg(not(unix))]
fn enforce_owner_only_permissions(_path: &Path) {}

fn write_private_bytes(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(path)?;
        file.write_all(bytes)?;
        enforce_owner_only_permissions(path);
        Ok(())
    }
    #[cfg(not(unix))]
    {
        fs::write(path, bytes)
    }
}

fn sanitize_lyrics_offsets(map: &mut HashMap<String, i32>) {
    map.retain(|k, v| {
        if k.trim().is_empty() || *v == 0 {
            return false;
        }
        *v = (*v).clamp(LYRICS_OFFSET_MIN_MS, LYRICS_OFFSET_MAX_MS);
        true
    });
    if map.len() > MAX_LYRICS_OFFSETS_STORED {
        let mut keys: Vec<String> = map.keys().cloned().collect();
        keys.sort();
        let excess = keys.len().saturating_sub(MAX_LYRICS_OFFSETS_STORED);
        for key in keys.into_iter().take(excess) {
            map.remove(&key);
        }
    }
}

static DISK_WRITES_DISABLED: AtomicBool = AtomicBool::new(false);

pub fn disable_disk_writes() {
    DISK_WRITES_DISABLED.store(true, Ordering::Release);
}

pub fn disk_writes_disabled() -> bool {
    DISK_WRITES_DISABLED.load(Ordering::Acquire)
}

/// User-resizable & movable compartment layout persisted across restarts.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct LayoutConfig {
    pub sidebar_width: f32,
    pub sidebar_on_right: bool,
    pub top_bar_height: f32,
    pub bottom_deck_height: f32,
    pub deck_on_top: bool,
    pub artists_split_ratio: f32,
    pub karaoke_controls_on_right: bool,
    pub karaoke_split_ratio: f32,
}

impl Default for LayoutConfig {
    fn default() -> Self {
        Self {
            sidebar_width: 212.0,
            sidebar_on_right: false,
            top_bar_height: 48.0,
            bottom_deck_height: 92.0,
            deck_on_top: false,
            artists_split_ratio: 0.46,
            karaoke_controls_on_right: false,
            karaoke_split_ratio: 0.38,
        }
    }
}

impl LayoutConfig {
    pub fn sanitize(&mut self) {
        self.sidebar_width = self.sidebar_width.clamp(148.0, 420.0);
        self.top_bar_height = self.top_bar_height.clamp(38.0, 76.0);
        self.bottom_deck_height = self.bottom_deck_height.clamp(68.0, 184.0);
        self.artists_split_ratio = self.artists_split_ratio.clamp(0.22, 0.78);
        self.karaoke_split_ratio = self.karaoke_split_ratio.clamp(0.26, 0.62);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VisualPreset {
    MaxPerformance,
    Balanced,
    VividShowcase,
    CalmVelvet,
    CrystalGlass,
    Custom,
}

impl VisualPreset {
    pub const ALL: [VisualPreset; 6] = [
        VisualPreset::MaxPerformance,
        VisualPreset::Balanced,
        VisualPreset::VividShowcase,
        VisualPreset::CalmVelvet,
        VisualPreset::CrystalGlass,
        VisualPreset::Custom,
    ];

    pub fn label_ru(self) -> &'static str {
        match self {
            VisualPreset::MaxPerformance => "Макс. скорость",
            VisualPreset::Balanced => "Баланс",
            VisualPreset::VividShowcase => "Красиво ярко",
            VisualPreset::CalmVelvet => "Красиво спокойно",
            VisualPreset::CrystalGlass => "Чистое стекло",
            VisualPreset::Custom => "Свой",
        }
    }

    pub fn label_en(self) -> &'static str {
        match self {
            VisualPreset::MaxPerformance => "Max Performance",
            VisualPreset::Balanced => "Balanced",
            VisualPreset::VividShowcase => "Vivid Showcase",
            VisualPreset::CalmVelvet => "Calm Velvet",
            VisualPreset::CrystalGlass => "Crystal Glass",
            VisualPreset::Custom => "Custom",
        }
    }

    pub fn desc_ru(self) -> &'static str {
        match self {
            VisualPreset::MaxPerformance => {
                "Минимум CPU/GPU: отключает шейдеры, свечение, звёзды и лишние эффекты"
            }
            VisualPreset::Balanced => {
                "Плавный Diffuse от обложки, аккуратное свечение и живая волна без лишней нагрузки"
            }
            VisualPreset::VividShowcase => {
                "Сочные волны Diffuse, звёзды, Bloom, Motion Blur и динамическая рамка обложки"
            }
            VisualPreset::CalmVelvet => {
                "Приглушённый бархатный Diffuse, медленное течение, мягкий свет и минимум отвлечений"
            }
            VisualPreset::CrystalGlass => {
                "Прозрачные стеклянные панели поверх живого Diffuse с чётким контуром"
            }
            VisualPreset::Custom => {
                "Ваши личные настройки (сохраняются автоматически при любом изменении)"
            }
        }
    }

    pub fn desc_en(self) -> &'static str {
        match self {
            VisualPreset::MaxPerformance => {
                "Minimum CPU/GPU: disables shaders, bloom, starfield, and heavy effects"
            }
            VisualPreset::Balanced => {
                "Smooth cover-synced Diffuse, gentle bloom, and live waveform with low overhead"
            }
            VisualPreset::VividShowcase => {
                "Rich liquid Diffuse, starfield, bloom, motion blur, and reactive cover rim"
            }
            VisualPreset::CalmVelvet => {
                "Soft muted velvet Diffuse, slow drift, subtle glow, and relaxed atmosphere"
            }
            VisualPreset::CrystalGlass => {
                "Frosted transparent glass panels over live Diffuse with crisp outlines"
            }
            VisualPreset::Custom => "Your personal settings (auto-saved on every tweak)",
        }
    }

    pub fn apply(self, p: &mut UiPreferences) {
        match self {
            VisualPreset::MaxPerformance => {
                p.ultra_performance_mode = true;
                p.performance_mode = true;
                p.adaptive_fps = true;
                p.dynamic_cover_theme = false;
                p.audio_reactive_bg = false;
                p.enable_bloom = false;
                p.enable_starfield = false;
                p.enable_motion_blur = false;
                p.enable_live_visualizer = false;
                p.enable_dynamic_cover_border = false;
                p.panel_opacity = 0.92;
            }
            VisualPreset::Balanced => {
                p.ultra_performance_mode = false;
                p.performance_mode = false;
                p.adaptive_fps = true;
                p.dynamic_cover_theme = true;
                p.audio_reactive_bg = true;
                p.audio_react_strength = 0.65;
                p.enable_bloom = true;
                p.bloom_strength = 0.48;
                p.enable_starfield = false;
                p.enable_motion_blur = false;
                p.enable_live_visualizer = true;
                p.visualizer_height = 0.70;
                p.enable_dynamic_cover_border = false;
                p.fluid_scale = 0.75;
                p.fluid_speed_min = 0.20;
                p.fluid_speed_max = 0.75;
                p.diffuse_brightness = 1.0;
                p.diffuse_saturation = 1.05;
                p.diffuse_warp = 1.0;
                p.diffuse_vignette = 0.28;
                p.panel_opacity = 0.72;
            }
            VisualPreset::VividShowcase => {
                p.ultra_performance_mode = false;
                p.performance_mode = false;
                p.adaptive_fps = true;
                p.dynamic_cover_theme = true;
                p.audio_reactive_bg = true;
                p.audio_react_strength = 0.95;
                p.enable_bloom = true;
                p.bloom_strength = 0.75;
                p.enable_starfield = true;
                p.starfield_intensity = 0.45;
                p.enable_motion_blur = true;
                p.motion_blur_amount = 0.45;
                p.enable_live_visualizer = true;
                p.visualizer_height = 0.92;
                p.enable_dynamic_cover_border = true;
                p.fluid_scale = 0.85;
                p.fluid_speed_min = 0.35;
                p.fluid_speed_max = 1.25;
                p.diffuse_brightness = 1.12;
                p.diffuse_saturation = 1.32;
                p.diffuse_warp = 1.30;
                p.diffuse_vignette = 0.22;
                p.panel_opacity = 0.56;
            }
            VisualPreset::CalmVelvet => {
                p.ultra_performance_mode = false;
                p.performance_mode = false;
                p.adaptive_fps = true;
                p.dynamic_cover_theme = true;
                p.audio_reactive_bg = true;
                p.audio_react_strength = 0.32;
                p.enable_bloom = true;
                p.bloom_strength = 0.35;
                p.enable_starfield = false;
                p.enable_motion_blur = false;
                p.enable_live_visualizer = true;
                p.visualizer_height = 0.55;
                p.enable_dynamic_cover_border = false;
                p.fluid_scale = 0.68;
                p.fluid_speed_min = 0.10;
                p.fluid_speed_max = 0.36;
                p.diffuse_brightness = 0.88;
                p.diffuse_saturation = 0.88;
                p.diffuse_warp = 0.75;
                p.diffuse_vignette = 0.42;
                p.panel_opacity = 0.65;
            }
            VisualPreset::CrystalGlass => {
                p.ultra_performance_mode = false;
                p.performance_mode = false;
                p.adaptive_fps = true;
                p.dynamic_cover_theme = true;
                p.audio_reactive_bg = true;
                p.audio_react_strength = 0.55;
                p.enable_bloom = true;
                p.bloom_strength = 0.50;
                p.enable_starfield = false;
                p.enable_motion_blur = false;
                p.enable_live_visualizer = true;
                p.visualizer_height = 0.72;
                p.enable_dynamic_cover_border = true;
                p.fluid_scale = 0.80;
                p.fluid_speed_min = 0.18;
                p.fluid_speed_max = 0.65;
                p.diffuse_brightness = 0.95;
                p.diffuse_saturation = 1.15;
                p.diffuse_warp = 1.05;
                p.diffuse_vignette = 0.32;
                p.panel_opacity = 0.12;
            }
            VisualPreset::Custom => {}
        }
    }

    pub fn detect(p: &UiPreferences) -> Option<VisualPreset> {
        if p.ultra_performance_mode {
            return Some(VisualPreset::MaxPerformance);
        }
        if !p.dynamic_cover_theme || p.performance_mode {
            return None;
        }
        for preset in [
            VisualPreset::CrystalGlass,
            VisualPreset::CalmVelvet,
            VisualPreset::VividShowcase,
            VisualPreset::Balanced,
        ] {
            let mut ref_p = p.clone();
            preset.apply(&mut ref_p);
            let same = p.enable_starfield == ref_p.enable_starfield
                && p.enable_motion_blur == ref_p.enable_motion_blur
                && p.enable_dynamic_cover_border == ref_p.enable_dynamic_cover_border
                && (p.panel_opacity - ref_p.panel_opacity).abs() < 0.03
                && (p.fluid_speed_max - ref_p.fluid_speed_max).abs() < 0.04
                && (p.diffuse_saturation - ref_p.diffuse_saturation).abs() < 0.04;
            if same {
                return Some(preset);
            }
        }
        None
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UiPreferences {
    // Track list columns & thumbnails (neutral/off on first launch!)
    pub show_list_covers: bool,
    pub show_track_numbers: bool,
    pub show_genre_column: bool,
    pub show_album_subtitle: bool,
    pub show_quality_column: bool,
    pub show_duration_column: bool,
    pub show_badges: bool,
    pub show_sort_bar: bool,
    pub row_scale: f32,
    pub deck_cover_size: f32,

    // Visual effects (ALL OFF / neutral on first launch until enabled by user!)
    pub dynamic_cover_theme: bool,
    pub diffuse_smear: f32,

    pub audio_reactive_bg: bool,
    pub audio_react_strength: f32,

    pub enable_bloom: bool,
    pub bloom_strength: f32,

    pub enable_starfield: bool,
    pub starfield_intensity: f32,

    pub enable_motion_blur: bool,
    pub motion_blur_amount: f32,

    pub enable_live_visualizer: bool,
    pub visualizer_style: VisualizerStyle,
    pub visualizer_height: f32,
    pub visualizer_sensitivity: f32,
    pub show_seek_dot: bool,
    pub show_sleep_timer_btn: bool,
    pub enable_dynamic_cover_border: bool,

    pub enable_custom_bg: bool,
    pub custom_background_path: Option<PathBuf>,
    pub custom_bg_dim: f32,

    pub auto_switch_to_lyrics: bool,
    pub lyrics_font_scale: f32,
    pub karaoke_show_extra_tools: bool,
    pub enable_spicy_lyrics: bool,
    #[serde(default)]
    pub lyrics_show_romanization: bool,
    #[serde(default)]
    pub lyrics_show_translation: bool,

    pub enable_ui_sounds: bool,
    pub mute_ui_sounds_during_playback: bool,
    pub ui_sound_volume: f32,

    pub show_signal_info: bool,
    pub panel_opacity: f32,

    // Diffuse configuration
    pub fluid_scale: f32,
    pub fluid_speed_min: f32,
    pub fluid_speed_max: f32,
    pub graphics_mode: DiffuseGraphicsMode,
    pub preserve_after_pause: bool,
    pub default_palette: DefaultFluidPalette,
    pub lock_default_palette: bool,
    pub performance_mode: bool,
    pub ultra_performance_mode: bool,
    pub adaptive_fps: bool,
    pub legibility_scrim: bool,
    pub legibility_strength: f32,
    #[serde(default = "default_one")]
    pub diffuse_brightness: f32,
    #[serde(default = "default_one")]
    pub diffuse_saturation: f32,
    #[serde(default = "default_one")]
    pub diffuse_warp: f32,
    #[serde(default = "default_diffuse_vignette")]
    pub diffuse_vignette: f32,
}

impl Default for UiPreferences {
    fn default() -> Self {
        // FIRST LAUNCH: flagship visuals enabled cleanly out of the box while keeping heavy extras optional.
        Self {
            show_list_covers: true,
            show_track_numbers: false,
            show_genre_column: false,
            show_album_subtitle: true,
            show_quality_column: false,
            show_duration_column: true,
            show_badges: false,
            show_sort_bar: true,
            row_scale: 1.0,
            deck_cover_size: 40.0,

            dynamic_cover_theme: true,
            diffuse_smear: 0.65,

            audio_reactive_bg: false,
            audio_react_strength: 0.70,

            enable_bloom: true,
            bloom_strength: 0.55,

            enable_starfield: false,
            starfield_intensity: 0.50,

            enable_motion_blur: false,
            motion_blur_amount: 0.55,

            enable_live_visualizer: false,
            visualizer_style: VisualizerStyle::SolidWave,
            visualizer_height: 0.70,
            visualizer_sensitivity: 1.0,
            show_seek_dot: true,
            show_sleep_timer_btn: false,
            enable_dynamic_cover_border: false,

            enable_custom_bg: false,
            custom_background_path: None,
            custom_bg_dim: 0.60,

            auto_switch_to_lyrics: false,
            lyrics_font_scale: 1.0,
            karaoke_show_extra_tools: false,
            enable_spicy_lyrics: true,
            lyrics_show_romanization: false,
            lyrics_show_translation: false,

            enable_ui_sounds: false,
            mute_ui_sounds_during_playback: true,
            ui_sound_volume: 0.55,

            show_signal_info: false,
            panel_opacity: 0.90,

            fluid_scale: 0.70,
            fluid_speed_min: 0.22,
            fluid_speed_max: 0.85,
            graphics_mode: DiffuseGraphicsMode::Blur,
            preserve_after_pause: false,
            default_palette: DefaultFluidPalette::ObsidianMist,
            lock_default_palette: false,
            performance_mode: false,
            ultra_performance_mode: false,
            adaptive_fps: true,
            legibility_scrim: false,
            legibility_strength: 0.70,
            diffuse_brightness: 1.0,
            diffuse_saturation: 1.0,
            diffuse_warp: 1.0,
            diffuse_vignette: 0.28,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavedStreamTrack {
    pub track: Track,
    #[serde(default)]
    pub cover_url: Option<String>,
}

/// Per-output-device EQ profile persisted by audio output device name.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DeviceEqProfile {
    pub preset_name: String,
    pub autoeq_id: Option<String>,
    pub gains: [f32; 10],
    pub enabled: bool,
}

impl Default for DeviceEqProfile {
    fn default() -> Self {
        Self {
            preset_name: "Flat".to_string(),
            autoeq_id: None,
            gains: [0.0; 10],
            enabled: false,
        }
    }
}

/// Scrobbling settings for Last.fm and ListenBrainz.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ScrobbleConfig {
    pub lastfm_enabled: bool,
    pub lastfm_api_key: String,
    pub lastfm_api_secret: String,
    pub lastfm_session_key: String,
    pub lastfm_username: String,
    pub listenbrainz_enabled: bool,
    pub listenbrainz_token: String,
}

impl ScrobbleConfig {
    pub fn lastfm_ready(&self) -> bool {
        self.lastfm_enabled
            && !self.lastfm_api_key.trim().is_empty()
            && !self.lastfm_api_secret.trim().is_empty()
            && !self.lastfm_session_key.trim().is_empty()
    }

    pub fn listenbrainz_ready(&self) -> bool {
        self.listenbrainz_enabled && !self.listenbrainz_token.trim().is_empty()
    }

    pub fn any_active(&self) -> bool {
        self.lastfm_ready() || self.listenbrainz_ready()
    }
}

/// OpenSubsonic / Navidrome / Jellyfin-Subsonic self-hosted server configuration.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SubsonicConfig {
    pub enabled: bool,
    pub server_url: String,
    pub username: String,
    pub password: String,
    pub server_name: String,
}

impl SubsonicConfig {
    pub fn is_configured(&self) -> bool {
        !self.server_url.trim().is_empty()
            && !self.username.trim().is_empty()
            && !self.password.is_empty()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub first_launch_completed: bool,
    pub language: Language,
    pub font_choice: FontChoice,
    pub ui_scale_enabled: bool,
    pub ui_scale: f32,
    pub view_mode: LibraryViewMode,
    pub layout: LayoutConfig,
    pub ui_prefs: UiPreferences,
    pub music_folders: Vec<PathBuf>,
    pub favorites: HashSet<PathBuf>,
    pub playlists: Vec<Playlist>,
    pub saved_stream_tracks: HashMap<PathBuf, SavedStreamTrack>,
    pub volume: f32,
    pub muted: bool,
    pub repeat_mode: RepeatMode,
    pub shuffle: bool,
    pub sort_field: SortField,
    pub sort_ascending: bool,
    pub custom_lrc_overrides: HashMap<PathBuf, PathBuf>,
    pub eq_enabled: bool,
    pub eq_preset: EqPreset,
    pub eq_preamp_db: f32,
    pub eq_bands_db: [f32; EQ_BANDS],
    #[serde(default = "default_true")]
    pub auto_preamp: bool,
    #[serde(default)]
    pub active_autoeq_id: Option<String>,
    #[serde(default)]
    pub device_eq_profiles: HashMap<String, DeviceEqProfile>,
    #[serde(default)]
    pub lyrics_offsets_ms: HashMap<String, i32>,
    #[serde(default)]
    pub scrobble: ScrobbleConfig,
    #[serde(default)]
    pub subsonic: SubsonicConfig,
    pub acoustic_mode: OutputAcousticMode,
    #[serde(default)]
    pub crossfade_secs: f32,
    #[serde(default)]
    pub normalize_loudness: bool,
    pub cover_dock_lifted: bool,
    pub always_on_top: bool,
    pub output_device_name: Option<String>,
    pub auto_check_updates: bool,
    pub skipped_update_tag: Option<String>,
    pub sidebar_tabs: Vec<SidebarTabEntry>,
    #[serde(default = "default_smart_playlists")]
    pub smart_playlists: Vec<SmartPlaylistEntry>,
    #[serde(default)]
    pub sidebar_library_collapsed: bool,
    #[serde(default)]
    pub sidebar_smart_collapsed: bool,
    #[serde(default)]
    pub sidebar_playlists_collapsed: bool,
    pub ytmusic_auth: YtMusicAuthMode,
    pub stream_view_mode: LibraryViewMode,
    pub stream_show_covers: bool,
    pub spotify: SpotifyConfig,
    pub yandex_music: YandexMusicConfig,
    pub tidal: TidalConfig,
    pub qobuz: QobuzConfig,
    pub enable_error_logging: bool,
    pub auto_send_error_reports: bool,
    pub error_report_webhook_url: String,
    #[serde(default = "default_true")]
    pub resume_last_session: bool,
    #[serde(default = "default_true")]
    pub minimize_to_tray: bool,
    #[serde(default = "default_true")]
    pub show_taskbar_widget: bool,
    #[serde(default)]
    pub taskbar_widget_x: Option<i32>,
    #[serde(default = "default_true")]
    pub global_hotkeys_enabled: bool,
    #[serde(default)]
    pub custom_visual_preset: Option<UiPreferences>,
    #[serde(default)]
    pub active_visual_preset_is_custom: bool,

    /// Kept separate on disk (`library_cache.json`) so `settings.json` saves instantaneously!
    #[serde(skip)]
    pub cached_tracks: Vec<Track>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            first_launch_completed: false,
            language: Language::En,
            font_choice: FontChoice::SoftSans,
            ui_scale_enabled: false,
            ui_scale: 1.0,
            view_mode: LibraryViewMode::List,
            layout: LayoutConfig::default(),
            ui_prefs: UiPreferences::default(),
            music_folders: Vec::new(),
            favorites: HashSet::new(),
            playlists: Vec::new(),
            saved_stream_tracks: HashMap::new(),
            volume: 0.75,
            muted: false,
            repeat_mode: RepeatMode::Off,
            shuffle: false,
            sort_field: SortField::Artist,
            sort_ascending: true,
            custom_lrc_overrides: HashMap::new(),
            eq_enabled: false,
            eq_preset: EqPreset::Flat,
            eq_preamp_db: 0.0,
            eq_bands_db: [0.0; EQ_BANDS],
            auto_preamp: true,
            active_autoeq_id: None,
            device_eq_profiles: HashMap::new(),
            lyrics_offsets_ms: HashMap::new(),
            scrobble: ScrobbleConfig::default(),
            subsonic: SubsonicConfig::default(),
            acoustic_mode: OutputAcousticMode::Direct,
            crossfade_secs: 0.0,
            normalize_loudness: false,
            cover_dock_lifted: false,
            always_on_top: false,
            output_device_name: None,
            auto_check_updates: true,
            skipped_update_tag: None,
            sidebar_tabs: SidebarTabId::ALL
                .iter()
                .map(|&id| SidebarTabEntry {
                    id,
                    visible: id.default_visible(),
                })
                .collect(),
            smart_playlists: default_smart_playlists(),
            sidebar_library_collapsed: false,
            sidebar_smart_collapsed: false,
            sidebar_playlists_collapsed: false,
            ytmusic_auth: YtMusicAuthMode::Guest,
            stream_view_mode: LibraryViewMode::List,
            stream_show_covers: true,
            spotify: SpotifyConfig::default(),
            yandex_music: YandexMusicConfig::default(),
            tidal: TidalConfig::default(),
            qobuz: QobuzConfig::default(),
            enable_error_logging: true,
            auto_send_error_reports: true,
            error_report_webhook_url: String::new(),
            resume_last_session: true,
            minimize_to_tray: true,
            show_taskbar_widget: true,
            taskbar_widget_x: None,
            global_hotkeys_enabled: true,
            custom_visual_preset: None,
            active_visual_preset_is_custom: false,
            cached_tracks: Vec::new(),
        }
    }
}

fn default_smart_playlists() -> Vec<SmartPlaylistEntry> {
    SmartPlaylistKind::ALL
        .iter()
        .map(|&kind| SmartPlaylistEntry {
            kind,
            visible: true,
        })
        .collect()
}

impl AppConfig {
    pub fn app_data_dir() -> PathBuf {
        #[cfg(test)]
        {
            let dir = std::env::temp_dir().join("void_hifi_unit_tests");
            let _ = fs::create_dir_all(&dir);
            return dir;
        }
        #[cfg(not(test))]
        {
            let base = dirs::config_dir()
                .or_else(dirs::data_local_dir)
                .unwrap_or_else(|| PathBuf::from("."));
            let dir = base.join("VoidHiFiPlayer");
            let _ = fs::create_dir_all(&dir);
            dir
        }
    }

    pub fn settings_path() -> PathBuf {
        Self::app_data_dir().join("settings_v2.json")
    }

    pub fn library_cache_path() -> PathBuf {
        Self::app_data_dir().join("library_cache_v2.json")
    }

    pub fn load() -> Self {
        let path = Self::settings_path();
        let bak_path = path.with_extension("json.bak");
        let mut cfg = if let Ok(bytes) = fs::read(&path) {
            match serde_json::from_slice::<Self>(&bytes) {
                Ok(parsed) => parsed,
                Err(err) => {
                    crate::error_log::record(
                        "config.load",
                        &format!("Failed to parse settings_v2.json: {err}"),
                    );
                    let corrupt_path = path.with_extension("json.corrupt.bak");
                    let _ = write_private_bytes(&corrupt_path, &bytes);
                    fs::read(&bak_path)
                        .ok()
                        .and_then(|b| serde_json::from_slice::<Self>(&b).ok())
                        .unwrap_or_default()
                }
            }
        } else {
            fs::read(&bak_path)
                .ok()
                .and_then(|b| serde_json::from_slice::<Self>(&b).ok())
                .unwrap_or_default()
        };

        cfg.ui_scale = cfg.ui_scale.clamp(0.75, 1.35);
        cfg.layout.sanitize();
        cfg.ui_prefs.panel_opacity = cfg.ui_prefs.panel_opacity.clamp(0.0, 1.0);
        cfg.ui_prefs.diffuse_brightness = cfg.ui_prefs.diffuse_brightness.clamp(0.35, 1.55);
        cfg.ui_prefs.diffuse_saturation = cfg.ui_prefs.diffuse_saturation.clamp(0.0, 1.75);
        cfg.ui_prefs.diffuse_warp = cfg.ui_prefs.diffuse_warp.clamp(0.25, 1.90);
        cfg.ui_prefs.diffuse_vignette = cfg.ui_prefs.diffuse_vignette.clamp(0.0, 0.85);
        cfg.ui_prefs.deck_cover_size = cfg.ui_prefs.deck_cover_size.clamp(28.0, 116.0);
        cfg.ui_prefs.visualizer_sensitivity = cfg.ui_prefs.visualizer_sensitivity.clamp(0.25, 2.80);
        cfg.eq_preamp_db = cfg.eq_preamp_db.clamp(-12.0, 6.0);
        for b in cfg.eq_bands_db.iter_mut() {
            *b = b.clamp(-12.0, 12.0);
        }
        for profile in cfg.device_eq_profiles.values_mut() {
            for g in profile.gains.iter_mut() {
                *g = g.clamp(-12.0, 12.0);
            }
        }
        sanitize_lyrics_offsets(&mut cfg.lyrics_offsets_ms);
        cfg.crossfade_secs = cfg.crossfade_secs.clamp(0.0, 10.0);

        if let Ok(cache_bytes) = fs::read(Self::library_cache_path()) {
            if let Ok(mut tracks) = serde_json::from_slice::<Vec<Track>>(&cache_bytes) {
                for t in tracks.iter_mut() {
                    t.normalize_artists();
                }
                cfg.cached_tracks = tracks;
            }
        }
        for entry in cfg.saved_stream_tracks.values_mut() {
            entry.track.normalize_artists();
        }

        cfg.sanitize_sidebar_tabs();
        cfg.sanitize_smart_playlists();
        cfg
    }

    pub fn sanitize_sidebar_tabs(&mut self) {
        let mut seen = HashSet::new();
        self.sidebar_tabs.retain(|e| seen.insert(e.id));
        for &id in &SidebarTabId::ALL {
            if !seen.contains(&id) {
                let entry = SidebarTabEntry {
                    id,
                    visible: id.default_visible(),
                };
                if id == SidebarTabId::Search {
                    let pos = self
                        .sidebar_tabs
                        .iter()
                        .position(|e| e.id == SidebarTabId::AllTracks)
                        .map(|i| i + 1)
                        .unwrap_or(0);
                    self.sidebar_tabs.insert(pos, entry);
                } else if id == SidebarTabId::Albums {
                    let pos = self
                        .sidebar_tabs
                        .iter()
                        .position(|e| e.id == SidebarTabId::Search)
                        .or_else(|| {
                            self.sidebar_tabs
                                .iter()
                                .position(|e| e.id == SidebarTabId::AllTracks)
                        })
                        .map(|i| i + 1)
                        .unwrap_or(0);
                    self.sidebar_tabs.insert(pos, entry);
                } else {
                    self.sidebar_tabs.push(entry);
                }
                seen.insert(id);
            }
        }
        if !self.sidebar_tabs.iter().any(|e| e.visible) {
            if let Some(first) = self.sidebar_tabs.first_mut() {
                first.visible = true;
            }
        }
    }

    pub fn is_sidebar_tab_visible(&self, id: SidebarTabId) -> bool {
        self.sidebar_tabs
            .iter()
            .find(|e| e.id == id)
            .map(|e| e.visible)
            .unwrap_or(false)
    }

    #[allow(dead_code)]
    pub fn move_sidebar_tab(&mut self, id: SidebarTabId, delta: isize) -> bool {
        let Some(idx) = self.sidebar_tabs.iter().position(|e| e.id == id) else {
            return false;
        };
        let target = idx as isize + delta;
        if target < 0 || (target as usize) >= self.sidebar_tabs.len() {
            return false;
        }
        self.sidebar_tabs.swap(idx, target as usize);
        self.save();
        true
    }

    pub fn reorder_sidebar_tab(&mut self, from_id: SidebarTabId, to_id: SidebarTabId) -> bool {
        if from_id == to_id {
            return false;
        }
        let Some(from_idx) = self.sidebar_tabs.iter().position(|e| e.id == from_id) else {
            return false;
        };
        let Some(to_idx) = self.sidebar_tabs.iter().position(|e| e.id == to_id) else {
            return false;
        };
        let item = self.sidebar_tabs.remove(from_idx);
        self.sidebar_tabs.insert(to_idx, item);
        self.save();
        true
    }

    pub fn reorder_playlist_track(
        &mut self,
        playlist_id: &str,
        from_path: &PathBuf,
        to_path: &PathBuf,
    ) -> bool {
        if from_path == to_path {
            return false;
        }
        let Some(pl) = self.playlists.iter_mut().find(|p| p.id == playlist_id) else {
            return false;
        };
        let Some(from_idx) = pl.tracks.iter().position(|p| p == from_path) else {
            return false;
        };
        let Some(to_idx) = pl.tracks.iter().position(|p| p == to_path) else {
            return false;
        };
        let item = pl.tracks.remove(from_idx);
        pl.tracks.insert(to_idx, item);
        self.save();
        true
    }

    pub fn set_sidebar_tab_visible(&mut self, id: SidebarTabId, visible: bool) -> bool {
        if !visible {
            let vis_count = self.sidebar_tabs.iter().filter(|e| e.visible).count();
            if vis_count <= 1 {
                return false;
            }
        }
        if let Some(entry) = self.sidebar_tabs.iter_mut().find(|e| e.id == id) {
            if entry.visible != visible {
                entry.visible = visible;
                self.save();
                return true;
            }
        }
        false
    }

    pub fn reset_sidebar_tabs(&mut self) {
        self.sidebar_tabs = SidebarTabId::ALL
            .iter()
            .map(|&id| SidebarTabEntry {
                id,
                visible: id.default_visible(),
            })
            .collect();
        self.save();
    }

    pub fn sanitize_smart_playlists(&mut self) {
        let mut seen = HashSet::new();
        self.smart_playlists.retain(|e| seen.insert(e.kind));
        for &kind in &SmartPlaylistKind::ALL {
            if !seen.contains(&kind) {
                self.smart_playlists.push(SmartPlaylistEntry {
                    kind,
                    visible: true,
                });
                seen.insert(kind);
            }
        }
    }

    pub fn set_smart_playlist_visible(&mut self, kind: SmartPlaylistKind, visible: bool) -> bool {
        if let Some(entry) = self.smart_playlists.iter_mut().find(|e| e.kind == kind) {
            if entry.visible != visible {
                entry.visible = visible;
                self.save();
                return true;
            }
        }
        false
    }

    pub fn reorder_smart_playlist(&mut self, from_kind: SmartPlaylistKind, to_kind: SmartPlaylistKind) -> bool {
        if from_kind == to_kind {
            return false;
        }
        let Some(from_idx) = self.smart_playlists.iter().position(|e| e.kind == from_kind) else {
            return false;
        };
        let Some(to_idx) = self.smart_playlists.iter().position(|e| e.kind == to_kind) else {
            return false;
        };
        let item = self.smart_playlists.remove(from_idx);
        self.smart_playlists.insert(to_idx, item);
        self.save();
        true
    }

    pub fn reset_smart_playlists(&mut self) {
        self.smart_playlists = default_smart_playlists();
        self.save();
    }

    /// Writes settings synchronously (blocking) to disk immediately.
    /// Used on clean exit so recent edits are always persisted before termination.
    pub fn save_sync(&self) {
        if disk_writes_disabled() {
            return;
        }
        Self::write_config_to_disk(self);
    }

    /// Schedules a debounced asynchronous settings write (~450ms coalesce) on a background thread
    /// so UI sliders, dragging, and favorites toggles never stall the main render thread.
    pub fn save(&self) {
        if disk_writes_disabled() {
            return;
        }
        struct PendingConfigSave {
            latest: Mutex<Option<AppConfig>>,
            cv: Condvar,
        }
        static SAVER: OnceLock<std::sync::Arc<PendingConfigSave>> = OnceLock::new();
        let shared = SAVER.get_or_init(|| {
            let state = std::sync::Arc::new(PendingConfigSave {
                latest: Mutex::new(None),
                cv: Condvar::new(),
            });
            let worker_state = std::sync::Arc::clone(&state);
            let _ = std::thread::Builder::new()
                .name("void-config-saver".to_string())
                .spawn(move || {
                    loop {
                        let mut guard = match worker_state.latest.lock() {
                            Ok(g) => g,
                            Err(poisoned) => poisoned.into_inner(),
                        };
                        while guard.is_none() {
                            guard = match worker_state.cv.wait(guard) {
                                Ok(g) => g,
                                Err(poisoned) => poisoned.into_inner(),
                            };
                        }
                        // Coalesce rapid updates (e.g. live slider drags) for 450ms
                        loop {
                            let (next_guard, res) = match worker_state
                                .cv
                                .wait_timeout(guard, Duration::from_millis(450))
                            {
                                Ok(pair) => pair,
                                Err(poisoned) => poisoned.into_inner(),
                            };
                            guard = next_guard;
                            if res.timed_out() {
                                break;
                            }
                        }
                        let snap = guard.take();
                        drop(guard);
                        if let Some(cfg) = snap {
                            AppConfig::write_config_to_disk(&cfg);
                        }
                    }
                });
            state
        });

        let mut guard = match shared.latest.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        *guard = Some(self.clone());
        shared.cv.notify_one();
    }

    pub fn lyrics_offset_ms(&self, track_key: &str) -> i32 {
        self.lyrics_offsets_ms.get(track_key).copied().unwrap_or(0)
    }

    #[allow(dead_code)]
    pub fn set_lyrics_offset_ms(&mut self, track_key: &str, offset_ms: i32) {
        let clamped = offset_ms.clamp(LYRICS_OFFSET_MIN_MS, LYRICS_OFFSET_MAX_MS);
        if clamped == 0 {
            self.lyrics_offsets_ms.remove(track_key);
        } else {
            self.lyrics_offsets_ms.insert(track_key.to_string(), clamped);
            if self.lyrics_offsets_ms.len() > MAX_LYRICS_OFFSETS_STORED {
                sanitize_lyrics_offsets(&mut self.lyrics_offsets_ms);
            }
        }
        self.save();
    }

    fn write_config_to_disk(cfg: &AppConfig) {
        if disk_writes_disabled() {
            return;
        }
        let path = Self::settings_path();
        let needs_offset_sanitize = cfg.lyrics_offsets_ms.len() > MAX_LYRICS_OFFSETS_STORED
            || cfg.lyrics_offsets_ms.values().any(|&v| {
                v == 0 || !(LYRICS_OFFSET_MIN_MS..=LYRICS_OFFSET_MAX_MS).contains(&v)
            });
        let json_res = if needs_offset_sanitize {
            let mut sanitized = cfg.clone();
            sanitize_lyrics_offsets(&mut sanitized.lyrics_offsets_ms);
            serde_json::to_vec_pretty(&sanitized)
        } else {
            serde_json::to_vec_pretty(cfg)
        };
        if let Ok(json) = json_res {
            if path.exists() {
                let bak_path = path.with_extension("json.bak");
                if fs::copy(&path, &bak_path).is_ok() {
                    enforce_owner_only_permissions(&bak_path);
                }
            }
            let tmp = path.with_extension("json.tmp");
            if write_private_bytes(&tmp, &json).is_ok() {
                if fs::rename(&tmp, &path).is_err() {
                    let _ = write_private_bytes(&path, &json);
                    let _ = fs::remove_file(&tmp);
                } else {
                    enforce_owner_only_permissions(&path);
                }
            } else {
                let _ = write_private_bytes(&path, &json);
            }
        }
    }

    /// Saves large track metadata cache asynchronously in the background when library changes.
    pub fn save_library_cache_tracks(tracks: &[Track]) {
        if disk_writes_disabled() {
            return;
        }
        let tracks_snap = tracks.to_vec();
        std::thread::spawn(move || {
            let path = Self::library_cache_path();
            if let Ok(json) = serde_json::to_vec(&tracks_snap) {
                let tmp = path.with_extension("json.tmp");
                if fs::write(&tmp, &json).is_ok() {
                    let _ = fs::rename(&tmp, &path).or_else(|_| fs::write(&path, &json));
                } else {
                    let _ = fs::write(&path, &json);
                }
            }
        });
    }

    pub fn is_favorite(&self, path: &PathBuf) -> bool {
        self.favorites.contains(path)
    }

    pub fn toggle_favorite(&mut self, path: &PathBuf) -> bool {
        let added = if self.favorites.contains(path) {
            self.favorites.remove(path);
            false
        } else {
            self.favorites.insert(path.clone());
            true
        };
        self.save();
        added
    }

    pub fn create_playlist(&mut self, name: String) -> String {
        let trimmed = name.trim();
        let final_name = if trimmed.is_empty() {
            match self.language {
                Language::Ru => format!("Плейлист {}", self.playlists.len() + 1),
                Language::En => format!("Playlist {}", self.playlists.len() + 1),
            }
        } else {
            trimmed.to_string()
        };
        let id = format!(
            "pl_{}_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis())
                .unwrap_or(0),
            self.playlists.len()
        );
        self.playlists.push(Playlist {
            id: id.clone(),
            name: final_name,
            tracks: Vec::new(),
            custom_cover: None,
            description: String::new(),
        });
        self.save();
        id
    }

    pub fn update_playlist_details(
        &mut self,
        playlist_id: &str,
        new_name: String,
        new_description: String,
    ) {
        if let Some(pl) = self.playlists.iter_mut().find(|p| p.id == playlist_id) {
            let trimmed = new_name.trim();
            if !trimmed.is_empty() {
                pl.name = trimmed.to_string();
            }
            pl.description = new_description.trim().to_string();
            self.save();
        }
    }

    pub fn set_playlist_cover(&mut self, playlist_id: &str, cover_path: Option<PathBuf>) {
        if let Some(pl) = self.playlists.iter_mut().find(|p| p.id == playlist_id) {
            pl.custom_cover = cover_path;
            self.save();
        }
    }

    pub fn remember_stream_track(&mut self, mut track: Track, cover_url: Option<String>) {
        track.normalize_artists();
        let path = track.path.clone();
        let prev_cover = self
            .saved_stream_tracks
            .get(&path)
            .and_then(|e| e.cover_url.clone());
        self.saved_stream_tracks.insert(
            path,
            SavedStreamTrack {
                track,
                cover_url: cover_url.or(prev_cover),
            },
        );
        self.save();
    }

    pub fn remember_stream_tracks_batch(&mut self, items: Vec<(Track, Option<String>)>) {
        for (mut track, cover_url) in items {
            track.normalize_artists();
            let path = track.path.clone();
            let prev_cover = self
                .saved_stream_tracks
                .get(&path)
                .and_then(|e| e.cover_url.clone());
            self.saved_stream_tracks.insert(
                path,
                SavedStreamTrack {
                    track,
                    cover_url: cover_url.or(prev_cover),
                },
            );
        }
    }

    pub fn add_track_to_playlist(&mut self, playlist_id: &str, track_path: PathBuf) {
        if let Some(pl) = self.playlists.iter_mut().find(|p| p.id == playlist_id) {
            if !pl.tracks.contains(&track_path) {
                pl.tracks.push(track_path);
                self.save();
            }
        }
    }

    pub fn add_tracks_to_playlist(&mut self, playlist_id: &str, track_paths: Vec<PathBuf>) -> usize {
        let mut added = 0usize;
        if let Some(pl) = self.playlists.iter_mut().find(|p| p.id == playlist_id) {
            for p in track_paths {
                if !pl.tracks.contains(&p) {
                    pl.tracks.push(p);
                    added += 1;
                }
            }
            if added > 0 {
                self.save();
            }
        }
        added
    }

    pub fn remove_track_from_playlist(&mut self, playlist_id: &str, track_path: &PathBuf) {
        if let Some(pl) = self.playlists.iter_mut().find(|p| p.id == playlist_id) {
            pl.tracks.retain(|p| p != track_path);
            self.save();
        }
    }

    pub fn delete_playlist(&mut self, playlist_id: &str) {
        self.playlists.retain(|p| p.id != playlist_id);
        self.save();
    }
}

fn default_true() -> bool {
    true
}

fn default_one() -> f32 {
    1.0
}

fn default_diffuse_vignette() -> f32 {
    0.28
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct SessionState {
    pub last_track_path: Option<PathBuf>,
    pub last_position_secs: f64,
    pub queue_paths: Vec<PathBuf>,
    pub current_queue_idx: Option<usize>,
}

impl SessionState {
    pub fn session_path() -> PathBuf {
        AppConfig::app_data_dir().join("session_state.json")
    }

    pub fn load() -> Self {
        let path = Self::session_path();
        if let Ok(bytes) = fs::read(&path) {
            if let Ok(st) = serde_json::from_slice::<Self>(&bytes) {
                return st;
            }
        }
        Self::default()
    }

    pub fn save_sync(&self) {
        if disk_writes_disabled() {
            return;
        }
        Self::write_session_to_disk(self);
    }

    pub fn save(&self) {
        if disk_writes_disabled() {
            return;
        }
        let snap = self.clone();
        let _ = std::thread::Builder::new()
            .name("void-session-saver".to_string())
            .spawn(move || Self::write_session_to_disk(&snap));
    }

    fn write_session_to_disk(st: &SessionState) {
        if disk_writes_disabled() {
            return;
        }
        let path = Self::session_path();
        if let Ok(json) = serde_json::to_vec_pretty(st) {
            let tmp = path.with_extension("json.tmp");
            if write_private_bytes(&tmp, &json).is_ok() {
                if fs::rename(&tmp, &path).is_err() {
                    let _ = write_private_bytes(&path, &json);
                    let _ = fs::remove_file(&tmp);
                } else {
                    enforce_owner_only_permissions(&path);
                }
            } else {
                let _ = write_private_bytes(&path, &json);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_stream_track(path: &str, title: &str, artist: &str) -> Track {
        Track {
            path: PathBuf::from(path),
            title: title.to_string(),
            artist: artist.to_string(),
            artists: Vec::new(),
            album: "Test Album".to_string(),
            genre: "Streaming".to_string(),
            duration_secs: 180.0,
            sample_rate: Some(44_100),
            bit_depth: None,
            channels: Some(2),
            bitrate_kbps: Some(256),
            codec: "Stream".to_string(),
            is_lossless: false,
            has_lrc: false,
            file_size: 0,
            file_mtime_secs: 0,
            search_blob: String::new(),
        }
    }

    #[test]
    fn saved_stream_tracks_roundtrip_and_batch_playlist_deduplicate() {
        let mut cfg = AppConfig::default();
        let pl_id = "pl_test".to_string();
        cfg.playlists.push(Playlist {
            id: pl_id.clone(),
            name: "Mix".to_string(),
            tracks: vec![PathBuf::from("C:/Music/local.flac")],
            custom_cover: None,
            description: String::new(),
        });

        let st1 = sample_stream_track("ytm://abc123", "Track One", "Artist A; Artist B");
        let st2 = sample_stream_track("spotify://xyz789", "Track Two", "Artist C");
        cfg.remember_stream_tracks_batch(vec![
            (st1.clone(), Some("https://img.example/1.jpg".to_string())),
            (st2.clone(), None),
        ]);

        let added = cfg.add_tracks_to_playlist(
            &pl_id,
            vec![
                PathBuf::from("C:/Music/local.flac"),
                st1.path.clone(),
                st1.path.clone(),
                st2.path.clone(),
            ],
        );
        assert_eq!(added, 2);
        assert_eq!(cfg.playlists[0].tracks.len(), 3);

        let json = serde_json::to_string(&cfg).expect("serialize");
        let decoded: AppConfig = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(decoded.saved_stream_tracks.len(), 2);
        assert_eq!(
            decoded
                .saved_stream_tracks
                .get(&st1.path)
                .and_then(|s| s.cover_url.as_deref()),
            Some("https://img.example/1.jpg")
        );
    }

    #[test]
    fn session_state_roundtrip_and_tab_reorder() {
        let mut cfg = AppConfig::default();
        let first = cfg.sidebar_tabs[0].id;
        let second = cfg.sidebar_tabs[1].id;
        assert!(cfg.reorder_sidebar_tab(first, second));
        assert_eq!(cfg.sidebar_tabs[1].id, first);

        let st = SessionState {
            last_track_path: Some(PathBuf::from("C:/Music/test.flac")),
            last_position_secs: 42.5,
            queue_paths: vec![PathBuf::from("C:/Music/test.flac")],
            current_queue_idx: Some(0),
        };
        let json = serde_json::to_string(&st).expect("serialize session");
        let parsed: SessionState = serde_json::from_str(&json).expect("deserialize session");
        assert_eq!(parsed.last_position_secs, 42.5);
        assert_eq!(parsed.current_queue_idx, Some(0));
    }

    #[test]
    fn test_app_data_dir_is_isolated_from_real_appdata() {
        let dir = AppConfig::app_data_dir();
        assert!(dir.starts_with(std::env::temp_dir()));
        assert_ne!(
            dir.file_name().and_then(|n| n.to_str()),
            Some("VoidHiFiPlayer")
        );
    }

    #[test]
    fn visual_presets_apply_and_detect_roundtrip() {
        for preset in VisualPreset::ALL {
            if preset == VisualPreset::Custom {
                continue;
            }
            let mut prefs = UiPreferences::default();
            preset.apply(&mut prefs);
            assert_eq!(VisualPreset::detect(&prefs), Some(preset));
        }
    }

    #[test]
    fn custom_visual_preset_autosave_and_restore_roundtrip() {
        let mut cfg = AppConfig::default();
        let mut custom = UiPreferences::default();
        custom.diffuse_saturation = 1.42;
        custom.panel_opacity = 0.35;
        custom.enable_starfield = true;
        cfg.custom_visual_preset = Some(custom.clone());
        cfg.ui_prefs = custom.clone();
        cfg.active_visual_preset_is_custom = true;

        let json = serde_json::to_string(&cfg).expect("serialize custom preset");
        let decoded: AppConfig = serde_json::from_str(&json).expect("deserialize custom preset");
        assert!(decoded.active_visual_preset_is_custom);
        assert_eq!(decoded.custom_visual_preset.as_ref(), Some(&custom));
        assert_eq!(decoded.ui_prefs, custom);
    }

    #[test]
    fn smart_playlists_and_sidebar_collapse_roundtrip() {
        let mut cfg = AppConfig::default();
        assert_eq!(cfg.smart_playlists.len(), SmartPlaylistKind::ALL.len());
        let first = cfg.smart_playlists[0].kind;
        let last = cfg.smart_playlists[2].kind;
        assert!(cfg.reorder_smart_playlist(first, last));
        assert_eq!(cfg.smart_playlists[2].kind, first);
        assert!(cfg.set_smart_playlist_visible(last, false));
        cfg.sidebar_library_collapsed = true;
        cfg.sidebar_smart_collapsed = true;

        let json = serde_json::to_string(&cfg).expect("serialize smart cfg");
        let mut decoded: AppConfig = serde_json::from_str(&json).expect("deserialize smart cfg");
        decoded.sanitize_smart_playlists();
        assert!(decoded.sidebar_library_collapsed);
        assert!(decoded.sidebar_smart_collapsed);
        assert!(!decoded
            .smart_playlists
            .iter()
            .find(|e| e.kind == last)
            .expect("entry")
            .visible);
    }

    #[test]
    fn diffuse_karaoke_cover_mode_roundtrip_and_legacy_default() {
        let mut cfg = AppConfig::default();
        cfg.ui_prefs.graphics_mode = DiffuseGraphicsMode::KaraokeCover;
        let json = serde_json::to_string(&cfg).expect("serialize config with KaraokeCover");
        let decoded: AppConfig =
            serde_json::from_str(&json).expect("deserialize config with KaraokeCover");
        assert_eq!(
            decoded.ui_prefs.graphics_mode,
            DiffuseGraphicsMode::KaraokeCover
        );

        let legacy: AppConfig = serde_json::from_str("{}").expect("deserialize empty legacy json");
        assert_eq!(legacy.ui_prefs.graphics_mode, DiffuseGraphicsMode::Blur);
    }

    #[test]
    fn flagship_ui_defaults_and_new_feature_configs_roundtrip() {
        let prefs = UiPreferences::default();
        assert!(prefs.show_list_covers);
        assert!(prefs.dynamic_cover_theme);
        assert!(prefs.enable_bloom);
        assert!(prefs.show_album_subtitle);

        let legacy: AppConfig = serde_json::from_str("{}").expect("legacy empty config");
        assert!(legacy.auto_preamp);
        assert!(legacy.active_autoeq_id.is_none());
        assert!(legacy.device_eq_profiles.is_empty());
        assert!(legacy.lyrics_offsets_ms.is_empty());
        assert!(!legacy.scrobble.any_active());
        assert!(!legacy.subsonic.is_configured());

        let mut cfg = AppConfig::default();
        cfg.auto_preamp = false;
        cfg.active_autoeq_id = Some("sennheiser-hd650".to_string());
        cfg.device_eq_profiles.insert(
            "USB DAC".to_string(),
            DeviceEqProfile {
                preset_name: "AutoEQ".to_string(),
                autoeq_id: Some("sennheiser-hd650".to_string()),
                gains: [1.5, 0.5, 0.0, -0.5, 0.0, 1.0, 2.0, 1.5, 0.5, -1.0],
                enabled: true,
            },
        );
        cfg.lyrics_offsets_ms
            .insert("track://demo".to_string(), -450);
        cfg.scrobble = ScrobbleConfig {
            lastfm_enabled: true,
            lastfm_api_key: "key".to_string(),
            lastfm_api_secret: "secret".to_string(),
            lastfm_session_key: "sk".to_string(),
            lastfm_username: "audiophile".to_string(),
            listenbrainz_enabled: true,
            listenbrainz_token: "lb-tok".to_string(),
        };
        cfg.subsonic = SubsonicConfig {
            enabled: true,
            server_url: "https://navidrome.local".to_string(),
            username: "void".to_string(),
            password: "pw".to_string(),
            server_name: "Home Navidrome".to_string(),
        };

        let json = serde_json::to_string(&cfg).expect("serialize");
        let decoded: AppConfig = serde_json::from_str(&json).expect("deserialize");
        assert!(!decoded.auto_preamp);
        assert_eq!(decoded.active_autoeq_id.as_deref(), Some("sennheiser-hd650"));
        assert_eq!(decoded.device_eq_profiles["USB DAC"].preset_name, "AutoEQ");
        assert_eq!(decoded.lyrics_offset_ms("track://demo"), -450);
        assert!(decoded.scrobble.lastfm_ready());
        assert!(decoded.scrobble.listenbrainz_ready());
        assert!(decoded.subsonic.is_configured());
    }

    #[test]
    fn sanitize_lyrics_offsets_clamps_and_caps_entries() {
        let mut map = HashMap::new();
        map.insert("zero".to_string(), 0);
        map.insert("z_too_high".to_string(), 999_999);
        map.insert("z_too_low".to_string(), -999_999);
        for i in 0..(MAX_LYRICS_OFFSETS_STORED + 50) {
            map.insert(format!("track_{i:05}"), 150);
        }
        sanitize_lyrics_offsets(&mut map);
        assert!(!map.contains_key("zero"));
        assert_eq!(map.get("z_too_high"), Some(&LYRICS_OFFSET_MAX_MS));
        assert_eq!(map.get("z_too_low"), Some(&LYRICS_OFFSET_MIN_MS));
        assert_eq!(map.len(), MAX_LYRICS_OFFSETS_STORED);
    }

    #[test]
    fn sanitize_sidebar_tabs_inserts_search_after_all_tracks() {
        let mut cfg = AppConfig::default();
        cfg.sidebar_tabs.retain(|e| e.id != SidebarTabId::Search);
        assert!(!cfg.sidebar_tabs.iter().any(|e| e.id == SidebarTabId::Search));

        cfg.sanitize_sidebar_tabs();
        let all_pos = cfg
            .sidebar_tabs
            .iter()
            .position(|e| e.id == SidebarTabId::AllTracks)
            .expect("AllTracks present");
        let search_pos = cfg
            .sidebar_tabs
            .iter()
            .position(|e| e.id == SidebarTabId::Search)
            .expect("Search inserted");
        assert_eq!(search_pos, all_pos + 1);
        assert!(cfg.sidebar_tabs[search_pos].visible);
        assert_eq!(cfg.sidebar_tabs.len(), SidebarTabId::ALL.len());
    }
}
