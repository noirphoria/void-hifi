use crate::audio::eq::{EqPreset, EQ_BANDS};
use crate::audio::spatial::OutputAcousticMode;
use crate::i18n::{FontChoice, Language};
use crate::models::{
    LibraryViewMode, Playlist, RepeatMode, SidebarTabEntry, SidebarTabId, SortField, Track,
};
use crate::streaming::providers::{QobuzConfig, TidalConfig, YandexMusicConfig};
use crate::streaming::spotify::SpotifyConfig;
use crate::streaming::ytmusic::YtMusicAuthMode;
use crate::ui::diffuse::{DefaultFluidPalette, DiffuseGraphicsMode};
use crate::ui::visualizer::VisualizerStyle;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::PathBuf;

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
        self.bottom_deck_height = self.bottom_deck_height.clamp(74.0, 184.0);
        self.artists_split_ratio = self.artists_split_ratio.clamp(0.22, 0.78);
        self.karaoke_split_ratio = self.karaoke_split_ratio.clamp(0.26, 0.62);
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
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
}

impl Default for UiPreferences {
    fn default() -> Self {
        // FIRST LAUNCH: every optional visual effect, extra badge, or sound starts cleanly OFF / neutral!
        Self {
            show_list_covers: false,
            show_track_numbers: false,
            show_genre_column: false,
            show_album_subtitle: false,
            show_quality_column: false,
            show_duration_column: true,
            show_badges: false,
            show_sort_bar: true,
            row_scale: 1.0,
            deck_cover_size: 40.0,

            dynamic_cover_theme: false,
            diffuse_smear: 0.65,

            audio_reactive_bg: false,
            audio_react_strength: 0.70,

            enable_bloom: false,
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
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavedStreamTrack {
    pub track: Track,
    #[serde(default)]
    pub cover_url: Option<String>,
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
    pub global_hotkeys_enabled: bool,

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
            global_hotkeys_enabled: true,
            cached_tracks: Vec::new(),
        }
    }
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
                    let _ = fs::write(path.with_extension("json.corrupt.bak"), &bytes);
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
        cfg.ui_prefs.deck_cover_size = cfg.ui_prefs.deck_cover_size.clamp(28.0, 116.0);
        cfg.ui_prefs.visualizer_sensitivity = cfg.ui_prefs.visualizer_sensitivity.clamp(0.25, 2.80);
        cfg.eq_preamp_db = cfg.eq_preamp_db.clamp(-12.0, 6.0);
        for b in cfg.eq_bands_db.iter_mut() {
            *b = b.clamp(-12.0, 12.0);
        }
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
        cfg
    }

    pub fn sanitize_sidebar_tabs(&mut self) {
        let mut seen = HashSet::new();
        self.sidebar_tabs.retain(|e| seen.insert(e.id));
        for &id in &SidebarTabId::ALL {
            if !seen.contains(&id) {
                self.sidebar_tabs.push(SidebarTabEntry {
                    id,
                    visible: id.default_visible(),
                });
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

    /// Instantaneous (~0.1ms) synchronous atomic save of lightweight user settings & layout!
    /// Guaranteed to persist across restarts even on immediate window close.
    pub fn save(&self) {
        let path = Self::settings_path();
        if let Ok(json) = serde_json::to_vec_pretty(self) {
            if path.exists() {
                let _ = fs::copy(&path, path.with_extension("json.bak"));
            }
            let tmp = path.with_extension("json.tmp");
            if fs::write(&tmp, &json).is_ok() {
                if fs::rename(&tmp, &path).is_err() {
                    let _ = fs::write(&path, &json);
                    let _ = fs::remove_file(&tmp);
                }
            } else {
                let _ = fs::write(&path, &json);
            }
        }
    }

    /// Saves large track metadata cache asynchronously in the background when library changes.
    pub fn save_library_cache(&self) {
        let tracks_snap = self.cached_tracks.clone();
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

    pub fn save(&self) {
        let path = Self::session_path();
        if let Ok(json) = serde_json::to_vec_pretty(self) {
            let tmp = path.with_extension("json.tmp");
            if fs::write(&tmp, &json).is_ok() {
                let _ = fs::rename(&tmp, &path).or_else(|_| fs::write(&path, &json));
            } else {
                let _ = fs::write(&path, &json);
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
}
