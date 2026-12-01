use crate::audio::engine::{list_output_devices, AudioEngine, UiSoundKind};
use crate::audio::eq::{EqPreset, EQ_BANDS, EQ_FREQS_HZ, EQ_LABELS};
use crate::audio::spatial::OutputAcousticMode;
use crate::audio::spectrum::SpectrumAnalyzer;
use crate::config::{AppConfig, LayoutConfig};
use crate::discord_rpc::{DiscordRpcClient, DiscordTrackPresence, VOID_DISCORD_APP_ID};
use crate::error_log;
use crate::i18n::{FontChoice, Language};
use crate::lyrics::{
    has_cached_spicy_miss, lookup_spicy_lyrics_for_track, resolve_track_lyrics_pipeline,
    LyricsDocument, ResolvedLyricsResult, SpicyLookupOutcome,
};
use crate::models::{
    format_time, CenterMode, LibraryViewMode, NavTab, RepeatMode, SidebarTabId, SortField, Track,
};
use crate::scanner::{
    inspect_single_file, load_track_artwork_rgba, load_track_artwork_rgba_sized,
    spawn_library_scan, ScanEvent,
};
use crate::stats::{format_listen_duration, ListeningStats};
use crate::streaming::providers::{self, ProviderTrack, StreamProvider};
use crate::streaming::spotify::{self, SpotifyAuthTokens, SpotifyTrack};
use crate::streaming::ytmusic::{
    self, fetch_remote_cover_rgba, is_ytm_virtual_path, YtMusicAuthMode, YtMusicTrack,
};
use crate::taskbar::{take_taskbar_action, TaskbarAction, TaskbarThumbToolbar};
use crate::ui::diffuse::{
    paint_gaussian_bloom, paint_rounded_uv_image, CoverPalette, DefaultFluidPalette,
    DiffuseEngine, DiffuseGraphicsMode, DiffuseUpdateParams,
};
use crate::ui::icons::{paint_icon, Icon};
use crate::ui::visualizer::{draw_live_frequency_seek_bar, VisualizerStyle};
use crate::ui::{
    apply_font_choice, configure_soft_monochrome_theme, contrast_fg, draw_motion_blurred_rect,
    draw_motion_blurred_text, emit_scroll_tick, emit_slider_tick, emit_ui_sfx,
    handle_frameless_window_resize, negative_ink, rel_luminance, soft_dual_range_row,
    soft_icon_button_accent, soft_param_row, soft_param_row_deferred, soft_pill_button_accent,
    take_pending_ui_sfx, BloomCtx, Spring1D, Starfield3D, BG_SHELL, BORDER_SOFT, BORDER_SUBTLE,
    PEARL_WHITE, PURE_WHITE, TEXT_DIM, TEXT_PRIMARY, TEXT_SECONDARY,
};
use crate::updater::{self, ReleaseUpdateInfo, UpdateCheckOutcome, CURRENT_VERSION};
use egui::{
    Align, Align2, Color32, ColorImage, Context, CornerRadius, CursorIcon, FontId, Key, Layout,
    Margin, PointerButton, Pos2, Rect, RichText, ScrollArea, Sense, Stroke, TextureHandle,
    TextureOptions, Ui, Vec2, ViewportCommand,
};
use rand::seq::SliceRandom;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::process::Command;
use std::sync::mpsc;
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum ArtistAlbumView {
    AllTracks,
    Album(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct NavSnapshot {
    center_mode: CenterMode,
    nav_tab: NavTab,
    selected_artist_filter: Option<String>,
    selected_artist_album: Option<ArtistAlbumView>,
    selected_genre_filter: Option<String>,
}

#[derive(Debug, Clone)]
enum PendingConfirmAction {
    ResetStats,
    DeletePlaylist { id: String, name: String },
    ResetEqualizer,
    ResetLayout,
    ClearErrorLogs,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LyricsLoadState {
    Idle,
    ScanningSpicy,
    Ready,
    MissingError { spicy_network_err: bool },
}

enum TrackAsyncEvent {
    CoverAndPalette {
        ticket: u64,
        cover_rgba: Option<(usize, usize, Vec<u8>)>,
        palette: CoverPalette,
    },
    LyricsResolved {
        ticket: u64,
        track_path: PathBuf,
        result: ResolvedLyricsResult,
    },
    AutoScanSpicyHit {
        track_path: PathBuf,
    },
    UpdateChecked {
        manual: bool,
        outcome: UpdateCheckOutcome,
    },
    StreamSearchDone {
        ticket: u64,
        append: bool,
        requested_count: usize,
        next_continuation: Option<String>,
        continuation_driven: bool,
        result: Result<Vec<YtMusicTrack>, String>,
    },
    StreamUrlResolved {
        ticket: u64,
        result: Result<String, String>,
    },
    YtmAutoDetectDone {
        result: Result<String, String>,
    },
    StreamToolsChecked {
        has_ytdlp: bool,
        has_ffmpeg: bool,
    },
    SpotifySearchDone {
        ticket: u64,
        append: bool,
        requested_count: usize,
        has_more: bool,
        refreshed_tokens: Option<SpotifyAuthTokens>,
        result: Result<Vec<SpotifyTrack>, String>,
    },
    SpotifyOAuthDone {
        result: Result<SpotifyAuthTokens, String>,
    },
    ProviderSearchDone {
        provider: StreamProvider,
        ticket: u64,
        append: bool,
        requested_count: usize,
        has_more: bool,
        result: Result<Vec<ProviderTrack>, String>,
    },
    ProviderAuthDone {
        provider: StreamProvider,
        result: Result<ProviderAuthOutcome, String>,
    },
    ErrorReportSent {
        result: Result<(), String>,
    },
    StreamAlbumSaved {
        playlist_id: String,
        album_name: String,
        result: Result<Vec<(Track, Option<String>)>, String>,
    },
}

#[derive(Debug, Clone)]
enum ProviderAuthOutcome {
    Yandex {
        uid: u64,
        display_name: String,
    },
    Tidal {
        access_token: String,
        refresh_token: Option<String>,
        user_id: u64,
        country_code: String,
        display_name: String,
    },
    Qobuz {
        user_auth_token: String,
        display_name: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ProviderFeedSource {
    None,
    LikedSongs,
    Search(String),
}

struct ProviderUiState {
    tracks: Vec<ProviderTrack>,
    search_query: String,
    loading: bool,
    loading_more: bool,
    has_more: bool,
    resolving_stream: bool,
    status: Option<(String, bool)>,
    feed_source: ProviderFeedSource,
    feed_ticket: u64,
    next_offset: usize,
    auth_drawer_open: bool,
    auth_busy: bool,
    auth_feedback: Option<(String, bool)>,
}

impl Default for ProviderUiState {
    fn default() -> Self {
        Self {
            tracks: Vec::new(),
            search_query: String::new(),
            loading: false,
            loading_more: false,
            has_more: false,
            resolving_stream: false,
            status: None,
            feed_source: ProviderFeedSource::None,
            feed_ticket: 0,
            next_offset: 0,
            auth_drawer_open: false,
            auth_busy: false,
            auth_feedback: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum YtmFeedSource {
    None,
    LikedMusic,
    Search(String),
    PlaylistUrl(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum SpotifyFeedSource {
    None,
    LikedSongs,
    Search(String),
    EntityUrl(String, String),
}

struct DecodedThumb {
    path: PathBuf,
    rgba: Option<(usize, usize, Vec<u8>)>,
}

struct OutgoingTrackGhost {
    title: String,
    direction: f32,
}

pub struct VoidHiFiApp {
    config: AppConfig,
    tracks: Vec<Track>,
    audio: AudioEngine,
    spectrum: SpectrumAnalyzer,
    starfield: Starfield3D,
    diffuse: DiffuseEngine,
    native_ppp: Option<f32>,

    // Square Pocket Mini MP3 Player Mode
    mini_player_mode: bool,
    mini_show_lyrics: bool,
    saved_window_size: Vec2,

    // Navigation & Filtering
    nav_tab: NavTab,
    center_mode: CenterMode,
    selected_artist_filter: Option<String>,
    selected_artist_album: Option<ArtistAlbumView>,
    selected_genre_filter: Option<String>,
    search_query: String,
    search_expanded: bool,
    focus_search_next_frame: bool,
    new_playlist_name: String,
    creating_playlist: bool,

    // Smooth Physics Animations
    sidebar_open: bool,
    sidebar_spring: Spring1D,
    top_pill_spring: Spring1D,
    sidebar_pill_spring: Spring1D,
    sort_pill_x_spring: Spring1D,
    sort_pill_w_spring: Spring1D,
    sort_pill_primed: bool,
    view_mode_pill_spring: Spring1D,
    skip_spring: Spring1D,
    view_slide_spring: Spring1D,
    outgoing_ghost: Option<OutgoingTrackGhost>,
    last_frame_time: f64,

    // Playback Queue & State
    playback_queue: Vec<PathBuf>,
    shuffled_order: Vec<usize>,
    current_queue_idx: Option<usize>,
    manual_queue_len: usize,
    current_track: Option<Track>,

    // Centered Synced Lyrics State
    active_lyrics: LyricsDocument,
    lyrics_scroll_y: f32,
    lyrics_scroll_vel: f32,
    lyrics_line_centers: Vec<f32>,
    lyrics_manual_cooldown: f32,

    // Artwork & Async Thumbnail Cache (used for both Tiles & List Cover Column)
    artwork_texture: Option<TextureHandle>,
    artwork_resolved_for: Option<PathBuf>,
    tile_thumbs: HashMap<PathBuf, Option<TextureHandle>>,
    pending_thumbs: HashSet<PathBuf>,
    thumb_req_tx: mpsc::Sender<(Track, Option<String>, Context)>,
    thumb_res_rx: mpsc::Receiver<DecodedThumb>,

    // Seek interaction
    seeking_drag_value: Option<f64>,

    // Background library scanner
    scan_rx: Option<mpsc::Receiver<ScanEvent>>,
    scan_status: Option<String>,
    show_folder_onboarding: bool,

    // UI scale is only committed when the slider is released
    pending_ui_scale: f32,
    // Equalizer band knob springs
    eq_springs: [Spring1D; EQ_BANDS],
    // Bottom-left cover art: 0 = below seek bar, 1 = lifted level with seek bar
    cover_lift_spring: Spring1D,
    cover_drag_dy: f32,
    // Mini player cover <-> lyrics flip (0 = cover, 1 = lyrics)
    mini_flip_spring: Spring1D,
    mini_vol_hud_timer: f32,
    mini_idle_secs: f32,
    mini_chrome_spring: Spring1D,
    current_track_has_cover: bool,
    fullscreen_idle_secs: f32,
    fs_chrome_spring: Spring1D,
    nav_history: Vec<NavSnapshot>,
    nav_future: Vec<NavSnapshot>,
    playlist_custom_order: bool,
    editing_playlist_id: Option<String>,
    edit_pl_name: String,
    edit_pl_desc: String,
    adding_to_playlist_id: Option<String>,
    pl_add_filter_query: String,
    dragging_track: Option<Track>,
    playlist_custom_thumbs: HashMap<String, (PathBuf, Option<TextureHandle>)>,
    lyrics_state: LyricsLoadState,
    spicy_autoscan_gen: std::sync::Arc<std::sync::atomic::AtomicU64>,
    available_output_devices: Vec<String>,
    applied_always_on_top: Option<bool>,
    action_toast: Option<(String, f32)>,
    checking_updates: bool,
    available_update: Option<ReleaseUpdateInfo>,
    update_banner_dismissed: bool,
    update_status_msg: Option<(String, bool)>,
    stats: ListeningStats,
    stats_subtab: u8,
    stats_sort_by_plays: bool,
    stats_session_track: Option<PathBuf>,
    stats_session_accum_secs: f64,
    stats_session_counted: bool,
    stats_last_tick: Option<std::time::Instant>,
    stats_dirty: bool,
    stats_save_timer: f32,
    pending_confirm: Option<PendingConfirmAction>,
    restore_maximized_after_fs: bool,
    pending_fs_enter_frames: u8,
    pending_max_restore_frames: u8,
    dragging_sidebar_tab: Option<SidebarTabId>,
    ytm_tracks: Vec<YtMusicTrack>,
    ytm_thumb_urls: HashMap<PathBuf, String>,
    ytm_search_query: String,
    ytm_loading: bool,
    ytm_resolving_stream: bool,
    ytm_status: Option<(String, bool)>,
    ytm_tools_checked: Option<(bool, bool)>,
    ytm_login_drawer_open: bool,
    ytm_login_advanced_open: bool,
    ytm_auto_detecting: bool,
    ytm_login_feedback: Option<(String, bool)>,
    stream_view_mode_spring: Spring1D,
    ytm_feed_source: YtmFeedSource,
    ytm_feed_ticket: u64,
    ytm_next_start: usize,
    ytm_loading_more: bool,
    ytm_has_more: bool,
    ytm_search_continuation: Option<String>,
    ytm_tools_checking: bool,
    spotify_setup_open: bool,
    spotify_tracks: Vec<SpotifyTrack>,
    spotify_search_query: String,
    spotify_loading: bool,
    spotify_loading_more: bool,
    spotify_has_more: bool,
    spotify_resolving_stream: bool,
    spotify_status: Option<(String, bool)>,
    spotify_feed_source: SpotifyFeedSource,
    spotify_feed_ticket: u64,
    spotify_next_offset: usize,
    spotify_oauth_running: bool,
    spotify_login_feedback: Option<(String, bool)>,
    ym_state: ProviderUiState,
    tidal_state: ProviderUiState,
    qobuz_state: ProviderUiState,
    tidal_token_input: String,
    qobuz_email_input: String,
    qobuz_pw_input: String,
    discord_rpc: DiscordRpcClient,
    discord_last_sync_secs: f64,
    error_report_sending: bool,

    // Zero-freeze async track asset loader + library view cache + Windows taskbar & media keys
    track_assets_tx: mpsc::Sender<TrackAsyncEvent>,
    track_assets_rx: mpsc::Receiver<TrackAsyncEvent>,
    track_load_ticket: u64,
    cached_visible_tracks: std::rc::Rc<Vec<Track>>,
    cached_visible_key: u64,
    taskbar: TaskbarThumbToolbar,
    screenshot_rig: Option<ScreenshotRig>,
}

impl VoidHiFiApp {
    pub fn new_with_mode(
        cc: &eframe::CreationContext<'_>,
        screenshot_dir: Option<PathBuf>,
    ) -> Self {
        let mut app = Self::new(cc);
        if let Some(out_dir) = screenshot_dir {
            error_log::configure(false, false, String::new());
            app.discord_rpc.reconfigure(false, String::new());
            app.init_screenshot_showcase(&cc.egui_ctx, out_dir);
        } else {
            app.sync_discord_presence(true, 0.0);
            app.spawn_stream_tools_check(Some(&cc.egui_ctx));
            if app.config.auto_check_updates {
                app.spawn_update_check(false, Some(&cc.egui_ctx));
            }
        }
        app
    }

    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let config = AppConfig::load();
        error_log::configure(
            config.enable_error_logging,
            config.auto_send_error_reports,
            config.error_report_webhook_url.clone(),
        );
        configure_soft_monochrome_theme(&cc.egui_ctx, config.font_choice);

        let audio = AudioEngine::new(
            config.volume,
            config.muted,
            config.eq_enabled,
            config.eq_preamp_db,
            config.eq_bands_db,
            config.acoustic_mode,
            config.ui_prefs.enable_ui_sounds,
            config.ui_prefs.mute_ui_sounds_during_playback,
            config.ui_prefs.ui_sound_volume,
            config.output_device_name.clone(),
        );
        let spectrum = SpectrumAnalyzer::new(std::sync::Arc::clone(&audio.spectrum_tap));
        let starfield = Starfield3D::new();
        let mut diffuse = DiffuseEngine::new();
        let init_pal = config.ui_prefs.default_palette.to_cover_palette();
        diffuse.current_palette = init_pal;
        diffuse.target_palette = init_pal;

        let show_folder_onboarding =
            !config.first_launch_completed || config.music_folders.is_empty();
        let cached_tracks = config.cached_tracks.clone();
        let initial_vm_idx = match config.view_mode {
            LibraryViewMode::List => 0.0,
            LibraryViewMode::Tiles => 1.0,
            LibraryViewMode::Compact => 2.0,
        };
        let initial_stream_vm_idx = match config.stream_view_mode {
            LibraryViewMode::List => 0.0,
            LibraryViewMode::Tiles => 1.0,
            LibraryViewMode::Compact => 2.0,
        };
        let pending_ui_scale = config.ui_scale;
        let eq_springs: [Spring1D; EQ_BANDS] =
            std::array::from_fn(|i| Spring1D::new(config.eq_bands_db[i], 170.0, 19.0));
        let cover_lift_spring =
            Spring1D::new(if config.cover_dock_lifted { 1.0 } else { 0.0 }, 210.0, 24.0);
        let (track_assets_tx, track_assets_rx) = mpsc::channel();

        // 3-worker background pool for non-blocking local & streaming cover thumbnails
        let (thumb_req_tx, thumb_req_rx) = mpsc::channel::<(Track, Option<String>, Context)>();
        let thumb_req_rx = std::sync::Arc::new(std::sync::Mutex::new(thumb_req_rx));
        let (thumb_res_tx, thumb_res_rx) = mpsc::channel::<DecodedThumb>();
        for worker_idx in 0..3 {
            let rx_shared = std::sync::Arc::clone(&thumb_req_rx);
            let tx_res = thumb_res_tx.clone();
            std::thread::Builder::new()
                .name(format!("void-thumb-worker-{worker_idx}"))
                .spawn(move || loop {
                    let item = {
                        let Ok(guard) = rx_shared.lock() else {
                            break;
                        };
                        guard.recv().ok()
                    };
                    let Some((track, remote_url, ctx)) = item else {
                        break;
                    };
                    let rgba = if let Some(url) = remote_url {
                        ytmusic::fetch_remote_cover_rgba_sized(&url, 180)
                    } else {
                        load_track_artwork_rgba_sized(&track, 160)
                    };
                    let _ = tx_res.send(DecodedThumb {
                        path: track.path,
                        rgba,
                    });
                    ctx.request_repaint();
                })
                .ok();
        }

        let discord_rpc = DiscordRpcClient::new(true, VOID_DISCORD_APP_ID.to_string());
        let tidal_token_input = config.tidal.access_token.clone();

        let mut app = Self {
            config,
            tracks: cached_tracks,
            audio,
            spectrum,
            starfield,
            diffuse,
            native_ppp: None,
            mini_player_mode: false,
            mini_show_lyrics: false,
            saved_window_size: Vec2::new(1120.0, 700.0),
            nav_tab: NavTab::AllTracks,
            center_mode: CenterMode::Library,
            selected_artist_filter: None,
            selected_artist_album: None,
            selected_genre_filter: None,
            search_query: String::new(),
            search_expanded: false,
            focus_search_next_frame: false,
            new_playlist_name: String::new(),
            creating_playlist: false,
            sidebar_open: true,
            sidebar_spring: Spring1D::new(1.0, 195.0, 25.0),
            top_pill_spring: Spring1D::new(0.0, 240.0, 26.0),
            sidebar_pill_spring: Spring1D::new(0.0, 240.0, 26.0),
            sort_pill_x_spring: Spring1D::new(0.0, 260.0, 27.0),
            sort_pill_w_spring: Spring1D::new(72.0, 260.0, 27.0),
            sort_pill_primed: false,
            view_mode_pill_spring: Spring1D::new(initial_vm_idx, 260.0, 27.0),
            skip_spring: Spring1D::new(0.0, 215.0, 25.0),
            view_slide_spring: Spring1D::new(0.0, 210.0, 25.0),
            outgoing_ghost: None,
            last_frame_time: 0.0,
            playback_queue: Vec::new(),
            shuffled_order: Vec::new(),
            current_queue_idx: None,
            manual_queue_len: 0,
            current_track: None,
            active_lyrics: LyricsDocument::default(),
            lyrics_scroll_y: 0.0,
            lyrics_scroll_vel: 0.0,
            lyrics_line_centers: Vec::new(),
            lyrics_manual_cooldown: 0.0,
            artwork_texture: None,
            artwork_resolved_for: None,
            tile_thumbs: HashMap::new(),
            pending_thumbs: HashSet::new(),
            thumb_req_tx,
            thumb_res_rx,
            seeking_drag_value: None,
            scan_rx: None,
            scan_status: None,
            show_folder_onboarding,
            pending_ui_scale,
            eq_springs,
            cover_lift_spring,
            cover_drag_dy: 0.0,
            mini_flip_spring: Spring1D::new(0.0, 190.0, 22.0),
            mini_vol_hud_timer: 0.0,
            mini_idle_secs: 0.0,
            mini_chrome_spring: Spring1D::new(1.0, 210.0, 25.0),
            current_track_has_cover: false,
            fullscreen_idle_secs: 0.0,
            fs_chrome_spring: Spring1D::new(1.0, 190.0, 24.0),
            nav_history: Vec::new(),
            nav_future: Vec::new(),
            playlist_custom_order: true,
            editing_playlist_id: None,
            edit_pl_name: String::new(),
            edit_pl_desc: String::new(),
            adding_to_playlist_id: None,
            pl_add_filter_query: String::new(),
            dragging_track: None,
            playlist_custom_thumbs: HashMap::new(),
            lyrics_state: LyricsLoadState::Idle,
            spicy_autoscan_gen: std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0)),
            available_output_devices: list_output_devices(),
            applied_always_on_top: None,
            action_toast: None,
            checking_updates: false,
            available_update: None,
            update_banner_dismissed: false,
            update_status_msg: None,
            stats: ListeningStats::load(),
            stats_subtab: 0,
            stats_sort_by_plays: false,
            stats_session_track: None,
            stats_session_accum_secs: 0.0,
            stats_session_counted: false,
            stats_last_tick: None,
            stats_dirty: false,
            stats_save_timer: 0.0,
            pending_confirm: None,
            restore_maximized_after_fs: false,
            pending_fs_enter_frames: 0,
            pending_max_restore_frames: 0,
            dragging_sidebar_tab: None,
            ytm_tracks: Vec::new(),
            ytm_thumb_urls: HashMap::new(),
            ytm_search_query: String::new(),
            ytm_loading: false,
            ytm_resolving_stream: false,
            ytm_status: None,
            ytm_tools_checked: None,
            ytm_login_drawer_open: false,
            ytm_login_advanced_open: false,
            ytm_auto_detecting: false,
            ytm_login_feedback: None,
            stream_view_mode_spring: Spring1D::new(initial_stream_vm_idx, 260.0, 27.0),
            ytm_feed_source: YtmFeedSource::None,
            ytm_feed_ticket: 0,
            ytm_next_start: 1,
            ytm_loading_more: false,
            ytm_has_more: false,
            ytm_search_continuation: None,
            ytm_tools_checking: false,
            spotify_setup_open: false,
            spotify_tracks: Vec::new(),
            spotify_search_query: String::new(),
            spotify_loading: false,
            spotify_loading_more: false,
            spotify_has_more: false,
            spotify_resolving_stream: false,
            spotify_status: None,
            spotify_feed_source: SpotifyFeedSource::None,
            spotify_feed_ticket: 0,
            spotify_next_offset: 0,
            spotify_oauth_running: false,
            spotify_login_feedback: None,
            ym_state: ProviderUiState::default(),
            tidal_state: ProviderUiState::default(),
            qobuz_state: ProviderUiState::default(),
            tidal_token_input,
            qobuz_email_input: String::new(),
            qobuz_pw_input: String::new(),
            discord_rpc,
            discord_last_sync_secs: 0.0,
            error_report_sending: false,
            track_assets_tx,
            track_assets_rx,
            track_load_ticket: 0,
            cached_visible_tracks: std::rc::Rc::new(Vec::new()),
            cached_visible_key: 0,
            taskbar: TaskbarThumbToolbar::new(),
            screenshot_rig: None,
        };

        if !app.config.music_folders.is_empty() {
            app.start_rescan();
        } else if !app.tracks.is_empty() && app.config.ui_prefs.enable_spicy_lyrics {
            app.spawn_spicy_library_autoscanner(Some(&cc.egui_ctx));
        }

        app
    }

    fn is_ultra_perf(&self) -> bool {
        self.config.ui_prefs.ultra_performance_mode
    }

    fn request_track_thumb(&mut self, track: &Track, ctx: &Context) {
        if self.is_ultra_perf() {
            return;
        }
        if self.tile_thumbs.contains_key(&track.path)
            || self.pending_thumbs.contains(&track.path)
            || self.pending_thumbs.len() >= 48
        {
            return;
        }
        self.pending_thumbs.insert(track.path.clone());
        let remote_url = self.remote_thumb_url(&track.path);
        let _ = self.thumb_req_tx.send((track.clone(), remote_url, ctx.clone()));
    }

    fn current_accent(&self) -> Color32 {
        if !self.is_ultra_perf() && self.config.ui_prefs.dynamic_cover_theme {
            self.diffuse.current_palette.accent_color()
        } else if self.config.ui_prefs.default_palette != DefaultFluidPalette::ObsidianMist {
            self.config
                .ui_prefs
                .default_palette
                .to_cover_palette()
                .accent_color()
        } else {
            PEARL_WHITE
        }
    }

    fn current_bloom(&self) -> BloomCtx {
        if !self.is_ultra_perf() && self.config.ui_prefs.enable_bloom {
            BloomCtx {
                tex: self.diffuse.bloom_tex_id(),
                strength: self.config.ui_prefs.bloom_strength.clamp(0.0, 1.3),
            }
        } else {
            BloomCtx::off()
        }
    }

    fn current_blur_amt(&self) -> f32 {
        if !self.is_ultra_perf() && self.config.ui_prefs.enable_motion_blur {
            self.config.ui_prefs.motion_blur_amount.clamp(0.0, 1.4)
        } else {
            0.0
        }
    }

    /// Computes effective background luminance behind stage/deck text and flips to negative dark ink
    /// whenever a bright cover palette + transparent panels would otherwise wash out ordinary text!
    fn stage_ink_colors(&self) -> (Color32, Color32, Color32) {
        let use_bg = self.config.ui_prefs.dynamic_cover_theme
            || (self.config.ui_prefs.enable_custom_bg
                && self.config.ui_prefs.custom_background_path.is_some());
        if !use_bg {
            return (TEXT_PRIMARY, TEXT_SECONDARY, self.current_accent());
        }
        let scrim_factor = if self.config.ui_prefs.legibility_scrim {
            let need = ((self.diffuse.live_bg_luminance - 0.12) / 0.45).clamp(0.0, 1.0);
            1.0 - need * 0.78 * self.config.ui_prefs.legibility_strength.clamp(0.0, 1.0)
        } else {
            1.0
        };
        let eff_bg_lum = self.diffuse.live_bg_luminance * scrim_factor;
        if eff_bg_lum > 0.50 {
            (
                Color32::from_rgb(12, 12, 16),
                Color32::from_rgb(44, 44, 54),
                Color32::from_rgb(8, 8, 12),
            )
        } else {
            let acc = self.current_accent();
            let safe_acc = if rel_luminance(acc) < eff_bg_lum + 0.18 {
                negative_ink(eff_bg_lum)
            } else {
                acc
            };
            (TEXT_PRIMARY, TEXT_SECONDARY, safe_acc)
        }
    }

    fn toggle_always_on_top(&mut self, ctx: &Context) {
        self.config.always_on_top = !self.config.always_on_top;
        self.applied_always_on_top = Some(self.config.always_on_top);
        ctx.send_viewport_cmd(ViewportCommand::WindowLevel(if self.config.always_on_top {
            egui::WindowLevel::AlwaysOnTop
        } else {
            egui::WindowLevel::Normal
        }));
        self.config.save();
    }

    fn toggle_mini_mp3_mode(&mut self, ctx: &Context, is_fullscreen: bool, is_maximized: bool) {
        if !self.mini_player_mode {
            let cur_rect = ctx.screen_rect();
            if !is_fullscreen && !is_maximized && cur_rect.width() > 500.0 {
                self.saved_window_size = cur_rect.size();
            }
            if is_fullscreen {
                ctx.send_viewport_cmd(ViewportCommand::Fullscreen(false));
            }
            if is_maximized {
                ctx.send_viewport_cmd(ViewportCommand::Maximized(false));
            }
            // Karaoke Split View is strictly for main & fullscreen modes, never Mini Player!
            if self.center_mode == CenterMode::Karaoke {
                self.center_mode = CenterMode::Library;
                self.top_pill_spring.target = 0.0;
            }
            self.mini_player_mode = true;
            ctx.send_viewport_cmd(ViewportCommand::InnerSize(Vec2::new(332.0, 412.0)));
        } else {
            self.mini_player_mode = false;
            let restore = Vec2::new(
                self.saved_window_size.x.max(860.0),
                self.saved_window_size.y.max(560.0),
            );
            ctx.send_viewport_cmd(ViewportCommand::InnerSize(restore));
        }
    }

    fn capture_nav_snapshot(&self) -> NavSnapshot {
        NavSnapshot {
            center_mode: self.center_mode,
            nav_tab: self.nav_tab.clone(),
            selected_artist_filter: self.selected_artist_filter.clone(),
            selected_artist_album: self.selected_artist_album.clone(),
            selected_genre_filter: self.selected_genre_filter.clone(),
        }
    }

    fn push_nav_history(&mut self) {
        let snap = self.capture_nav_snapshot();
        if self.nav_history.last() != Some(&snap) {
            if self.nav_history.len() >= 48 {
                self.nav_history.remove(0);
            }
            self.nav_history.push(snap);
        }
        self.nav_future.clear();
    }

    fn apply_nav_snapshot(&mut self, snap: NavSnapshot, slide_dx: f32) {
        self.center_mode = snap.center_mode;
        self.nav_tab = snap.nav_tab;
        self.selected_artist_filter = snap.selected_artist_filter;
        self.selected_artist_album = snap.selected_artist_album;
        self.selected_genre_filter = snap.selected_genre_filter;
        if self.center_mode.is_top_tab() {
            self.top_pill_spring.target = self.center_mode.index() as f32;
        }
        self.view_slide_spring.pos = slide_dx;
        self.view_slide_spring.target = 0.0;
        self.cached_visible_key = 0;
    }

    fn navigate_history_step(&mut self, back: bool, ctx: &Context) {
        if back {
            if let Some(prev) = self.nav_history.pop() {
                let cur = self.capture_nav_snapshot();
                self.nav_future.push(cur);
                self.apply_nav_snapshot(prev, -28.0);
                emit_ui_sfx(ctx, UiSoundKind::TabSwitch);
            } else if self.center_mode == CenterMode::Library
                && self.nav_tab == NavTab::Artists
                && self.selected_artist_album.is_some()
            {
                let cur = self.capture_nav_snapshot();
                self.nav_future.push(cur);
                self.selected_artist_album = None;
                self.view_slide_spring.pos = -28.0;
                self.view_slide_spring.target = 0.0;
                self.cached_visible_key = 0;
                emit_ui_sfx(ctx, UiSoundKind::TabSwitch);
            } else if self.center_mode != CenterMode::Library {
                let cur = self.capture_nav_snapshot();
                self.nav_future.push(cur);
                self.center_mode = CenterMode::Library;
                self.top_pill_spring.target = 0.0;
                self.view_slide_spring.pos = -28.0;
                self.view_slide_spring.target = 0.0;
                emit_ui_sfx(ctx, UiSoundKind::TabSwitch);
            }
        } else if let Some(next) = self.nav_future.pop() {
            let cur = self.capture_nav_snapshot();
            self.nav_history.push(cur);
            self.apply_nav_snapshot(next, 28.0);
            emit_ui_sfx(ctx, UiSoundKind::TabSwitch);
        }
    }

    fn switch_center_mode(&mut self, next: CenterMode) {
        if self.center_mode != next {
            self.push_nav_history();
            let old_idx = self.center_mode.index();
            let new_idx = next.index();
            let dir = if new_idx > old_idx { 34.0 } else { -34.0 };
            self.center_mode = next;
            if next.is_top_tab() {
                self.top_pill_spring.target = new_idx as f32;
            }
            self.view_slide_spring.pos = dir;
            self.view_slide_spring.target = 0.0;
        }
    }

    fn toggle_sidebar(&mut self) {
        // Clicking the Sidebar Drawer button while in Karaoke Split Mode exits Karaoke back to Library!
        if self.center_mode == CenterMode::Karaoke {
            self.switch_center_mode(CenterMode::Library);
            self.sidebar_open = true;
            self.sidebar_spring.target = 1.0;
            return;
        }
        self.sidebar_open = !self.sidebar_open;
        self.sidebar_spring.target = if self.sidebar_open { 1.0 } else { 0.0 };
    }

    fn start_rescan(&mut self) {
        if self.config.music_folders.is_empty() {
            return;
        }
        self.scan_status = Some("...".to_string());
        self.scan_rx = Some(spawn_library_scan(self.config.music_folders.clone()));
    }

    fn pick_primary_music_folder(&mut self, replace_existing: bool) {
        let tr = self.config.language.tr();
        if let Some(folder) = rfd::FileDialog::new()
            .set_title(tr.choose_music_folder)
            .pick_folder()
        {
            if replace_existing {
                self.config.music_folders.clear();
            }
            if !self.config.music_folders.contains(&folder) {
                self.config.music_folders.push(folder);
            }
            self.config.first_launch_completed = true;
            self.config.save();
            self.show_folder_onboarding = false;
            self.start_rescan();
        }
    }

    fn pick_custom_background(&mut self) {
        let tr = self.config.language.tr();
        if let Some(img_path) = rfd::FileDialog::new()
            .set_title(tr.lbl_custom_bg)
            .add_filter("Images (PNG, JPG, WebP)", &["png", "jpg", "jpeg", "webp"])
            .pick_file()
        {
            self.config.ui_prefs.custom_background_path = Some(img_path);
            self.config.ui_prefs.enable_custom_bg = true;
            self.config.save();
        }
    }

    fn pick_single_media_file(&mut self) {
        let tr = self.config.language.tr();
        if let Some(files) = rfd::FileDialog::new()
            .set_title(tr.open_file_tip)
            .pick_files()
        {
            let mut first_to_play = None;
            for path in files {
                if let Some(track) = inspect_single_file(&path) {
                    if !self.tracks.iter().any(|t| t.path == track.path) {
                        self.tracks.push(track.clone());
                    }
                    if first_to_play.is_none() {
                        first_to_play = Some(track.path);
                    }
                }
            }
            self.cached_visible_key = 0;
            self.config.cached_tracks = self.tracks.clone();
            self.config.first_launch_completed = true;
            self.config.save();
            self.config.save_library_cache();
            self.show_folder_onboarding = false;

            if let Some(p) = first_to_play {
                let visible = self.compute_filtered_sorted_tracks();
                let queue: Vec<PathBuf> = visible.iter().map(|t| t.path.clone()).collect();
                self.play_track_from_queue(&p, queue, None, 1.0);
            }
        }
    }

    fn attach_custom_lrc_for_track(&mut self, track_path: PathBuf) {
        let tr = self.config.language.tr();
        let mut dlg = rfd::FileDialog::new()
            .set_title(tr.attach_lrc)
            .add_filter(
                "Lyrics (.lrc, .ttml, .json, .txt)",
                &["lrc", "ttml", "json", "txt"],
            );
        if let Some(parent) = track_path.parent() {
            if parent.is_dir() {
                dlg = dlg.set_directory(parent);
            }
        }
        if let Some(lrc_file) = dlg.pick_file() {
            self.config
                .custom_lrc_overrides
                .insert(track_path.clone(), lrc_file.clone());
            if let Some(t) = self.tracks.iter_mut().find(|t| t.path == track_path) {
                t.has_lrc = true;
            }
            self.cached_visible_key = 0;
            self.config.cached_tracks = self.tracks.clone();
            self.config.save();
            self.config.save_library_cache();

            if self
                .current_track
                .as_ref()
                .map(|c| c.path == track_path)
                .unwrap_or(false)
            {
                self.active_lyrics = LyricsDocument::load_for_track(&track_path, Some(&lrc_file));
                self.lyrics_state = if self.active_lyrics.is_empty() {
                    LyricsLoadState::MissingError {
                        spicy_network_err: false,
                    }
                } else {
                    LyricsLoadState::Ready
                };
                self.lyrics_line_centers.clear();
                self.lyrics_scroll_y = 0.0;
                self.lyrics_manual_cooldown = 0.0;
                if self.center_mode != CenterMode::Karaoke {
                    self.switch_center_mode(CenterMode::Lyrics);
                }
            }
        }
    }

    fn pick_playlist_custom_cover(&mut self, playlist_id: String) {
        let tr = self.config.language.tr();
        if let Some(img_path) = rfd::FileDialog::new()
            .set_title(tr.tip_playlist_cover)
            .add_filter("Images (PNG, JPG, WebP)", &["png", "jpg", "jpeg", "webp"])
            .pick_file()
        {
            self.playlist_custom_thumbs.remove(&playlist_id);
            self.config.set_playlist_cover(&playlist_id, Some(img_path));
        }
    }

    fn resolve_playlist_cover_tex(
        &mut self,
        pl: &crate::models::Playlist,
        ctx: &Context,
    ) -> Option<egui::TextureId> {
        if let Some(ref custom_path) = pl.custom_cover {
            let needs_load = self
                .playlist_custom_thumbs
                .get(&pl.id)
                .map(|(loaded_p, _)| loaded_p != custom_path)
                .unwrap_or(true);
            if needs_load {
                let tex_opt = std::fs::read(custom_path)
                    .ok()
                    .and_then(|bytes| image::load_from_memory(&bytes).ok())
                    .map(|img| {
                        let resized = img.thumbnail(160, 160).to_rgba8();
                        let ci = ColorImage::from_rgba_unmultiplied(
                            [resized.width() as usize, resized.height() as usize],
                            resized.as_raw(),
                        );
                        ctx.load_texture(
                            format!("pl_cov_{}", pl.id),
                            ci,
                            TextureOptions::LINEAR,
                        )
                    });
                self.playlist_custom_thumbs
                    .insert(pl.id.clone(), (custom_path.clone(), tex_opt));
            }
            if let Some((_, Some(ref tex))) = self.playlist_custom_thumbs.get(&pl.id) {
                return Some(tex.id());
            }
        }

        // Default playlist cover: automatically uses the cover art of the 1st added track!
        if let Some(first_path) = pl.tracks.first() {
            if let Some(Some(ref tex)) = self.tile_thumbs.get(first_path) {
                return Some(tex.id());
            }
            if !self.tile_thumbs.contains_key(first_path) {
                if let Some(first_track) = self.resolve_library_or_saved_track(first_path) {
                    self.request_track_thumb(&first_track, ctx);
                }
            }
        }
        None
    }

    fn active_cover_palette(&self) -> CoverPalette {
        if self.config.ui_prefs.lock_default_palette
            || (!self.current_track_has_cover
                && self.config.ui_prefs.default_palette != DefaultFluidPalette::ObsidianMist)
        {
            self.config.ui_prefs.default_palette.to_cover_palette()
        } else {
            self.diffuse.target_palette
        }
    }

    fn peek_next_track(&self) -> Option<Track> {
        let cur_path = self.current_track.as_ref()?.path.clone();
        if !self.playback_queue.is_empty() && !self.shuffled_order.is_empty() {
            let cur_q_idx = self
                .current_queue_idx
                .filter(|&i| self.playback_queue.get(i) == Some(&cur_path))
                .or_else(|| self.playback_queue.iter().position(|p| p == &cur_path))
                .unwrap_or(0);
            let ord_pos = self
                .shuffled_order
                .iter()
                .position(|&i| i == cur_q_idx)
                .unwrap_or(0);
            let next_ord = if ord_pos + 1 < self.shuffled_order.len() {
                Some(ord_pos + 1)
            } else if self.config.repeat_mode != RepeatMode::Off || self.shuffled_order.len() > 1 {
                Some(0)
            } else {
                None
            }?;
            let next_p = self.playback_queue.get(self.shuffled_order[next_ord])?;
            return self.find_track_by_path(next_p);
        }
        let vis = &self.cached_visible_tracks;
        if let Some(idx) = vis.iter().position(|t| t.path == cur_path) {
            if idx + 1 < vis.len() {
                return Some(vis[idx + 1].clone());
            } else if !vis.is_empty() {
                return Some(vis[0].clone());
            }
        }
        None
    }

    fn trigger_manual_spicy_fetch(&mut self, ctx: &Context) {
        let Some(track) = self.current_track.clone() else {
            return;
        };
        let ticket = self.track_load_ticket;
        let tx = self.track_assets_tx.clone();
        let custom_lrc = self.config.custom_lrc_overrides.get(&track.path).cloned();
        let data_dir = AppConfig::app_data_dir();
        let ctx_wake = ctx.clone();

        self.active_lyrics = LyricsDocument::default();
        self.lyrics_state = LyricsLoadState::ScanningSpicy;

        std::thread::Builder::new()
            .name("void-spicy-reload".to_string())
            .spawn(move || {
                let result = resolve_track_lyrics_pipeline(
                    &track.path,
                    &track.title,
                    &track.artist,
                    &track.album,
                    track.duration_secs,
                    custom_lrc.as_deref(),
                    true,
                    &data_dir,
                    true,
                );
                let _ = tx.send(TrackAsyncEvent::LyricsResolved {
                    ticket,
                    track_path: track.path,
                    result,
                });
                ctx_wake.request_repaint();
            })
            .ok();
    }

    /// Gently scans uncached library tracks against SpicyLyrics in the background so `LRC` badges
    /// and local `spicy_cache/` populate automatically without exceeding API rate limits.
    fn spawn_spicy_library_autoscanner(&mut self, ctx_opt: Option<&Context>) {
        if !self.config.ui_prefs.enable_spicy_lyrics || self.screenshot_rig.is_some() {
            return;
        }
        let gen = self
            .spicy_autoscan_gen
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
            + 1;
        let gen_ref = std::sync::Arc::clone(&self.spicy_autoscan_gen);
        let tx = self.track_assets_tx.clone();
        let ctx_wake = ctx_opt.cloned();
        let data_dir = AppConfig::app_data_dir();
        let candidates: Vec<Track> = self
            .tracks
            .iter()
            .filter(|t| !t.has_lrc)
            .cloned()
            .collect();

        if candidates.is_empty() {
            return;
        }

        std::thread::Builder::new()
            .name("void-spicy-autoscan".to_string())
            .spawn(move || {
                for trk in candidates {
                    if gen_ref.load(std::sync::atomic::Ordering::SeqCst) != gen {
                        break;
                    }
                    if has_cached_spicy_miss(&trk.title, &trk.artist, trk.duration_secs, &data_dir) {
                        continue;
                    }
                    match lookup_spicy_lyrics_for_track(
                        &trk.path,
                        &trk.title,
                        &trk.artist,
                        &trk.album,
                        trk.duration_secs,
                        &data_dir,
                        false,
                    ) {
                        SpicyLookupOutcome::Found(_) => {
                            let _ = tx.send(TrackAsyncEvent::AutoScanSpicyHit {
                                track_path: trk.path,
                            });
                            if let Some(ref c) = ctx_wake {
                                c.request_repaint();
                            }
                        }
                        SpicyLookupOutcome::NotFound => {}
                        SpicyLookupOutcome::NetworkError => {
                            // Back off politely if offline or rate-limited
                            std::thread::sleep(Duration::from_secs(6));
                        }
                    }
                    // Polite 1.5s pacing (~20 tracks/min) well inside SpicyLyrics' 30 req / 15s window
                    std::thread::sleep(Duration::from_millis(1500));
                }
            })
            .ok();
    }

    fn compute_filtered_sorted_tracks(&self) -> Vec<Track> {
        let q = self.search_query.trim().to_lowercase();

        let mut list: Vec<Track> = match &self.nav_tab {
            NavTab::AllTracks => self.tracks.clone(),
            NavTab::Favorites => {
                let mut seen: std::collections::HashSet<PathBuf> = std::collections::HashSet::new();
                let mut favs: Vec<Track> = self
                    .tracks
                    .iter()
                    .filter(|t| self.config.favorites.contains(&t.path))
                    .inspect(|t| {
                        seen.insert(t.path.clone());
                    })
                    .cloned()
                    .collect();
                for path in &self.config.favorites {
                    if !seen.contains(path) {
                        if let Some(saved) = self.config.saved_stream_tracks.get(path) {
                            seen.insert(path.clone());
                            favs.push(saved.track.clone());
                        }
                    }
                }
                favs
            }
            NavTab::Artists => self
                .tracks
                .iter()
                .filter(|t| {
                    let artist_ok = self
                        .selected_artist_filter
                        .as_ref()
                        .map(|key| t.matches_artist_key(key))
                        .unwrap_or(true);
                    let album_ok = match &self.selected_artist_album {
                        Some(ArtistAlbumView::Album(alb)) => {
                            t.album.trim().eq_ignore_ascii_case(alb.trim())
                        }
                        _ => true,
                    };
                    artist_ok && album_ok
                })
                .cloned()
                .collect(),
            NavTab::Genres => self
                .tracks
                .iter()
                .filter(|t| {
                    self.selected_genre_filter
                        .as_ref()
                        .map(|g| &t.genre == g)
                        .unwrap_or(true)
                })
                .cloned()
                .collect(),
            NavTab::Playlist(pl_id) => {
                if let Some(pl) = self.config.playlists.iter().find(|p| &p.id == pl_id) {
                    pl.tracks
                        .iter()
                        .filter_map(|p| self.resolve_library_or_saved_track(p))
                        .collect()
                } else {
                    Vec::new()
                }
            }
        };

        if !q.is_empty() {
            list.retain(|t| {
                t.title.to_lowercase().contains(&q)
                    || t.artist.to_lowercase().contains(&q)
                    || t.album.to_lowercase().contains(&q)
                    || t.genre.to_lowercase().contains(&q)
            });
        }

        let is_playlist_custom =
            matches!(self.nav_tab, NavTab::Playlist(_)) && self.playlist_custom_order;
        if !is_playlist_custom {
            let asc = self.config.sort_ascending;
            list.sort_by(|a, b| {
                let ord = match self.config.sort_field {
                    SortField::Title => a.title.to_lowercase().cmp(&b.title.to_lowercase()),
                    SortField::Artist => a
                        .artist
                        .to_lowercase()
                        .cmp(&b.artist.to_lowercase())
                        .then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase())),
                    SortField::Genre => a
                        .genre
                        .to_lowercase()
                        .cmp(&b.genre.to_lowercase())
                        .then_with(|| a.artist.to_lowercase().cmp(&b.artist.to_lowercase()))
                        .then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase())),
                    SortField::Album => a
                        .album
                        .to_lowercase()
                        .cmp(&b.album.to_lowercase())
                        .then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase())),
                    SortField::Duration => a
                        .duration_secs
                        .partial_cmp(&b.duration_secs)
                        .unwrap_or(std::cmp::Ordering::Equal),
                    SortField::Quality => {
                        let score_a = (a.is_lossless as u64) * 1_000_000
                            + a.sample_rate.unwrap_or(0) as u64
                            + a.bit_depth.unwrap_or(0) as u64 * 100;
                        let score_b = (b.is_lossless as u64) * 1_000_000
                            + b.sample_rate.unwrap_or(0) as u64
                            + b.bit_depth.unwrap_or(0) as u64 * 100;
                        score_a.cmp(&score_b)
                    }
                };
                if asc {
                    ord
                } else {
                    ord.reverse()
                }
            });
        }

        list
    }

    /// Zero-allocation steady-state accessor for filtered & sorted tracks.
    fn get_visible_tracks_rc(&mut self) -> std::rc::Rc<Vec<Track>> {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.tracks.len().hash(&mut h);
        self.config.saved_stream_tracks.len().hash(&mut h);
        if let Some(first) = self.tracks.first() {
            first.path.hash(&mut h);
        }
        if let Some(last) = self.tracks.last() {
            last.path.hash(&mut h);
            last.has_lrc.hash(&mut h);
        }
        match &self.nav_tab {
            NavTab::AllTracks => 1_u8.hash(&mut h),
            NavTab::Favorites => {
                2_u8.hash(&mut h);
                let mut fav_xor = 0_u64;
                for p in &self.config.favorites {
                    let mut ph = std::collections::hash_map::DefaultHasher::new();
                    p.hash(&mut ph);
                    fav_xor ^= ph.finish();
                }
                self.config.favorites.len().hash(&mut h);
                fav_xor.hash(&mut h);
            }
            NavTab::Artists => 3_u8.hash(&mut h),
            NavTab::Genres => 4_u8.hash(&mut h),
            NavTab::Playlist(id) => {
                6_u8.hash(&mut h);
                id.hash(&mut h);
                self.playlist_custom_order.hash(&mut h);
                if let Some(pl) = self.config.playlists.iter().find(|p| &p.id == id) {
                    pl.tracks.len().hash(&mut h);
                    for tp in &pl.tracks {
                        tp.hash(&mut h);
                    }
                }
            }
        }
        self.selected_artist_filter.hash(&mut h);
        self.selected_artist_album.hash(&mut h);
        self.selected_genre_filter.hash(&mut h);
        self.search_query.hash(&mut h);
        (self.config.sort_field as u8).hash(&mut h);
        self.config.sort_ascending.hash(&mut h);

        let key = h.finish().max(1);
        if self.cached_visible_key != key {
            self.cached_visible_tracks = std::rc::Rc::new(self.compute_filtered_sorted_tracks());
            self.cached_visible_key = key;
        }
        std::rc::Rc::clone(&self.cached_visible_tracks)
    }

    fn rebuild_shuffle_order(&mut self, anchor_path: Option<&PathBuf>) {
        let len = self.playback_queue.len();
        let mut indices: Vec<usize> = (0..len).collect();
        if self.config.shuffle && len > 1 {
            let mut rng = rand::thread_rng();
            indices.shuffle(&mut rng);
            if let Some(anchor) = anchor_path {
                if let Some(orig_idx) = self.playback_queue.iter().position(|p| p == anchor) {
                    if let Some(pos) = indices.iter().position(|&i| i == orig_idx) {
                        indices.swap(0, pos);
                    }
                }
            }
        }
        self.shuffled_order = indices;
        self.manual_queue_len = 0;
        self.current_queue_idx =
            anchor_path.and_then(|a| self.playback_queue.iter().position(|p| p == a));
    }

    fn play_track_from_queue(
        &mut self,
        path: &PathBuf,
        new_queue: Vec<PathBuf>,
        ctx_opt: Option<&Context>,
        skip_dir: f32,
    ) {
        self.playback_queue = new_queue;
        if !self.playback_queue.contains(path) {
            self.playback_queue.push(path.clone());
        }
        self.rebuild_shuffle_order(Some(path));
        self.start_playing_path(path, ctx_opt, skip_dir);
    }

    fn is_virtual_stream_path(path: &std::path::Path) -> bool {
        is_ytm_virtual_path(path).is_some()
            || spotify::is_spotify_virtual_path(path).is_some()
            || providers::parse_provider_virtual_path(path).is_some()
    }

    fn remote_thumb_url(&self, path: &PathBuf) -> Option<String> {
        self.ytm_thumb_urls.get(path).cloned().or_else(|| {
            self.config
                .saved_stream_tracks
                .get(path)
                .and_then(|s| s.cover_url.clone())
        })
    }

    fn resolve_library_or_saved_track(&self, path: &PathBuf) -> Option<Track> {
        self.tracks
            .iter()
            .find(|t| &t.path == path)
            .cloned()
            .or_else(|| {
                self.config
                    .saved_stream_tracks
                    .get(path)
                    .map(|s| s.track.clone())
            })
            .or_else(|| self.find_track_by_path(path))
    }

    fn toggle_favorite_path(&mut self, path: &PathBuf) {
        if !self.config.is_favorite(path) && Self::is_virtual_stream_path(path) {
            if let Some(trk) = self.find_track_by_path(path) {
                let cov = self.remote_thumb_url(path);
                self.config.remember_stream_track(trk, cov);
            }
        }
        self.config.toggle_favorite(path);
        self.cached_visible_key = 0;
    }

    fn save_stream_tracks_to_playlist(
        &mut self,
        playlist_id_opt: Option<String>,
        items: Vec<(Track, Option<String>)>,
        toast_prefix: &str,
        ctx: &Context,
    ) -> String {
        let pl_id = playlist_id_opt.unwrap_or_else(|| self.config.create_playlist(String::new()));
        if !items.is_empty() {
            let mut paths = Vec::with_capacity(items.len());
            for (trk, cov) in &items {
                if let Some(ref url) = cov {
                    self.ytm_thumb_urls.insert(trk.path.clone(), url.clone());
                }
                paths.push(trk.path.clone());
            }
            self.config.remember_stream_tracks_batch(items);
            self.config.add_tracks_to_playlist(&pl_id, paths);
            self.cached_visible_key = 0;
        }
        let pl_name = self
            .config
            .playlists
            .iter()
            .find(|p| p.id == pl_id)
            .map(|p| p.name.clone())
            .unwrap_or_default();
        self.action_toast = Some((format!("{toast_prefix}: {pl_name}"), 2.4));
        emit_ui_sfx(ctx, UiSoundKind::ToggleOn);
        ctx.request_repaint();
        pl_id
    }

    #[allow(clippy::too_many_arguments)]
    fn save_stream_album_to_playlist(
        &mut self,
        playlist_id_opt: Option<String>,
        source_prefix: &'static str,
        source_label: &'static str,
        album_name: String,
        artist_name: String,
        feed_matches: Vec<(Track, Option<String>)>,
        ctx: &Context,
    ) {
        let tr = self.config.language.tr();
        let pl_id = if feed_matches.is_empty() {
            playlist_id_opt.unwrap_or_else(|| self.config.create_playlist(String::new()))
        } else {
            self.save_stream_tracks_to_playlist(
                playlist_id_opt,
                feed_matches.clone(),
                tr.toast_album_saved,
                ctx,
            )
        };
        if feed_matches.len() < 2 && !album_name.trim().is_empty() {
            self.action_toast = Some((format!("{} ({})", tr.toast_album_loading, album_name), 2.5));
            let tx = self.track_assets_tx.clone();
            let ctx_wake = ctx.clone();
            std::thread::Builder::new()
                .name("void-album-save".to_string())
                .spawn(move || {
                    let result = providers::fetch_album_tracks_via_catalog(
                        source_prefix,
                        source_label,
                        &album_name,
                        &artist_name,
                    );
                    let _ = tx.send(TrackAsyncEvent::StreamAlbumSaved {
                        playlist_id: pl_id,
                        album_name,
                        result,
                    });
                    ctx_wake.request_repaint();
                })
                .ok();
        }
    }

    fn find_track_by_path(&self, path: &PathBuf) -> Option<Track> {
        if let Some(t) = self.tracks.iter().find(|t| &t.path == path) {
            return Some(t.clone());
        }
        if let Some(t) = self
            .ytm_tracks
            .iter()
            .find(|yt| &yt.virtual_path() == path)
            .map(YtMusicTrack::to_track)
        {
            return Some(t);
        }
        if let Some(t) = self
            .spotify_tracks
            .iter()
            .find(|sp| &sp.virtual_path() == path)
            .map(SpotifyTrack::to_track)
        {
            return Some(t);
        }
        if let Some((prov, id)) = providers::parse_provider_virtual_path(path) {
            if let Some(t) = self
                .provider_state_ref(prov)
                .tracks
                .iter()
                .find(|pt| pt.id == id)
                .map(ProviderTrack::to_track)
            {
                return Some(t);
            }
        }
        if let Some(saved) = self.config.saved_stream_tracks.get(path) {
            return Some(saved.track.clone());
        }
        None
    }

    fn provider_state_ref(&self, p: StreamProvider) -> &ProviderUiState {
        match p {
            StreamProvider::YandexMusic => &self.ym_state,
            StreamProvider::Tidal => &self.tidal_state,
            StreamProvider::Qobuz => &self.qobuz_state,
        }
    }

    fn provider_state_mut(&mut self, p: StreamProvider) -> &mut ProviderUiState {
        match p {
            StreamProvider::YandexMusic => &mut self.ym_state,
            StreamProvider::Tidal => &mut self.tidal_state,
            StreamProvider::Qobuz => &mut self.qobuz_state,
        }
    }

    fn sync_discord_presence(&mut self, force: bool, now_time: f64) {
        if !force && (now_time - self.discord_last_sync_secs) < 1.0 {
            return;
        }
        self.discord_last_sync_secs = now_time;
        if self.screenshot_rig.is_some() {
            return;
        }
        let presence = Some(match self.current_track.as_ref() {
            Some(t) => {
                let source_badge = if is_ytm_virtual_path(&t.path).is_some() {
                    "YouTube Music".to_string()
                } else if spotify::is_spotify_virtual_path(&t.path).is_some() {
                    "Spotify".to_string()
                } else if let Some((prov, _)) = providers::parse_provider_virtual_path(&t.path) {
                    prov.display_name().to_string()
                } else {
                    t.quality_badge()
                };
                let track_web_url = if let Some(vid) = is_ytm_virtual_path(&t.path) {
                    if vid.starts_with("it_") {
                        None
                    } else {
                        Some(format!("https://music.youtube.com/watch?v={vid}"))
                    }
                } else if let Some(sid) = spotify::is_spotify_virtual_path(&t.path) {
                    if sid.starts_with("it_") {
                        None
                    } else {
                        Some(format!("https://open.spotify.com/track/{sid}"))
                    }
                } else if let Some((prov, pid)) = providers::parse_provider_virtual_path(&t.path) {
                    prov.web_track_url(pid)
                } else {
                    None
                };
                DiscordTrackPresence {
                    track_key: t.path.to_string_lossy().into_owned(),
                    title: t.title.clone(),
                    artist: t.artist.clone(),
                    album: t.album.clone(),
                    source_badge,
                    cover_url: self.remote_thumb_url(&t.path),
                    track_web_url,
                    position_secs: self.audio.telemetry.position_secs(),
                    duration_secs: t.duration_secs,
                    is_playing: self.audio.telemetry.is_playing(),
                }
            }
            None => DiscordTrackPresence {
                track_key: "__void_idle__".to_string(),
                title: "VOID Hi-Fi".to_string(),
                artist: "Hi-Fi Lossless Player".to_string(),
                album: "VOID".to_string(),
                source_badge: String::new(),
                cover_url: None,
                track_web_url: None,
                position_secs: 0.0,
                duration_secs: 0.0,
                is_playing: true,
            },
        });
        self.discord_rpc.update_presence(presence);
    }

    fn prefetch_next_stream_track(&self, cur_path: &PathBuf) {
        if self.playback_queue.is_empty() || self.shuffled_order.len() != self.playback_queue.len() {
            return;
        }
        let Some(cur_q_idx) = self.playback_queue.iter().position(|p| p == cur_path) else {
            return;
        };
        let Some(ord_pos) = self.shuffled_order.iter().position(|&i| i == cur_q_idx) else {
            return;
        };
        let next_ord = ord_pos + 1;
        if next_ord >= self.shuffled_order.len() {
            return;
        }
        let next_path = &self.playback_queue[self.shuffled_order[next_ord]];
        if let Some(vid) = is_ytm_virtual_path(next_path) {
            ytmusic::prefetch_stream_audio_url(vid.to_string(), self.config.ytmusic_auth.clone());
        } else if let Some(sp_id) = spotify::is_spotify_virtual_path(next_path) {
            if let Some(sp_trk) = self.find_track_by_path(next_path) {
                spotify::prefetch_spotify_audio_url(
                    sp_id.to_string(),
                    sp_trk.title,
                    sp_trk.artist,
                    self.config.ytmusic_auth.clone(),
                );
            }
        } else if let Some((prov, pid)) = providers::parse_provider_virtual_path(next_path) {
            if let Some(pt_trk) = self.find_track_by_path(next_path) {
                providers::prefetch_provider_audio_url(
                    prov,
                    pid.to_string(),
                    pt_trk.title,
                    pt_trk.artist,
                    self.config.yandex_music.clone(),
                    self.config.tidal.clone(),
                    self.config.qobuz.clone(),
                    self.config.ytmusic_auth.clone(),
                );
            }
        }
    }

    fn enqueue_track(
        &mut self,
        target_path: PathBuf,
        play_next: bool,
        visible_tracks: &[Track],
        ctx: &Context,
    ) {
        let tr = self.config.language.tr();
        let title_label = self
            .find_track_by_path(&target_path)
            .map(|t| truncate_chars(&t.title, 28))
            .unwrap_or_default();

        let Some(cur_path) = self.current_track.as_ref().map(|t| t.path.clone()) else {
            self.play_track_from_queue(&target_path, vec![target_path.clone()], Some(ctx), 1.0);
            emit_ui_sfx(ctx, UiSoundKind::ToggleOn);
            return;
        };

        if self.playback_queue.is_empty() {
            let mut base_q: Vec<PathBuf> = visible_tracks.iter().map(|t| t.path.clone()).collect();
            if !base_q.contains(&cur_path) {
                base_q.insert(0, cur_path.clone());
            }
            self.playback_queue = base_q;
            self.rebuild_shuffle_order(Some(&cur_path));
        } else if self.shuffled_order.len() != self.playback_queue.len() {
            self.rebuild_shuffle_order(Some(&cur_path));
        }

        let cur_q_idx = self
            .current_queue_idx
            .filter(|&i| self.playback_queue.get(i) == Some(&cur_path))
            .or_else(|| self.playback_queue.iter().position(|p| p == &cur_path))
            .unwrap_or(0);
        self.current_queue_idx = Some(cur_q_idx);

        let cur_ord_pos = self
            .shuffled_order
            .iter()
            .position(|&i| i == cur_q_idx)
            .unwrap_or(0);

        let auto_tail_start = (cur_ord_pos + 1 + self.manual_queue_len).min(self.shuffled_order.len());
        if auto_tail_start < self.shuffled_order.len() {
            let mut tail_pos = auto_tail_start;
            while tail_pos < self.shuffled_order.len() {
                let q_i = self.shuffled_order[tail_pos];
                if q_i != cur_q_idx && self.playback_queue.get(q_i) == Some(&target_path) {
                    self.shuffled_order.remove(tail_pos);
                } else {
                    tail_pos += 1;
                }
            }
        }

        let new_q_idx = self.playback_queue.len();
        self.playback_queue.push(target_path);

        let insert_pos = if play_next {
            (cur_ord_pos + 1).min(self.shuffled_order.len())
        } else {
            (cur_ord_pos + 1 + self.manual_queue_len).min(self.shuffled_order.len())
        };
        self.shuffled_order.insert(insert_pos, new_q_idx);
        self.manual_queue_len += 1;

        let prefix = if play_next {
            tr.toast_play_next
        } else {
            tr.toast_added_to_queue
        };
        let msg = if title_label.is_empty() {
            prefix.to_string()
        } else {
            format!("{prefix}: {title_label}")
        };
        self.action_toast = Some((msg, 2.2));
        emit_ui_sfx(ctx, UiSoundKind::ToggleOn);
        ctx.request_repaint();
    }

    fn spawn_update_check(&mut self, manual: bool, ctx_opt: Option<&Context>) {
        if self.checking_updates {
            return;
        }
        self.checking_updates = true;
        if manual {
            let tr = self.config.language.tr();
            self.update_status_msg = Some((tr.lbl_checking_updates.to_string(), false));
        }
        let tx = self.track_assets_tx.clone();
        let ctx_wake = ctx_opt.cloned();
        std::thread::Builder::new()
            .name("void-update-checker".to_string())
            .spawn(move || {
                let outcome = updater::fetch_latest_github_release();
                let _ = tx.send(TrackAsyncEvent::UpdateChecked { manual, outcome });
                if let Some(c) = ctx_wake {
                    c.request_repaint();
                }
            })
            .ok();
    }

    fn start_playing_path(&mut self, path: &PathBuf, ctx_opt: Option<&Context>, skip_dir: f32) {
        let Some(track) = self.find_track_by_path(path) else {
            return;
        };

        if let Some(ref prev) = self.current_track {
            self.outgoing_ghost = Some(OutgoingTrackGhost {
                title: prev.title.clone(),
                direction: skip_dir.signum(),
            });
        }
        let dir = if skip_dir == 0.0 { 1.0 } else { skip_dir.signum() };
        self.skip_spring.pos = dir * 82.0;
        self.skip_spring.vel = -dir * 175.0;
        self.skip_spring.target = 0.0;

        let ytm_vid = is_ytm_virtual_path(&track.path).map(str::to_string);
        let sp_id = spotify::is_spotify_virtual_path(&track.path).map(str::to_string);
        let prov_id = providers::parse_provider_virtual_path(&track.path)
            .map(|(p, id)| (p, id.to_string()));
        self.ym_state.resolving_stream = false;
        self.tidal_state.resolving_stream = false;
        self.qobuz_state.resolving_stream = false;
        if ytm_vid.is_some() || sp_id.is_some() || prov_id.is_some() {
            self.audio.stop();
            self.ytm_resolving_stream = ytm_vid.is_some();
            self.spotify_resolving_stream = sp_id.is_some();
            if let Some((prov, _)) = prov_id {
                self.provider_state_mut(prov).resolving_stream = true;
            }
        } else {
            self.ytm_resolving_stream = false;
            self.spotify_resolving_stream = false;
            self.audio.play(track.path.clone(), false);
        }

        if self.stats_dirty && self.screenshot_rig.is_none() {
            self.stats.save();
            self.stats_dirty = false;
            self.stats_save_timer = 0.0;
        }
        self.stats_session_track = Some(track.path.clone());
        self.stats_session_accum_secs = 0.0;
        self.stats_session_counted = false;

        // Reset lyrics & artwork state immediately WITHOUT blocking UI on disk/JPEG/FLAC decode!
        self.active_lyrics = LyricsDocument::default();
        self.lyrics_state = LyricsLoadState::ScanningSpicy;
        self.lyrics_line_centers.clear();
        self.lyrics_scroll_y = 0.0;
        self.lyrics_scroll_vel = 0.0;
        self.lyrics_manual_cooldown = 0.0;
        self.artwork_resolved_for = Some(track.path.clone());
        self.artwork_texture = None;
        self.current_track_has_cover = false;

        // Spawn instant cover loader (~4ms) + Priority Lyrics Pipeline (SpicyLyrics -> .LRC -> FLAC -> Error Screen)!
        self.track_load_ticket = self.track_load_ticket.wrapping_add(1);
        let ticket = self.track_load_ticket;
        let tx_cov = self.track_assets_tx.clone();
        let tx_lyr = self.track_assets_tx.clone();
        let custom_lrc = self
            .config
            .custom_lrc_overrides
            .get(&track.path)
            .cloned();
        let def_pal = self.config.ui_prefs.default_palette;
        let use_spicy = self.config.ui_prefs.enable_spicy_lyrics;
        let data_dir = AppConfig::app_data_dir();
        let track_for_cov = track.clone();
        let track_for_lyr = track.clone();
        let remote_thumb = self.remote_thumb_url(&track.path);
        let ctx_wake_cov = ctx_opt.cloned();
        let ctx_wake_lyr = ctx_opt.cloned();

        if let Some(vid) = ytm_vid {
            let tx_stream = self.track_assets_tx.clone();
            let auth = self.config.ytmusic_auth.clone();
            let ctx_wake_s = ctx_opt.cloned();
            let yt_title = track.title.clone();
            let yt_artist = track.artist.clone();
            std::thread::Builder::new()
                .name("void-ytm-resolve".to_string())
                .spawn(move || {
                    let result = ytmusic::resolve_ytm_or_search_audio_url(
                        &vid,
                        &yt_title,
                        &yt_artist,
                        &auth,
                    );
                    let _ = tx_stream.send(TrackAsyncEvent::StreamUrlResolved { ticket, result });
                    if let Some(c) = ctx_wake_s {
                        c.request_repaint();
                    }
                })
                .ok();
            self.prefetch_next_stream_track(path);
        } else if let Some(sid) = sp_id {
            let tx_stream = self.track_assets_tx.clone();
            let auth = self.config.ytmusic_auth.clone();
            let ctx_wake_s = ctx_opt.cloned();
            let sp_title = track.title.clone();
            let sp_artist = track.artist.clone();
            std::thread::Builder::new()
                .name("void-spotify-resolve".to_string())
                .spawn(move || {
                    let result =
                        spotify::resolve_spotify_audio_url(&sid, &sp_title, &sp_artist, &auth);
                    let _ = tx_stream.send(TrackAsyncEvent::StreamUrlResolved { ticket, result });
                    if let Some(c) = ctx_wake_s {
                        c.request_repaint();
                    }
                })
                .ok();
            self.prefetch_next_stream_track(path);
        } else if let Some((prov, pid)) = prov_id {
            let tx_stream = self.track_assets_tx.clone();
            let ym_cfg = self.config.yandex_music.clone();
            let tidal_cfg = self.config.tidal.clone();
            let qobuz_cfg = self.config.qobuz.clone();
            let ytm_auth = self.config.ytmusic_auth.clone();
            let ctx_wake_s = ctx_opt.cloned();
            let p_title = track.title.clone();
            let p_artist = track.artist.clone();
            std::thread::Builder::new()
                .name("void-provider-resolve".to_string())
                .spawn(move || {
                    let result = providers::resolve_provider_audio_url(
                        prov, &pid, &p_title, &p_artist, &ym_cfg, &tidal_cfg, &qobuz_cfg,
                        &ytm_auth,
                    );
                    let _ = tx_stream.send(TrackAsyncEvent::StreamUrlResolved { ticket, result });
                    if let Some(c) = ctx_wake_s {
                        c.request_repaint();
                    }
                })
                .ok();
            self.prefetch_next_stream_track(path);
        }

        std::thread::Builder::new()
            .name("void-track-cover".to_string())
            .spawn(move || {
                let cover_rgba = if let Some(ref url) = remote_thumb {
                    fetch_remote_cover_rgba(url)
                        .or_else(|| load_track_artwork_rgba(&track_for_cov))
                } else {
                    load_track_artwork_rgba(&track_for_cov)
                };
                let palette = match &cover_rgba {
                    Some((w, h, rgba)) => CoverPalette::from_rgba(*w, *h, rgba),
                    None => {
                        if def_pal != DefaultFluidPalette::ObsidianMist {
                            def_pal.to_cover_palette()
                        } else {
                            procedural_palette_for_track(&track_for_cov)
                        }
                    }
                };
                let _ = tx_cov.send(TrackAsyncEvent::CoverAndPalette {
                    ticket,
                    cover_rgba,
                    palette,
                });
                if let Some(c) = ctx_wake_cov {
                    c.request_repaint();
                }
            })
            .ok();

        std::thread::Builder::new()
            .name("void-track-lyrics".to_string())
            .spawn(move || {
                let result = resolve_track_lyrics_pipeline(
                    &track_for_lyr.path,
                    &track_for_lyr.title,
                    &track_for_lyr.artist,
                    &track_for_lyr.album,
                    track_for_lyr.duration_secs,
                    custom_lrc.as_deref(),
                    use_spicy,
                    &data_dir,
                    false,
                );
                let _ = tx_lyr.send(TrackAsyncEvent::LyricsResolved {
                    ticket,
                    track_path: track_for_lyr.path,
                    result,
                });
                if let Some(c) = ctx_wake_lyr {
                    c.request_repaint();
                }
            })
            .ok();

        self.current_track = Some(track);
    }

    fn step_track(&mut self, forward: bool, auto_advance: bool, ctx: &Context) {
        let skip_dir = if forward { 1.0 } else { -1.0 };

        if self.playback_queue.is_empty() {
            let visible = self.compute_filtered_sorted_tracks();
            if visible.is_empty() {
                return;
            }
            self.playback_queue = visible.iter().map(|t| t.path.clone()).collect();
            self.rebuild_shuffle_order(None);
        }

        let Some(cur_path) = self.current_track.as_ref().map(|t| t.path.clone()) else {
            if let Some(&idx) = self.shuffled_order.first() {
                if let Some(p) = self.playback_queue.get(idx).cloned() {
                    self.current_queue_idx = Some(idx);
                    self.start_playing_path(&p, Some(ctx), skip_dir);
                }
            }
            return;
        };

        if auto_advance && self.config.repeat_mode == RepeatMode::One {
            self.start_playing_path(&cur_path, Some(ctx), 1.0);
            return;
        }

        if !forward && !auto_advance && self.audio.telemetry.position_secs() > 3.5 {
            self.seek_audio(0.0);
            self.skip_spring.pos = -48.0;
            self.skip_spring.target = 0.0;
            return;
        }

        if self.shuffled_order.is_empty() {
            self.rebuild_shuffle_order(Some(&cur_path));
        }

        let cur_queue_idx = self
            .current_queue_idx
            .filter(|&i| self.playback_queue.get(i) == Some(&cur_path))
            .or_else(|| self.playback_queue.iter().position(|p| p == &cur_path))
            .unwrap_or(0);
        let order_pos = self
            .shuffled_order
            .iter()
            .position(|&i| i == cur_queue_idx)
            .unwrap_or(0);

        let len = self.shuffled_order.len();
        if len == 0 {
            return;
        }

        let next_order_pos = if forward {
            if order_pos + 1 < len {
                Some(order_pos + 1)
            } else if !auto_advance || self.config.repeat_mode == RepeatMode::All {
                Some(0)
            } else {
                None
            }
        } else if order_pos > 0 {
            Some(order_pos - 1)
        } else {
            Some(len - 1)
        };

        if let Some(pos) = next_order_pos {
            let target_queue_idx = self.shuffled_order[pos];
            if let Some(target_path) = self.playback_queue.get(target_queue_idx).cloned() {
                self.current_queue_idx = Some(target_queue_idx);
                if forward {
                    self.manual_queue_len = self.manual_queue_len.saturating_sub(1);
                }
                self.start_playing_path(&target_path, Some(ctx), skip_dir);
            }
        } else {
            self.audio.stop();
            self.diffuse
                .reset_to_default(self.config.ui_prefs.default_palette);
        }
    }

    fn seek_audio(&mut self, secs: f64) {
        let clamped = secs.max(0.0);
        self.audio.seek(clamped);
        self.lyrics_manual_cooldown = 0.0;
    }

    fn effective_duration(&self) -> f64 {
        let tel_dur = self.audio.telemetry.duration_secs();
        let meta_dur = self
            .current_track
            .as_ref()
            .map(|t| t.duration_secs)
            .unwrap_or(0.0);
        if meta_dur > 0.1 {
            meta_dur.max(tel_dur)
        } else {
            tel_dur
        }
    }

    fn set_fullscreen_safe(&mut self, ctx: &Context, enable: bool, is_maximized: bool) {
        if enable {
            self.pending_max_restore_frames = 0;
            if is_maximized {
                self.restore_maximized_after_fs = true;
                ctx.send_viewport_cmd(ViewportCommand::Maximized(false));
                self.pending_fs_enter_frames = 2;
            } else {
                self.restore_maximized_after_fs = false;
                self.pending_fs_enter_frames = 0;
                ctx.send_viewport_cmd(ViewportCommand::Fullscreen(true));
            }
        } else {
            self.pending_fs_enter_frames = 0;
            ctx.send_viewport_cmd(ViewportCommand::Fullscreen(false));
            if self.restore_maximized_after_fs {
                self.restore_maximized_after_fs = false;
                self.pending_max_restore_frames = 2;
            }
        }
    }

    fn handle_keyboard_shortcuts(&mut self, ctx: &Context, is_fullscreen: bool, is_maximized: bool) {
        if self.pending_confirm.is_some() {
            return;
        }
        // Mouse Side Buttons (XButton1 = Back, XButton2 = Forward) work anywhere in the window!
        let (mouse_back, mouse_fwd) = ctx.input(|i| {
            (
                i.pointer.button_pressed(PointerButton::Extra1),
                i.pointer.button_pressed(PointerButton::Extra2),
            )
        });
        if !self.mini_player_mode {
            if mouse_back {
                self.navigate_history_step(true, ctx);
                return;
            }
            if mouse_fwd {
                self.navigate_history_step(false, ctx);
                return;
            }
        }

        if !self.mini_player_mode && ctx.input(|i| i.modifiers.ctrl && i.key_pressed(Key::F)) {
            if self.center_mode != CenterMode::Library {
                self.switch_center_mode(CenterMode::Library);
            }
            self.search_expanded = true;
            self.focus_search_next_frame = true;
            emit_ui_sfx(ctx, UiSoundKind::SoftTap);
            return;
        }
        if ctx.wants_keyboard_input() {
            return;
        }
        let (alt_back, alt_fwd) = ctx.input(|i| {
            (
                i.modifiers.alt && i.key_pressed(Key::ArrowLeft),
                i.modifiers.alt && i.key_pressed(Key::ArrowRight),
            )
        });
        if !self.mini_player_mode && alt_back {
            self.navigate_history_step(true, ctx);
            return;
        }
        if !self.mini_player_mode && alt_fwd {
            self.navigate_history_step(false, ctx);
            return;
        }
        let (
            k_space,
            k_f11,
            k_esc,
            k_k,
            k_right,
            k_left,
            k_up,
            k_down,
            k_m,
            k_tab,
        ) = ctx.input(|i| {
            (
                i.key_pressed(Key::Space),
                i.key_pressed(Key::F11),
                i.key_pressed(Key::Escape),
                i.key_pressed(Key::K),
                i.key_pressed(Key::ArrowRight),
                i.key_pressed(Key::ArrowLeft),
                i.key_pressed(Key::ArrowUp),
                i.key_pressed(Key::ArrowDown),
                i.key_pressed(Key::M),
                i.key_pressed(Key::Tab),
            )
        });

        if k_space && self.current_track.is_some() {
            self.audio.toggle_pause();
        }
        if k_f11 {
            if self.mini_player_mode {
                self.mini_player_mode = false;
            }
            self.set_fullscreen_safe(ctx, !is_fullscreen, is_maximized);
        }
        if k_esc {
            if is_fullscreen {
                self.set_fullscreen_safe(ctx, false, is_maximized);
            } else if self.center_mode == CenterMode::Karaoke {
                self.switch_center_mode(CenterMode::Library);
            }
        }
        if k_k && !self.mini_player_mode {
            if self.center_mode == CenterMode::Karaoke {
                self.switch_center_mode(CenterMode::Library);
            } else {
                self.switch_center_mode(CenterMode::Karaoke);
            }
        }
        if k_right {
            let target = (self.audio.telemetry.position_secs() + 5.0)
                .min(self.effective_duration().max(5.0));
            self.seek_audio(target);
        }
        if k_left {
            let target = (self.audio.telemetry.position_secs() - 5.0).max(0.0);
            self.seek_audio(target);
        }
        if k_up {
            self.config.volume = (self.config.volume + 0.05).clamp(0.0, 1.0);
            self.audio.set_volume(self.config.volume);
            self.config.save();
        }
        if k_down {
            self.config.volume = (self.config.volume - 0.05).clamp(0.0, 1.0);
            self.audio.set_volume(self.config.volume);
            self.config.save();
        }
        if k_m {
            self.config.muted = !self.config.muted;
            self.audio.set_muted(self.config.muted);
            self.config.save();
        }
        if k_tab && !self.mini_player_mode {
            self.toggle_sidebar();
        }
    }

    fn drain_async_track_and_scan_channels(&mut self, ctx: &Context) -> bool {
        let mut updated = false;

        while let Ok(ev) = self.track_assets_rx.try_recv() {
            match ev {
                TrackAsyncEvent::CoverAndPalette {
                    ticket,
                    cover_rgba,
                    palette,
                } => {
                    if ticket != self.track_load_ticket {
                        continue;
                    }
                    self.current_track_has_cover = cover_rgba.is_some();
                    self.diffuse.set_target_palette(palette);
                    if let Some((w, h, rgba)) = cover_rgba {
                        let img = ColorImage::from_rgba_unmultiplied([w, h], &rgba);
                        self.artwork_texture =
                            Some(ctx.load_texture("track_artwork", img, TextureOptions::LINEAR));
                    } else {
                        self.artwork_texture = None;
                    }
                    updated = true;
                }
                TrackAsyncEvent::LyricsResolved {
                    ticket,
                    track_path,
                    result,
                } => {
                    if let ResolvedLyricsResult::Found(_) = &result {
                        if let Some(t) = self.tracks.iter_mut().find(|t| t.path == track_path) {
                            if !t.has_lrc {
                                t.has_lrc = true;
                                self.cached_visible_key = 0;
                                self.config.cached_tracks = self.tracks.clone();
                                self.config.save_library_cache();
                            }
                        }
                    }
                    if ticket != self.track_load_ticket {
                        continue;
                    }
                    match result {
                        ResolvedLyricsResult::Found(lyrics) => {
                            self.active_lyrics = lyrics;
                            self.lyrics_state = LyricsLoadState::Ready;
                            self.lyrics_line_centers.clear();
                            self.lyrics_scroll_y = 0.0;

                            if self.config.ui_prefs.auto_switch_to_lyrics
                                && !self.active_lyrics.is_empty()
                                && self.active_lyrics.is_synced
                                && self.center_mode != CenterMode::Settings
                                && self.center_mode != CenterMode::Equalizer
                                && self.center_mode != CenterMode::Stats
                                && self.center_mode != CenterMode::Streaming
                                && self.center_mode != CenterMode::YouTubeMusic
                                && self.center_mode != CenterMode::Spotify
                                && self.center_mode != CenterMode::YandexMusic
                                && self.center_mode != CenterMode::Tidal
                                && self.center_mode != CenterMode::Qobuz
                                && self.center_mode != CenterMode::Karaoke
                            {
                                self.switch_center_mode(CenterMode::Lyrics);
                            }
                        }
                        ResolvedLyricsResult::Missing { spicy_network_err } => {
                            if spicy_network_err {
                                error_log::record(
                                    "lyrics.spicy",
                                    "SpicyLyrics network request failed",
                                );
                            }
                            self.active_lyrics = LyricsDocument::default();
                            self.lyrics_state = LyricsLoadState::MissingError { spicy_network_err };
                            self.lyrics_line_centers.clear();
                            self.lyrics_scroll_y = 0.0;
                        }
                    }
                    updated = true;
                }
                TrackAsyncEvent::AutoScanSpicyHit { track_path } => {
                    if let Some(t) = self.tracks.iter_mut().find(|t| t.path == track_path) {
                        if !t.has_lrc {
                            t.has_lrc = true;
                            self.cached_visible_key = 0;
                            self.config.cached_tracks = self.tracks.clone();
                            self.config.save_library_cache();
                            updated = true;
                        }
                    }
                }
                TrackAsyncEvent::UpdateChecked { manual, outcome } => {
                    self.checking_updates = false;
                    let tr = self.config.language.tr();
                    match outcome {
                        UpdateCheckOutcome::UpdateAvailable(info) => {
                            let is_skipped = self.config.skipped_update_tag.as_deref()
                                == Some(info.tag_name.as_str());
                            if manual || !is_skipped {
                                self.update_banner_dismissed = false;
                            }
                            self.update_status_msg = Some((
                                format!("{} v{}", tr.banner_new_version, info.version_clean),
                                false,
                            ));
                            self.available_update = Some(info);
                        }
                        UpdateCheckOutcome::UpToDate(ver) => {
                            self.available_update = None;
                            if manual {
                                self.update_status_msg =
                                    Some((format!("{} (v{ver})", tr.lbl_up_to_date), false));
                            }
                        }
                        UpdateCheckOutcome::Failed => {
                            if manual {
                                error_log::record("updater", "GitHub Releases update check failed");
                                self.update_status_msg =
                                    Some((tr.lbl_update_check_failed.to_string(), true));
                            }
                        }
                    }
                    updated = true;
                }
                TrackAsyncEvent::StreamSearchDone {
                    ticket,
                    append,
                    requested_count,
                    next_continuation,
                    continuation_driven,
                    result,
                } => {
                    if ticket != self.ytm_feed_ticket {
                        continue;
                    }
                    if append {
                        self.ytm_loading_more = false;
                    } else {
                        self.ytm_loading = false;
                    }
                    match result {
                        Ok(list) => {
                            let raw_len = list.len();
                            self.ytm_search_continuation = next_continuation.clone();
                            if !append {
                                let cur_keep = self.current_track.as_ref().and_then(|ct| {
                                    self.ytm_thumb_urls
                                        .get(&ct.path)
                                        .map(|u| (ct.path.clone(), u.clone()))
                                });
                                self.ytm_thumb_urls.clear();
                                if let Some((p, u)) = cur_keep {
                                    self.ytm_thumb_urls.insert(p, u);
                                }
                                for item in &list {
                                    if let Some(ref url) = item.thumbnail_url {
                                        self.ytm_thumb_urls.insert(item.virtual_path(), url.clone());
                                    }
                                }
                                self.ytm_tracks = list;
                                self.ytm_next_start = 1 + raw_len;
                                self.ytm_has_more = if continuation_driven {
                                    self.ytm_search_continuation.is_some()
                                } else {
                                    raw_len >= requested_count
                                };
                                self.ytm_status = None;
                            } else {
                                let prev_last_path =
                                    self.ytm_tracks.last().map(YtMusicTrack::virtual_path);
                                let mut seen: HashSet<String> = self
                                    .ytm_tracks
                                    .iter()
                                    .map(|t| t.video_id.clone())
                                    .collect();
                                let mut added_paths: Vec<PathBuf> = Vec::new();
                                for item in list {
                                    if seen.insert(item.video_id.clone()) {
                                        if let Some(ref url) = item.thumbnail_url {
                                            self.ytm_thumb_urls
                                                .insert(item.virtual_path(), url.clone());
                                        }
                                        added_paths.push(item.virtual_path());
                                        self.ytm_tracks.push(item);
                                    }
                                }
                                self.ytm_next_start += requested_count;
                                self.ytm_has_more = if continuation_driven {
                                    self.ytm_search_continuation.is_some()
                                } else {
                                    raw_len >= requested_count && !added_paths.is_empty()
                                };

                                if !added_paths.is_empty()
                                    && prev_last_path.is_some()
                                    && self.playback_queue.last() == prev_last_path.as_ref()
                                {
                                    self.playback_queue.extend(added_paths);
                                    if self.config.shuffle {
                                        let anchor =
                                            self.current_track.as_ref().map(|t| t.path.clone());
                                        self.rebuild_shuffle_order(anchor.as_ref());
                                    }
                                }
                            }
                        }
                        Err(err) => {
                            error_log::record("ytmusic.search", &err);
                            self.ytm_has_more = false;
                            self.ytm_search_continuation = None;
                            if append {
                                self.action_toast = Some((err, 3.0));
                            } else {
                                self.ytm_status = Some((err, true));
                            }
                        }
                    }
                    updated = true;
                }
                TrackAsyncEvent::StreamUrlResolved { ticket, result } => {
                    if ticket != self.track_load_ticket {
                        continue;
                    }
                    self.ytm_resolving_stream = false;
                    self.spotify_resolving_stream = false;
                    self.ym_state.resolving_stream = false;
                    self.tidal_state.resolving_stream = false;
                    self.qobuz_state.resolving_stream = false;
                    match result {
                        Ok(url) => {
                            self.audio.play(PathBuf::from(url), true);
                            self.ytm_status = None;
                            self.spotify_status = None;
                            self.ym_state.status = None;
                            self.tidal_state.status = None;
                            self.qobuz_state.status = None;
                        }
                        Err(err) => {
                            error_log::record("streaming.playback", &err);
                            self.ytm_status = Some((err.clone(), true));
                            self.spotify_status = Some((err.clone(), true));
                            self.action_toast = Some((err, 3.0));
                        }
                    }
                    updated = true;
                }
                TrackAsyncEvent::YtmAutoDetectDone { result } => {
                    self.ytm_auto_detecting = false;
                    let tr = self.config.language.tr();
                    match result {
                        Ok(browser) => {
                            self.config.ytmusic_auth = YtMusicAuthMode::Browser(browser);
                            self.config.save();
                            let lbl = ytmusic::auth_display_label(&self.config.ytmusic_auth);
                            self.ytm_login_drawer_open = false;
                            self.ytm_login_feedback =
                                Some((format!("{} ({lbl})", tr.stream_status_connected), false));
                        }
                        Err(err) => {
                            error_log::record("ytmusic.auth", &err);
                            self.ytm_login_feedback = Some((err, true));
                        }
                    }
                    updated = true;
                }
                TrackAsyncEvent::StreamToolsChecked {
                    has_ytdlp,
                    has_ffmpeg,
                } => {
                    self.ytm_tools_checking = false;
                    self.ytm_tools_checked = Some((has_ytdlp, has_ffmpeg));
                    updated = true;
                }
                TrackAsyncEvent::SpotifyOAuthDone { result } => {
                    self.spotify_oauth_running = false;
                    let tr = self.config.language.tr();
                    match result {
                        Ok(tokens) => {
                            self.config.spotify.access_token = Some(tokens.access_token);
                            if let Some(rt) = tokens.refresh_token {
                                self.config.spotify.refresh_token = Some(rt);
                            }
                            self.config.spotify.expires_at_unix = tokens.expires_at_unix;
                            if let Some(name) = tokens.display_name {
                                self.config.spotify.connected_user = Some(name);
                            }
                            self.config.save();
                            let who = self
                                .config
                                .spotify
                                .connected_user
                                .clone()
                                .unwrap_or_else(|| "Spotify".to_string());
                            self.spotify_login_feedback =
                                Some((format!("{} ({who})", tr.stream_status_connected), false));
                            self.action_toast =
                                Some((format!("{} ({who})", tr.stream_status_connected), 2.5));
                        }
                        Err(err) => {
                            error_log::record("spotify.auth", &err);
                            self.spotify_login_feedback = Some((err, true));
                        }
                    }
                    updated = true;
                }
                TrackAsyncEvent::SpotifySearchDone {
                    ticket,
                    append,
                    requested_count,
                    has_more,
                    refreshed_tokens,
                    result,
                } => {
                    if let Some(tokens) = refreshed_tokens {
                        self.config.spotify.access_token = Some(tokens.access_token);
                        if let Some(rt) = tokens.refresh_token {
                            self.config.spotify.refresh_token = Some(rt);
                        }
                        self.config.spotify.expires_at_unix = tokens.expires_at_unix;
                        self.config.save();
                    }
                    if ticket != self.spotify_feed_ticket {
                        continue;
                    }
                    if append {
                        self.spotify_loading_more = false;
                    } else {
                        self.spotify_loading = false;
                    }
                    match result {
                        Ok(list) => {
                            let raw_len = list.len();
                            if !append {
                                let cur_keep = self.current_track.as_ref().and_then(|ct| {
                                    spotify::is_spotify_virtual_path(&ct.path).and_then(|_| {
                                        self.ytm_thumb_urls
                                            .get(&ct.path)
                                            .map(|u| (ct.path.clone(), u.clone()))
                                    })
                                });
                                if let Some((p, u)) = cur_keep {
                                    self.ytm_thumb_urls.insert(p, u);
                                }
                                for item in &list {
                                    if let Some(ref url) = item.cover_url {
                                        self.ytm_thumb_urls.insert(item.virtual_path(), url.clone());
                                    }
                                }
                                self.spotify_tracks = list;
                                self.spotify_next_offset = raw_len;
                                self.spotify_has_more = has_more;
                                self.spotify_status = None;
                            } else {
                                let prev_last_path =
                                    self.spotify_tracks.last().map(SpotifyTrack::virtual_path);
                                let mut seen: HashSet<String> = self
                                    .spotify_tracks
                                    .iter()
                                    .map(|t| t.id.clone())
                                    .collect();
                                let mut added_paths: Vec<PathBuf> = Vec::new();
                                for item in list {
                                    if seen.insert(item.id.clone()) {
                                        if let Some(ref url) = item.cover_url {
                                            self.ytm_thumb_urls
                                                .insert(item.virtual_path(), url.clone());
                                        }
                                        added_paths.push(item.virtual_path());
                                        self.spotify_tracks.push(item);
                                    }
                                }
                                self.spotify_next_offset += requested_count.max(raw_len);
                                self.spotify_has_more = has_more && !added_paths.is_empty();

                                if !added_paths.is_empty()
                                    && prev_last_path.is_some()
                                    && self.playback_queue.last() == prev_last_path.as_ref()
                                {
                                    self.playback_queue.extend(added_paths);
                                    if self.config.shuffle {
                                        let anchor =
                                            self.current_track.as_ref().map(|t| t.path.clone());
                                        self.rebuild_shuffle_order(anchor.as_ref());
                                    }
                                }
                            }
                        }
                        Err(err) => {
                            error_log::record("spotify.search", &err);
                            self.spotify_has_more = false;
                            if append {
                                self.action_toast = Some((err, 3.0));
                            } else {
                                self.spotify_status = Some((err, true));
                            }
                        }
                    }
                    updated = true;
                }
                TrackAsyncEvent::ProviderAuthDone { provider, result } => {
                    self.provider_state_mut(provider).auth_busy = false;
                    let tr = self.config.language.tr();
                    match result {
                        Ok(outcome) => {
                            let who = match outcome {
                                ProviderAuthOutcome::Yandex { uid, display_name } => {
                                    self.config.yandex_music.uid = Some(uid);
                                    self.config.yandex_music.connected_user =
                                        Some(display_name.clone());
                                    display_name
                                }
                                ProviderAuthOutcome::Tidal {
                                    access_token,
                                    refresh_token,
                                    user_id,
                                    country_code,
                                    display_name,
                                } => {
                                    self.config.tidal.access_token = access_token.clone();
                                    self.tidal_token_input = access_token;
                                    self.config.tidal.refresh_token = refresh_token;
                                    self.config.tidal.user_id = Some(user_id);
                                    self.config.tidal.country_code = country_code;
                                    self.config.tidal.connected_user = Some(display_name.clone());
                                    display_name
                                }
                                ProviderAuthOutcome::Qobuz {
                                    user_auth_token,
                                    display_name,
                                } => {
                                    self.config.qobuz.user_auth_token = user_auth_token;
                                    self.config.qobuz.connected_user = Some(display_name.clone());
                                    self.qobuz_pw_input.clear();
                                    display_name
                                }
                            };
                            self.config.save();
                            let msg = format!("{} ({who})", tr.stream_status_connected);
                            let st = self.provider_state_mut(provider);
                            st.auth_drawer_open = false;
                            st.auth_feedback = Some((msg.clone(), false));
                            self.action_toast = Some((msg, 2.5));
                        }
                        Err(err) => {
                            let prov_tag = format!("{provider:?}").to_lowercase();
                            error_log::record(&format!("{prov_tag}.auth"), &err);
                            self.provider_state_mut(provider).auth_feedback = Some((err, true));
                        }
                    }
                    updated = true;
                }
                TrackAsyncEvent::ProviderSearchDone {
                    provider,
                    ticket,
                    append,
                    requested_count,
                    has_more,
                    result,
                } => {
                    if ticket != self.provider_state_ref(provider).feed_ticket {
                        continue;
                    }
                    {
                        let st = self.provider_state_mut(provider);
                        if append {
                            st.loading_more = false;
                        } else {
                            st.loading = false;
                        }
                    }
                    match result {
                        Ok(list) => {
                            let raw_len = list.len();
                            for item in &list {
                                if let Some(ref url) = item.cover_url {
                                    self.ytm_thumb_urls.insert(item.virtual_path(), url.clone());
                                }
                            }
                            if !append {
                                let st = self.provider_state_mut(provider);
                                st.tracks = list;
                                st.next_offset = raw_len;
                                st.has_more = has_more;
                                st.status = None;
                            } else {
                                let prev_last_path = self
                                    .provider_state_ref(provider)
                                    .tracks
                                    .last()
                                    .map(ProviderTrack::virtual_path);
                                let mut seen: HashSet<String> = self
                                    .provider_state_ref(provider)
                                    .tracks
                                    .iter()
                                    .map(|t| t.id.clone())
                                    .collect();
                                let mut added_paths = Vec::new();
                                {
                                    let st = self.provider_state_mut(provider);
                                    for item in list {
                                        if seen.insert(item.id.clone()) {
                                            added_paths.push(item.virtual_path());
                                            st.tracks.push(item);
                                        }
                                    }
                                    st.next_offset += requested_count.max(raw_len);
                                    st.has_more = has_more && !added_paths.is_empty();
                                }
                                if !added_paths.is_empty()
                                    && prev_last_path.is_some()
                                    && self.playback_queue.last() == prev_last_path.as_ref()
                                {
                                    self.playback_queue.extend(added_paths);
                                    if self.config.shuffle {
                                        let anchor =
                                            self.current_track.as_ref().map(|t| t.path.clone());
                                        self.rebuild_shuffle_order(anchor.as_ref());
                                    }
                                }
                            }
                        }
                        Err(err) => {
                            let prov_tag = format!("{provider:?}").to_lowercase();
                            error_log::record(&format!("{prov_tag}.search"), &err);
                            self.provider_state_mut(provider).has_more = false;
                            if append {
                                self.action_toast = Some((err, 3.0));
                            } else {
                                self.provider_state_mut(provider).status = Some((err, true));
                            }
                        }
                    }
                    updated = true;
                }
                TrackAsyncEvent::ErrorReportSent { result } => {
                    self.error_report_sending = false;
                    let tr = self.config.language.tr();
                    match result {
                        Ok(()) => {
                            self.action_toast = Some((tr.toast_log_sent.to_string(), 2.8));
                        }
                        Err(err) => {
                            let short: String = err.chars().take(110).collect();
                            self.action_toast = Some((short, 3.5));
                        }
                    }
                    updated = true;
                }
                TrackAsyncEvent::StreamAlbumSaved {
                    playlist_id,
                    album_name,
                    result,
                } => {
                    let tr = self.config.language.tr();
                    match result {
                        Ok(items) => {
                            self.save_stream_tracks_to_playlist(
                                Some(playlist_id),
                                items,
                                tr.toast_album_saved,
                                ctx,
                            );
                        }
                        Err(err) => {
                            error_log::record("stream.save_album", &err);
                            self.action_toast =
                                Some((format!("{}: {}", album_name, err), 3.2));
                        }
                    }
                    updated = true;
                }
            }
        }

        while let Ok(decoded) = self.thumb_res_rx.try_recv() {
            self.pending_thumbs.remove(&decoded.path);
            let tex_opt = decoded.rgba.map(|(w, h, rgba)| {
                let ci = ColorImage::from_rgba_unmultiplied([w, h], &rgba);
                ctx.load_texture(
                    format!("thumb_{}", self.tile_thumbs.len()),
                    ci,
                    TextureOptions::LINEAR,
                )
            });
            self.tile_thumbs.insert(decoded.path, tex_opt);
            updated = true;
        }

        let mut finished_scan = false;
        if let Some(ref rx) = self.scan_rx {
            while let Ok(ev) = rx.try_recv() {
                match ev {
                    ScanEvent::Progress { scanned, .. } => {
                        self.scan_status = Some(format!("{scanned}"));
                    }
                    ScanEvent::Finished(mut scanned_tracks) => {
                        for t in &mut scanned_tracks {
                            if self.config.custom_lrc_overrides.contains_key(&t.path) {
                                t.has_lrc = true;
                            }
                        }
                        self.tracks = scanned_tracks;
                        self.cached_visible_key = 0;
                        self.config.cached_tracks = self.tracks.clone();
                        self.config.save();
                        self.config.save_library_cache();
                        finished_scan = true;
                        updated = true;
                    }
                }
            }
        }
        if finished_scan {
            self.scan_rx = None;
            self.scan_status = None;
            self.spawn_spicy_library_autoscanner(Some(ctx));
        }

        if self.audio.telemetry.take_finished() {
            self.step_track(true, true, ctx);
            updated = true;
        }
        let now_t = ctx.input(|i| i.time);
        self.sync_discord_presence(false, now_t);

        updated
    }

    fn handle_taskbar_buttons(&mut self, ctx: &Context) {
        while let Some(act) = take_taskbar_action() {
            match act {
                TaskbarAction::ToggleFavorite => {
                    if let Some(path) = self.current_track.as_ref().map(|t| t.path.clone()) {
                        self.toggle_favorite_path(&path);
                    }
                }
                TaskbarAction::Prev => {
                    self.step_track(false, false, ctx);
                }
                TaskbarAction::PlayPause => {
                    if self.current_track.is_some() {
                        self.audio.toggle_pause();
                    } else {
                        self.step_track(true, false, ctx);
                    }
                }
                TaskbarAction::Next => {
                    self.step_track(true, false, ctx);
                }
                TaskbarAction::Play => {
                    if self.current_track.is_some() {
                        if !self.audio.telemetry.is_playing() {
                            self.audio.toggle_pause();
                        }
                    } else {
                        self.step_track(true, false, ctx);
                    }
                }
                TaskbarAction::Pause => {
                    if self.current_track.is_some() && self.audio.telemetry.is_playing() {
                        self.audio.toggle_pause();
                    }
                }
                TaskbarAction::Stop => {
                    self.audio.stop();
                }
            }
        }
    }

    fn sync_taskbar_and_smtc(&mut self, frame: &eframe::Frame, ctx: &Context) {
        let cur_is_fav = self
            .current_track
            .as_ref()
            .map(|t| self.config.is_favorite(&t.path))
            .unwrap_or(false);
        let (title, artist) = self
            .current_track
            .as_ref()
            .map(|t| (t.title.as_str(), t.artist.as_str()))
            .unwrap_or(("VOID", ""));
        self.taskbar.sync(
            frame,
            ctx,
            self.current_track.is_some(),
            self.audio.telemetry.is_playing(),
            cur_is_fav,
            self.config.language == Language::Ru,
            title,
            artist,
        );
    }

    fn poll_background_events(&mut self, ctx: &Context, dt: f32) -> bool {
        let mut animating = self.drain_async_track_and_scan_channels(ctx);

        animating |= self.sidebar_spring.step(dt);
        animating |= self.top_pill_spring.step(dt);
        animating |= self.sidebar_pill_spring.step(dt);
        animating |= self.sort_pill_x_spring.step(dt);
        animating |= self.sort_pill_w_spring.step(dt);
        animating |= self.view_mode_pill_spring.step(dt);
        animating |= self.stream_view_mode_spring.step(dt);
        animating |= self.skip_spring.step(dt);
        animating |= self.view_slide_spring.step(dt);
        for (i, sp) in self.eq_springs.iter_mut().enumerate() {
            sp.target = self.config.eq_bands_db[i];
            animating |= sp.step(dt);
        }
        self.cover_lift_spring.target = if self.config.cover_dock_lifted { 1.0 } else { 0.0 };
        animating |= self.cover_lift_spring.step(dt);
        self.mini_flip_spring.target = if self.mini_show_lyrics { 1.0 } else { 0.0 };
        animating |= self.mini_flip_spring.step(dt);
        if self.mini_vol_hud_timer > 0.0 {
            self.mini_vol_hud_timer = (self.mini_vol_hud_timer - dt).max(0.0);
            animating = true;
        }
        if let Some((_, ref mut rem)) = self.action_toast {
            *rem -= dt;
            if *rem <= 0.0 {
                self.action_toast = None;
            } else {
                animating = true;
            }
        }

        // Fullscreen 3-second inactivity auto-hide for non-essential menus!
        let is_fs_now = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
        let user_active = ctx.input(|i| {
            i.pointer.delta().length_sq() > 0.25
                || i.pointer.any_down()
                || i.pointer.any_pressed()
                || i.raw_scroll_delta.length_sq() > 0.20
                || !i.keys_down.is_empty()
        }) || ctx.wants_keyboard_input()
            || self.dragging_track.is_some();
        if !is_fs_now || user_active {
            self.fullscreen_idle_secs = 0.0;
        } else {
            self.fullscreen_idle_secs = (self.fullscreen_idle_secs + dt).min(60.0);
            if self.fullscreen_idle_secs < 3.15 {
                animating = true;
            }
        }
        let hide_fs_chrome = is_fs_now && self.fullscreen_idle_secs >= 3.0;
        self.fs_chrome_spring.target = if hide_fs_chrome { 0.0 } else { 1.0 };
        animating |= self.fs_chrome_spring.step(dt);

        // Mini-Player inactivity auto-hide: hides buttons/timeline when pointer leaves or stays still!
        if self.mini_player_mode {
            let ptr_inside = ctx.input(|i| i.pointer.hover_pos().is_some());
            let ptr_moved = ctx.input(|i| {
                i.pointer.delta().length_sq() > 0.20
                    || i.pointer.any_down()
                    || i.pointer.any_pressed()
                    || i.raw_scroll_delta.length_sq() > 0.20
            });
            if ptr_moved {
                self.mini_idle_secs = 0.0;
            } else if !ptr_inside {
                self.mini_idle_secs = (self.mini_idle_secs + dt * 2.4).min(30.0);
            } else {
                self.mini_idle_secs = (self.mini_idle_secs + dt).min(30.0);
            }
            if self.mini_idle_secs < 2.35 {
                animating = true;
            }
            let hide_mini_ui = self.mini_idle_secs >= 2.2;
            self.mini_chrome_spring.target = if hide_mini_ui { 0.0 } else { 1.0 };
            animating |= self.mini_chrome_spring.step(dt);
        } else {
            self.mini_idle_secs = 0.0;
            self.mini_chrome_spring.pos = 1.0;
            self.mini_chrome_spring.target = 1.0;
        }

        let ultra = self.is_ultra_perf();
        if !ultra && self.config.ui_prefs.enable_dynamic_cover_border && self.current_track.is_some()
        {
            animating = true;
        }

        if !self.skip_spring.is_moving() {
            self.outgoing_ghost = None;
        }
        if self.lyrics_manual_cooldown > 0.0 {
            self.lyrics_manual_cooldown = (self.lyrics_manual_cooldown - dt).max(0.0);
        }

        if !ultra {
            let p = &self.config.ui_prefs;
            let need_fft = !p.adaptive_fps
                || p.enable_live_visualizer
                || p.audio_reactive_bg
                || p.enable_dynamic_cover_border
                || p.enable_bloom;
            if need_fft {
                let is_sound_live = self.audio.telemetry.is_playing() && !self.config.muted;
                let out_sr = self.audio.telemetry.output_sample_rate();
                self.spectrum.update(out_sr, is_sound_live);
            }
        }

        let custom_bg = if !ultra && self.config.ui_prefs.enable_custom_bg {
            self.config.ui_prefs.custom_background_path.clone()
        } else {
            None
        };
        self.diffuse
            .sync_custom_background(ctx, custom_bg.as_deref());

        if !ultra {
            let bass_e = self.spectrum.bass_energy();
            let rms_e = self.audio.telemetry.live_rms();
            let p = &self.config.ui_prefs;
            let params = DiffuseUpdateParams {
                fluid_enabled: p.dynamic_cover_theme,
                fluid_scale: p.fluid_scale,
                speed_min: p.fluid_speed_min,
                speed_max: p.fluid_speed_max,
                graphics_mode: p.graphics_mode,
                live_beats_enabled: p.audio_reactive_bg,
                live_beats_strength: p.audio_react_strength,
                preserve_after_pause: p.preserve_after_pause,
                default_palette: p.default_palette,
                lock_default_palette: p.lock_default_palette,
                performance_mode: p.performance_mode,
                is_playing: self.audio.telemetry.is_playing(),
                has_track: self.current_track.is_some(),
                track_has_cover: self.current_track_has_cover,
            };
            animating |= self.diffuse.update(ctx, dt, bass_e, rms_e, &params);
        }

        animating
    }

    fn tick_listening_stats(&mut self) {
        if self.screenshot_rig.is_some() {
            return;
        }
        let now = std::time::Instant::now();
        let delta = self
            .stats_last_tick
            .map(|prev| now.saturating_duration_since(prev).as_secs_f64())
            .unwrap_or(0.0)
            .clamp(0.0, 1.5);
        self.stats_last_tick = Some(now);

        if delta <= 0.0 || !self.audio.telemetry.is_playing() {
            return;
        }
        let Some(track) = self.current_track.clone() else {
            return;
        };

        if self.stats_session_track.as_ref() != Some(&track.path) {
            self.stats_session_track = Some(track.path.clone());
            self.stats_session_accum_secs = 0.0;
            self.stats_session_counted = false;
        }

        self.stats_session_accum_secs += delta;
        let threshold = if track.duration_secs > 1.0 {
            (track.duration_secs * 0.35).clamp(5.0, 20.0)
        } else {
            15.0
        };
        let mut newly_counted = false;
        if !self.stats_session_counted && self.stats_session_accum_secs >= threshold {
            self.stats_session_counted = true;
            newly_counted = true;
        }

        self.stats.record_listen_delta(&track, delta, newly_counted);
        self.stats_dirty = true;
        self.stats_save_timer += delta as f32;
        if newly_counted || self.stats_save_timer >= 25.0 {
            self.stats.save();
            self.stats_dirty = false;
            self.stats_save_timer = 0.0;
        }
    }
}

impl eframe::App for VoidHiFiApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 0.0]
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if self.screenshot_rig.is_none() {
            // Guarantee all settings, EQ, volume, favorites, and compartment layout save on exit!
            self.config.save();
            if self.stats_dirty {
                self.stats.save();
            }
        }
    }

    fn update(&mut self, ctx: &Context, frame: &mut eframe::Frame) {
        if self.step_screenshot_showcase(ctx) {
            return;
        }
        self.tick_listening_stats();
        self.handle_taskbar_buttons(ctx);
        self.sync_taskbar_and_smtc(frame, ctx);

        // ULTRA-LOW-POWER MINIMIZED MODE (~0.0% CPU while playing Lossless audio in background!)
        let screen_rect = ctx.screen_rect();
        let is_minimized = ctx.input(|i| i.viewport().minimized.unwrap_or(false))
            || screen_rect.width() < 20.0
            || screen_rect.height() < 20.0;
        if is_minimized {
            self.drain_async_track_and_scan_channels(ctx);
            self.sync_taskbar_and_smtc(frame, ctx);
            ctx.request_repaint_after(Duration::from_millis(400));
            return;
        }

        if self.applied_always_on_top != Some(self.config.always_on_top) {
            self.applied_always_on_top = Some(self.config.always_on_top);
            ctx.send_viewport_cmd(ViewportCommand::WindowLevel(if self.config.always_on_top {
                egui::WindowLevel::AlwaysOnTop
            } else {
                egui::WindowLevel::Normal
            }));
        }

        let native = *self
            .native_ppp
            .get_or_insert_with(|| ctx.native_pixels_per_point().unwrap_or(1.0));
        let eff_scale = if self.config.ui_scale_enabled {
            self.config.ui_scale
        } else {
            1.0
        };
        let desired_ppp = (native * eff_scale).clamp(0.70, 2.75);
        if (ctx.pixels_per_point() - desired_ppp).abs() > 0.01 {
            ctx.set_pixels_per_point(desired_ppp);
        }

        let now = ctx.input(|i| i.time);
        let dt = if self.last_frame_time > 0.0 {
            (now - self.last_frame_time).clamp(0.001, 0.04) as f32
        } else {
            0.016
        };
        self.last_frame_time = now;

        let is_fullscreen = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
        let is_maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
        let is_expanded_win = is_fullscreen || is_maximized;

        if self.pending_fs_enter_frames > 0 {
            self.pending_fs_enter_frames -= 1;
            if self.pending_fs_enter_frames == 0 {
                ctx.send_viewport_cmd(ViewportCommand::Fullscreen(true));
            }
            ctx.request_repaint();
        }
        if self.pending_max_restore_frames > 0 {
            self.pending_max_restore_frames -= 1;
            if self.pending_max_restore_frames == 0 {
                ctx.send_viewport_cmd(ViewportCommand::Maximized(true));
            }
            ctx.request_repaint();
        }

        let mut needs_fast_repaint = self.poll_background_events(ctx, dt);
        if self.screenshot_rig.is_some() {
            self.inject_showcase_spectrum();
        }
        self.handle_keyboard_shortcuts(ctx, is_fullscreen, is_maximized);

        handle_frameless_window_resize(ctx, screen_rect, is_expanded_win);

        let outer_pad = if is_expanded_win { 0.0 } else { 4.0 };
        let shell_rect = screen_rect.shrink(outer_pad);
        let shell_rounding = if is_expanded_win { 0 } else { 22 };
        let accent = self.current_accent();

        if !self.mini_player_mode {
            let scroll_dy = ctx.input(|i| i.raw_scroll_delta.y);
            if scroll_dy.abs() > 1.5 {
                emit_scroll_tick(ctx, scroll_dy);
            }
        }

        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ctx, |ui| {
                let root_painter = ui.painter();
                root_painter.rect_filled(shell_rect, CornerRadius::same(shell_rounding), BG_SHELL);

                let ultra = self.is_ultra_perf();
                let use_diffuse = !ultra && self.config.ui_prefs.dynamic_cover_theme;
                let use_custom = !ultra
                    && self.config.ui_prefs.enable_custom_bg
                    && self.config.ui_prefs.custom_background_path.is_some();
                self.diffuse.paint_background(
                    root_painter,
                    shell_rect,
                    shell_rounding as f32,
                    use_diffuse,
                    use_custom,
                    self.config.ui_prefs.custom_bg_dim,
                );

                if !ultra && self.config.ui_prefs.enable_starfield {
                    let clip_painter = ui.painter_at(shell_rect.shrink(1.0));
                    let pointer_pos = ctx.input(|i| i.pointer.latest_pos());
                    needs_fast_repaint |= self.starfield.update_and_paint(
                        &clip_painter,
                        shell_rect,
                        pointer_pos,
                        now,
                        self.audio.telemetry.live_rms(),
                        self.config.ui_prefs.starfield_intensity,
                        accent,
                    );
                }

                root_painter.rect_stroke(
                    shell_rect,
                    CornerRadius::same(shell_rounding),
                    Stroke::new(1.0_f32, BORDER_SOFT),
                    egui::StrokeKind::Inside,
                );

                // SQUARE POCKET MP3 PLAYER MODE!
                if self.mini_player_mode && !is_expanded_win {
                    self.draw_square_mp3_player(
                        ui,
                        ctx,
                        shell_rect,
                        now,
                        is_fullscreen,
                        is_maximized,
                    );
                    return;
                }

                let compact = !is_expanded_win || screen_rect.width() < 1080.0;
                let h_pad = if compact { 10.0 } else { 16.0 };

                // RESIZABLE & MOVABLE COMPARTMENTS (+ 3s Fullscreen Auto-Hide)!
                self.config.layout.sanitize();
                let fs_vis = if is_fullscreen {
                    self.fs_chrome_spring.pos.clamp(0.0, 1.0)
                } else {
                    1.0
                };
                let max_top_h = (shell_rect.height() * 0.20).clamp(38.0, 76.0);
                let raw_top_h = self.config.layout.top_bar_height.clamp(38.0, max_top_h);
                let top_h = raw_top_h * fs_vis;
                let custom_art_s = self.config.ui_prefs.deck_cover_size.clamp(28.0, 116.0);
                let min_deck_for_art = if custom_art_s > 44.0 {
                    (custom_art_s + 18.0).max(74.0)
                } else {
                    74.0
                };
                let max_deck_h =
                    (shell_rect.height() - raw_top_h - 150.0).clamp(min_deck_for_art, 184.0);
                let raw_deck_h = self
                    .config
                    .layout
                    .bottom_deck_height
                    .max(min_deck_for_art)
                    .clamp(74.0, max_deck_h);
                let auto_hide_stage_chrome = is_fullscreen
                    && matches!(self.center_mode, CenterMode::Lyrics | CenterMode::NowPlaying);
                let deck_vis = if auto_hide_stage_chrome { fs_vis } else { 1.0 };
                let deck_h = raw_deck_h * deck_vis;
                let deck_on_top = self.config.layout.deck_on_top;
                let sidebar_on_right = self.config.layout.sidebar_on_right;
                let in_karaoke = self.center_mode == CenterMode::Karaoke;

                let top_rect = Rect::from_min_max(
                    shell_rect.min,
                    Pos2::new(shell_rect.right(), shell_rect.top() + top_h),
                );
                let (deck_rect, mid_rect) = if in_karaoke {
                    let mr = Rect::from_min_max(
                        Pos2::new(shell_rect.left(), top_rect.bottom()),
                        shell_rect.max,
                    );
                    (Rect::NOTHING, mr)
                } else if deck_on_top {
                    let dr = Rect::from_min_max(
                        Pos2::new(shell_rect.left(), top_rect.bottom()),
                        Pos2::new(shell_rect.right(), top_rect.bottom() + deck_h),
                    );
                    let mr = Rect::from_min_max(
                        Pos2::new(shell_rect.left(), dr.bottom()),
                        shell_rect.max,
                    );
                    (dr, mr)
                } else {
                    let dr = Rect::from_min_max(
                        Pos2::new(shell_rect.left(), shell_rect.bottom() - deck_h),
                        shell_rect.max,
                    );
                    let mr = Rect::from_min_max(
                        Pos2::new(shell_rect.left(), top_rect.bottom()),
                        Pos2::new(shell_rect.right(), dr.top()),
                    );
                    (dr, mr)
                };

                // 1. Top Bar (glides away smoothly after 3s idle in Fullscreen!)
                if fs_vis > 0.04 {
                    let anim_top = Rect::from_min_size(
                        Pos2::new(
                            shell_rect.left(),
                            shell_rect.top() - (1.0 - fs_vis) * raw_top_h,
                        ),
                        Vec2::new(shell_rect.width(), raw_top_h),
                    );
                    let mut top_ui = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(anim_top.shrink2(Vec2::new(h_pad, 4.0)))
                            .layout(Layout::left_to_right(Align::Center)),
                    );
                    top_ui.set_clip_rect(top_rect);
                    self.draw_integrated_top_bar(
                        &mut top_ui,
                        ctx,
                        is_maximized,
                        is_fullscreen,
                        compact,
                    );
                }

                // Full 0% .. 100% panel opacity range!
                let op = self.config.ui_prefs.panel_opacity.clamp(0.0, 1.0);
                let panel_alpha = (op * 252.0).round() as u8;
                let panel_border = Color32::from_rgba_unmultiplied(
                    255,
                    255,
                    255,
                    if op <= 0.015 {
                        0
                    } else {
                        (10.0 + op * 18.0).round() as u8
                    },
                );
                let blur_amt = self.current_blur_amt();

                if in_karaoke {
                    let karaoke_base = Rect::from_min_max(
                        Pos2::new(mid_rect.left() + h_pad, mid_rect.top() + 4.0),
                        Pos2::new(mid_rect.right() - h_pad, mid_rect.bottom() - 10.0),
                    );
                    needs_fast_repaint |= self.draw_karaoke_split_stage(
                        ui,
                        ctx,
                        karaoke_base,
                        now,
                        dt,
                        compact,
                        panel_alpha,
                        panel_border,
                        use_diffuse,
                        fs_vis,
                    );
                    return;
                }

                // 2. Sidebar (movable Left <-> Right, resizable width; auto-opens during track drag!)
                let sb_force_drag = if self.dragging_track.is_some() {
                    1.0
                } else {
                    self.sidebar_spring.pos.clamp(0.0, 1.0)
                };
                let drawer_t = sb_force_drag * deck_vis;
                let max_sb_w = (mid_rect.width() - 260.0).clamp(148.0, 420.0);
                let drawer_full_w = self.config.layout.sidebar_width.clamp(148.0, max_sb_w);
                let drawer_space = drawer_full_w * drawer_t;

                if drawer_t > 0.005 {
                    let drawer_margin = if compact { 6.0 } else { 10.0 };
                    let (drawer_card_rect, clip_area, vel) = if !sidebar_on_right {
                        let slide_x = -(1.0 - drawer_t) * (drawer_full_w + 16.0);
                        let card = Rect::from_min_size(
                            Pos2::new(
                                mid_rect.left() + drawer_margin + slide_x,
                                mid_rect.top() + 2.0,
                            ),
                            Vec2::new(
                                drawer_full_w - drawer_margin,
                                (mid_rect.height() - 6.0).max(80.0),
                            ),
                        );
                        let clip = Rect::from_min_max(
                            mid_rect.min,
                            Pos2::new(mid_rect.left() + drawer_space + 12.0, mid_rect.bottom()),
                        );
                        (card, clip, Vec2::new(self.sidebar_spring.vel * drawer_full_w, 0.0))
                    } else {
                        let slide_x = (1.0 - drawer_t) * (drawer_full_w + 16.0);
                        let card_w = drawer_full_w - drawer_margin;
                        let card = Rect::from_min_size(
                            Pos2::new(
                                mid_rect.right() - drawer_margin - card_w + slide_x,
                                mid_rect.top() + 2.0,
                            ),
                            Vec2::new(card_w, (mid_rect.height() - 6.0).max(80.0)),
                        );
                        let clip = Rect::from_min_max(
                            Pos2::new(mid_rect.right() - drawer_space - 12.0, mid_rect.top()),
                            mid_rect.max,
                        );
                        (card, clip, Vec2::new(-self.sidebar_spring.vel * drawer_full_w, 0.0))
                    };

                    let drawer_painter = ui.painter_at(clip_area);
                    let s = if use_diffuse {
                        self.diffuse.current_palette.surface_tint(14, 0.15)
                    } else {
                        Color32::from_rgb(14, 14, 17)
                    };
                    let tinted_drawer =
                        Color32::from_rgba_unmultiplied(s.r(), s.g(), s.b(), panel_alpha);

                    if panel_alpha > 0 {
                        draw_motion_blurred_rect(
                            &drawer_painter,
                            drawer_card_rect,
                            15,
                            tinted_drawer,
                            Stroke::new(1.0_f32, panel_border),
                            vel,
                            blur_amt,
                        );
                    }

                    // Top drag grip on Sidebar card: drag across window center to dock Left <-> Right!
                    let sb_grip_rect = Rect::from_center_size(
                        Pos2::new(drawer_card_rect.center().x, drawer_card_rect.top() + 5.5),
                        Vec2::new(38.0, 9.0),
                    );
                    let sb_grip_resp = ui
                        .interact(
                            sb_grip_rect,
                            ui.id().with("sb_dock_move_grip"),
                            Sense::click_and_drag(),
                        )
                        .on_hover_cursor(CursorIcon::Grab);
                    paint_compartment_grip(
                        &drawer_painter,
                        sb_grip_rect.center(),
                        true,
                        sb_grip_resp.hovered() || sb_grip_resp.dragged(),
                        accent,
                    );
                    if sb_grip_resp.dragged() {
                        if let Some(pos) = ctx.input(|i| i.pointer.latest_pos()) {
                            let want_right = pos.x > shell_rect.center().x;
                            if self.config.layout.sidebar_on_right != want_right {
                                self.config.layout.sidebar_on_right = want_right;
                                emit_ui_sfx(ctx, UiSoundKind::TabSwitch);
                                self.config.save();
                            }
                        }
                    }
                    self.compartment_context_menu(&sb_grip_resp);

                    let pad_in = if compact { 8.0 } else { 11.0 };
                    let sb_inner = Rect::from_min_max(
                        Pos2::new(
                            drawer_card_rect.left() + pad_in,
                            drawer_card_rect.top() + 10.0,
                        ),
                        Pos2::new(
                            drawer_card_rect.right() - pad_in,
                            drawer_card_rect.bottom() - pad_in,
                        ),
                    );
                    let mut drawer_ui = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(sb_inner)
                            .layout(Layout::top_down(Align::Min)),
                    );
                    drawer_ui.set_clip_rect(clip_area.intersect(drawer_card_rect.shrink(2.0)));
                    self.draw_redesigned_sidebar(&mut drawer_ui, compact);
                }

                // 3. Center Stage
                let stage_base = if !sidebar_on_right {
                    Rect::from_min_max(
                        Pos2::new(mid_rect.left() + drawer_space + h_pad, mid_rect.top() + 2.0),
                        Pos2::new(mid_rect.right() - h_pad, mid_rect.bottom() - 4.0),
                    )
                } else {
                    Rect::from_min_max(
                        Pos2::new(mid_rect.left() + h_pad, mid_rect.top() + 2.0),
                        Pos2::new(
                            mid_rect.right() - drawer_space - h_pad,
                            mid_rect.bottom() - 4.0,
                        ),
                    )
                };
                let view_dx = self.view_slide_spring.pos;
                let view_vx = self.view_slide_spring.vel;
                let stage_rect = stage_base.translate(Vec2::new(view_dx, 0.0));

                let bg_lum = if use_diffuse || use_custom {
                    self.diffuse.live_bg_luminance
                } else {
                    0.05
                };
                if self.config.ui_prefs.legibility_scrim && (use_diffuse || use_custom) {
                    let need = ((bg_lum - 0.12) / 0.45).clamp(0.0, 1.0);
                    let a = (need
                        * 205.0
                        * self.config.ui_prefs.legibility_strength.clamp(0.0, 1.0))
                        as u8;
                    if a > 3 {
                        ui.painter().rect_filled(
                            stage_base.expand2(Vec2::new(h_pad * 0.5, 2.0)),
                            CornerRadius::same(16),
                            Color32::from_rgba_unmultiplied(8, 8, 11, a),
                        );
                    }
                }

                let mut stage_ui = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(stage_rect)
                        .layout(Layout::top_down(Align::Min)),
                );
                stage_ui.set_clip_rect(stage_base);

                match self.center_mode {
                    CenterMode::Library => {
                        self.draw_library_workspace(&mut stage_ui, ctx, compact);
                    }
                    CenterMode::Lyrics | CenterMode::Karaoke => {
                        needs_fast_repaint |=
                            self.draw_centered_lyrics_stage(&mut stage_ui, dt, compact);
                    }
                    CenterMode::NowPlaying => {
                        self.draw_now_playing_stage(&mut stage_ui, view_vx, compact);
                    }
                    CenterMode::Settings => self.draw_settings_stage(&mut stage_ui, ctx),
                    CenterMode::Equalizer => self.draw_equalizer_stage(&mut stage_ui, compact),
                    CenterMode::Stats => self.draw_stats_stage(&mut stage_ui, ctx, compact),
                    CenterMode::Streaming => self.draw_streaming_hub_stage(&mut stage_ui, ctx, compact),
                    CenterMode::YouTubeMusic => self.draw_ytmusic_stage(&mut stage_ui, ctx, compact),
                    CenterMode::Spotify => self.draw_spotify_stage(&mut stage_ui, ctx, compact),
                    CenterMode::YandexMusic => {
                        self.draw_provider_stage(StreamProvider::YandexMusic, &mut stage_ui, ctx, compact)
                    }
                    CenterMode::Tidal => {
                        self.draw_provider_stage(StreamProvider::Tidal, &mut stage_ui, ctx, compact)
                    }
                    CenterMode::Qobuz => {
                        self.draw_provider_stage(StreamProvider::Qobuz, &mut stage_ui, ctx, compact)
                    }
                }

                // 4. Player Deck (movable Bottom <-> Top, resizable height)
                if deck_vis > 0.04 && deck_rect.height() > 14.0 {
                    let anim_deck_rect = if deck_on_top {
                        Rect::from_min_size(
                            Pos2::new(
                                shell_rect.left(),
                                top_rect.bottom() - (1.0 - deck_vis) * raw_deck_h,
                            ),
                            Vec2::new(shell_rect.width(), raw_deck_h),
                        )
                    } else {
                        Rect::from_min_size(
                            Pos2::new(
                                shell_rect.left(),
                                shell_rect.bottom() - raw_deck_h * deck_vis,
                            ),
                            Vec2::new(shell_rect.width(), raw_deck_h),
                        )
                    };
                    let deck_clip = deck_rect.intersect(shell_rect);
                    let deck_card =
                        anim_deck_rect.shrink2(Vec2::new(if compact { 6.0 } else { 10.0 }, 3.5));
                    let ds = if use_diffuse {
                        self.diffuse.current_palette.surface_tint(12, 0.16)
                    } else {
                        Color32::from_rgb(12, 12, 15)
                    };
                    let tinted_deck =
                        Color32::from_rgba_unmultiplied(ds.r(), ds.g(), ds.b(), panel_alpha);
                    let deck_bg_painter = ui.painter_at(deck_clip);
                    if panel_alpha > 0 {
                        deck_bg_painter.rect_filled(deck_card, CornerRadius::same(15), tinted_deck);
                        deck_bg_painter.rect_stroke(
                            deck_card,
                            CornerRadius::same(15),
                            Stroke::new(1.0_f32, panel_border),
                            egui::StrokeKind::Inside,
                        );
                    }

                    // Drag grip on Player Deck: drag vertically across window center to dock Bottom <-> Top!
                    let deck_grip_y = if deck_on_top {
                        deck_card.top() + 4.5
                    } else {
                        deck_card.bottom() - 4.5
                    };
                    let deck_grip_rect = Rect::from_center_size(
                        Pos2::new(deck_card.center().x, deck_grip_y),
                        Vec2::new(44.0, 8.0),
                    );
                    let deck_grip_resp = ui
                        .interact(
                            deck_grip_rect,
                            ui.id().with("deck_dock_move_grip"),
                            Sense::click_and_drag(),
                        )
                        .on_hover_cursor(CursorIcon::Grab);
                    paint_compartment_grip(
                        &deck_bg_painter,
                        deck_grip_rect.center(),
                        true,
                        deck_grip_resp.hovered() || deck_grip_resp.dragged(),
                        accent,
                    );
                    if deck_grip_resp.dragged() {
                        if let Some(pos) = ctx.input(|i| i.pointer.latest_pos()) {
                            let want_top = pos.y < shell_rect.center().y;
                            if self.config.layout.deck_on_top != want_top {
                                self.config.layout.deck_on_top = want_top;
                                emit_ui_sfx(ctx, UiSoundKind::TabSwitch);
                                self.config.save();
                            }
                        }
                    }
                    self.compartment_context_menu(&deck_grip_resp);

                    let base_need: f32 = if compact { 66.0 } else { 78.0 };
                    let content_need_h = if custom_art_s > 44.0 {
                        base_need.max(custom_art_s + 10.0)
                    } else {
                        base_need
                    };
                    let inner_deck =
                        deck_card.shrink2(Vec2::new(h_pad, if compact { 3.0 } else { 5.0 }));
                    let extra_v = ((inner_deck.height() - content_need_h) * 0.5).max(0.0);
                    // Symmetric vertical centering so enlarged cover art is NEVER clipped on bottom!
                    let centered_deck = inner_deck.shrink2(Vec2::new(0.0, extra_v));

                    let mut deck_ui = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(centered_deck)
                            .layout(Layout::top_down(Align::Min)),
                    );
                    deck_ui.set_clip_rect(deck_card.shrink(1.0).intersect(deck_clip));
                    self.draw_bottom_deck(&mut deck_ui, ctx, deck_card, now, compact);
                }

                // 5. Interactive Compartment Resize Splitters (drag any border to grow/shrink!)
                if fs_vis > 0.5 {
                    self.handle_compartment_splitters(
                        ui,
                        shell_rect,
                        top_rect,
                        deck_rect,
                        mid_rect,
                        drawer_space,
                        drawer_t,
                        h_pad,
                        accent,
                    );
                }

                // Floating Drag & Drop Track Pill (drag any track onto a playlist in Sidebar!)
                if let Some(ref dragged) = self.dragging_track.clone() {
                    if let Some(ptr) = ctx.input(|i| i.pointer.latest_pos()) {
                        ctx.set_cursor_icon(CursorIcon::Grabbing);
                        let tip_p = ctx.layer_painter(egui::LayerId::new(
                            egui::Order::Tooltip,
                            egui::Id::new("void_drag_track_ghost"),
                        ));
                        let lbl = format!("+ {}", truncate_chars(&dragged.title, 26));
                        let g = tip_p.layout_no_wrap(
                            lbl,
                            FontId::proportional(12.0),
                            PURE_WHITE,
                        );
                        let pill_r = Rect::from_min_size(
                            Pos2::new(ptr.x + 12.0, ptr.y - 14.0),
                            Vec2::new(g.size().x + 22.0, 28.0),
                        );
                        tip_p.rect_filled(
                            pill_r,
                            CornerRadius::same(14),
                            Color32::from_rgba_unmultiplied(16, 16, 22, 238),
                        );
                        tip_p.rect_stroke(
                            pill_r,
                            CornerRadius::same(14),
                            Stroke::new(1.2_f32, accent),
                            egui::StrokeKind::Inside,
                        );
                        tip_p.galley(
                            Pos2::new(pill_r.left() + 11.0, pill_r.center().y - g.size().y * 0.5),
                            g,
                            accent,
                        );
                    }
                    if ctx.input(|i| !i.pointer.primary_down()) {
                        self.dragging_track = None;
                    }
                }
            });

        if self.show_folder_onboarding && !self.mini_player_mode {
            self.draw_onboarding_modal(ctx);
        }
        if self.pending_confirm.is_some() {
            self.draw_confirm_modal(ctx);
        }

        if !self.mini_player_mode
            && self.screenshot_rig.is_none()
            && (!is_fullscreen || self.fullscreen_idle_secs < 3.0)
        {
            self.draw_update_banner_overlay(ctx);
        }
        self.draw_action_toast_overlay(ctx);

        // Hide OS mouse cursor together with fullscreen chrome after 3s of inactivity!
        if is_fullscreen
            && self.fullscreen_idle_secs >= 3.0
            && !ctx.is_context_menu_open()
            && self.editing_playlist_id.is_none()
            && self.adding_to_playlist_id.is_none()
            && !self.show_folder_onboarding
            && self.pending_confirm.is_none()
        {
            ctx.set_cursor_icon(CursorIcon::None);
        }

        if let Some(sfx_kind) = take_pending_ui_sfx(ctx) {
            self.audio.ui_sfx.trigger(sfx_kind);
        }

        if self.is_ultra_perf() {
            let active_synced_lyrics = self.audio.telemetry.is_playing()
                && matches!(self.center_mode, CenterMode::Lyrics | CenterMode::Karaoke)
                && self.active_lyrics.is_synced;
            if needs_fast_repaint
                || self.lyrics_scroll_vel.abs() > 0.5
                || self.scan_rx.is_some()
            {
                ctx.request_repaint_after(Duration::from_millis(33));
            } else if active_synced_lyrics {
                ctx.request_repaint_after(Duration::from_millis(50));
            } else if self.audio.telemetry.is_playing() {
                ctx.request_repaint_after(Duration::from_millis(250));
            } else {
                ctx.request_repaint_after(Duration::from_millis(600));
            }
        } else if self.config.ui_prefs.adaptive_fps {
            let p = &self.config.ui_prefs;
            let active_synced_lyrics = self.audio.telemetry.is_playing()
                && matches!(self.center_mode, CenterMode::Lyrics | CenterMode::Karaoke)
                && self.active_lyrics.is_synced;
            let visual_fx_live = self.audio.telemetry.is_playing()
                && (p.enable_live_visualizer
                    || p.dynamic_cover_theme
                    || p.enable_starfield
                    || p.enable_dynamic_cover_border
                    || active_synced_lyrics);
            if needs_fast_repaint
                || self.scan_rx.is_some()
                || self.lyrics_scroll_vel.abs() > 0.5
                || visual_fx_live
            {
                ctx.request_repaint_after(Duration::from_millis(16));
            } else if self.audio.telemetry.is_playing() {
                ctx.request_repaint_after(Duration::from_millis(125));
            } else {
                ctx.request_repaint_after(Duration::from_millis(400));
            }
        } else if needs_fast_repaint
            || self.audio.telemetry.is_playing()
            || self.scan_rx.is_some()
            || self.lyrics_scroll_vel.abs() > 0.5
        {
            ctx.request_repaint_after(Duration::from_millis(16));
        } else {
            ctx.request_repaint_after(Duration::from_millis(250));
        }
    }
}

impl VoidHiFiApp {
    fn draw_confirm_modal(&mut self, ctx: &Context) {
        let Some(action) = self.pending_confirm.clone() else {
            return;
        };
        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.pending_confirm = None;
            emit_ui_sfx(ctx, UiSoundKind::SoftTap);
            return;
        }
        let tr = self.config.language.tr();
        let accent = self.current_accent();
        let bloom = self.current_bloom();
        let screen = ctx.screen_rect();

        let dim_painter = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::new("void_confirm_modal_dim"),
        ));
        dim_painter.rect_filled(
            screen.shrink(4.0),
            CornerRadius::same(22),
            Color32::from_rgba_unmultiplied(4, 4, 6, 200),
        );

        let desc = match &action {
            PendingConfirmAction::ResetStats => tr.confirm_reset_stats.to_string(),
            PendingConfirmAction::DeletePlaylist { name, .. } => {
                if name.trim().is_empty() {
                    tr.confirm_delete_playlist.to_string()
                } else {
                    format!("«{}» — {}", name.trim(), tr.confirm_delete_playlist)
                }
            }
            PendingConfirmAction::ResetEqualizer => tr.confirm_reset_eq.to_string(),
            PendingConfirmAction::ResetLayout => tr.confirm_reset_layout.to_string(),
            PendingConfirmAction::ClearErrorLogs => tr.confirm_clear_logs.to_string(),
        };

        let mut confirmed = false;
        let mut cancelled = false;

        egui::Window::new("void_confirm_action_modal")
            .title_bar(false)
            .collapsible(false)
            .resizable(false)
            .order(egui::Order::Tooltip)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .fixed_size(Vec2::new(390.0, 158.0))
            .frame(
                egui::Frame::NONE
                    .fill(Color32::from_rgb(14, 14, 19))
                    .corner_radius(CornerRadius::same(18))
                    .stroke(Stroke::new(1.0_f32, BORDER_SOFT))
                    .inner_margin(Margin::same(20)),
            )
            .show(ctx, |ui| {
                ui.vertical_centered(|ui| {
                    ui.label(RichText::new(tr.confirm_title).size(16.0).strong().color(PEARL_WHITE));
                    ui.add_space(10.0);
                    ui.label(RichText::new(desc).size(12.5).color(TEXT_SECONDARY));
                    ui.add_space(18.0);
                    ui.horizontal(|ui| {
                        ui.add_space(34.0);
                        if soft_pill_button_accent(
                            ui,
                            "confirm_modal_cancel",
                            tr.confirm_cancel,
                            Vec2::new(134.0, 32.0),
                            false,
                            false,
                            accent,
                            BloomCtx::off(),
                        )
                        .clicked()
                        {
                            cancelled = true;
                        }
                        ui.add_space(10.0);
                        let danger = Color32::from_rgb(235, 92, 92);
                        if soft_pill_button_accent(
                            ui,
                            "confirm_modal_yes",
                            tr.confirm_yes,
                            Vec2::new(134.0, 32.0),
                            true,
                            true,
                            danger,
                            bloom,
                        )
                        .clicked()
                        {
                            confirmed = true;
                        }
                    });
                });
            });

        if cancelled {
            self.pending_confirm = None;
            emit_ui_sfx(ctx, UiSoundKind::SoftTap);
            return;
        }
        if confirmed {
            self.pending_confirm = None;
            match action {
                PendingConfirmAction::ResetStats => {
                    self.stats.clear();
                    self.stats.save();
                    self.stats_dirty = false;
                    self.stats_save_timer = 0.0;
                    self.stats_session_accum_secs = 0.0;
                    self.stats_session_counted = false;
                }
                PendingConfirmAction::DeletePlaylist { id, .. } => {
                    self.playlist_custom_thumbs.remove(&id);
                    if self.editing_playlist_id.as_deref() == Some(id.as_str()) {
                        self.editing_playlist_id = None;
                    }
                    if self.adding_to_playlist_id.as_deref() == Some(id.as_str()) {
                        self.adding_to_playlist_id = None;
                    }
                    if self.nav_tab == NavTab::Playlist(id.clone()) {
                        self.nav_tab = NavTab::AllTracks;
                    }
                    self.config.delete_playlist(&id);
                    self.cached_visible_key = 0;
                }
                PendingConfirmAction::ResetEqualizer => {
                    self.config.eq_preset = EqPreset::Flat;
                    self.config.eq_bands_db = [0.0; EQ_BANDS];
                    self.config.eq_preamp_db = 0.0;
                    self.audio.eq_params.update(
                        self.config.eq_enabled,
                        self.config.eq_preamp_db,
                        &self.config.eq_bands_db,
                    );
                    self.config.save();
                }
                PendingConfirmAction::ResetLayout => {
                    self.config.layout = LayoutConfig::default();
                    self.config.save();
                }
                PendingConfirmAction::ClearErrorLogs => {
                    error_log::clear_logs();
                    self.action_toast = Some((tr.toast_log_cleared.to_string(), 2.2));
                }
            }
            emit_ui_sfx(ctx, UiSoundKind::ToggleOff);
        }
    }

    fn draw_update_banner_overlay(&mut self, ctx: &Context) {
        if self.update_banner_dismissed {
            return;
        }
        let Some(info) = self.available_update.clone() else {
            return;
        };
        let tr = self.config.language.tr();
        let accent = self.current_accent();
        let bloom = self.current_bloom();

        let mut download_clicked = false;
        let mut skip_clicked = false;
        let mut dismiss_clicked = false;

        egui::Area::new(egui::Id::new("void_update_release_banner"))
            .order(egui::Order::Foreground)
            .anchor(Align2::RIGHT_TOP, Vec2::new(-18.0, 54.0))
            .show(ctx, |ui| {
                egui::Frame::NONE
                    .fill(Color32::from_rgba_unmultiplied(15, 15, 20, 242))
                    .corner_radius(CornerRadius::same(14))
                    .stroke(Stroke::new(
                        1.1_f32,
                        Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 145),
                    ))
                    .inner_margin(Margin::symmetric(14, 10))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            let (dot_r, _) =
                                ui.allocate_exact_size(Vec2::splat(8.0), Sense::hover());
                            ui.painter().circle_filled(dot_r.center(), 4.0, accent);
                            ui.label(
                                RichText::new(format!(
                                    "{} v{}",
                                    tr.banner_new_version, info.version_clean
                                ))
                                .size(12.5)
                                .strong()
                                .color(PEARL_WHITE),
                            );
                            ui.add_space(4.0);
                            if soft_pill_button_accent(
                                ui,
                                "upd_banner_dl",
                                tr.btn_download_update,
                                Vec2::new(82.0, 24.0),
                                true,
                                true,
                                accent,
                                bloom,
                            )
                            .clicked()
                            {
                                download_clicked = true;
                            }
                            if soft_pill_button_accent(
                                ui,
                                "upd_banner_skip",
                                tr.btn_skip_version,
                                Vec2::new(88.0, 24.0),
                                false,
                                false,
                                accent,
                                BloomCtx::off(),
                            )
                            .clicked()
                            {
                                skip_clicked = true;
                            }
                            if soft_pill_button_accent(
                                ui,
                                "upd_banner_hide",
                                tr.btn_later,
                                Vec2::new(66.0, 24.0),
                                false,
                                false,
                                accent,
                                BloomCtx::off(),
                            )
                            .clicked()
                            {
                                dismiss_clicked = true;
                            }
                        });
                    });
            });

        if download_clicked {
            updater::open_external_url(&info.html_url);
            self.update_banner_dismissed = true;
        }
        if skip_clicked {
            self.config.skipped_update_tag = Some(info.tag_name);
            self.config.save();
            self.update_banner_dismissed = true;
        }
        if dismiss_clicked {
            self.update_banner_dismissed = true;
        }
    }

    fn draw_action_toast_overlay(&self, ctx: &Context) {
        let Some((ref text, rem)) = self.action_toast else {
            return;
        };
        let alpha_t = (rem / 0.35).clamp(0.0, 1.0);
        let accent = self.current_accent();
        let screen = ctx.screen_rect();
        let tp = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Tooltip,
            egui::Id::new("void_action_toast"),
        ));
        let g = tp.layout_no_wrap(
            text.clone(),
            FontId::proportional(12.5),
            Color32::from_rgba_unmultiplied(245, 245, 250, (245.0 * alpha_t) as u8),
        );
        let pill_w = g.size().x + 28.0;
        let pill_h = 30.0;
        let pill_r = Rect::from_center_size(
            Pos2::new(screen.center().x, (screen.bottom() - 108.0).max(48.0)),
            Vec2::new(pill_w, pill_h),
        );
        tp.rect_filled(
            pill_r,
            CornerRadius::same(15),
            Color32::from_rgba_unmultiplied(16, 16, 22, (232.0 * alpha_t) as u8),
        );
        tp.rect_stroke(
            pill_r,
            CornerRadius::same(15),
            Stroke::new(
                1.1_f32,
                Color32::from_rgba_unmultiplied(
                    accent.r(),
                    accent.g(),
                    accent.b(),
                    (150.0 * alpha_t) as u8,
                ),
            ),
            egui::StrokeKind::Inside,
        );
        tp.galley(
            Pos2::new(pill_r.left() + 14.0, pill_r.center().y - g.size().y * 0.5),
            g,
            Color32::from_rgba_unmultiplied(245, 245, 250, (245.0 * alpha_t) as u8),
        );
    }
    #[allow(clippy::too_many_arguments)]
    fn handle_compartment_splitters(
        &mut self,
        ui: &mut Ui,
        shell_rect: Rect,
        top_rect: Rect,
        deck_rect: Rect,
        mid_rect: Rect,
        drawer_space: f32,
        drawer_t: f32,
        h_pad: f32,
        accent: Color32,
    ) {
        let mut save_needed = false;

        // A. Top Bar bottom edge splitter (only when deck isn't sharing that exact edge, or always resize top_bar_height)
        let top_split_y = top_rect.bottom();
        let top_split_rect = Rect::from_min_max(
            Pos2::new(shell_rect.left() + 18.0, top_split_y - 3.0),
            Pos2::new(shell_rect.right() - 18.0, top_split_y + 3.0),
        );
        let top_sp = ui
            .interact(
                top_split_rect,
                ui.id().with("split_top_bar"),
                Sense::click_and_drag(),
            )
            .on_hover_cursor(CursorIcon::ResizeVertical);
        if top_sp.hovered() || top_sp.dragged() {
            paint_splitter_highlight(ui.painter(), top_split_rect, true, accent);
        }
        if top_sp.double_clicked() {
            self.config.layout.top_bar_height = LayoutConfig::default().top_bar_height;
            save_needed = true;
        } else if top_sp.dragged() {
            self.config.layout.top_bar_height =
                (self.config.layout.top_bar_height + top_sp.drag_delta().y).clamp(38.0, 76.0);
        }
        if top_sp.drag_stopped() {
            save_needed = true;
        }
        self.compartment_context_menu(&top_sp);

        // B. Player Deck resize splitter (inner edge between Deck and Mid workspace)
        let deck_split_y = if self.config.layout.deck_on_top {
            deck_rect.bottom()
        } else {
            deck_rect.top()
        };
        let deck_split_rect = Rect::from_min_max(
            Pos2::new(shell_rect.left() + 18.0, deck_split_y - 3.5),
            Pos2::new(shell_rect.right() - 18.0, deck_split_y + 3.5),
        );
        let deck_sp = ui
            .interact(
                deck_split_rect,
                ui.id().with("split_player_deck"),
                Sense::click_and_drag(),
            )
            .on_hover_cursor(CursorIcon::ResizeVertical);
        if deck_sp.hovered() || deck_sp.dragged() {
            paint_splitter_highlight(ui.painter(), deck_split_rect, true, accent);
        }
        if deck_sp.double_clicked() {
            self.config.layout.bottom_deck_height = LayoutConfig::default().bottom_deck_height;
            save_needed = true;
        } else if deck_sp.dragged() {
            let dy = deck_sp.drag_delta().y;
            let delta = if self.config.layout.deck_on_top {
                dy
            } else {
                -dy
            };
            let custom_art = self.config.ui_prefs.deck_cover_size.clamp(28.0, 116.0);
            let min_d: f32 = if custom_art > 44.0 {
                (custom_art + 16.0).max(74.0)
            } else {
                74.0
            };
            let max_d = (shell_rect.height() - top_rect.height() - 170.0).clamp(min_d, 184.0);
            self.config.layout.bottom_deck_height =
                (self.config.layout.bottom_deck_height + delta).clamp(min_d, max_d);
        }
        if deck_sp.drag_stopped() {
            save_needed = true;
        }
        self.compartment_context_menu(&deck_sp);

        // C. Sidebar vertical resize splitter (inner edge between Sidebar and Center Stage)
        if drawer_t > 0.85 && self.sidebar_open {
            let sb_split_x = if !self.config.layout.sidebar_on_right {
                mid_rect.left() + drawer_space + h_pad * 0.45
            } else {
                mid_rect.right() - drawer_space - h_pad * 0.45
            };
            let sb_split_rect = Rect::from_min_max(
                Pos2::new(sb_split_x - 4.0, mid_rect.top() + 8.0),
                Pos2::new(sb_split_x + 4.0, mid_rect.bottom() - 8.0),
            );
            let sb_sp = ui
                .interact(
                    sb_split_rect,
                    ui.id().with("split_sidebar_w"),
                    Sense::click_and_drag(),
                )
                .on_hover_cursor(CursorIcon::ResizeHorizontal);
            if sb_sp.hovered() || sb_sp.dragged() {
                paint_splitter_highlight(ui.painter(), sb_split_rect, false, accent);
            }
            if sb_sp.double_clicked() {
                self.config.layout.sidebar_width = LayoutConfig::default().sidebar_width;
                save_needed = true;
            } else if sb_sp.dragged() {
                let dx = sb_sp.drag_delta().x;
                let delta = if !self.config.layout.sidebar_on_right {
                    dx
                } else {
                    -dx
                };
                let max_sb = (mid_rect.width() - 260.0).clamp(148.0, 420.0);
                self.config.layout.sidebar_width =
                    (self.config.layout.sidebar_width + delta).clamp(148.0, max_sb);
            }
            if sb_sp.drag_stopped() {
                save_needed = true;
            }
            self.compartment_context_menu(&sb_sp);
        }

        if save_needed {
            self.config.save();
        }
    }

    fn compartment_context_menu(&mut self, resp: &egui::Response) {
        let tr = self.config.language.tr();
        let mut changed = false;
        resp.context_menu(|ui| {
            ui.label(RichText::new(tr.lbl_sidebar_pos).size(11.0).color(TEXT_DIM));
            if ui
                .selectable_label(!self.config.layout.sidebar_on_right, tr.lbl_pos_left)
                .clicked()
            {
                self.config.layout.sidebar_on_right = false;
                changed = true;
                ui.close_menu();
            }
            if ui
                .selectable_label(self.config.layout.sidebar_on_right, tr.lbl_pos_right)
                .clicked()
            {
                self.config.layout.sidebar_on_right = true;
                changed = true;
                ui.close_menu();
            }
            ui.separator();
            ui.label(RichText::new(tr.lbl_deck_pos).size(11.0).color(TEXT_DIM));
            if ui
                .selectable_label(!self.config.layout.deck_on_top, tr.lbl_pos_bottom)
                .clicked()
            {
                self.config.layout.deck_on_top = false;
                changed = true;
                ui.close_menu();
            }
            if ui
                .selectable_label(self.config.layout.deck_on_top, tr.lbl_pos_top)
                .clicked()
            {
                self.config.layout.deck_on_top = true;
                changed = true;
                ui.close_menu();
            }
            ui.separator();
            if ui.button(tr.btn_reset_layout).clicked() {
                self.pending_confirm = Some(PendingConfirmAction::ResetLayout);
                ui.close_menu();
            }
        });
        if changed {
            self.config.save();
        }
    }

    /// Dedicated Square Pocket Hi-Fi MP3 Player Mode (~332x412) with minimalist controls!
    fn draw_square_mp3_player(
        &mut self,
        ui: &mut Ui,
        ctx: &Context,
        shell_rect: Rect,
        now: f64,
        is_fullscreen: bool,
        is_maximized: bool,
    ) {
        let tr = self.config.language.tr();
        let accent = self.current_accent();
        let bloom = self.current_bloom();
        let blur_amt = self.current_blur_amt();

        let wheel_y = ctx.input(|i| i.raw_scroll_delta.y);
        if wheel_y.abs() > 0.5 {
            let delta = (wheel_y.signum() * 0.04).clamp(-0.08, 0.08);
            self.config.volume = (self.config.volume + delta).clamp(0.0, 1.0);
            if self.config.muted && delta > 0.0 {
                self.config.muted = false;
                self.audio.set_muted(false);
            }
            self.audio.set_volume(self.config.volume);
            self.mini_vol_hud_timer = 1.15;
            emit_slider_tick(ctx, self.config.volume);
            self.config.save();
        }

        if self.diffuse.live_bg_luminance > 0.14 {
            let a =
                (((self.diffuse.live_bg_luminance - 0.14) / 0.45).clamp(0.0, 1.0) * 175.0) as u8;
            ui.painter().rect_filled(
                shell_rect.shrink(1.0),
                CornerRadius::same(21),
                Color32::from_rgba_unmultiplied(8, 8, 11, a),
            );
        }

        let inner = shell_rect.shrink(11.0);
        let chrome_vis = self.mini_chrome_spring.pos.clamp(0.0, 1.0);
        let mut mp3_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(inner)
                .layout(Layout::top_down(Align::Center)),
        );
        mp3_ui.set_clip_rect(shell_rect.shrink(3.0));

        // 1. Minimalist Draggable Top Strip (auto-hides smoothly when pointer is idle!)
        if chrome_vis > 0.06 {
            mp3_ui.horizontal(|ui| {
                if let Some(ref track) = self.current_track.clone() {
                    let is_fav = self.config.is_favorite(&track.path);
                    if soft_icon_button_accent(
                        ui,
                        "mp3_fav",
                        if is_fav {
                            Icon::HeartFilled
                        } else {
                            Icon::HeartOutline
                        },
                        25.0,
                        12.5,
                        is_fav,
                        false,
                        accent,
                        bloom,
                    )
                    .clicked()
                    {
                        self.toggle_favorite_path(&track.path);
                    }
                } else {
                    ui.add_space(25.0);
                }

                // Circular Radial Volume Indicator & Control (Click = Mute, Vertical Drag = Adjust Volume)
                {
                    let eff_vol = if self.config.muted {
                        0.0
                    } else {
                        self.config.volume.clamp(0.0, 1.0)
                    };
                    let (v_rect, v_resp) =
                        ui.allocate_exact_size(Vec2::splat(26.0), Sense::click_and_drag());
                    let pct_txt = if self.config.muted {
                        format!("{} (0%)", tr.tip_mute)
                    } else {
                        format!("{:.0}%", eff_vol * 100.0)
                    };
                    let v_resp = v_resp
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_text(pct_txt);

                    if v_resp.dragged() {
                        let dy = -v_resp.drag_delta().y;
                        if dy.abs() > 0.1 {
                            let nv = (self.config.volume + dy * 0.0065).clamp(0.0, 1.0);
                            self.config.volume = nv;
                            if self.config.muted && nv > 0.01 {
                                self.config.muted = false;
                                self.audio.set_muted(false);
                            }
                            self.audio.set_volume(nv);
                            self.mini_vol_hud_timer = 1.15;
                            emit_slider_tick(ctx, nv);
                            self.config.save();
                        }
                    } else if v_resp.clicked() {
                        self.config.muted = !self.config.muted;
                        self.audio.set_muted(self.config.muted);
                        self.mini_vol_hud_timer = 1.15;
                        emit_ui_sfx(
                            ctx,
                            if self.config.muted {
                                UiSoundKind::ToggleOff
                            } else {
                                UiSoundKind::ToggleOn
                            },
                        );
                        self.config.save();
                    }

                    let vp = ui.painter();
                    let vc = v_rect.center();
                    let vr = 10.6_f32;
                    let hov = v_resp.hovered() || v_resp.dragged();
                    vp.circle_filled(
                        vc,
                        vr + 1.4,
                        Color32::from_rgba_unmultiplied(18, 18, 24, if hov { 235 } else { 185 }),
                    );
                    paint_radial_volume_arc(vp, vc, vr, eff_vol, 2.1, accent, bloom);
                    let spk_ic = if self.config.muted || eff_vol <= 0.005 {
                        Icon::VolumeMute
                    } else if eff_vol < 0.48 {
                        Icon::VolumeLow
                    } else {
                        Icon::VolumeHigh
                    };
                    paint_icon(
                        vp,
                        vc,
                        10.2,
                        spk_ic,
                        if self.config.muted {
                            TEXT_DIM
                        } else if hov {
                            PURE_WHITE
                        } else {
                            PEARL_WHITE
                        },
                    );
                }

                if self.mini_vol_hud_timer > 0.0 {
                    let hud_a = ((self.mini_vol_hud_timer / 0.30).clamp(0.0, 1.0) * 235.0) as u8;
                    let pct = if self.config.muted {
                        "MUTE".to_string()
                    } else {
                        format!("{:.0}%", self.config.volume.clamp(0.0, 1.0) * 100.0)
                    };
                    ui.label(
                        RichText::new(pct)
                            .font(FontId::monospace(10.5))
                            .color(Color32::from_rgba_unmultiplied(
                                accent.r(),
                                accent.g(),
                                accent.b(),
                                hud_a,
                            )),
                    );
                }

                let drag_w = (ui.available_width() - 88.0).max(12.0);
                let (_, d_resp) =
                    ui.allocate_exact_size(Vec2::new(drag_w, 25.0), Sense::click_and_drag());
                if d_resp.dragged_by(PointerButton::Primary) {
                    ctx.send_viewport_cmd(ViewportCommand::StartDrag);
                }

                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if soft_icon_button_accent(
                        ui,
                        "mp3_close",
                        Icon::Close,
                        25.0,
                        11.0,
                        false,
                        false,
                        accent,
                        BloomCtx::off(),
                    )
                    .clicked()
                    {
                        ctx.send_viewport_cmd(ViewportCommand::Close);
                    }
                    if soft_icon_button_accent(
                        ui,
                        "mp3_restore_full",
                        Icon::MiniPlayer,
                        25.0,
                        13.0,
                        true,
                        false,
                        accent,
                        bloom,
                    )
                    .on_hover_text(tr.tip_exit_mini_mp3)
                    .clicked()
                    {
                        self.toggle_mini_mp3_mode(ctx, is_fullscreen, is_maximized);
                    }
                    if soft_icon_button_accent(
                        ui,
                        "mp3_always_top",
                        Icon::Pin,
                        25.0,
                        12.5,
                        self.config.always_on_top,
                        false,
                        accent,
                        bloom,
                    )
                    .on_hover_text(tr.tip_always_on_top)
                    .clicked()
                    {
                        self.toggle_always_on_top(ctx);
                    }
                });
            });
            mp3_ui.add_space(4.0);
        }

        // 2. Rounded MP3 Player Screen (smoothly grows & centers when UI auto-hides!)
        let chrome_reserve = 124.0 * chrome_vis;
        let max_art_cap = 210.0 + (1.0 - chrome_vis) * 68.0;
        let screen_side = (mp3_ui.available_height() - chrome_reserve - 44.0 * (1.0 - chrome_vis))
            .min(mp3_ui.available_width() - 10.0)
            .clamp(108.0, max_art_cap);
        if chrome_vis <= 0.06 {
            let idle_pad = ((mp3_ui.available_height() - screen_side - 44.0) * 0.5).max(4.0);
            mp3_ui.add_space(idle_pad);
        }
        let skip_x = self.skip_spring.pos * 0.45;
        let skip_vel = Vec2::new(self.skip_spring.vel * 0.45, 0.0);
        let bounce = if self.config.ui_prefs.audio_reactive_bg {
            (self.spectrum.bass_energy() * 3.5).min(4.0)
        } else {
            0.0
        };

        let (art_base, art_resp) =
            mp3_ui.allocate_exact_size(Vec2::splat(screen_side), Sense::click_and_drag());
        let art_resp = art_resp.on_hover_cursor(CursorIcon::PointingHand);
        if art_resp.dragged_by(PointerButton::Primary) {
            ctx.send_viewport_cmd(ViewportCommand::StartDrag);
        } else if art_resp.clicked() {
            self.mini_show_lyrics = !self.mini_show_lyrics;
        }

        let flip_t = self.mini_flip_spring.pos.clamp(0.0, 1.0);
        let flip_scale_x = (1.0 - flip_t * 2.0).abs().max(0.08);
        let base_shifted = art_base
            .translate(Vec2::new(skip_x, -bounce * 0.35))
            .expand(bounce * 0.25);
        let disp_rect = Rect::from_center_size(
            base_shifted.center(),
            Vec2::new(base_shifted.width() * flip_scale_x, base_shifted.height()),
        );
        let p = mp3_ui.painter_at(shell_rect.shrink(4.0));

        if bloom.is_on() {
            paint_gaussian_bloom(
                &p,
                bloom.tex,
                disp_rect,
                accent,
                bloom.strength * (0.42 + self.spectrum.bass_energy() * 0.35),
            );
        }

        draw_motion_blurred_rect(
            &p,
            disp_rect,
            18,
            Color32::from_rgba_unmultiplied(16, 16, 20, 224),
            Stroke::new(1.0_f32, BORDER_SUBTLE),
            skip_vel,
            blur_amt,
        );

        if flip_t >= 0.5 && !self.active_lyrics.is_empty() {
            let pos = self.audio.telemetry.position_secs();
            let idx = self.active_lyrics.center_focus_index(pos);
            let line_txt = self
                .active_lyrics
                .lines
                .get(idx)
                .map(|l| l.text.as_str())
                .unwrap_or("...");
            let wrap_w = (disp_rect.width() - 18.0).max(40.0);
            let galley = p.layout(
                line_txt.to_string(),
                FontId::proportional(14.5),
                PURE_WHITE,
                wrap_w,
            );
            p.with_clip_rect(disp_rect.shrink(6.0)).galley(
                Pos2::new(
                    disp_rect.center().x - galley.size().x * 0.5,
                    disp_rect.center().y - galley.size().y * 0.5,
                ),
                galley,
                PURE_WHITE,
            );
        } else if let Some(ref tex) = self.artwork_texture {
            let dyn_border = !self.is_ultra_perf() && self.config.ui_prefs.enable_dynamic_cover_border;
            let inset = if dyn_border { 2.0 } else { 4.0 };
            paint_rounded_uv_image(
                &p,
                tex.id(),
                disp_rect.shrink(inset),
                15.0,
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                PURE_WHITE,
            );
            if dyn_border {
                paint_dynamic_cover_border(
                    &p,
                    disp_rect.shrink(1.0),
                    16.5,
                    &self.active_cover_palette(),
                    now,
                    self.spectrum.bass_energy(),
                    bloom,
                );
            }
        } else {
            let c = disp_rect.center();
            let r = (disp_rect.width().min(disp_rect.height())) * 0.34;
            p.circle_stroke(
                c,
                r,
                Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 42)),
            );
            p.circle_filled(c, r * 0.15, accent);
        }

        mp3_ui.add_space(8.0);

        // 3. Minimal Centered Track Title & Artist
        let (txt_rect, _) =
            mp3_ui.allocate_exact_size(Vec2::new(inner.width(), 36.0), Sense::hover());
        let tp = mp3_ui.painter_at(txt_rect);
        if let Some(ref track) = self.current_track {
            draw_motion_blurred_text(
                &tp,
                Pos2::new(txt_rect.center().x + skip_x, txt_rect.top() + 9.0),
                Align2::CENTER_CENTER,
                &truncate_chars(&track.title, 28),
                FontId::proportional(14.0),
                PURE_WHITE,
                skip_vel,
                blur_amt,
            );
            draw_motion_blurred_text(
                &tp,
                Pos2::new(txt_rect.center().x + skip_x * 0.7, txt_rect.bottom() - 8.0),
                Align2::CENTER_CENTER,
                &truncate_chars(&track.artist, 30),
                FontId::proportional(11.5),
                TEXT_SECONDARY,
                skip_vel * 0.7,
                blur_amt,
            );
        } else {
            tp.text(
                txt_rect.center(),
                Align2::CENTER_CENTER,
                tr.select_track_prompt,
                FontId::proportional(12.5),
                TEXT_SECONDARY,
            );
        }

        mp3_ui.add_space(2.0);

        // 4. Compact Live Frequency Wave Seek Bar + 5-Icon Transport Row (auto-hide when idle!)
        if chrome_vis > 0.06 {
            let live_pos = self.audio.telemetry.position_secs();
            let dur = self.effective_duration();
            let seek_out = draw_live_frequency_seek_bar(
                &mut mp3_ui,
                &self.spectrum,
                live_pos,
                dur,
                self.current_track.is_some(),
                self.config.ui_prefs.enable_live_visualizer,
                self.config.ui_prefs.visualizer_style,
                self.config.ui_prefs.visualizer_height,
                self.config.ui_prefs.visualizer_sensitivity,
                self.config.ui_prefs.show_seek_dot,
                bloom,
                accent,
                true,
                now,
                self.seeking_drag_value,
            );
            if seek_out.is_dragging {
                self.seeking_drag_value = seek_out.drag_preview_secs;
            } else {
                self.seeking_drag_value = None;
            }
            if let Some(target_secs) = seek_out.seek_to_secs {
                self.seek_audio(target_secs);
            }

            mp3_ui.add_space(4.0);

            mp3_ui.horizontal(|ui| {
                let spacing = ui.spacing().item_spacing.x;
                let row_w = 30.0 * 4.0 + 38.0 + spacing * 4.0;
                let pad = ((ui.available_width() - row_w) * 0.5).max(0.0);
                ui.add_space(pad);

                let shuf = self.config.shuffle;
                if soft_icon_button_accent(
                    ui,
                    "mp3_shuf",
                    Icon::Shuffle,
                    30.0,
                    14.0,
                    shuf,
                    false,
                    accent,
                    bloom,
                )
                .clicked()
                {
                    self.config.shuffle = !self.config.shuffle;
                    self.config.save();
                    let anchor = self.current_track.as_ref().map(|t| t.path.clone());
                    self.rebuild_shuffle_order(anchor.as_ref());
                }

                if soft_icon_button_accent(
                    ui,
                    "mp3_prev",
                    Icon::Prev,
                    30.0,
                    14.0,
                    false,
                    false,
                    accent,
                    BloomCtx::off(),
                )
                .clicked()
                {
                    self.step_track(false, false, ctx);
                }

                let playing = self.audio.telemetry.is_playing();
                if soft_icon_button_accent(
                    ui,
                    "mp3_play",
                    if playing { Icon::Pause } else { Icon::Play },
                    38.0,
                    16.0,
                    true,
                    true,
                    accent,
                    bloom,
                )
                .clicked()
                {
                    if self.current_track.is_some() {
                        self.audio.toggle_pause();
                    } else {
                        self.step_track(true, false, ctx);
                    }
                }

                if soft_icon_button_accent(
                    ui,
                    "mp3_next",
                    Icon::Next,
                    30.0,
                    14.0,
                    false,
                    false,
                    accent,
                    BloomCtx::off(),
                )
                .clicked()
                {
                    self.step_track(true, false, ctx);
                }

                let rep = self.config.repeat_mode;
                if soft_icon_button_accent(
                    ui,
                    "mp3_rep",
                    if rep == RepeatMode::One {
                        Icon::RepeatOne
                    } else {
                        Icon::Repeat
                    },
                    30.0,
                    14.5,
                    rep != RepeatMode::Off,
                    false,
                    accent,
                    bloom,
                )
                .clicked()
                {
                    self.config.repeat_mode = rep.cycle();
                    self.config.save();
                }
            });
        }
    }

    fn draw_integrated_top_bar(
        &mut self,
        ui: &mut Ui,
        ctx: &Context,
        is_maximized: bool,
        is_fullscreen: bool,
        compact: bool,
    ) {
        let tr = self.config.language.tr();
        let blur_amt = self.current_blur_amt();
        let bloom = self.current_bloom();
        let accent = self.current_accent();

        let bar_rect = ui.max_rect();
        let very_narrow = bar_rect.width() < 640.0;
        let btn_sz = if very_narrow {
            27.0
        } else if compact {
            30.0
        } else {
            34.0
        };
        let win_btn_sz = if very_narrow { 25.0 } else { 28.0 };

        let nav_items = [
            (CenterMode::Library, Icon::Library, tr.tip_tab_library),
            (CenterMode::Settings, Icon::Settings, tr.tip_tab_settings),
        ];
        let slot_w = if compact { 36.0_f32 } else { 42.0_f32 };
        let capsule_h = (bar_rect.height() - 2.0).clamp(26.0, if compact { 31.0 } else { 35.0 });
        let capsule_w = slot_w * (nav_items.len() as f32) + 8.0;

        let show_brand = !compact && bar_rect.width() >= 760.0;
        let left_needed_w =
            btn_sz + (if show_brand { 48.0 } else { 0.0 }) + (if compact { 8.0 } else { 14.0 }) + capsule_w + 8.0;
        let left_zone = Rect::from_min_max(
            bar_rect.min,
            Pos2::new(
                (bar_rect.left() + left_needed_w).min(bar_rect.right()),
                bar_rect.bottom(),
            ),
        );

        // Render Left Zone (Sidebar Toggle + Brand + [Library | Settings] Capsule)
        let mut left_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(left_zone)
                .layout(Layout::left_to_right(Align::Center)),
        );
        left_ui.set_clip_rect(left_zone.expand(4.0));

        if soft_icon_button_accent(
            &mut left_ui,
            "top_drawer_btn",
            Icon::SidebarDrawer,
            btn_sz,
            15.0,
            self.sidebar_open && self.center_mode != CenterMode::Karaoke,
            false,
            accent,
            bloom,
        )
        .on_hover_text(tr.tip_sidebar)
        .clicked()
        {
            self.toggle_sidebar();
        }

        if show_brand {
            left_ui.add_space(3.0);
            left_ui.label(
                RichText::new("VOID")
                    .size(13.5)
                    .color(Color32::from_gray(190)),
            );
        }

        left_ui.add_space(if compact { 6.0 } else { 12.0 });

        let (cap_rect, _) =
            left_ui.allocate_exact_size(Vec2::new(capsule_w, capsule_h), Sense::hover());
        let top_cap_op = self.config.ui_prefs.panel_opacity.clamp(0.0, 1.0);
        let top_cap_a = (top_cap_op * 210.0).round() as u8;
        if top_cap_a > 2 {
            left_ui.painter().rect_filled(
                cap_rect,
                CornerRadius::same(13),
                Color32::from_rgba_unmultiplied(20, 20, 24, top_cap_a),
            );
            left_ui.painter().rect_stroke(
                cap_rect,
                CornerRadius::same(13),
                Stroke::new(
                    1.0_f32,
                    Color32::from_rgba_unmultiplied(255, 255, 255, (top_cap_op * 22.0) as u8),
                ),
                egui::StrokeKind::Inside,
            );
        }

        let pill_idx = self.top_pill_spring.pos.clamp(0.0, 1.0);
        let pill_vis = left_ui.ctx().animate_bool_with_time_and_easing(
            left_ui.make_persistent_id("top_pill_vis"),
            self.center_mode.is_top_tab(),
            0.22,
            egui::emath::easing::cubic_out,
        );
        let pill_x = cap_rect.left() + 4.0 + pill_idx * slot_w;
        let pill_rect = Rect::from_min_size(
            Pos2::new(pill_x + 2.0, cap_rect.top() + 3.0),
            Vec2::new(slot_w - 4.0, capsule_h - 6.0),
        )
        .shrink((1.0 - pill_vis) * 6.0);
        let pill_col = Color32::from_rgba_unmultiplied(
            accent.r(),
            accent.g(),
            accent.b(),
            (pill_vis * 255.0) as u8,
        );
        if bloom.is_on() && pill_vis > 0.05 {
            paint_gaussian_bloom(
                left_ui.painter(),
                bloom.tex,
                pill_rect,
                accent,
                bloom.strength * 0.45 * pill_vis,
            );
        }
        if pill_vis > 0.01 {
            draw_motion_blurred_rect(
                left_ui.painter(),
                pill_rect,
                10,
                pill_col,
                Stroke::NONE,
                Vec2::new(self.top_pill_spring.vel * slot_w, 0.0),
                blur_amt,
            );
        }

        let active_fg = contrast_fg(accent);
        for (i, (mode, icon, tip)) in nav_items.into_iter().enumerate() {
            let slot_rect = Rect::from_min_size(
                Pos2::new(cap_rect.left() + 4.0 + (i as f32) * slot_w, cap_rect.top()),
                Vec2::new(slot_w, capsule_h),
            );
            let resp = left_ui
                .interact(slot_rect, left_ui.id().with(("top_nav_slot", i)), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text(tip);

            let dist = 1.0 - (1.0 - (pill_idx - i as f32).abs().clamp(0.0, 1.0)) * pill_vis;
            let off_col = if resp.hovered() {
                PEARL_WHITE
            } else {
                Color32::from_gray(155)
            };
            let ic_col = lerp_color32(active_fg, off_col, dist);
            paint_icon(
                left_ui.painter(),
                slot_rect.center(),
                if compact { 14.5 } else { 16.0 },
                icon,
                ic_col,
            );

            if resp.clicked() {
                self.switch_center_mode(mode);
            }
        }

        // Right Zone gets remaining space after Left Zone so controls NEVER collide!
        let right_zone = Rect::from_min_max(
            Pos2::new(left_zone.right() + 6.0, bar_rect.top()),
            bar_rect.max,
        );
        let mut right_used_left = right_zone.right();

        if right_zone.width() > 40.0 {
            let mut right_ui = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(right_zone)
                    .layout(Layout::right_to_left(Align::Center)),
            );
            right_ui.set_clip_rect(right_zone.expand(2.0));

            if soft_icon_button_accent(
                &mut right_ui,
                "win_close",
                Icon::Close,
                win_btn_sz,
                12.5,
                false,
                false,
                accent,
                BloomCtx::off(),
            )
            .clicked()
            {
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }

            let max_icon = if is_maximized {
                Icon::Restore
            } else {
                Icon::Maximize
            };
            if soft_icon_button_accent(
                &mut right_ui,
                "win_max",
                max_icon,
                win_btn_sz,
                12.5,
                false,
                false,
                accent,
                BloomCtx::off(),
            )
            .clicked()
            {
                if is_fullscreen {
                    self.set_fullscreen_safe(ctx, false, is_maximized);
                } else {
                    ctx.send_viewport_cmd(ViewportCommand::Maximized(!is_maximized));
                }
            }

            if soft_icon_button_accent(
                &mut right_ui,
                "win_min",
                Icon::Minimize,
                win_btn_sz,
                12.5,
                false,
                false,
                accent,
                BloomCtx::off(),
            )
            .clicked()
            {
                ctx.send_viewport_cmd(ViewportCommand::Minimized(true));
            }

            let (div_rect, _) =
                right_ui.allocate_exact_size(Vec2::new(6.0, 18.0), Sense::hover());
            right_ui.painter().line_segment(
                [
                    Pos2::new(div_rect.center().x, div_rect.top()),
                    Pos2::new(div_rect.center().x, div_rect.bottom()),
                ],
                Stroke::new(1.0_f32, BORDER_SUBTLE),
            );

            let fs_icon = if is_fullscreen {
                Icon::FullscreenExit
            } else {
                Icon::Fullscreen
            };
            if soft_icon_button_accent(
                &mut right_ui,
                "win_fullscreen_left",
                fs_icon,
                win_btn_sz,
                13.5,
                is_fullscreen,
                false,
                accent,
                bloom,
            )
            .on_hover_text(tr.tip_fullscreen)
            .clicked()
            {
                self.set_fullscreen_safe(ctx, !is_fullscreen, is_maximized);
            }

            if soft_icon_button_accent(
                &mut right_ui,
                "win_mini_mp3_left",
                Icon::MiniPlayer,
                win_btn_sz,
                14.0,
                self.mini_player_mode,
                false,
                accent,
                bloom,
            )
            .on_hover_text(tr.tip_mini_mp3)
            .clicked()
            {
                self.toggle_mini_mp3_mode(ctx, is_fullscreen, is_maximized);
            }

            if soft_icon_button_accent(
                &mut right_ui,
                "win_always_top_left",
                Icon::Pin,
                win_btn_sz,
                13.5,
                self.config.always_on_top,
                false,
                accent,
                bloom,
            )
            .on_hover_text(tr.tip_always_on_top)
            .clicked()
            {
                self.toggle_always_on_top(ctx);
            }

            right_ui.add_space(4.0);

            match self.center_mode {
                CenterMode::Library => {
                    // Unified Animated Smoked-Glass Pill Search Bar (`[🔍 frameless input ... ×]`)
                    let search_active = self.search_expanded || !self.search_query.is_empty();
                    let open_t = right_ui.ctx().animate_bool_with_time_and_easing(
                        right_ui.make_persistent_id("top_search_capsule_open"),
                        search_active,
                        0.22,
                        egui::emath::easing::cubic_out,
                    );

                    if !search_active && open_t < 0.04 {
                        if soft_icon_button_accent(
                            &mut right_ui,
                            "toggle_search_btn",
                            Icon::Search,
                            win_btn_sz,
                            13.5,
                            false,
                            false,
                            accent,
                            bloom,
                        )
                        .on_hover_text(format!("{} (Ctrl+F)", tr.search_hint))
                        .clicked()
                        {
                            self.search_expanded = true;
                            self.focus_search_next_frame = true;
                        }
                    } else if right_ui.available_width() > 48.0 {
                        let target_w = (right_ui.available_width() - 6.0)
                            .clamp(92.0, if compact { 176.0 } else { 238.0 });
                        let pill_w =
                            (win_btn_sz + (target_w - win_btn_sz) * open_t.max(0.15)).max(win_btn_sz);
                        let pill_h = (win_btn_sz + 1.0).clamp(26.0, 30.0);
                        let (cap_r, _) = right_ui
                            .allocate_exact_size(Vec2::new(pill_w, pill_h), Sense::hover());

                        // Right-click (ПКМ) anywhere on the search capsule immediately clears non-empty text!
                        let rmb_clear = right_ui.input(|i| {
                            i.pointer.button_clicked(PointerButton::Secondary)
                                && i.pointer
                                    .interact_pos()
                                    .or_else(|| i.pointer.latest_pos())
                                    .map(|p| cap_r.contains(p))
                                    .unwrap_or(false)
                        });
                        if rmb_clear && !self.search_query.is_empty() {
                            self.search_query.clear();
                            self.cached_visible_key = 0;
                            self.focus_search_next_frame = true;
                            emit_ui_sfx(ctx, UiSoundKind::KeyBackspace);
                        }

                        let search_id = egui::Id::new("void_top_search_input");
                        let is_focused = right_ui.ctx().memory(|m| m.has_focus(search_id));
                        let focus_t = right_ui.ctx().animate_bool_with_time_and_easing(
                            right_ui.make_persistent_id("top_search_focus_glow"),
                            is_focused,
                            0.18,
                            egui::emath::easing::cubic_out,
                        );

                        if bloom.is_on() && focus_t > 0.05 {
                            paint_gaussian_bloom(
                                right_ui.painter(),
                                bloom.tex,
                                cap_r,
                                accent,
                                bloom.strength * 0.28 * focus_t,
                            );
                        }

                        right_ui.painter().rect_filled(
                            cap_r,
                            CornerRadius::same(14),
                            Color32::from_rgba_unmultiplied(
                                18,
                                18,
                                23,
                                (205.0 + focus_t * 35.0) as u8,
                            ),
                        );
                        let border_c = lerp_color32(
                            Color32::from_rgba_unmultiplied(255, 255, 255, 28),
                            Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 165),
                            focus_t,
                        );
                        right_ui.painter().rect_stroke(
                            cap_r,
                            CornerRadius::same(14),
                            Stroke::new(1.0_f32, border_c),
                            egui::StrokeKind::Inside,
                        );

                        // Left magnifying glass icon inside pill (click collapses when empty)
                        let ic_rect = Rect::from_min_size(cap_r.min, Vec2::new(28.0, pill_h));
                        let ic_resp = right_ui
                            .interact(
                                ic_rect,
                                right_ui.id().with("search_cap_ic"),
                                Sense::click(),
                            )
                            .on_hover_cursor(CursorIcon::PointingHand);
                        paint_icon(
                            right_ui.painter(),
                            Pos2::new(cap_r.left() + 14.5, cap_r.center().y),
                            13.0,
                            Icon::Search,
                            if focus_t > 0.2 || !self.search_query.is_empty() {
                                accent
                            } else {
                                TEXT_SECONDARY
                            },
                        );
                        if ic_resp.clicked() {
                            if self.search_query.is_empty() {
                                self.search_expanded = false;
                            } else {
                                self.focus_search_next_frame = true;
                            }
                            emit_ui_sfx(ctx, UiSoundKind::SoftTap);
                        }

                        // Right clear / collapse icon inside pill
                        let clear_rect = Rect::from_min_size(
                            Pos2::new(cap_r.right() - 25.0, cap_r.top()),
                            Vec2::new(25.0, pill_h),
                        );
                        let clear_resp = right_ui
                            .interact(
                                clear_rect,
                                right_ui.id().with("search_cap_clr"),
                                Sense::click(),
                            )
                            .on_hover_cursor(CursorIcon::PointingHand);
                        let clr_hov = clear_resp.hovered();
                        if !self.search_query.is_empty() || clr_hov {
                            paint_icon(
                                right_ui.painter(),
                                Pos2::new(cap_r.right() - 12.5, cap_r.center().y),
                                9.8,
                                Icon::Close,
                                if clr_hov { PURE_WHITE } else { TEXT_DIM },
                            );
                        }
                        if clear_resp.clicked() {
                            if !self.search_query.is_empty() {
                                self.search_query.clear();
                                self.focus_search_next_frame = true;
                                emit_ui_sfx(ctx, UiSoundKind::KeyBackspace);
                            } else {
                                self.search_expanded = false;
                                emit_ui_sfx(ctx, UiSoundKind::SoftTap);
                            }
                        }

                        // Frameless singleline input cleanly centered inside capsule
                        let edit_rect = Rect::from_min_max(
                            Pos2::new(cap_r.left() + 27.0, cap_r.top() + 2.0),
                            Pos2::new((cap_r.right() - 25.0).max(cap_r.left() + 34.0), cap_r.bottom() - 2.0),
                        );
                        if edit_rect.width() > 14.0 {
                            let mut edit_ui = right_ui.new_child(
                                egui::UiBuilder::new()
                                    .max_rect(edit_rect)
                                    .layout(Layout::left_to_right(Align::Center)),
                            );
                            edit_ui.set_clip_rect(edit_rect);
                            let prev_chars = self.search_query.chars().count();
                            let te_resp = edit_ui.add(
                                egui::TextEdit::singleline(&mut self.search_query)
                                    .id(search_id)
                                    .frame(false)
                                    .font(FontId::proportional(12.2))
                                    .text_color(PURE_WHITE)
                                    .hint_text(
                                        RichText::new(tr.search_hint)
                                            .size(11.8)
                                            .color(TEXT_DIM),
                                    )
                                    .desired_width(edit_rect.width()),
                            );
                            if te_resp.changed() {
                                let new_chars = self.search_query.chars().count();
                                if new_chars > prev_chars {
                                    emit_ui_sfx(ctx, UiSoundKind::KeyType);
                                } else if new_chars < prev_chars {
                                    emit_ui_sfx(ctx, UiSoundKind::KeyBackspace);
                                }
                            }
                            if self.focus_search_next_frame {
                                te_resp.request_focus();
                                self.focus_search_next_frame = false;
                            }
                            if te_resp.has_focus()
                                && edit_ui.input(|i| i.key_pressed(Key::Escape))
                            {
                                self.search_query.clear();
                                self.search_expanded = false;
                                te_resp.surrender_focus();
                            }
                        }
                    }
                }
                CenterMode::Lyrics | CenterMode::Karaoke => {
                    let in_kar = self.center_mode == CenterMode::Karaoke;
                    if right_ui.available_width() > 30.0
                        && soft_icon_button_accent(
                            &mut right_ui,
                            "top_karaoke_toggle",
                            Icon::Karaoke,
                            win_btn_sz,
                            14.0,
                            in_kar,
                            in_kar,
                            accent,
                            bloom,
                        )
                        .on_hover_text(tr.tip_karaoke_btn)
                        .clicked()
                    {
                        if in_kar {
                            self.switch_center_mode(CenterMode::Lyrics);
                        } else {
                            self.switch_center_mode(CenterMode::Karaoke);
                        }
                        emit_ui_sfx(ctx, UiSoundKind::TabSwitch);
                    }
                    // In Karaoke Split Mode, keep the top window bar clean unless extra timing tools are explicitly enabled!
                    if !in_kar {
                        if let Some(track_path) = self.current_track.as_ref().map(|t| t.path.clone()) {
                            if right_ui.available_width() > 30.0
                                && soft_icon_button_accent(
                                    &mut right_ui,
                                    "top_attach_lrc_icon",
                                    Icon::FolderPlus,
                                    win_btn_sz,
                                    14.0,
                                    false,
                                    false,
                                    accent,
                                    BloomCtx::off(),
                                )
                                .on_hover_text(tr.attach_lrc)
                                .clicked()
                            {
                                self.attach_custom_lrc_for_track(track_path);
                            }
                            if self.active_lyrics.is_synced && right_ui.available_width() > 92.0 {
                                if soft_pill_button_accent(
                                    &mut right_ui,
                                    "lrc_p",
                                    "+0.1s",
                                    Vec2::new(40.0, 24.0),
                                    false,
                                    false,
                                    accent,
                                    BloomCtx::off(),
                                )
                                .clicked()
                                {
                                    self.active_lyrics.user_offset_secs += 0.1;
                                }
                                if soft_pill_button_accent(
                                    &mut right_ui,
                                    "lrc_m",
                                    "-0.1s",
                                    Vec2::new(40.0, 24.0),
                                    false,
                                    false,
                                    accent,
                                    BloomCtx::off(),
                                )
                                .clicked()
                                {
                                    self.active_lyrics.user_offset_secs -= 0.1;
                                }
                            }
                        }
                    }
                }
                _ => {}
            }

            right_used_left = right_ui.min_rect().left();
        }

        // Window Drag Area strictly occupies the unoccupied space between Left & Right controls!
        let drag_rect = Rect::from_min_max(
            Pos2::new(left_zone.right(), bar_rect.top()),
            Pos2::new((right_used_left - 4.0).max(left_zone.right() + 8.0), bar_rect.bottom()),
        );
        if drag_rect.width() > 6.0 {
            let drag_resp =
                ui.interact(drag_rect, ui.id().with("top_window_drag_zone"), Sense::click_and_drag());
            if drag_resp.dragged_by(PointerButton::Primary) && !is_fullscreen {
                ctx.send_viewport_cmd(ViewportCommand::StartDrag);
            }
            if drag_resp.double_clicked() {
                if is_fullscreen {
                    self.set_fullscreen_safe(ctx, false, is_maximized);
                } else {
                    ctx.send_viewport_cmd(ViewportCommand::Maximized(!is_maximized));
                }
            }
        }
    }

    fn draw_redesigned_sidebar(&mut self, ui: &mut Ui, compact: bool) {
        let tr = self.config.language.tr();
        let blur_amt = self.current_blur_amt();
        let bloom = self.current_bloom();
        let accent = self.current_accent();

        let visible_tabs: Vec<SidebarTabId> = self
            .config
            .sidebar_tabs
            .iter()
            .filter(|e| e.visible)
            .map(|e| e.id)
            .collect();
        let hidden_tabs: Vec<SidebarTabId> = self
            .config
            .sidebar_tabs
            .iter()
            .filter(|e| !e.visible)
            .map(|e| e.id)
            .collect();

        let is_tab_selected = |tab_id: SidebarTabId| -> bool {
            match tab_id {
                SidebarTabId::AllTracks => {
                    self.center_mode == CenterMode::Library && self.nav_tab == NavTab::AllTracks
                }
                SidebarTabId::Favorites => {
                    self.center_mode == CenterMode::Library && self.nav_tab == NavTab::Favorites
                }
                SidebarTabId::Artists => {
                    self.center_mode == CenterMode::Library && self.nav_tab == NavTab::Artists
                }
                SidebarTabId::Genres => {
                    self.center_mode == CenterMode::Library && self.nav_tab == NavTab::Genres
                }
                SidebarTabId::Streaming => self.center_mode == CenterMode::Streaming,
                SidebarTabId::YouTubeMusic => self.center_mode == CenterMode::YouTubeMusic,
                SidebarTabId::Spotify => self.center_mode == CenterMode::Spotify,
                SidebarTabId::YandexMusic => self.center_mode == CenterMode::YandexMusic,
                SidebarTabId::Tidal => self.center_mode == CenterMode::Tidal,
                SidebarTabId::Qobuz => self.center_mode == CenterMode::Qobuz,
                SidebarTabId::Equalizer => self.center_mode == CenterMode::Equalizer,
                SidebarTabId::Stats => self.center_mode == CenterMode::Stats,
            }
        };

        let active_nav_idx: Option<usize> = visible_tabs.iter().position(|&id| is_tab_selected(id));
        if let Some(idx) = active_nav_idx {
            self.sidebar_pill_spring.target = idx as f32;
        }

        let row_h = if compact { 31.0_f32 } else { 35.0_f32 };
        let row_gap = 2.5_f32;
        let block_h = (row_h + row_gap) * (visible_tabs.len() as f32);
        let (nav_block_rect, _) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), block_h), Sense::hover());

        if active_nav_idx.is_some() {
            let py = nav_block_rect.top() + self.sidebar_pill_spring.pos * (row_h + row_gap);
            let pill_rect = Rect::from_min_size(
                Pos2::new(nav_block_rect.left(), py),
                Vec2::new(nav_block_rect.width(), row_h),
            );
            if bloom.is_on() {
                paint_gaussian_bloom(
                    ui.painter(),
                    bloom.tex,
                    pill_rect,
                    accent,
                    bloom.strength * 0.35,
                );
            }
            draw_motion_blurred_rect(
                ui.painter(),
                pill_rect,
                10,
                accent,
                Stroke::NONE,
                Vec2::new(0.0, self.sidebar_pill_spring.vel * (row_h + row_gap)),
                blur_amt,
            );
        }

        let mut tab_action_activate: Option<SidebarTabId> = None;
        let mut tab_action_move: Option<(SidebarTabId, isize)> = None;
        let mut tab_action_hide: Option<SidebarTabId> = None;
        let mut tab_action_show: Option<SidebarTabId> = None;
        let mut tab_swap_with: Option<(SidebarTabId, SidebarTabId)> = None;
        let ptr_pos = ui.ctx().input(|i| i.pointer.latest_pos());
        let ptr_down = ui.ctx().input(|i| i.pointer.primary_down());

        let sel_fg = contrast_fg(accent);
        for (i, &tab_id) in visible_tabs.iter().enumerate() {
            let (icon, label) = sidebar_tab_meta(tab_id, tr);
            let y = nav_block_rect.top() + (i as f32) * (row_h + row_gap);
            let r = Rect::from_min_size(
                Pos2::new(nav_block_rect.left(), y),
                Vec2::new(nav_block_rect.width(), row_h),
            );
            let resp = ui
                .interact(r, ui.id().with(("sb_tab_row", tab_id)), Sense::click_and_drag())
                .on_hover_cursor(CursorIcon::PointingHand);

            let is_sel = active_nav_idx == Some(i);
            let is_dragging_me = self.dragging_sidebar_tab == Some(tab_id);
            if !is_sel && (resp.hovered() || is_dragging_me) {
                ui.painter().rect_filled(
                    r,
                    CornerRadius::same(10),
                    Color32::from_rgba_unmultiplied(255, 255, 255, if is_dragging_me { 24 } else { 14 }),
                );
            }

            let fg = if is_sel {
                sel_fg
            } else if resp.hovered() || is_dragging_me {
                PEARL_WHITE
            } else {
                TEXT_SECONDARY
            };

            let ic = if tab_id == SidebarTabId::Favorites && is_sel {
                Icon::HeartFilled
            } else {
                icon
            };
            paint_icon(
                ui.painter(),
                Pos2::new(r.left() + 14.0, r.center().y),
                if compact { 13.5 } else { 15.0 },
                ic,
                fg,
            );
            let right_pad = if tab_id == SidebarTabId::Equalizer && self.config.eq_enabled {
                18.0
            } else {
                8.0
            };
            let txt_clip = Rect::from_min_max(
                Pos2::new(r.left() + 29.0, r.top()),
                Pos2::new(r.right() - right_pad, r.bottom()),
            );
            ui.painter().with_clip_rect(txt_clip).text(
                Pos2::new(r.left() + 29.0, r.center().y),
                Align2::LEFT_CENTER,
                label,
                FontId::proportional(if compact { 12.0 } else { 13.0 }),
                fg,
            );
            if tab_id == SidebarTabId::Equalizer && self.config.eq_enabled {
                ui.painter().circle_filled(
                    Pos2::new(r.right() - 10.0, r.center().y),
                    2.6,
                    if is_sel { sel_fg } else { accent },
                );
            }

            if resp.drag_started_by(PointerButton::Primary) {
                self.dragging_sidebar_tab = Some(tab_id);
            }
            if let Some(drag_id) = self.dragging_sidebar_tab {
                if drag_id != tab_id && ptr_down && ptr_pos.map(|p| r.contains(p)).unwrap_or(false) {
                    tab_swap_with = Some((drag_id, tab_id));
                }
            }
            if resp.clicked() {
                tab_action_activate = Some(tab_id);
            }

            resp.context_menu(|ui| {
                if ui.button(tr.ctx_tab_move_up).clicked() {
                    tab_action_move = Some((tab_id, -1));
                    ui.close_menu();
                }
                if ui.button(tr.ctx_tab_move_down).clicked() {
                    tab_action_move = Some((tab_id, 1));
                    ui.close_menu();
                }
                if visible_tabs.len() > 1 && ui.button(tr.ctx_tab_hide).clicked() {
                    tab_action_hide = Some(tab_id);
                    ui.close_menu();
                }
                if !hidden_tabs.is_empty() {
                    ui.separator();
                    ui.menu_button(tr.ctx_tab_show_hidden, |ui| {
                        for &hid in &hidden_tabs {
                            let (_, h_lbl) = sidebar_tab_meta(hid, tr);
                            if ui.button(h_lbl).clicked() {
                                tab_action_show = Some(hid);
                                ui.close_menu();
                            }
                        }
                    });
                }
            });
        }

        if !ptr_down {
            self.dragging_sidebar_tab = None;
        }
        if let Some((a, b)) = tab_swap_with {
            if let (Some(ia), Some(ib)) = (
                self.config.sidebar_tabs.iter().position(|e| e.id == a),
                self.config.sidebar_tabs.iter().position(|e| e.id == b),
            ) {
                self.config.sidebar_tabs.swap(ia, ib);
                self.config.save();
                emit_ui_sfx(ui.ctx(), UiSoundKind::SliderTick);
            }
        }
        if let Some((id, delta)) = tab_action_move {
            self.config.move_sidebar_tab(id, delta);
            emit_ui_sfx(ui.ctx(), UiSoundKind::SoftTap);
        }
        if let Some(id) = tab_action_hide {
            self.config.set_sidebar_tab_visible(id, false);
            emit_ui_sfx(ui.ctx(), UiSoundKind::SoftTap);
        }
        if let Some(id) = tab_action_show {
            self.config.set_sidebar_tab_visible(id, true);
            emit_ui_sfx(ui.ctx(), UiSoundKind::ToggleOn);
        }
        if let Some(tab_id) = tab_action_activate {
            self.push_nav_history();
            match tab_id {
                SidebarTabId::AllTracks => {
                    self.nav_tab = NavTab::AllTracks;
                    self.switch_center_mode(CenterMode::Library);
                }
                SidebarTabId::Favorites => {
                    self.nav_tab = NavTab::Favorites;
                    self.switch_center_mode(CenterMode::Library);
                }
                SidebarTabId::Artists => {
                    self.selected_artist_album = None;
                    self.nav_tab = NavTab::Artists;
                    self.switch_center_mode(CenterMode::Library);
                }
                SidebarTabId::Genres => {
                    self.nav_tab = NavTab::Genres;
                    self.switch_center_mode(CenterMode::Library);
                }
                SidebarTabId::Streaming => self.switch_center_mode(CenterMode::Streaming),
                SidebarTabId::YouTubeMusic => self.switch_center_mode(CenterMode::YouTubeMusic),
                SidebarTabId::Spotify => self.switch_center_mode(CenterMode::Spotify),
                SidebarTabId::YandexMusic => self.switch_center_mode(CenterMode::YandexMusic),
                SidebarTabId::Tidal => self.switch_center_mode(CenterMode::Tidal),
                SidebarTabId::Qobuz => self.switch_center_mode(CenterMode::Qobuz),
                SidebarTabId::Equalizer => self.switch_center_mode(CenterMode::Equalizer),
                SidebarTabId::Stats => self.switch_center_mode(CenterMode::Stats),
            }
            emit_ui_sfx(ui.ctx(), UiSoundKind::TabSwitch);
        }

        ui.add_space(7.0);
        ui.painter().line_segment(
            [
                Pos2::new(ui.cursor().left() + 4.0, ui.cursor().top()),
                Pos2::new(
                    ui.cursor().left() + ui.available_width() - 4.0,
                    ui.cursor().top(),
                ),
            ],
            Stroke::new(1.0_f32, BORDER_SUBTLE),
        );
        ui.add_space(6.0);

        ui.horizontal(|ui| {
            ui.label(RichText::new(tr.playlists).size(11.0).color(TEXT_DIM));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let add_resp = soft_icon_button_accent(
                    ui,
                    "sb_add_pl",
                    Icon::Plus,
                    24.0,
                    11.5,
                    self.creating_playlist || self.dragging_track.is_some(),
                    false,
                    accent,
                    bloom,
                );
                if self.dragging_track.is_some()
                    && add_resp.hovered()
                    && ui.ctx().input(|i| i.pointer.any_released())
                {
                    if let Some(dragged) = self.dragging_track.take() {
                        let new_id = self.config.create_playlist(String::new());
                        self.config.add_track_to_playlist(&new_id, dragged.path);
                        self.cached_visible_key = 0;
                        emit_ui_sfx(ui.ctx(), UiSoundKind::ToggleOn);
                    }
                } else if add_resp.clicked() {
                    self.creating_playlist = !self.creating_playlist;
                }
            });
        });

        if self.creating_playlist {
            ui.add_space(3.0);
            ui.horizontal(|ui| {
                let edit_w = (ui.available_width() - 40.0).max(48.0);
                let prev_pl_chars = self.new_playlist_name.chars().count();
                let edit = egui::TextEdit::singleline(&mut self.new_playlist_name)
                    .id(egui::Id::new("void_new_playlist_input"))
                    .hint_text(tr.new_playlist_hint)
                    .desired_width(edit_w);
                let resp = ui.add(edit);
                if resp.changed() {
                    let new_pl_chars = self.new_playlist_name.chars().count();
                    if new_pl_chars > prev_pl_chars {
                        emit_ui_sfx(ui.ctx(), UiSoundKind::KeyType);
                    } else if new_pl_chars < prev_pl_chars {
                        emit_ui_sfx(ui.ctx(), UiSoundKind::KeyBackspace);
                    }
                }
                let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                if soft_pill_button_accent(
                    ui,
                    "sb_ok_pl",
                    "OK",
                    Vec2::new(34.0, 24.0),
                    true,
                    true,
                    accent,
                    bloom,
                )
                .clicked()
                    || enter
                {
                    let name = std::mem::take(&mut self.new_playlist_name);
                    let id = self.config.create_playlist(name);
                    self.nav_tab = NavTab::Playlist(id);
                    self.switch_center_mode(CenterMode::Library);
                    self.creating_playlist = false;
                }
            });
        }

        ui.add_space(4.0);
        let sb_full_rect = ui.max_rect();
        let dock_h = if compact { 32.0_f32 } else { 35.0_f32 };
        let avail_pl_h = (ui.available_height() - (dock_h + 10.0)).max(24.0);

        let mut playlist_to_delete: Option<String> = None;
        let mut playlist_to_play: Option<String> = None;
        let mut playlist_to_edit: Option<crate::models::Playlist> = None;
        let mut pick_cover_for_pl: Option<String> = None;
        let mut reset_cover_for_pl: Option<String> = None;
        let mut dropped_on_pl: Option<(String, PathBuf)> = None;
        let pointer_pos = ui.ctx().input(|i| i.pointer.latest_pos());
        let released_now = ui.ctx().input(|i| i.pointer.any_released());

        ScrollArea::vertical()
            .id_salt("soft_playlists_scroll")
            .max_height(avail_pl_h)
            .show(ui, |ui| {
                if self.config.playlists.is_empty() {
                    ui.label(RichText::new(tr.no_playlists).size(11.0).color(TEXT_DIM));
                }
                let playlists_snapshot = self.config.playlists.clone();
                let row_w = ui.available_width().max(80.0);
                let pl_row_h = if compact { 36.0_f32 } else { 40.0_f32 };

                for pl in playlists_snapshot {
                    let target_tab = NavTab::Playlist(pl.id.clone());
                    let selected =
                        self.nav_tab == target_tab && self.center_mode == CenterMode::Library;
                    let cov_tex = self.resolve_playlist_cover_tex(&pl, ui.ctx());

                    let (row_r, row_resp) =
                        ui.allocate_exact_size(Vec2::new(row_w, pl_row_h), Sense::click());
                    let row_resp = row_resp.on_hover_cursor(CursorIcon::PointingHand);
                    let hov_t = ui.ctx().animate_bool_with_time_and_easing(
                        ui.make_persistent_id(("sb_pl_hov", &pl.id)),
                        row_resp.hovered(),
                        0.15,
                        egui::emath::easing::cubic_out,
                    );

                    if selected {
                        if bloom.is_on() {
                            paint_gaussian_bloom(
                                ui.painter(),
                                bloom.tex,
                                row_r,
                                accent,
                                bloom.strength * 0.24,
                            );
                        }
                        ui.painter().rect_filled(
                            row_r,
                            CornerRadius::same(9),
                            Color32::from_rgba_unmultiplied(
                                accent.r(),
                                accent.g(),
                                accent.b(),
                                36,
                            ),
                        );
                        ui.painter().rect_stroke(
                            row_r,
                            CornerRadius::same(9),
                            Stroke::new(
                                1.0_f32,
                                Color32::from_rgba_unmultiplied(
                                    accent.r(),
                                    accent.g(),
                                    accent.b(),
                                    96,
                                ),
                            ),
                            egui::StrokeKind::Inside,
                        );
                    } else if hov_t > 0.01 {
                        ui.painter().rect_filled(
                            row_r,
                            CornerRadius::same(9),
                            Color32::from_rgba_unmultiplied(255, 255, 255, (hov_t * 16.0) as u8),
                        );
                    }

                    let cov_sz = pl_row_h - 8.0;
                    let cov_r = Rect::from_min_size(
                        Pos2::new(row_r.left() + 5.0, row_r.center().y - cov_sz * 0.5),
                        Vec2::splat(cov_sz),
                    );
                    ui.painter().rect_filled(
                        cov_r,
                        CornerRadius::same(6),
                        Color32::from_rgba_unmultiplied(24, 24, 30, 225),
                    );
                    if let Some(tid) = cov_tex {
                        paint_rounded_uv_image(
                            ui.painter(),
                            tid,
                            cov_r,
                            6.0,
                            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                            PURE_WHITE,
                        );
                    } else {
                        paint_icon(ui.painter(), cov_r.center(), 13.0, Icon::Disc, accent);
                    }

                    let del_rect = Rect::from_center_size(
                        Pos2::new(row_r.right() - 12.0, row_r.center().y),
                        Vec2::splat(20.0),
                    );
                    let del_hov = pointer_pos.map(|p| del_rect.contains(p)).unwrap_or(false);

                    let txt_right = if hov_t > 0.05 {
                        del_rect.left() - 2.0
                    } else {
                        row_r.right() - 6.0
                    };
                    let txt_clip = Rect::from_min_max(
                        Pos2::new(cov_r.right() + 8.0, row_r.top() + 2.0),
                        Pos2::new(txt_right.max(cov_r.right() + 16.0), row_r.bottom() - 2.0),
                    );
                    let tp = ui.painter_at(txt_clip);
                    tp.text(
                        Pos2::new(txt_clip.left(), row_r.top() + if compact { 4.5 } else { 5.5 }),
                        Align2::LEFT_TOP,
                        &pl.name,
                        FontId::proportional(if compact { 12.0 } else { 12.8 }),
                        if selected { accent } else { PEARL_WHITE },
                    );
                    tp.text(
                        Pos2::new(
                            txt_clip.left(),
                            row_r.bottom() - if compact { 4.0 } else { 5.0 },
                        ),
                        Align2::LEFT_BOTTOM,
                        format!("{} • {}", tr.lbl_playlist_badge, pl.tracks.len()),
                        FontId::proportional(10.0),
                        TEXT_SECONDARY,
                    );

                    if hov_t > 0.05 {
                        paint_icon(
                            ui.painter(),
                            del_rect.center(),
                            10.5,
                            Icon::Trash,
                            if del_hov {
                                Color32::from_rgb(245, 110, 110)
                            } else {
                                TEXT_DIM
                            },
                        );
                    }

                    if row_resp.clicked() {
                        if let Some(pos) = row_resp.interact_pointer_pos() {
                            if del_rect.contains(pos) {
                                playlist_to_delete = Some(pl.id.clone());
                            } else if cov_r.contains(pos) && selected {
                                pick_cover_for_pl = Some(pl.id.clone());
                            } else {
                                self.push_nav_history();
                                self.nav_tab = target_tab;
                                self.center_mode = CenterMode::Library;
                                self.top_pill_spring.target = 0.0;
                                self.view_slide_spring.pos = 24.0;
                                self.view_slide_spring.target = 0.0;
                                emit_ui_sfx(ui.ctx(), UiSoundKind::TabSwitch);
                            }
                        }
                    }

                    row_resp.context_menu(|ui| {
                        if ui.button(tr.ctx_play).clicked() {
                            playlist_to_play = Some(pl.id.clone());
                            ui.close_menu();
                        }
                        if ui.button(tr.btn_pl_edit_details).clicked() {
                            playlist_to_edit = Some(pl.clone());
                            ui.close_menu();
                        }
                        if ui.button(tr.tip_playlist_cover).clicked() {
                            pick_cover_for_pl = Some(pl.id.clone());
                            ui.close_menu();
                        }
                        if pl.custom_cover.is_some() && ui.button(tr.btn_clear_bg).clicked() {
                            reset_cover_for_pl = Some(pl.id.clone());
                            ui.close_menu();
                        }
                        ui.separator();
                        if ui
                            .button(
                                RichText::new(tr.btn_pl_delete)
                                    .color(Color32::from_rgb(245, 115, 115)),
                            )
                            .clicked()
                        {
                            playlist_to_delete = Some(pl.id.clone());
                            ui.close_menu();
                        }
                    });

                    // Highlight & accept Drag-and-Drop track onto this playlist row!
                    if let Some(ref dragged) = self.dragging_track {
                        let drop_r = row_r.expand(1.5);
                        if pointer_pos.map(|p| drop_r.contains(p)).unwrap_or(false) {
                            ui.painter().rect_filled(
                                drop_r,
                                CornerRadius::same(9),
                                Color32::from_rgba_unmultiplied(
                                    accent.r(),
                                    accent.g(),
                                    accent.b(),
                                    48,
                                ),
                            );
                            ui.painter().rect_stroke(
                                drop_r,
                                CornerRadius::same(9),
                                Stroke::new(1.6_f32, accent),
                                egui::StrokeKind::Inside,
                            );
                            if released_now {
                                dropped_on_pl = Some((pl.id.clone(), dragged.path.clone()));
                            }
                        }
                    }
                }
            });

        if let Some((pl_id, track_path)) = dropped_on_pl {
            self.config.add_track_to_playlist(&pl_id, track_path);
            self.dragging_track = None;
            self.cached_visible_key = 0;
            emit_ui_sfx(ui.ctx(), UiSoundKind::ToggleOn);
        }
        if let Some(pl) = playlist_to_edit {
            self.push_nav_history();
            self.nav_tab = NavTab::Playlist(pl.id.clone());
            self.center_mode = CenterMode::Library;
            self.editing_playlist_id = Some(pl.id);
            self.edit_pl_name = pl.name;
            self.edit_pl_desc = pl.description;
        }
        if let Some(play_pl_id) = playlist_to_play {
            if let Some(pl) = self.config.playlists.iter().find(|p| p.id == play_pl_id) {
                if let Some(first) = pl.tracks.first().cloned() {
                    let q = pl.tracks.clone();
                    let ctx_c = ui.ctx().clone();
                    self.play_track_from_queue(&first, q, Some(&ctx_c), 1.0);
                }
            }
        }
        if let Some(pl_id) = pick_cover_for_pl {
            self.pick_playlist_custom_cover(pl_id);
        }
        if let Some(pl_id) = reset_cover_for_pl {
            self.playlist_custom_thumbs.remove(&pl_id);
            self.config.set_playlist_cover(&pl_id, None);
        }
        if let Some(del_id) = playlist_to_delete {
            let name = self
                .config
                .playlists
                .iter()
                .find(|p| p.id == del_id)
                .map(|p| p.name.clone())
                .unwrap_or_default();
            self.pending_confirm = Some(PendingConfirmAction::DeletePlaylist { id: del_id, name });
        }

        // Fixed Symmetric 4-Slot Smoked-Glass Bottom Toolbar Dock (transparent with panel_opacity!)
        let dock_rect = Rect::from_min_max(
            Pos2::new(sb_full_rect.left(), sb_full_rect.bottom() - dock_h),
            sb_full_rect.max,
        );
        let dock_op = self.config.ui_prefs.panel_opacity.clamp(0.0, 1.0);
        let dock_alpha = (dock_op * 178.0).round() as u8;
        if dock_alpha > 2 {
            ui.painter().rect_filled(
                dock_rect,
                CornerRadius::same(11),
                Color32::from_rgba_unmultiplied(20, 20, 26, dock_alpha),
            );
            ui.painter().rect_stroke(
                dock_rect,
                CornerRadius::same(11),
                Stroke::new(
                    1.0_f32,
                    Color32::from_rgba_unmultiplied(255, 255, 255, (dock_op * 24.0) as u8),
                ),
                egui::StrokeKind::Inside,
            );
        }

        let slot_w = dock_rect.width() / 4.0;
        let dock_actions = [
            (Icon::Folder, tr.change_folder_tip, 0usize),
            (Icon::FolderPlus, tr.add_folder_tip, 1usize),
            (Icon::FileAudio, tr.open_file_tip, 2usize),
            (Icon::Refresh, tr.rescan_tip, 3usize),
        ];
        for (ic, tip, act_idx) in dock_actions {
            let sr = Rect::from_min_size(
                Pos2::new(dock_rect.left() + (act_idx as f32) * slot_w, dock_rect.top()),
                Vec2::new(slot_w, dock_h),
            );
            let s_resp = ui
                .interact(sr, ui.id().with(("sb_bot_dock", act_idx)), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text(tip);
            let h_t = ui.ctx().animate_bool_with_time_and_easing(
                ui.make_persistent_id(("sb_bot_dock_h", act_idx)),
                s_resp.hovered(),
                0.15,
                egui::emath::easing::cubic_out,
            );
            if h_t > 0.01 {
                ui.painter().rect_filled(
                    sr.shrink2(Vec2::new(3.0, 3.0)),
                    CornerRadius::same(8),
                    Color32::from_rgba_unmultiplied(255, 255, 255, (h_t * 24.0) as u8),
                );
            }
            let ic_col = lerp_color32(TEXT_SECONDARY, PEARL_WHITE, h_t);
            paint_icon(
                ui.painter(),
                sr.center(),
                if compact { 14.0 } else { 15.0 },
                ic,
                ic_col,
            );
            if s_resp.clicked() {
                emit_ui_sfx(ui.ctx(), UiSoundKind::SoftTap);
                match act_idx {
                    0 => self.pick_primary_music_folder(true),
                    1 => self.pick_primary_music_folder(false),
                    2 => self.pick_single_media_file(),
                    _ => self.start_rescan(),
                }
            }
        }
    }

    fn draw_library_workspace(&mut self, ui: &mut Ui, ctx: &Context, compact: bool) {
        let tr = self.config.language.tr();
        let prefs = self.config.ui_prefs.clone();
        let accent = self.current_accent();
        let bloom = self.current_bloom();
        let blur_amt = self.current_blur_amt();

        // NON-OVERLAPPING TRACK LIST HEADER BAR:
        // Right View Switcher (`[ List | Tiles | Compact ]`) is reserved FIRST;
        // Left Sort Tabs automatically fit / scroll horizontally inside remaining width!
        let hdr_h = if compact { 27.0_f32 } else { 30.0_f32 };
        // If viewing a Playlist, render the Spotify-style Hero Header + Action Bar right at the top!
        let in_playlist_id = if let NavTab::Playlist(ref pid) = self.nav_tab {
            Some(pid.clone())
        } else {
            None
        };
        if let Some(ref pl_id) = in_playlist_id {
            if self.draw_spotify_playlist_hero(ui, ctx, pl_id, compact) {
                return;
            }
        }

        let show_top_bar_row = in_playlist_id.is_none() || !self.playlist_custom_order;
        if show_top_bar_row {
            let (hdr_rect, _) =
                ui.allocate_exact_size(Vec2::new(ui.available_width(), hdr_h), Sense::hover());

            let slot_w = if compact { 30.0_f32 } else { 33.0_f32 };
            let cap_h = if compact { 26.0_f32 } else { 29.0_f32 };
            let cap_w = slot_w * 3.0 + 6.0;
            let vm_rect = Rect::from_min_size(
                Pos2::new(
                    (hdr_rect.right() - cap_w).max(hdr_rect.left()),
                    hdr_rect.center().y - cap_h * 0.5,
                ),
                Vec2::new(cap_w, cap_h),
            );

            // Paint Right View Switcher (only if not already shown in Playlist Action Bar)
            if in_playlist_id.is_none() {
                let vm_target = match self.config.view_mode {
                    LibraryViewMode::List => 0.0,
                    LibraryViewMode::Tiles => 1.0,
                    LibraryViewMode::Compact => 2.0,
                };
                self.view_mode_pill_spring.target = vm_target;

                ui.painter().rect_filled(
                    vm_rect,
                    CornerRadius::same(11),
                    Color32::from_rgba_unmultiplied(20, 20, 24, 195),
                );
                ui.painter().rect_stroke(
                    vm_rect,
                    CornerRadius::same(11),
                    Stroke::new(1.0_f32, BORDER_SUBTLE),
                    egui::StrokeKind::Inside,
                );

                let v_pos = self.view_mode_pill_spring.pos;
                let v_pill = Rect::from_min_size(
                    Pos2::new(vm_rect.left() + 3.0 + v_pos * slot_w, vm_rect.top() + 2.5),
                    Vec2::new(slot_w, cap_h - 5.0),
                );
                if bloom.is_on() {
                    paint_gaussian_bloom(
                        ui.painter(),
                        bloom.tex,
                        v_pill,
                        accent,
                        bloom.strength * 0.35,
                    );
                }
                draw_motion_blurred_rect(
                    ui.painter(),
                    v_pill,
                    9,
                    accent,
                    Stroke::NONE,
                    Vec2::new(self.view_mode_pill_spring.vel * slot_w, 0.0),
                    blur_amt,
                );

                let vm_modes = [
                    (LibraryViewMode::List, Icon::ViewList, tr.tip_view_list),
                    (LibraryViewMode::Tiles, Icon::ViewTiles, tr.tip_view_tiles),
                    (LibraryViewMode::Compact, Icon::ViewCompact, tr.tip_view_compact),
                ];
                let on_fg = contrast_fg(accent);
                for (i, (vm, ic, tip)) in vm_modes.into_iter().enumerate() {
                    let sr = Rect::from_min_size(
                        Pos2::new(vm_rect.left() + 3.0 + (i as f32) * slot_w, vm_rect.top()),
                        Vec2::new(slot_w, cap_h),
                    );
                    let r_resp = ui
                        .interact(sr, ui.id().with(("inlist_vm", i)), Sense::click())
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_text(tip);
                    let dist = (v_pos - i as f32).abs().clamp(0.0, 1.0);
                    let off_c = if r_resp.hovered() {
                        PEARL_WHITE
                    } else {
                        TEXT_SECONDARY
                    };
                    paint_icon(
                        ui.painter(),
                        sr.center(),
                        13.5,
                        ic,
                        lerp_color32(on_fg, off_c, dist),
                    );
                    if r_resp.clicked() {
                        self.config.view_mode = vm;
                        self.config.save();
                    }
                }
            }

            // Paint Left Sort Tabs as a sleek Unified Segmented Smoked-Glass Rail
            let right_limit = if in_playlist_id.is_none() {
                (vm_rect.left() - 10.0).max(hdr_rect.left())
            } else {
                hdr_rect.right()
            };
            let tabs_zone = Rect::from_min_max(hdr_rect.min, Pos2::new(right_limit, hdr_rect.bottom()));
            if prefs.show_sort_bar && tabs_zone.width() > 90.0 {
                let mut tabs_ui = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(tabs_zone)
                        .layout(Layout::left_to_right(Align::Center)),
                );
                // Expand vertical clip slightly so soft Gaussian bloom around the active pill is NEVER chopped into a harsh box!
                tabs_ui.set_clip_rect(Rect::from_min_max(
                    Pos2::new(tabs_zone.left() - 4.0, tabs_zone.top() - 10.0),
                    Pos2::new(tabs_zone.right() + 2.0, tabs_zone.bottom() + 10.0),
                ));

                ScrollArea::horizontal()
                    .id_salt("sort_tabs_hscroll")
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                    .show(&mut tabs_ui, |ui| {
                        let sort_fields = [
                            (SortField::Artist, tr.sort_artist),
                            (SortField::Genre, tr.sort_genre),
                            (SortField::Title, tr.sort_title),
                            (SortField::Album, tr.sort_album),
                            (SortField::Duration, tr.sort_duration),
                            (SortField::Quality, tr.sort_quality),
                        ];

                        let tight = tabs_zone.width() < 430.0;
                        let tab_h = cap_h;
                        let font = FontId::proportional(if tight {
                            11.0
                        } else if compact {
                            11.5
                        } else {
                            12.0
                        });
                        let pad_w = if tight {
                            15.0
                        } else if compact {
                            19.0
                        } else {
                            23.0
                        };
                        let rail_pad = 3.0_f32;
                        let seg_gap = 2.0_f32;

                        let mut widths: Vec<f32> = Vec::with_capacity(sort_fields.len());
                        for &(f, name) in &sort_fields {
                            let g = ui
                                .painter()
                                .layout_no_wrap(name.to_string(), font.clone(), PEARL_WHITE);
                            let arrow_extra = if self.config.sort_field == f {
                                12.0
                            } else {
                                0.0
                            };
                            widths.push((g.size().x + pad_w + arrow_extra).max(46.0));
                        }

                        let total_tabs_w: f32 = widths.iter().sum::<f32>()
                            + seg_gap * ((widths.len() - 1) as f32)
                            + rail_pad * 2.0;
                        let (strip_rect, _) =
                            ui.allocate_exact_size(Vec2::new(total_tabs_w, tab_h), Sense::hover());

                        let rail_alpha =
                            (prefs.panel_opacity.clamp(0.0, 1.0) * 195.0).round() as u8;
                        if rail_alpha > 2 {
                            ui.painter().rect_filled(
                                strip_rect,
                                CornerRadius::same(11),
                                Color32::from_rgba_unmultiplied(18, 18, 22, rail_alpha),
                            );
                            ui.painter().rect_stroke(
                                strip_rect,
                                CornerRadius::same(11),
                                Stroke::new(
                                    1.0_f32,
                                    Color32::from_rgba_unmultiplied(
                                        255,
                                        255,
                                        255,
                                        (prefs.panel_opacity.clamp(0.0, 1.0) * 20.0) as u8,
                                    ),
                                ),
                                egui::StrokeKind::Inside,
                            );
                        }

                        let mut cur_x = rail_pad;
                        let mut active_local_x = rail_pad;
                        let mut active_w = widths[0];
                        let mut active_idx = 0usize;
                        let mut tab_rects = Vec::with_capacity(sort_fields.len());

                        for (i, &(f, _)) in sort_fields.iter().enumerate() {
                            let w = widths[i];
                            let r = Rect::from_min_size(
                                Pos2::new(strip_rect.left() + cur_x, strip_rect.top() + 2.5),
                                Vec2::new(w, tab_h - 5.0),
                            );
                            tab_rects.push((r, f));
                            if self.config.sort_field == f {
                                active_local_x = cur_x;
                                active_w = w;
                                active_idx = i;
                            }
                            cur_x += w + seg_gap;
                        }

                        if !self.sort_pill_primed {
                            self.sort_pill_x_spring.pos = active_local_x;
                            self.sort_pill_w_spring.pos = active_w;
                            self.sort_pill_primed = true;
                        }
                        self.sort_pill_x_spring.target = active_local_x;
                        self.sort_pill_w_spring.target = active_w;

                        let mut hover_factors = [0.0_f32; 6];
                        for (i, &(r, f)) in tab_rects.iter().enumerate() {
                            let hit_r = r.expand2(Vec2::new(0.5, 2.5));
                            let resp = ui
                                .interact(hit_r, ui.id().with(("anim_sort_tab", i)), Sense::click())
                                .on_hover_cursor(CursorIcon::PointingHand);
                            let hover_t = ui.ctx().animate_bool_with_time_and_easing(
                                ui.make_persistent_id(("sort_tab_h", i)),
                                resp.hovered(),
                                0.15,
                                egui::emath::easing::cubic_out,
                            );
                            hover_factors[i] = hover_t;

                            if self.config.sort_field != f && hover_t > 0.01 {
                                ui.painter().rect_filled(
                                    r,
                                    CornerRadius::same(8),
                                    Color32::from_rgba_unmultiplied(
                                        255,
                                        255,
                                        255,
                                        (hover_t * 20.0) as u8,
                                    ),
                                );
                            }
                            // Hairline divider only between inactive neighbours
                            if i + 1 < tab_rects.len() && i != active_idx && i + 1 != active_idx {
                                let div_x = r.right() + seg_gap * 0.5;
                                ui.painter().line_segment(
                                    [
                                        Pos2::new(div_x, strip_rect.top() + 7.5),
                                        Pos2::new(div_x, strip_rect.bottom() - 7.5),
                                    ],
                                    Stroke::new(
                                        1.0_f32,
                                        Color32::from_rgba_unmultiplied(255, 255, 255, 11),
                                    ),
                                );
                            }
                            if resp.clicked() {
                                if self.config.sort_field == f {
                                    self.config.sort_ascending = !self.config.sort_ascending;
                                    emit_ui_sfx(
                                        ui.ctx(),
                                        if self.config.sort_ascending {
                                            UiSoundKind::ToggleOn
                                        } else {
                                            UiSoundKind::ToggleOff
                                        },
                                    );
                                } else {
                                    self.config.sort_field = f;
                                    self.config.sort_ascending = true;
                                    emit_ui_sfx(ui.ctx(), UiSoundKind::TabSwitch);
                                }
                                self.cached_visible_key = 0;
                                self.config.save();
                            }
                        }

                        let glide_rect = Rect::from_min_size(
                            Pos2::new(
                                strip_rect.left() + self.sort_pill_x_spring.pos,
                                strip_rect.top() + 2.5,
                            ),
                            Vec2::new(self.sort_pill_w_spring.pos.max(36.0), tab_h - 5.0),
                        );
                        if bloom.is_on() {
                            paint_gaussian_bloom(
                                ui.painter(),
                                bloom.tex,
                                glide_rect.shrink(2.0),
                                accent,
                                bloom.strength * 0.30,
                            );
                        }
                        draw_motion_blurred_rect(
                            ui.painter(),
                            glide_rect,
                            8,
                            accent,
                            Stroke::NONE,
                            Vec2::new(self.sort_pill_x_spring.vel, 0.0),
                            blur_amt,
                        );

                        let on_fg = contrast_fg(accent);
                        for (i, &(r, f)) in tab_rects.iter().enumerate() {
                            let (_, name) = sort_fields[i];
                            let overlap_w = r.intersect(glide_rect).width().max(0.0);
                            let cov = (overlap_w / r.width().max(1.0)).clamp(0.0, 1.0);
                            let base_off = lerp_color32(TEXT_SECONDARY, PEARL_WHITE, hover_factors[i]);
                            let col = lerp_color32(base_off, on_fg, cov);

                            if self.config.sort_field == f {
                                let g = ui.painter().layout_no_wrap(
                                    name.to_string(),
                                    font.clone(),
                                    col,
                                );
                                let total_in = g.size().x + 11.5;
                                let start_x = r.center().x - total_in * 0.5;
                                ui.painter().galley(
                                    Pos2::new(start_x, r.center().y - g.size().y * 0.5),
                                    g,
                                    col,
                                );
                                paint_icon(
                                    ui.painter(),
                                    Pos2::new(start_x + total_in - 4.0, r.center().y + 0.5),
                                    9.5,
                                    if self.config.sort_ascending {
                                        Icon::SortAsc
                                    } else {
                                        Icon::SortDesc
                                    },
                                    col,
                                );
                            } else {
                                ui.painter().text(
                                    r.center(),
                                    Align2::CENTER_CENTER,
                                    name,
                                    font.clone(),
                                    col,
                                );
                            }
                        }
                    });
            }

            ui.add_space(4.0);
        }

        if self.nav_tab == NavTab::Artists {
            if self.selected_artist_album.is_none() {
                self.draw_artists_albums_split_browser(ui, compact);
                return;
            } else {
                let artist_disp = self
                    .selected_artist_filter
                    .as_ref()
                    .and_then(|key| {
                        self.tracks.iter().find_map(|t| {
                            t.artists
                                .iter()
                                .find(|a| a.trim().to_lowercase() == *key)
                                .cloned()
                        })
                    })
                    .or_else(|| self.selected_artist_filter.clone())
                    .unwrap_or_default();
                let album_disp = match &self.selected_artist_album {
                    Some(ArtistAlbumView::Album(a)) => a.clone(),
                    _ => tr.lbl_all_artist_tracks.to_string(),
                };
                ui.horizontal(|ui| {
                    if soft_pill_button_accent(
                        ui,
                        "btn_back_artists_split",
                        tr.btn_back_to_artists,
                        Vec2::new(156.0, 27.0),
                        true,
                        false,
                        accent,
                        bloom,
                    )
                    .clicked()
                    {
                        self.push_nav_history();
                        self.selected_artist_album = None;
                        self.view_slide_spring.pos = -28.0;
                        self.view_slide_spring.target = 0.0;
                    }
                    ui.add_space(8.0);
                    let (ink_pri, ink_sec, _) = self.stage_ink_colors();
                    ui.label(RichText::new(artist_disp).size(13.5).color(ink_pri));
                    ui.label(RichText::new(" / ").size(13.0).color(TEXT_DIM));
                    ui.label(RichText::new(album_disp).size(13.0).color(ink_sec));
                });
                ui.add_space(6.0);
            }
        } else if self.nav_tab == NavTab::Genres {
            let mut counts: BTreeMap<String, usize> = BTreeMap::new();
            for t in &self.tracks {
                *counts.entry(t.genre.clone()).or_insert(0) += 1;
            }
            let gen_strip_rect = Rect::from_min_size(
                ui.cursor().min,
                Vec2::new(ui.available_width(), 29.0),
            );
            let ptr_in_genres = ctx.input(|i| {
                i.pointer
                    .hover_pos()
                    .map(|p| gen_strip_rect.expand(3.0).contains(p))
                    .unwrap_or(false)
            });
            let mut wheel_dx = 0.0_f32;
            if ptr_in_genres {
                ctx.input_mut(|i| {
                    let dy = if i.smooth_scroll_delta.y.abs() > 0.1 {
                        i.smooth_scroll_delta.y
                    } else {
                        i.raw_scroll_delta.y
                    };
                    if dy.abs() > 0.1 {
                        wheel_dx = dy * 1.45;
                        i.smooth_scroll_delta.y = 0.0;
                        i.raw_scroll_delta.y = 0.0;
                    }
                });
            }
            ScrollArea::horizontal()
                .id_salt("soft_gen_chips")
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                .show(ui, |ui| {
                    if wheel_dx.abs() > 0.1 {
                        ui.scroll_with_delta(Vec2::new(wheel_dx, 0.0));
                    }
                    ui.horizontal(|ui| {
                        let all_sel = self.selected_genre_filter.is_none();
                        if soft_pill_button_accent(
                            ui,
                            "gen_all",
                            tr.all_genres,
                            Vec2::new(54.0, 25.0),
                            all_sel,
                            all_sel,
                            accent,
                            bloom,
                        )
                        .clicked()
                            && !all_sel
                        {
                            self.push_nav_history();
                            self.selected_genre_filter = None;
                        }
                        for (genre, _) in counts {
                            let sel =
                                self.selected_genre_filter.as_deref() == Some(genre.as_str());
                            let gw = (genre.chars().count() as f32 * 7.2 + 22.0).clamp(58.0, 140.0);
                            if soft_pill_button_accent(
                                ui,
                                ("gen_c", &genre),
                                &genre,
                                Vec2::new(gw, 25.0),
                                sel,
                                sel,
                                accent,
                                bloom,
                            )
                            .clicked()
                                && !sel
                            {
                                self.push_nav_history();
                                self.selected_genre_filter = Some(genre);
                            }
                        }
                    });
                });
            ui.add_space(4.0);
        }

        let visible_tracks = self.get_visible_tracks_rc();
        if visible_tracks.is_empty() {
            ui.vertical_centered(|ui| {
                ui.add_space(ui.available_height() * 0.34);
                ui.label(
                    RichText::new(tr.empty_section)
                        .size(15.5)
                        .color(TEXT_SECONDARY),
                );
                ui.add_space(12.0);
                if self.tracks.is_empty()
                    && soft_pill_button_accent(
                        ui,
                        "empty_choose_folder",
                        tr.choose_music_folder,
                        Vec2::new(220.0, 36.0),
                        true,
                        true,
                        accent,
                        bloom,
                    )
                    .clicked()
                {
                    self.pick_primary_music_folder(true);
                }
            });
            return;
        }

        match self.config.view_mode {
            LibraryViewMode::Tiles => {
                self.draw_tiles_grid_view(ui, ctx, &visible_tracks, compact);
            }
            LibraryViewMode::List => {
                self.draw_adaptive_rows_view(ui, ctx, &visible_tracks, compact, false);
            }
            LibraryViewMode::Compact => {
                self.draw_adaptive_rows_view(ui, ctx, &visible_tracks, true, true);
            }
        }
    }

    /// Split-screen Artists (Left) + Albums of Selected Artist (Right), with user-resizable divider!
    fn draw_artists_albums_split_browser(&mut self, ui: &mut Ui, compact: bool) {
        let tr = self.config.language.tr();
        let accent = self.current_accent();
        let bloom = self.current_bloom();
        let q = self.search_query.trim().to_lowercase();

        let mut artist_map: BTreeMap<String, (String, usize, BTreeMap<String, (String, usize)>)> =
            BTreeMap::new();

        for t in &self.tracks {
            let names: Vec<String> = if t.artists.is_empty() {
                vec![t.artist.clone()]
            } else {
                t.artists.clone()
            };
            for raw_name in names {
                let clean = raw_name.trim();
                if clean.is_empty() {
                    continue;
                }
                let key = clean.to_lowercase();
                if !q.is_empty()
                    && !key.contains(&q)
                    && !t.album.to_lowercase().contains(&q)
                    && !t.title.to_lowercase().contains(&q)
                {
                    continue;
                }
                let entry = artist_map
                    .entry(key)
                    .or_insert_with(|| (clean.to_string(), 0, BTreeMap::new()));
                entry.1 += 1;
                let alb_clean = t.album.trim();
                let alb_key = alb_clean.to_lowercase();
                let alb_entry = entry
                    .2
                    .entry(alb_key)
                    .or_insert_with(|| (alb_clean.to_string(), 0));
                alb_entry.1 += 1;
            }
        }

        let artist_list: Vec<(String, String, usize)> = artist_map
            .iter()
            .map(|(k, (disp, cnt, _))| (k.clone(), disp.clone(), *cnt))
            .collect();

        if artist_list.is_empty() {
            ui.vertical_centered(|ui| {
                ui.add_space(ui.available_height() * 0.35);
                ui.label(
                    RichText::new(tr.empty_section)
                        .size(15.0)
                        .color(TEXT_SECONDARY),
                );
            });
            return;
        }

        if self
            .selected_artist_filter
            .as_ref()
            .map(|k| !artist_map.contains_key(k))
            .unwrap_or(true)
        {
            self.selected_artist_filter = Some(artist_list[0].0.clone());
        }

        let avail = ui.available_size();
        let gap = 12.0_f32;
        let pane_h = (avail.y - 4.0).max(120.0);
        let usable_w = (avail.x - gap).max(240.0);
        let ratio = self.config.layout.artists_split_ratio.clamp(0.22, 0.78);
        let left_w = (usable_w * ratio).clamp(120.0, usable_w - 120.0);
        let right_w = (usable_w - left_w).max(120.0);
        let row_h = if compact { 34.0 } else { 38.0 };

        let (split_area, _) =
            ui.allocate_exact_size(Vec2::new(avail.x, pane_h), Sense::hover());
        let left_rect = Rect::from_min_size(split_area.min, Vec2::new(left_w, pane_h));
        let divider_rect = Rect::from_min_size(
            Pos2::new(left_rect.right(), split_area.top()),
            Vec2::new(gap, pane_h),
        );
        let right_rect = Rect::from_min_size(
            Pos2::new(divider_rect.right(), split_area.top()),
            Vec2::new(right_w, pane_h),
        );

        // Interactive vertical splitter between Artists & Albums panes!
        let div_resp = ui
            .interact(
                divider_rect,
                ui.id().with("artists_albums_splitter"),
                Sense::click_and_drag(),
            )
            .on_hover_cursor(CursorIcon::ResizeHorizontal);
        paint_compartment_grip(
            ui.painter(),
            divider_rect.center(),
            false,
            div_resp.hovered() || div_resp.dragged(),
            accent,
        );
        if div_resp.double_clicked() {
            self.config.layout.artists_split_ratio = LayoutConfig::default().artists_split_ratio;
            self.config.save();
        } else if div_resp.dragged() {
            let new_ratio =
                (self.config.layout.artists_split_ratio + div_resp.drag_delta().x / usable_w)
                    .clamp(0.22, 0.78);
            self.config.layout.artists_split_ratio = new_ratio;
        }
        if div_resp.drag_stopped() {
            self.config.save();
        }

        let pane_op = self.config.ui_prefs.panel_opacity.clamp(0.0, 1.0);
        let pane_a = (pane_op * 215.0).round() as u8;
        let pane_border = Color32::from_rgba_unmultiplied(
            255,
            255,
            255,
            if pane_op <= 0.015 {
                0
            } else {
                (10.0 + pane_op * 18.0) as u8
            },
        );

        // LEFT PANE: Artists
        if pane_a > 0 {
            ui.painter().rect_filled(
                left_rect,
                CornerRadius::same(14),
                Color32::from_rgba_unmultiplied(14, 14, 18, pane_a),
            );
            ui.painter().rect_stroke(
                left_rect,
                CornerRadius::same(14),
                Stroke::new(1.0_f32, pane_border),
                egui::StrokeKind::Inside,
            );
        }

        let mut left_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(left_rect.shrink(8.0))
                .layout(Layout::top_down(Align::Min)),
        );
        left_ui.set_clip_rect(left_rect.shrink(3.0));
        left_ui.label(
            RichText::new(format!("{} ({})", tr.artists, artist_list.len()))
                .size(11.5)
                .color(TEXT_DIM),
        );
        left_ui.add_space(4.0);

        ScrollArea::vertical()
            .id_salt("artists_vertical_pane")
            .auto_shrink([false, false])
            .show_rows(&mut left_ui, row_h, artist_list.len(), |ui, range| {
                let sel_fg = contrast_fg(accent);
                for idx in range {
                    let (ref key, ref disp, count) = artist_list[idx];
                    let is_sel = self.selected_artist_filter.as_deref() == Some(key.as_str());
                    let (r, resp) = ui.allocate_exact_size(
                        Vec2::new(ui.available_width(), row_h - 2.0),
                        Sense::click(),
                    );
                    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
                    let hov_t = ui.ctx().animate_bool_with_time_and_easing(
                        ui.make_persistent_id(("art_row_h", key)),
                        resp.hovered(),
                        0.15,
                        egui::emath::easing::cubic_out,
                    );

                    if is_sel {
                        if bloom.is_on() {
                            paint_gaussian_bloom(
                                ui.painter(),
                                bloom.tex,
                                r,
                                accent,
                                bloom.strength * 0.28,
                            );
                        }
                        ui.painter().rect_filled(r, CornerRadius::same(10), accent);
                    } else if hov_t > 0.01 {
                        ui.painter().rect_filled(
                            r,
                            CornerRadius::same(10),
                            Color32::from_rgba_unmultiplied(255, 255, 255, (hov_t * 18.0) as u8),
                        );
                    }

                    let fg = if is_sel {
                        sel_fg
                    } else if hov_t > 0.1 {
                        PEARL_WHITE
                    } else {
                        TEXT_PRIMARY
                    };
                    let cnt_col = if is_sel { sel_fg } else { TEXT_SECONDARY };

                    paint_icon(
                        ui.painter(),
                        Pos2::new(r.left() + 14.0, r.center().y),
                        13.5,
                        Icon::Artist,
                        fg,
                    );
                    let text_clip = Rect::from_min_max(
                        Pos2::new(r.left() + 28.0, r.top()),
                        Pos2::new((r.right() - 38.0).max(r.left() + 34.0), r.bottom()),
                    );
                    ui.painter().with_clip_rect(text_clip).text(
                        Pos2::new(r.left() + 28.0, r.center().y),
                        Align2::LEFT_CENTER,
                        disp,
                        FontId::proportional(if compact { 12.5 } else { 13.5 }),
                        fg,
                    );
                    ui.painter().text(
                        Pos2::new(r.right() - 10.0, r.center().y),
                        Align2::RIGHT_CENTER,
                        format!("{count}"),
                        FontId::monospace(10.5),
                        cnt_col,
                    );

                    if resp.clicked() && !is_sel {
                        self.push_nav_history();
                        self.selected_artist_filter = Some(key.clone());
                        emit_ui_sfx(ui.ctx(), UiSoundKind::TabSwitch);
                    }
                }
            });

        // RIGHT PANE: Albums of Selected Artist
        if pane_a > 0 {
            ui.painter().rect_filled(
                right_rect,
                CornerRadius::same(14),
                Color32::from_rgba_unmultiplied(14, 14, 18, pane_a),
            );
            ui.painter().rect_stroke(
                right_rect,
                CornerRadius::same(14),
                Stroke::new(1.0_f32, pane_border),
                egui::StrokeKind::Inside,
            );
        }

        let mut right_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(right_rect.shrink(8.0))
                .layout(Layout::top_down(Align::Min)),
        );
        right_ui.set_clip_rect(right_rect.shrink(3.0));

        if let Some(sel_key) = self.selected_artist_filter.clone() {
            if let Some((art_disp, total_cnt, albums)) = artist_map.get(&sel_key) {
                right_ui.label(
                    RichText::new(format!("{art_disp}  •  {}", tr.lbl_artist_albums))
                        .size(12.0)
                        .color(accent),
                );
                right_ui.add_space(4.0);

                let album_vec: Vec<(String, usize)> = albums.values().cloned().collect();

                ScrollArea::vertical()
                    .id_salt(("artist_albums_pane", &sel_key))
                    .auto_shrink([false, false])
                    .show(&mut right_ui, |ui| {
                        let (all_r, all_resp) = ui.allocate_exact_size(
                            Vec2::new(ui.available_width(), row_h),
                            Sense::click(),
                        );
                        let all_resp = all_resp.on_hover_cursor(CursorIcon::PointingHand);
                        let all_hov = ui.ctx().animate_bool_with_time_and_easing(
                            ui.make_persistent_id(("alb_all_h", &sel_key)),
                            all_resp.hovered(),
                            0.16,
                            egui::emath::easing::cubic_out,
                        );
                        ui.painter().rect_filled(
                            all_r,
                            CornerRadius::same(10),
                            Color32::from_rgba_unmultiplied(
                                accent.r(),
                                accent.g(),
                                accent.b(),
                                (24.0 + all_hov * 32.0) as u8,
                            ),
                        );
                        ui.painter().rect_stroke(
                            all_r,
                            CornerRadius::same(10),
                            Stroke::new(
                                1.0_f32,
                                Color32::from_rgba_unmultiplied(
                                    accent.r(),
                                    accent.g(),
                                    accent.b(),
                                    80,
                                ),
                            ),
                            egui::StrokeKind::Inside,
                        );
                        paint_icon(
                            ui.painter(),
                            Pos2::new(all_r.left() + 15.0, all_r.center().y),
                            14.0,
                            Icon::Library,
                            accent,
                        );
                        let all_clip = Rect::from_min_max(
                            Pos2::new(all_r.left() + 32.0, all_r.top()),
                            Pos2::new((all_r.right() - 40.0).max(all_r.left() + 40.0), all_r.bottom()),
                        );
                        ui.painter().with_clip_rect(all_clip).text(
                            Pos2::new(all_r.left() + 32.0, all_r.center().y),
                            Align2::LEFT_CENTER,
                            tr.lbl_all_artist_tracks,
                            FontId::proportional(13.0),
                            PEARL_WHITE,
                        );
                        ui.painter().text(
                            Pos2::new(all_r.right() - 12.0, all_r.center().y),
                            Align2::RIGHT_CENTER,
                            format!("{total_cnt}"),
                            FontId::monospace(10.5),
                            accent,
                        );
                        if all_resp.clicked() {
                            self.push_nav_history();
                            self.selected_artist_album = Some(ArtistAlbumView::AllTracks);
                            self.view_slide_spring.pos = 28.0;
                            self.view_slide_spring.target = 0.0;
                            emit_ui_sfx(ui.ctx(), UiSoundKind::SoftTap);
                        }

                        ui.add_space(4.0);

                        for (alb_idx, (alb_name, alb_cnt)) in album_vec.into_iter().enumerate() {
                            let (ar, aresp) = ui.allocate_exact_size(
                                Vec2::new(ui.available_width(), row_h),
                                Sense::click(),
                            );
                            let aresp = aresp.on_hover_cursor(CursorIcon::PointingHand);
                            let ahov = ui.ctx().animate_bool_with_time_and_easing(
                                ui.make_persistent_id(("alb_item_h", &sel_key, alb_idx)),
                                aresp.hovered(),
                                0.15,
                                egui::emath::easing::cubic_out,
                            );
                            ui.painter().rect_filled(
                                ar,
                                CornerRadius::same(10),
                                Color32::from_rgba_unmultiplied(
                                    255,
                                    255,
                                    255,
                                    (10.0 + ahov * 20.0) as u8,
                                ),
                            );
                            paint_icon(
                                ui.painter(),
                                Pos2::new(ar.left() + 15.0, ar.center().y),
                                14.0,
                                Icon::Disc,
                                if ahov > 0.1 { accent } else { TEXT_SECONDARY },
                            );
                            let ac_rect = Rect::from_min_max(
                                Pos2::new(ar.left() + 32.0, ar.top()),
                                Pos2::new((ar.right() - 40.0).max(ar.left() + 40.0), ar.bottom()),
                            );
                            ui.painter().with_clip_rect(ac_rect).text(
                                Pos2::new(ar.left() + 32.0, ar.center().y),
                                Align2::LEFT_CENTER,
                                &alb_name,
                                FontId::proportional(if compact { 12.5 } else { 13.2 }),
                                if ahov > 0.1 { PURE_WHITE } else { TEXT_PRIMARY },
                            );
                            ui.painter().text(
                                Pos2::new(ar.right() - 12.0, ar.center().y),
                                Align2::RIGHT_CENTER,
                                format!("{alb_cnt}"),
                                FontId::monospace(10.5),
                                TEXT_SECONDARY,
                            );

                            let album_for_ctx = alb_name.clone();
                            let sel_key_ctx = sel_key.clone();
                            aresp.context_menu(|ui| {
                                ui.menu_button(tr.ctx_add_to_playlist, |ui| {
                                    let mut pick: Option<Option<String>> = None;
                                    draw_playlist_picker_submenu(
                                        ui,
                                        &self.config.playlists,
                                        tr.ctx_new_playlist_with_track,
                                        &mut pick,
                                    );
                                    if let Some(target_pl) = pick {
                                        let album_paths: Vec<PathBuf> = self
                                            .tracks
                                            .iter()
                                            .filter(|t| {
                                                t.matches_artist_key(&sel_key_ctx)
                                                    && t.album.trim().eq_ignore_ascii_case(album_for_ctx.trim())
                                            })
                                            .map(|t| t.path.clone())
                                            .collect();
                                        let pl_id = target_pl.unwrap_or_else(|| {
                                            self.config.create_playlist(String::new())
                                        });
                                        let added =
                                            self.config.add_tracks_to_playlist(&pl_id, album_paths);
                                        self.cached_visible_key = 0;
                                        let pl_name = self
                                            .config
                                            .playlists
                                            .iter()
                                            .find(|p| p.id == pl_id)
                                            .map(|p| p.name.clone())
                                            .unwrap_or_default();
                                        self.action_toast = Some((
                                            format!("{}: {} ({added})", tr.toast_album_saved, pl_name),
                                            2.4,
                                        ));
                                        emit_ui_sfx(ui.ctx(), UiSoundKind::ToggleOn);
                                        ui.close_menu();
                                    }
                                });
                            });

                            if aresp.clicked() {
                                self.push_nav_history();
                                self.selected_artist_album =
                                    Some(ArtistAlbumView::Album(alb_name));
                                self.view_slide_spring.pos = 28.0;
                                self.view_slide_spring.target = 0.0;
                                emit_ui_sfx(ui.ctx(), UiSoundKind::SoftTap);
                            }
                        }
                    });
            }
        } else {
            right_ui.vertical_centered(|ui| {
                ui.add_space(pane_h * 0.42);
                ui.label(
                    RichText::new(tr.hint_select_artist)
                        .size(13.5)
                        .color(TEXT_SECONDARY),
                );
            });
        }
    }

    /// Renders a Spotify-style Hero Header + Action Bar + Inline Track-Adder & Editor for `NavTab::Playlist`.
    /// Returns `true` if the playlist was deleted during this frame (so the caller returns early cleanly).
    fn draw_spotify_playlist_hero(
        &mut self,
        ui: &mut Ui,
        ctx: &Context,
        pl_id: &str,
        compact: bool,
    ) -> bool {
        let Some(pl) = self.config.playlists.iter().find(|p| p.id == pl_id).cloned() else {
            return false;
        };
        let tr = self.config.language.tr();
        let accent = self.current_accent();
        let bloom = self.current_bloom();
        let blur_amt = self.current_blur_amt();

        // Compute live count & total duration from resolved library + saved streaming tracks
        let mut resolved_tracks: Vec<Track> = Vec::with_capacity(pl.tracks.len());
        let mut total_secs = 0.0_f64;
        for path in &pl.tracks {
            if let Some(t) = self.resolve_library_or_saved_track(path) {
                total_secs += t.duration_secs.max(0.0);
                resolved_tracks.push(t);
            }
        }
        let stats_text = format_playlist_stats(resolved_tracks.len(), total_secs, self.config.language);
        let cov_tex = self.resolve_playlist_cover_tex(&pl, ctx);

        let cover_sz = if compact { 82.0_f32 } else { 108.0_f32 };
        let hero_h = cover_sz + 8.0;
        let (hero_rect, _) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), hero_h), Sense::hover());

        // Subtle Spotify-like ambient gradient wash behind hero card
        let hero_bg_a = (self.config.ui_prefs.panel_opacity.clamp(0.0, 1.0) * 115.0) as u8;
        if hero_bg_a > 4 {
            ui.painter().rect_filled(
                hero_rect.expand2(Vec2::new(2.0, 2.0)),
                CornerRadius::same(16),
                Color32::from_rgba_unmultiplied(
                    (accent.r() as u16 / 6 + 12) as u8,
                    (accent.g() as u16 / 6 + 12) as u8,
                    (accent.b() as u16 / 6 + 16) as u8,
                    hero_bg_a,
                ),
            );
        }

        let cov_rect = Rect::from_min_size(
            Pos2::new(hero_rect.left() + 6.0, hero_rect.center().y - cover_sz * 0.5),
            Vec2::splat(cover_sz),
        );
        let c_resp = ui
            .interact(cov_rect, ui.id().with(("pl_hero_cov", &pl.id)), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text(tr.tip_playlist_cover);
        let c_hov = ctx.animate_bool_with_time_and_easing(
            ui.make_persistent_id(("pl_hero_cov_h", &pl.id)),
            c_resp.hovered(),
            0.16,
            egui::emath::easing::cubic_out,
        );

        if bloom.is_on() && c_hov > 0.04 {
            paint_gaussian_bloom(
                ui.painter(),
                bloom.tex,
                cov_rect,
                accent,
                bloom.strength * 0.35 * c_hov,
            );
        }
        ui.painter().rect_filled(
            cov_rect,
            CornerRadius::same(14),
            Color32::from_rgba_unmultiplied(22, 22, 28, 238),
        );
        if let Some(tid) = cov_tex {
            paint_rounded_uv_image(
                ui.painter(),
                tid,
                cov_rect,
                14.0,
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                PURE_WHITE,
            );
        } else {
            paint_icon(
                ui.painter(),
                cov_rect.center(),
                cover_sz * 0.42,
                Icon::Disc,
                accent,
            );
        }
        if c_hov > 0.02 {
            ui.painter().rect_filled(
                cov_rect,
                CornerRadius::same(14),
                Color32::from_rgba_unmultiplied(6, 6, 10, (c_hov * 135.0) as u8),
            );
            paint_icon(
                ui.painter(),
                cov_rect.center(),
                22.0,
                Icon::Edit,
                Color32::from_rgba_unmultiplied(255, 255, 255, (c_hov * 240.0) as u8),
            );
        }
        ui.painter().rect_stroke(
            cov_rect,
            CornerRadius::same(14),
            Stroke::new(
                1.0_f32,
                if c_hov > 0.1 { accent } else { BORDER_SUBTLE },
            ),
            egui::StrokeKind::Inside,
        );
        if c_resp.clicked() {
            self.pick_playlist_custom_cover(pl.id.clone());
        } else if c_resp.secondary_clicked() {
            self.playlist_custom_thumbs.remove(&pl.id);
            self.config.set_playlist_cover(&pl.id, None);
        }

        // Right-side Hero Typography (Badge/Description + Large Bold Title + "• N треков, X ч. Y мин.")
        let txt_left = cov_rect.right() + if compact { 14.0 } else { 18.0 };
        let txt_rect = Rect::from_min_max(
            Pos2::new(txt_left, cov_rect.top() + 2.0),
            Pos2::new((hero_rect.right() - 10.0).max(txt_left + 40.0), cov_rect.bottom() - 2.0),
        );
        let (ink_pri, ink_sec, _) = self.stage_ink_colors();
        let tp = ui.painter_at(txt_rect);
        let subtitle = if pl.description.trim().is_empty() {
            tr.lbl_playlist_badge
        } else {
            pl.description.trim()
        };
        tp.text(
            Pos2::new(txt_rect.left(), txt_rect.top() + if compact { 8.0 } else { 12.0 }),
            Align2::LEFT_CENTER,
            truncate_chars(subtitle, 68),
            FontId::proportional(if compact { 11.5 } else { 12.5 }),
            ink_sec,
        );
        let title_sz = if compact {
            21.0
        } else if pl.name.chars().count() > 26 {
            24.0
        } else {
            29.0
        };
        tp.text(
            Pos2::new(txt_rect.left(), txt_rect.center().y + 1.0),
            Align2::LEFT_CENTER,
            truncate_chars(&pl.name, 42),
            FontId::proportional(title_sz),
            ink_pri,
        );
        tp.text(
            Pos2::new(txt_rect.left(), txt_rect.bottom() - if compact { 9.0 } else { 12.0 }),
            Align2::LEFT_CENTER,
            stats_text,
            FontId::proportional(if compact { 11.5 } else { 12.5 }),
            ink_sec,
        );

        ui.add_space(6.0);

        // Action Bar below Hero: [▶ Play] [🔀] [+ Добавить] [✎ Сведения] [🗑 Удалить плейлист] ... [Свой порядок] [List|Tiles|Compact]
        let mut delete_requested = false;
        let is_playing_this_pl = self.audio.telemetry.is_playing()
            && self
                .current_track
                .as_ref()
                .map(|ct| pl.tracks.contains(&ct.path))
                .unwrap_or(false);

        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = if compact { 6.0 } else { 8.0 };

            // 1. Large Circular Play / Pause Button (Spotify style)
            if soft_icon_button_accent(
                ui,
                ("pl_hero_play", &pl.id),
                if is_playing_this_pl {
                    Icon::Pause
                } else {
                    Icon::Play
                },
                if compact { 34.0 } else { 38.0 },
                16.0,
                true,
                true,
                accent,
                bloom,
            )
            .clicked()
            {
                if is_playing_this_pl {
                    self.audio.toggle_pause();
                } else if let Some(ref ct) = self.current_track.clone() {
                    if pl.tracks.contains(&ct.path) {
                        self.audio.toggle_pause();
                    } else if let Some(first) = resolved_tracks.first() {
                        self.start_playing_path(&first.path.clone(), Some(ctx), 1.0);
                    }
                } else if let Some(first) = resolved_tracks.first() {
                    self.start_playing_path(&first.path.clone(), Some(ctx), 1.0);
                }
            }

            // 2. Shuffle Play Button
            if soft_icon_button_accent(
                ui,
                ("pl_hero_shuf", &pl.id),
                Icon::Shuffle,
                32.0,
                14.5,
                self.config.shuffle,
                false,
                accent,
                bloom,
            )
            .on_hover_text(tr.tip_shuffle)
            .clicked()
            {
                self.config.shuffle = !self.config.shuffle;
                self.config.save();
                let anchor = self.current_track.as_ref().map(|t| t.path.clone());
                self.rebuild_shuffle_order(anchor.as_ref());
                if self.config.shuffle && !resolved_tracks.is_empty() && !is_playing_this_pl {
                    let pick_idx = ((ctx.input(|i| i.time) * 997.0) as usize) % resolved_tracks.len();
                    let p = resolved_tracks[pick_idx].path.clone();
                    self.start_playing_path(&p, Some(ctx), 1.0);
                }
            }

            // 3. [+ Добавить] Track Picker Toggle
            let add_open = self.adding_to_playlist_id.as_deref() == Some(pl.id.as_str());
            let add_w = (tr.btn_pl_add_tracks.chars().count() as f32 * 6.8 + 22.0).clamp(84.0, 126.0);
            if soft_pill_button_accent(
                ui,
                ("pl_hero_add", &pl.id),
                tr.btn_pl_add_tracks,
                Vec2::new(add_w, 29.0),
                add_open,
                add_open,
                accent,
                bloom,
            )
            .clicked()
            {
                if add_open {
                    self.adding_to_playlist_id = None;
                } else {
                    self.adding_to_playlist_id = Some(pl.id.clone());
                    self.editing_playlist_id = None;
                }
            }

            // 4. [✎ Название и сведения] Inline Editor Toggle
            let edit_open = self.editing_playlist_id.as_deref() == Some(pl.id.as_str());
            let edit_lbl = if compact {
                "✎"
            } else {
                tr.btn_pl_edit_details
            };
            let edit_w = if compact {
                34.0
            } else {
                (edit_lbl.chars().count() as f32 * 6.4 + 22.0).clamp(96.0, 168.0)
            };
            if soft_pill_button_accent(
                ui,
                ("pl_hero_edit", &pl.id),
                edit_lbl,
                Vec2::new(edit_w, 29.0),
                edit_open,
                edit_open,
                accent,
                bloom,
            )
            .on_hover_text(tr.btn_pl_edit_details)
            .clicked()
            {
                if edit_open {
                    self.editing_playlist_id = None;
                } else {
                    self.editing_playlist_id = Some(pl.id.clone());
                    self.edit_pl_name = pl.name.clone();
                    self.edit_pl_desc = pl.description.clone();
                    self.adding_to_playlist_id = None;
                }
            }

            // 5. [🗑 Удалить плейлист] Prominent Delete Button!
            let del_w = if compact {
                34.0
            } else {
                (tr.btn_pl_delete.chars().count() as f32 * 6.4 + 34.0).clamp(118.0, 168.0)
            };
            let (del_r, del_resp) =
                ui.allocate_exact_size(Vec2::new(del_w, 29.0), Sense::click());
            let del_resp = del_resp
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text(tr.btn_pl_delete);
            let del_hov = ctx.animate_bool_with_time_and_easing(
                ui.make_persistent_id(("pl_hero_del_h", &pl.id)),
                del_resp.hovered(),
                0.15,
                egui::emath::easing::cubic_out,
            );
            let danger_col = Color32::from_rgb(242, 92, 92);
            ui.painter().rect_filled(
                del_r,
                CornerRadius::same(11),
                Color32::from_rgba_unmultiplied(
                    (22.0 + del_hov * 48.0) as u8,
                    (20.0 - del_hov * 4.0) as u8,
                    (24.0 - del_hov * 4.0) as u8,
                    (195.0 + del_hov * 40.0) as u8,
                ),
            );
            ui.painter().rect_stroke(
                del_r,
                CornerRadius::same(11),
                Stroke::new(
                    1.0_f32,
                    lerp_color32(BORDER_SUBTLE, danger_col, del_hov * 0.85),
                ),
                egui::StrokeKind::Inside,
            );
            let del_fg = lerp_color32(TEXT_SECONDARY, danger_col, del_hov);
            if compact {
                paint_icon(ui.painter(), del_r.center(), 13.5, Icon::Trash, del_fg);
            } else {
                paint_icon(
                    ui.painter(),
                    Pos2::new(del_r.left() + 14.0, del_r.center().y),
                    13.0,
                    Icon::Trash,
                    del_fg,
                );
                ui.painter().text(
                    Pos2::new(del_r.left() + 26.0, del_r.center().y),
                    Align2::LEFT_CENTER,
                    tr.btn_pl_delete,
                    FontId::proportional(11.8),
                    del_fg,
                );
            }
            if del_resp.clicked() {
                delete_requested = true;
            }

            // Right-Aligned [Свой порядок] Toggle + View Switcher [List | Tiles | Compact]
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let slot_w = if compact { 29.0_f32 } else { 32.0_f32 };
                let cap_h = 28.0_f32;
                let cap_w = slot_w * 3.0 + 6.0;
                let (vm_rect, _) =
                    ui.allocate_exact_size(Vec2::new(cap_w, cap_h), Sense::hover());

                let vm_target = match self.config.view_mode {
                    LibraryViewMode::List => 0.0,
                    LibraryViewMode::Tiles => 1.0,
                    LibraryViewMode::Compact => 2.0,
                };
                self.view_mode_pill_spring.target = vm_target;
                ui.painter().rect_filled(
                    vm_rect,
                    CornerRadius::same(10),
                    Color32::from_rgba_unmultiplied(20, 20, 24, 195),
                );
                ui.painter().rect_stroke(
                    vm_rect,
                    CornerRadius::same(10),
                    Stroke::new(1.0_f32, BORDER_SUBTLE),
                    egui::StrokeKind::Inside,
                );
                let v_pos = self.view_mode_pill_spring.pos;
                let v_pill = Rect::from_min_size(
                    Pos2::new(vm_rect.left() + 3.0 + v_pos * slot_w, vm_rect.top() + 2.5),
                    Vec2::new(slot_w, cap_h - 5.0),
                );
                draw_motion_blurred_rect(
                    ui.painter(),
                    v_pill,
                    8,
                    accent,
                    Stroke::NONE,
                    Vec2::new(self.view_mode_pill_spring.vel * slot_w, 0.0),
                    blur_amt,
                );
                let vm_modes = [
                    (LibraryViewMode::List, Icon::ViewList, tr.tip_view_list),
                    (LibraryViewMode::Tiles, Icon::ViewTiles, tr.tip_view_tiles),
                    (LibraryViewMode::Compact, Icon::ViewCompact, tr.tip_view_compact),
                ];
                let on_fg = contrast_fg(accent);
                for (i, (vm, ic, tip)) in vm_modes.into_iter().enumerate() {
                    let sr = Rect::from_min_size(
                        Pos2::new(vm_rect.left() + 3.0 + (i as f32) * slot_w, vm_rect.top()),
                        Vec2::new(slot_w, cap_h),
                    );
                    let r_resp = ui
                        .interact(sr, ui.id().with(("pl_vm", i)), Sense::click())
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_text(tip);
                    let dist = (v_pos - i as f32).abs().clamp(0.0, 1.0);
                    let off_c = if r_resp.hovered() {
                        PEARL_WHITE
                    } else {
                        TEXT_SECONDARY
                    };
                    paint_icon(
                        ui.painter(),
                        sr.center(),
                        13.0,
                        ic,
                        lerp_color32(on_fg, off_c, dist),
                    );
                    if r_resp.clicked() {
                        self.config.view_mode = vm;
                        self.config.save();
                    }
                }

                if ui.available_width() > 110.0 {
                    let ord_w =
                        (tr.lbl_pl_custom_order.chars().count() as f32 * 6.5 + 20.0).clamp(92.0, 128.0);
                    if soft_pill_button_accent(
                        ui,
                        ("pl_cust_ord", &pl.id),
                        tr.lbl_pl_custom_order,
                        Vec2::new(ord_w, 28.0),
                        self.playlist_custom_order,
                        false,
                        accent,
                        BloomCtx::off(),
                    )
                    .clicked()
                    {
                        self.playlist_custom_order = !self.playlist_custom_order;
                        self.cached_visible_key = 0;
                    }
                }
            });
        });

        if delete_requested {
            self.pending_confirm = Some(PendingConfirmAction::DeletePlaylist {
                id: pl.id.clone(),
                name: pl.name.clone(),
            });
        }

        // Inline Playlist Name & Description Editor Drawer
        if self.editing_playlist_id.as_deref() == Some(pl.id.as_str()) {
            ui.add_space(6.0);
            egui::Frame::NONE
                .fill(Color32::from_rgba_unmultiplied(16, 16, 22, 224))
                .corner_radius(CornerRadius::same(12))
                .stroke(Stroke::new(1.0_f32, BORDER_SOFT))
                .inner_margin(Margin::symmetric(12, 10))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.add_sized(
                            [180.0, 26.0],
                            egui::TextEdit::singleline(&mut self.edit_pl_name)
                                .hint_text(tr.new_playlist_hint)
                                .font(FontId::proportional(13.0))
                                .text_color(PURE_WHITE),
                        );
                        ui.add_sized(
                            [(ui.available_width() - 108.0).max(90.0), 26.0],
                            egui::TextEdit::singleline(&mut self.edit_pl_desc)
                                .hint_text(tr.hint_pl_desc)
                                .font(FontId::proportional(12.5))
                                .text_color(PEARL_WHITE),
                        );
                        if soft_pill_button_accent(
                            ui,
                            ("pl_save_meta", &pl.id),
                            tr.btn_save,
                            Vec2::new(88.0, 26.0),
                            true,
                            true,
                            accent,
                            bloom,
                        )
                        .clicked()
                            || ui.input(|i| i.key_pressed(Key::Enter))
                        {
                            self.config.update_playlist_details(
                                &pl.id,
                                self.edit_pl_name.clone(),
                                self.edit_pl_desc.clone(),
                            );
                            self.editing_playlist_id = None;
                            emit_ui_sfx(ctx, UiSoundKind::ToggleOn);
                        }
                    });
                });
        }

        // Inline Track Quick-Adder Drawer (`+ Добавить` from library or disk!)
        if self.adding_to_playlist_id.as_deref() == Some(pl.id.as_str()) {
            ui.add_space(6.0);
            egui::Frame::NONE
                .fill(Color32::from_rgba_unmultiplied(16, 16, 22, 228))
                .corner_radius(CornerRadius::same(12))
                .stroke(Stroke::new(1.0_f32, BORDER_SOFT))
                .inner_margin(Margin::symmetric(12, 8))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.add_sized(
                            [(ui.available_width() - 125.0).max(110.0), 25.0],
                            egui::TextEdit::singleline(&mut self.pl_add_filter_query)
                                .hint_text(tr.search_hint)
                                .font(FontId::proportional(12.5))
                                .text_color(PURE_WHITE),
                        );
                        if soft_pill_button_accent(
                            ui,
                            ("pl_add_disk_f", &pl.id),
                            tr.open_single_file,
                            Vec2::new(108.0, 25.0),
                            false,
                            false,
                            accent,
                            BloomCtx::off(),
                        )
                        .clicked()
                        {
                            if let Some(file) = rfd::FileDialog::new()
                                .add_filter(
                                    "Audio",
                                    &["flac", "wav", "aiff", "aif", "mp3", "m4a", "ogg", "opus"],
                                )
                                .pick_file()
                            {
                                if !self.tracks.iter().any(|t| t.path == file) {
                                    if let Some(t) = crate::scanner::inspect_single_file(&file) {
                                        self.tracks.push(t);
                                    }
                                }
                                self.config.add_track_to_playlist(&pl.id, file);
                                self.cached_visible_key = 0;
                                emit_ui_sfx(ctx, UiSoundKind::ToggleOn);
                            }
                        }
                    });
                    ui.add_space(4.0);
                    let q_low = self.pl_add_filter_query.trim().to_lowercase();
                    let candidates: Vec<Track> = self
                        .tracks
                        .iter()
                        .filter(|t| !pl.tracks.contains(&t.path))
                        .filter(|t| {
                            q_low.is_empty()
                                || t.title.to_lowercase().contains(&q_low)
                                || t.artist.to_lowercase().contains(&q_low)
                                || t.album.to_lowercase().contains(&q_low)
                        })
                        .take(40)
                        .cloned()
                        .collect();

                    ScrollArea::vertical()
                        .id_salt(("pl_quick_add_scroll", &pl.id))
                        .max_height(132.0)
                        .show(ui, |ui| {
                            if candidates.is_empty() {
                                ui.label(
                                    RichText::new(tr.empty_section)
                                        .size(12.0)
                                        .color(TEXT_DIM),
                                );
                            }
                            for cand in candidates {
                                ui.horizontal(|ui| {
                                    let lbl = format!(
                                        "{} — {}",
                                        truncate_chars(&cand.artist, 24),
                                        truncate_chars(&cand.title, 34)
                                    );
                                    ui.label(
                                        RichText::new(lbl).size(12.2).color(PEARL_WHITE),
                                    );
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        if soft_pill_button_accent(
                                            ui,
                                            ("pl_qadd_btn", &cand.path),
                                            "+",
                                            Vec2::new(30.0, 22.0),
                                            true,
                                            false,
                                            accent,
                                            BloomCtx::off(),
                                        )
                                        .clicked()
                                        {
                                            self.config.add_track_to_playlist(&pl.id, cand.path.clone());
                                            self.cached_visible_key = 0;
                                            emit_ui_sfx(ctx, UiSoundKind::ToggleOn);
                                        }
                                    });
                                });
                            }
                        });
                });
        }

        ui.add_space(6.0);
        false
    }

    fn draw_adaptive_rows_view(
        &mut self,
        ui: &mut Ui,
        ctx: &Context,
        visible_tracks: &[Track],
        compact: bool,
        dense_single_line: bool,
    ) {
        let tr = self.config.language.tr();
        let prefs = self.config.ui_prefs.clone();
        let accent = self.current_accent();
        let bloom = self.current_bloom();
        let current_playing_path = self.current_track.as_ref().map(|t| t.path.clone());
        let active_playlist_id = match &self.nav_tab {
            NavTab::Playlist(id) => Some(id.clone()),
            _ => None,
        };
        let playlists_snapshot = self.config.playlists.clone();

        let mut play_request: Option<PathBuf> = None;
        let mut play_next_req: Option<PathBuf> = None;
        let mut add_to_queue_req: Option<PathBuf> = None;
        let mut fav_toggle_request: Option<PathBuf> = None;
        let mut add_to_playlist_req: Option<(String, PathBuf)> = None;
        let mut create_playlist_with_track: Option<PathBuf> = None;
        let mut remove_from_playlist_req: Option<(String, PathBuf)> = None;
        let mut attach_lrc_req: Option<PathBuf> = None;
        let mut filter_genre_req: Option<String> = None;
        let mut thumbs_to_request: Vec<Track> = Vec::new();

        let base_h = if dense_single_line {
            if prefs.show_list_covers {
                34.0
            } else {
                28.0
            }
        } else if compact {
            if prefs.show_list_covers {
                40.0
            } else {
                36.0
            }
        } else if prefs.show_list_covers {
            46.0
        } else {
            43.0
        };
        let row_h = (base_h * prefs.row_scale.clamp(0.80, 1.35)).max(24.0);

        ScrollArea::vertical()
            .id_salt(("adaptive_list_scroll", dense_single_line))
            .auto_shrink([false, false])
            .show_rows(ui, row_h, visible_tracks.len(), |ui, row_range| {
                for idx in row_range {
                    let track = &visible_tracks[idx];
                    let is_current = current_playing_path.as_ref() == Some(&track.path);
                    let is_fav = self.config.is_favorite(&track.path);

                    let full_w = ui.available_width().max(160.0);
                    let (row_rect, _) =
                        ui.allocate_exact_size(Vec2::new(full_w, row_h - 2.0), Sense::hover());

                    let heart_rect = Rect::from_center_size(
                        Pos2::new(row_rect.left() + 14.0, row_rect.center().y),
                        Vec2::splat(24.0),
                    );
                    let plus_rect = Rect::from_center_size(
                        Pos2::new(row_rect.right() - 14.0, row_rect.center().y),
                        Vec2::splat(24.0),
                    );
                    let body_rect = Rect::from_min_max(
                        Pos2::new(heart_rect.right() + 2.0, row_rect.top()),
                        Pos2::new(plus_rect.left() - 2.0, row_rect.bottom()),
                    );

                    let body_resp = ui
                        .interact(
                            body_rect,
                            ui.id().with(("arow_b", &track.path)),
                            Sense::click_and_drag(),
                        )
                        .on_hover_cursor(CursorIcon::PointingHand);
                    if body_resp.drag_started_by(PointerButton::Primary) {
                        self.dragging_track = Some(track.clone());
                    }
                    let hover_t = ui.ctx().animate_bool_with_time_and_easing(
                        ui.make_persistent_id(("arow_h", &track.path)),
                        body_resp.hovered(),
                        0.15,
                        egui::emath::easing::cubic_out,
                    );

                    let painter = ui.painter();
                    if is_current {
                        if bloom.is_on() {
                            paint_gaussian_bloom(
                                painter,
                                bloom.tex,
                                row_rect,
                                accent,
                                bloom.strength * 0.25,
                            );
                        }
                        painter.rect_filled(
                            row_rect,
                            CornerRadius::same(10),
                            Color32::from_rgba_unmultiplied(
                                (accent.r() as f32 * 0.22) as u8,
                                (accent.g() as f32 * 0.22) as u8,
                                (accent.b() as f32 * 0.22) as u8,
                                200,
                            ),
                        );
                        painter.rect_stroke(
                            row_rect,
                            CornerRadius::same(10),
                            Stroke::new(
                                1.0_f32,
                                Color32::from_rgba_unmultiplied(
                                    accent.r(),
                                    accent.g(),
                                    accent.b(),
                                    70,
                                ),
                            ),
                            egui::StrokeKind::Inside,
                        );
                    } else if hover_t > 0.01 {
                        painter.rect_filled(
                            row_rect,
                            CornerRadius::same(9),
                            Color32::from_rgba_unmultiplied(255, 255, 255, (hover_t * 15.0) as u8),
                        );
                    }

                    let h_resp = ui
                        .interact(
                            heart_rect,
                            ui.id().with(("arow_f", &track.path)),
                            Sense::click(),
                        )
                        .on_hover_cursor(CursorIcon::PointingHand);
                    let pop_t = ui.ctx().animate_bool_with_time_and_easing(
                        ui.make_persistent_id(("arow_pop", &track.path)),
                        is_fav,
                        0.28,
                        egui::emath::easing::linear,
                    );
                    let pop = (pop_t * std::f32::consts::PI).sin() * 0.45;
                    paint_icon(
                        painter,
                        heart_rect.center(),
                        13.0 * (1.0 + pop),
                        if is_fav {
                            Icon::HeartFilled
                        } else {
                            Icon::HeartOutline
                        },
                        if is_fav {
                            accent
                        } else if h_resp.hovered() {
                            PEARL_WHITE
                        } else {
                            TEXT_SECONDARY
                        },
                    );
                    if h_resp.clicked() {
                        fav_toggle_request = Some(track.path.clone());
                    }

                    let mut left_x = body_rect.left() + 6.0;
                    let tag_cy = body_rect.center().y;

                    // Optional Cover Art Thumbnail on the LEFT in List / Compact View!
                    if prefs.show_list_covers {
                        let cov_sz = (row_rect.height() - 6.0).clamp(20.0, 44.0);
                        let cov_rect = Rect::from_min_size(
                            Pos2::new(left_x, tag_cy - cov_sz * 0.5),
                            Vec2::splat(cov_sz),
                        );
                        if let Some(cached) = self.tile_thumbs.get(&track.path) {
                            if let Some(ref tex) = cached {
                                paint_rounded_uv_image(
                                    painter,
                                    tex.id(),
                                    cov_rect,
                                    6.0,
                                    Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                                    PURE_WHITE,
                                );
                            } else {
                                paint_placeholder_mini_cover(painter, cov_rect, track, 6);
                            }
                        } else {
                            thumbs_to_request.push(track.clone());
                            paint_placeholder_mini_cover(painter, cov_rect, track, 6);
                        }
                        left_x += cov_sz + 8.0;
                    }

                    if prefs.show_track_numbers {
                        painter.text(
                            Pos2::new(left_x, tag_cy),
                            Align2::LEFT_CENTER,
                            format!("{:02}", idx + 1),
                            FontId::monospace(10.5),
                            if is_current { accent } else { TEXT_DIM },
                        );
                        left_x += 24.0;
                    }

                    let mut right_cursor = body_rect.right() - 4.0;

                    if prefs.show_duration_column && right_cursor > left_x + 90.0 {
                        let dur_str = format_time(track.duration_secs);
                        let g = painter.layout_no_wrap(
                            dur_str,
                            FontId::monospace(10.5),
                            TEXT_SECONDARY,
                        );
                        right_cursor -= g.size().x;
                        painter.galley(
                            Pos2::new(right_cursor, tag_cy - g.size().y * 0.5),
                            g,
                            TEXT_SECONDARY,
                        );
                        right_cursor -= 8.0;
                    }

                    if prefs.show_quality_column && right_cursor > left_x + 170.0 {
                        right_cursor = paint_inline_tag_rtl(
                            painter,
                            Pos2::new(right_cursor, tag_cy),
                            &track.quality_badge(),
                            accent,
                            track.is_hires(),
                        );
                    }

                    if prefs.show_badges && right_cursor > left_x + 145.0 {
                        if track.has_lrc {
                            right_cursor = paint_inline_tag_rtl(
                                painter,
                                Pos2::new(right_cursor, tag_cy),
                                "LRC",
                                accent,
                                false,
                            );
                        }
                        if track.is_hires() {
                            right_cursor = paint_inline_tag_rtl(
                                painter,
                                Pos2::new(right_cursor, tag_cy),
                                "HI-RES",
                                accent,
                                true,
                            );
                        } else if track.is_lossless {
                            right_cursor = paint_inline_tag_rtl(
                                painter,
                                Pos2::new(right_cursor, tag_cy),
                                "LOSSLESS",
                                accent,
                                false,
                            );
                        }
                    }

                    if prefs.show_genre_column && right_cursor > left_x + 135.0 {
                        let max_g_chars = if compact { 12 } else { 18 };
                        let g_short = truncate_chars(&track.genre, max_g_chars);
                        let next_x = paint_inline_tag_rtl(
                            painter,
                            Pos2::new(right_cursor, tag_cy),
                            &g_short,
                            TEXT_SECONDARY,
                            false,
                        );
                        let g_rect = Rect::from_min_max(
                            Pos2::new(next_x + 4.0, body_rect.top() + 4.0),
                            Pos2::new(right_cursor, body_rect.bottom() - 4.0),
                        );
                        if ui
                            .interact(
                                g_rect,
                                ui.id().with(("arow_g", &track.path)),
                                Sense::click(),
                            )
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .clicked()
                        {
                            filter_genre_req = Some(track.genre.clone());
                        }
                        right_cursor = next_x;
                    }

                    let text_clip = Rect::from_min_max(
                        Pos2::new(left_x, body_rect.top()),
                        Pos2::new((right_cursor - 6.0).max(left_x + 36.0), body_rect.bottom()),
                    );
                    let text_painter = ui.painter_at(text_clip);
                    let title_col = if is_current {
                        accent
                    } else {
                        Color32::from_gray((218.0 + hover_t * 32.0) as u8)
                    };

                    if dense_single_line {
                        text_painter.text(
                            Pos2::new(left_x, tag_cy),
                            Align2::LEFT_CENTER,
                            format!("{}  —  {}", track.title, track.artist),
                            FontId::proportional(12.5),
                            title_col,
                        );
                    } else {
                        let title_sz = if compact { 13.0 } else { 14.0 };
                        let sub_sz = if compact { 10.5 } else { 11.5 };
                        text_painter.text(
                            Pos2::new(left_x, body_rect.top() + if compact { 3.0 } else { 4.5 }),
                            Align2::LEFT_TOP,
                            &track.title,
                            FontId::proportional(title_sz),
                            title_col,
                        );
                        let sub = if prefs.show_album_subtitle {
                            format!("{} • {}", track.artist, track.album)
                        } else {
                            track.artist.clone()
                        };
                        text_painter.text(
                            Pos2::new(
                                left_x,
                                body_rect.bottom() - if compact { 3.0 } else { 4.5 },
                            ),
                            Align2::LEFT_BOTTOM,
                            sub,
                            FontId::proportional(sub_sz),
                            TEXT_SECONDARY,
                        );
                    }

                    if body_resp.clicked() {
                        play_request = Some(track.path.clone());
                    }

                    body_resp.context_menu(|ui| {
                        self.populate_track_context_menu(
                            ui,
                            track,
                            is_fav,
                            &playlists_snapshot,
                            active_playlist_id.as_deref(),
                            &mut play_request,
                            &mut play_next_req,
                            &mut add_to_queue_req,
                            &mut fav_toggle_request,
                            &mut add_to_playlist_req,
                            &mut create_playlist_with_track,
                            &mut remove_from_playlist_req,
                            &mut attach_lrc_req,
                        );
                    });

                    let plus_resp = ui
                        .interact(
                            plus_rect,
                            ui.id().with(("arow_plus", &track.path)),
                            Sense::click(),
                        )
                        .on_hover_cursor(CursorIcon::PointingHand);
                    let plus_hov = ui.ctx().animate_bool_with_time_and_easing(
                        ui.make_persistent_id(("arow_ph", &track.path)),
                        plus_resp.hovered(),
                        0.15,
                        egui::emath::easing::cubic_out,
                    );
                    let plus_vis = (hover_t * 0.75 + plus_hov * 0.9 + 0.22).clamp(0.0, 1.0);
                    if plus_hov > 0.02 {
                        ui.painter().circle_filled(
                            plus_rect.center(),
                            11.0,
                            Color32::from_rgba_unmultiplied(255, 255, 255, (plus_hov * 26.0) as u8),
                        );
                    }
                    paint_icon(
                        ui.painter(),
                        plus_rect.center(),
                        11.5,
                        Icon::Plus,
                        Color32::from_rgba_unmultiplied(
                            220,
                            220,
                            230,
                            (plus_vis * 215.0) as u8,
                        ),
                    );
                    let popup_id = ui.make_persistent_id(("pl_popup", &track.path));
                    if plus_resp.clicked() {
                        emit_ui_sfx(ui.ctx(), UiSoundKind::SoftTap);
                        ui.memory_mut(|mem| mem.toggle_popup(popup_id));
                    }
                    egui::popup::popup_below_widget(
                        ui,
                        popup_id,
                        &plus_resp,
                        egui::PopupCloseBehavior::CloseOnClickOutside,
                        |ui| {
                            ui.set_min_width(150.0);
                            for pl in &playlists_snapshot {
                                if ui.button(&pl.name).clicked() {
                                    add_to_playlist_req = Some((pl.id.clone(), track.path.clone()));
                                    ui.memory_mut(|m| m.close_popup());
                                }
                            }
                            if ui.button(tr.ctx_new_playlist_with_track).clicked() {
                                create_playlist_with_track = Some(track.path.clone());
                                ui.memory_mut(|m| m.close_popup());
                            }
                        },
                    );
                }
            });

        for t in thumbs_to_request {
            self.request_track_thumb(&t, ctx);
        }
        if let Some(g) = filter_genre_req {
            self.nav_tab = NavTab::Genres;
            self.selected_genre_filter = Some(g);
        }
        self.apply_deferred_track_actions(
            ctx,
            visible_tracks,
            play_request,
            play_next_req,
            add_to_queue_req,
            fav_toggle_request,
            add_to_playlist_req,
            create_playlist_with_track,
            remove_from_playlist_req,
            attach_lrc_req,
        );
    }

    fn draw_tiles_grid_view(
        &mut self,
        ui: &mut Ui,
        ctx: &Context,
        visible_tracks: &[Track],
        compact: bool,
    ) {
        let prefs = self.config.ui_prefs.clone();
        let accent = self.current_accent();
        let bloom = self.current_bloom();
        let current_playing_path = self.current_track.as_ref().map(|t| t.path.clone());
        let active_playlist_id = match &self.nav_tab {
            NavTab::Playlist(id) => Some(id.clone()),
            _ => None,
        };
        let playlists_snapshot = self.config.playlists.clone();

        let mut play_request: Option<PathBuf> = None;
        let mut play_next_req: Option<PathBuf> = None;
        let mut add_to_queue_req: Option<PathBuf> = None;
        let mut fav_toggle_request: Option<PathBuf> = None;
        let mut add_to_playlist_req: Option<(String, PathBuf)> = None;
        let mut create_playlist_with_track: Option<PathBuf> = None;
        let mut remove_from_playlist_req: Option<(String, PathBuf)> = None;
        let mut attach_lrc_req: Option<PathBuf> = None;
        let mut thumbs_to_request: Vec<Track> = Vec::new();

        let avail_w = (ui.available_width() - 8.0).max(200.0);
        let target_w =
            (if compact { 140.0_f32 } else { 174.0_f32 }) * prefs.row_scale.clamp(0.80, 1.35);
        let gap = if compact { 10.0_f32 } else { 14.0_f32 };
        let cols = ((avail_w + gap) / (target_w + gap)).floor().max(2.0) as usize;
        let tile_w = ((avail_w - gap * ((cols - 1) as f32)) / (cols as f32)).max(100.0);
        let tile_h = tile_w + if compact { 44.0 } else { 52.0 };
        let num_rows = visible_tracks.len().div_ceil(cols);

        ScrollArea::vertical()
            .id_salt("tiles_grid_scroll")
            .auto_shrink([false, false])
            .show_rows(ui, tile_h + gap, num_rows, |ui, row_range| {
                for row_idx in row_range {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = gap;
                        for col_idx in 0..cols {
                            let idx = row_idx * cols + col_idx;
                            if idx >= visible_tracks.len() {
                                break;
                            }
                            let track = &visible_tracks[idx];
                            let is_current = current_playing_path.as_ref() == Some(&track.path);
                            let is_fav = self.config.is_favorite(&track.path);

                            if !self.tile_thumbs.contains_key(&track.path) {
                                thumbs_to_request.push(track.clone());
                            }

                            let (card_rect, card_resp) = ui.allocate_exact_size(
                                Vec2::new(tile_w, tile_h),
                                Sense::click_and_drag(),
                            );
                            let card_resp = card_resp.on_hover_cursor(CursorIcon::PointingHand);
                            if card_resp.drag_started_by(PointerButton::Primary) {
                                self.dragging_track = Some(track.clone());
                            }

                            let hover_t = ui.ctx().animate_bool_with_time_and_easing(
                                ui.make_persistent_id(("tile_h", &track.path)),
                                card_resp.hovered(),
                                0.18,
                                egui::emath::easing::cubic_out,
                            );

                            let draw_rect = card_rect.expand(hover_t * 2.0);
                            let painter = ui.painter();

                            if bloom.is_on() && (is_current || hover_t > 0.05) {
                                paint_gaussian_bloom(
                                    painter,
                                    bloom.tex,
                                    draw_rect,
                                    accent,
                                    bloom.strength
                                        * if is_current {
                                            0.38 + hover_t * 0.20
                                        } else {
                                            hover_t * 0.24
                                        },
                                );
                            }

                            let card_bg = if is_current {
                                Color32::from_rgba_unmultiplied(
                                    accent.r(),
                                    accent.g(),
                                    accent.b(),
                                    34,
                                )
                            } else {
                                Color32::from_rgba_unmultiplied(
                                    22,
                                    22,
                                    27,
                                    (190.0 + hover_t * 45.0) as u8,
                                )
                            };
                            painter.rect_filled(draw_rect, CornerRadius::same(14), card_bg);
                            painter.rect_stroke(
                                draw_rect,
                                CornerRadius::same(14),
                                Stroke::new(
                                    1.0_f32,
                                    if is_current {
                                        Color32::from_rgba_unmultiplied(
                                            accent.r(),
                                            accent.g(),
                                            accent.b(),
                                            135,
                                        )
                                    } else {
                                        BORDER_SUBTLE
                                    },
                                ),
                                egui::StrokeKind::Inside,
                            );

                            let art_pad = 7.0;
                            let art_side = tile_w - art_pad * 2.0;
                            let art_rect = Rect::from_min_size(
                                Pos2::new(card_rect.left() + art_pad, card_rect.top() + art_pad),
                                Vec2::splat(art_side),
                            );

                            if let Some(Some(ref tex)) = self.tile_thumbs.get(&track.path) {
                                paint_rounded_uv_image(
                                    painter,
                                    tex.id(),
                                    art_rect,
                                    10.0,
                                    Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                                    PURE_WHITE,
                                );
                            } else {
                                paint_placeholder_mini_cover(painter, art_rect, track, 10);
                            }

                            if hover_t > 0.04 || is_current {
                                let play_c =
                                    Pos2::new(art_rect.right() - 18.0, art_rect.bottom() - 18.0);
                                let a = ((if is_current { 0.95 } else { hover_t }) * 240.0) as u8;
                                painter.circle_filled(
                                    play_c,
                                    14.0,
                                    Color32::from_rgba_unmultiplied(
                                        accent.r(),
                                        accent.g(),
                                        accent.b(),
                                        a,
                                    ),
                                );
                                let ic = if is_current && self.audio.telemetry.is_playing() {
                                    Icon::Pause
                                } else {
                                    Icon::Play
                                };
                                paint_icon(painter, play_c, 12.0, ic, contrast_fg(accent));
                            }

                            let fav_rect = Rect::from_center_size(
                                Pos2::new(art_rect.left() + 14.0, art_rect.top() + 14.0),
                                Vec2::splat(22.0),
                            );
                            let fav_resp = ui
                                .interact(
                                    fav_rect,
                                    ui.id().with(("tile_fav", &track.path)),
                                    Sense::click(),
                                )
                                .on_hover_cursor(CursorIcon::PointingHand);
                            if is_fav || hover_t > 0.05 {
                                painter.circle_filled(
                                    fav_rect.center(),
                                    10.5,
                                    Color32::from_rgba_unmultiplied(10, 10, 12, 165),
                                );
                                paint_icon(
                                    painter,
                                    fav_rect.center(),
                                    11.5,
                                    if is_fav {
                                        Icon::HeartFilled
                                    } else {
                                        Icon::HeartOutline
                                    },
                                    if is_fav { accent } else { PEARL_WHITE },
                                );
                            }
                            if fav_resp.clicked() {
                                fav_toggle_request = Some(track.path.clone());
                            } else if card_resp.clicked() {
                                play_request = Some(track.path.clone());
                            }

                            if prefs.show_genre_column || prefs.show_badges {
                                let tag_lbl = if prefs.show_genre_column {
                                    truncate_chars(&track.genre, 10)
                                } else {
                                    track.codec.clone()
                                };
                                let _ = paint_inline_tag_rtl(
                                    painter,
                                    Pos2::new(art_rect.right() - 6.0, art_rect.top() + 13.0),
                                    &tag_lbl,
                                    PEARL_WHITE,
                                    false,
                                );
                            }

                            let txt_clip = Rect::from_min_max(
                                Pos2::new(card_rect.left() + 8.0, art_rect.bottom() + 4.0),
                                Pos2::new(card_rect.right() - 8.0, card_rect.bottom() - 4.0),
                            );
                            let tp = ui.painter_at(txt_clip);
                            tp.text(
                                Pos2::new(txt_clip.left(), txt_clip.top() + 1.0),
                                Align2::LEFT_TOP,
                                &track.title,
                                FontId::proportional(if compact { 12.0 } else { 13.0 }),
                                if is_current { accent } else { TEXT_PRIMARY },
                            );
                            tp.text(
                                Pos2::new(txt_clip.left(), txt_clip.bottom() - 2.0),
                                Align2::LEFT_BOTTOM,
                                &track.artist,
                                FontId::proportional(if compact { 10.5 } else { 11.0 }),
                                TEXT_SECONDARY,
                            );

                            card_resp.context_menu(|ui| {
                                self.populate_track_context_menu(
                                    ui,
                                    track,
                                    is_fav,
                                    &playlists_snapshot,
                                    active_playlist_id.as_deref(),
                                    &mut play_request,
                                    &mut play_next_req,
                                    &mut add_to_queue_req,
                                    &mut fav_toggle_request,
                                    &mut add_to_playlist_req,
                                    &mut create_playlist_with_track,
                                    &mut remove_from_playlist_req,
                                    &mut attach_lrc_req,
                                );
                            });
                        }
                    });
                }
            });

        for t in thumbs_to_request {
            self.request_track_thumb(&t, ctx);
        }
        self.apply_deferred_track_actions(
            ctx,
            visible_tracks,
            play_request,
            play_next_req,
            add_to_queue_req,
            fav_toggle_request,
            add_to_playlist_req,
            create_playlist_with_track,
            remove_from_playlist_req,
            attach_lrc_req,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn populate_track_context_menu(
        &self,
        ui: &mut Ui,
        track: &Track,
        is_fav: bool,
        playlists_snapshot: &[crate::models::Playlist],
        active_playlist_id: Option<&str>,
        play_request: &mut Option<PathBuf>,
        play_next_req: &mut Option<PathBuf>,
        add_to_queue_req: &mut Option<PathBuf>,
        fav_toggle_request: &mut Option<PathBuf>,
        add_to_playlist_req: &mut Option<(String, PathBuf)>,
        create_playlist_with_track: &mut Option<PathBuf>,
        remove_from_playlist_req: &mut Option<(String, PathBuf)>,
        attach_lrc_req: &mut Option<PathBuf>,
    ) {
        let tr = self.config.language.tr();
        if ui.button(tr.ctx_play).clicked() {
            *play_request = Some(track.path.clone());
            ui.close_menu();
        }
        if ui.button(tr.ctx_play_next).clicked() {
            *play_next_req = Some(track.path.clone());
            ui.close_menu();
        }
        if ui.button(tr.ctx_add_to_queue).clicked() {
            *add_to_queue_req = Some(track.path.clone());
            ui.close_menu();
        }
        ui.separator();
        let fav_lbl = if is_fav {
            tr.ctx_fav_remove
        } else {
            tr.ctx_fav_add
        };
        if ui.button(fav_lbl).clicked() {
            *fav_toggle_request = Some(track.path.clone());
            ui.close_menu();
        }
        ui.menu_button(tr.ctx_add_to_playlist, |ui| {
            for pl in playlists_snapshot {
                if ui.button(&pl.name).clicked() {
                    *add_to_playlist_req = Some((pl.id.clone(), track.path.clone()));
                    ui.close_menu();
                }
            }
            if !playlists_snapshot.is_empty() {
                ui.separator();
            }
            if ui.button(tr.ctx_new_playlist_with_track).clicked() {
                *create_playlist_with_track = Some(track.path.clone());
                ui.close_menu();
            }
        });
        if let Some(pl_id) = active_playlist_id {
            if ui.button(tr.ctx_remove_from_playlist).clicked() {
                *remove_from_playlist_req = Some((pl_id.to_string(), track.path.clone()));
                ui.close_menu();
            }
        }
        if !Self::is_virtual_stream_path(&track.path) {
            ui.separator();
            if ui.button(tr.ctx_attach_lrc).clicked() {
                *attach_lrc_req = Some(track.path.clone());
                ui.close_menu();
            }
            if ui.button(tr.ctx_show_in_folder).clicked() {
                reveal_in_explorer(&track.path);
                ui.close_menu();
            }
        } else {
            ui.separator();
            if ui.button(tr.ctx_attach_lrc).clicked() {
                *attach_lrc_req = Some(track.path.clone());
                ui.close_menu();
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn apply_deferred_track_actions(
        &mut self,
        ctx: &Context,
        visible_tracks: &[Track],
        play_request: Option<PathBuf>,
        play_next_req: Option<PathBuf>,
        add_to_queue_req: Option<PathBuf>,
        fav_toggle_request: Option<PathBuf>,
        add_to_playlist_req: Option<(String, PathBuf)>,
        create_playlist_with_track: Option<PathBuf>,
        remove_from_playlist_req: Option<(String, PathBuf)>,
        attach_lrc_req: Option<PathBuf>,
    ) {
        if let Some(next_path) = play_next_req {
            self.enqueue_track(next_path, true, visible_tracks, ctx);
        }
        if let Some(q_path) = add_to_queue_req {
            self.enqueue_track(q_path, false, visible_tracks, ctx);
        }
        if let Some(fav_path) = fav_toggle_request {
            self.toggle_favorite_path(&fav_path);
        }
        if let Some((pl_id, track_path)) = add_to_playlist_req {
            self.config.add_track_to_playlist(&pl_id, track_path);
            self.cached_visible_key = 0;
        }
        if let Some(track_path) = create_playlist_with_track {
            let new_id = self.config.create_playlist(String::new());
            self.config.add_track_to_playlist(&new_id, track_path);
            self.cached_visible_key = 0;
        }
        if let Some((pl_id, track_path)) = remove_from_playlist_req {
            self.config.remove_track_from_playlist(&pl_id, &track_path);
            self.cached_visible_key = 0;
        }
        if let Some(track_path) = attach_lrc_req {
            self.attach_custom_lrc_for_track(track_path);
        }
        if let Some(target_path) = play_request {
            let queue: Vec<PathBuf> = visible_tracks.iter().map(|t| t.path.clone()).collect();
            self.play_track_from_queue(&target_path, queue, Some(ctx), 1.0);
        }
    }

    /// Pure borderless floating `.LRC` / SpicyLyrics stage (ZERO boxes, borders, or outlines around lines!).
    fn draw_centered_lyrics_stage(&mut self, ui: &mut Ui, dt: f32, compact: bool) -> bool {
        let tr = self.config.language.tr();
        let bloom = self.current_bloom();
        let accent = self.current_accent();
        let font_mul = self.config.ui_prefs.lyrics_font_scale.clamp(0.75, 1.45);

        let Some(track) = self.current_track.clone() else {
            ui.vertical_centered(|ui| {
                ui.add_space(ui.available_height() * 0.42);
                ui.label(
                    RichText::new(tr.select_track_prompt)
                        .size(15.0)
                        .color(TEXT_SECONDARY),
                );
            });
            return false;
        };

        if self.active_lyrics.is_empty() {
            let ctx_clone = ui.ctx().clone();
            if self.lyrics_state == LyricsLoadState::ScanningSpicy {
                let pulse = (ui.input(|i| i.time) as f32 * 4.2).sin() * 0.5 + 0.5;
                ui.vertical_centered(|ui| {
                    ui.add_space(ui.available_height() * 0.36);
                    let (dot_r, _) = ui.allocate_exact_size(Vec2::splat(26.0), Sense::hover());
                    if bloom.is_on() {
                        paint_gaussian_bloom(
                            ui.painter(),
                            bloom.tex,
                            dot_r.expand(6.0),
                            accent,
                            bloom.strength * (0.35 + pulse * 0.45),
                        );
                    }
                    ui.painter().circle_stroke(
                        dot_r.center(),
                        8.0 + pulse * 3.0,
                        Stroke::new(
                            1.5_f32,
                            Color32::from_rgba_unmultiplied(
                                accent.r(),
                                accent.g(),
                                accent.b(),
                                (90.0 + pulse * 140.0) as u8,
                            ),
                        ),
                    );
                    ui.painter().circle_filled(dot_r.center(), 3.8, accent);
                    ui.add_space(10.0);
                    ui.label(RichText::new(&track.title).size(18.0).color(PEARL_WHITE));
                    ui.add_space(5.0);
                    ui.label(
                        RichText::new(tr.lyr_scanning_sl)
                            .size(12.8)
                            .color(TEXT_SECONDARY),
                    );
                });
                return true;
            }

            let net_err = matches!(
                self.lyrics_state,
                LyricsLoadState::MissingError {
                    spicy_network_err: true
                }
            );
            let err_desc = if net_err {
                tr.lyr_err_net_fail
            } else {
                tr.lyr_err_not_found
            };
            let card_op = self.config.ui_prefs.panel_opacity.clamp(0.0, 1.0);
            let card_w = (ui.available_width() - 28.0).clamp(220.0, 440.0);

            ui.vertical_centered(|ui| {
                ui.add_space((ui.available_height() * 0.26).max(16.0));
                egui::Frame::NONE
                    .fill(Color32::from_rgba_unmultiplied(
                        18,
                        15,
                        20,
                        (card_op * 218.0).max(52.0) as u8,
                    ))
                    .corner_radius(CornerRadius::same(18))
                    .stroke(Stroke::new(
                        1.0_f32,
                        Color32::from_rgba_unmultiplied(244, 102, 102, 96),
                    ))
                    .inner_margin(Margin::symmetric(22, 20))
                    .show(ui, |ui| {
                        ui.set_max_width(card_w);
                        ui.vertical_centered(|ui| {
                            let (badge_r, _) =
                                ui.allocate_exact_size(Vec2::splat(34.0), Sense::hover());
                            let warn_col = Color32::from_rgb(246, 108, 108);
                            ui.painter().circle_filled(
                                badge_r.center(),
                                17.0,
                                Color32::from_rgba_unmultiplied(246, 108, 108, 28),
                            );
                            ui.painter().circle_stroke(
                                badge_r.center(),
                                17.0,
                                Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(246, 108, 108, 130)),
                            );
                            ui.painter().text(
                                badge_r.center(),
                                Align2::CENTER_CENTER,
                                "!",
                                FontId::proportional(18.0),
                                warn_col,
                            );

                            ui.add_space(10.0);
                            ui.label(RichText::new(tr.lyr_err_title).size(17.5).color(PURE_WHITE));
                            ui.add_space(4.0);
                            ui.label(
                                RichText::new(format!("{} — {}", track.artist, track.title))
                                    .size(12.2)
                                    .color(accent),
                            );
                            ui.add_space(8.0);
                            ui.label(
                                RichText::new(err_desc)
                                    .size(12.2)
                                    .color(TEXT_SECONDARY),
                            );
                            ui.add_space(16.0);

                            ui.horizontal_wrapped(|ui| {
                                let w_reload = 166.0_f32;
                                let w_attach = 152.0_f32;
                                let tot_btn_w = w_reload + w_attach + ui.spacing().item_spacing.x;
                                if ui.available_width() > tot_btn_w {
                                    ui.add_space((ui.available_width() - tot_btn_w) * 0.5);
                                }
                                if soft_pill_button_accent(
                                    ui,
                                    "err_reload_sl_btn",
                                    tr.btn_reload_sl,
                                    Vec2::new(w_reload, 34.0),
                                    true,
                                    true,
                                    accent,
                                    bloom,
                                )
                                .clicked()
                                {
                                    self.trigger_manual_spicy_fetch(&ctx_clone);
                                }
                                if soft_pill_button_accent(
                                    ui,
                                    "err_attach_lrc_btn",
                                    tr.btn_attach_lyrics_file,
                                    Vec2::new(w_attach, 34.0),
                                    true,
                                    false,
                                    accent,
                                    BloomCtx::off(),
                                )
                                .clicked()
                                {
                                    self.attach_custom_lrc_for_track(track.path.clone());
                                }
                            });
                        });
                    });
            });
            return false;
        }

        let pos_secs = self.audio.telemetry.position_secs();
        let adj_time = self.active_lyrics.adjusted_time(pos_secs);
        let active_idx = self.active_lyrics.active_index_at(pos_secs);
        let interlude_now = self.active_lyrics.active_interlude_at(pos_secs);
        let focus_idx = self.active_lyrics.center_focus_index(pos_secs);
        let is_synced = self.active_lyrics.is_synced;
        let perf_mode = self.config.ui_prefs.performance_mode || self.is_ultra_perf();
        let now_sec = ui.input(|i| i.time);

        // Adapt base lyric ink RGB (255,255,255 on dark/normal fluid, dark ink only on ultra-bright custom light wallpaper)
        let (stage_pri, _, _) = self.stage_ink_colors();
        let ink_rgb = if rel_luminance(stage_pri) < 0.25 {
            [14_u8, 14, 20]
        } else {
            [255_u8, 255, 255]
        };

        let viewport_rect = ui.available_rect_before_wrap();
        let viewport_h = viewport_rect.height().max(160.0);

        let pointer_in_lyrics = ui.ctx().input(|i| {
            i.pointer
                .hover_pos()
                .map(|p| viewport_rect.contains(p))
                .unwrap_or(false)
        });
        let wheel_delta_y = if pointer_in_lyrics {
            ui.ctx().input(|i| {
                if i.smooth_scroll_delta.y.abs() > 0.1 {
                    i.smooth_scroll_delta.y
                } else {
                    i.raw_scroll_delta.y
                }
            })
        } else {
            0.0
        };

        if wheel_delta_y.abs() > 0.1 {
            self.lyrics_manual_cooldown = 4.5;
            self.lyrics_scroll_vel = -wheel_delta_y * 10.0;
        }

        let mut animating_scroll = false;
        if is_synced
            && self.lyrics_manual_cooldown <= 0.0
            && focus_idx < self.lyrics_line_centers.len()
        {
            // Anchor active line slightly above geometric middle (~44% height), matching SpicyLyrics' reading sweet-spot
            let target_y = (self.lyrics_line_centers[focus_idx] - viewport_h * 0.44).max(0.0);
            let omega = 6.2_f32;
            let diff = target_y - self.lyrics_scroll_y;
            if diff.abs() > 0.25 || self.lyrics_scroll_vel.abs() > 0.4 {
                let acc = omega * omega * diff - 2.0 * omega * self.lyrics_scroll_vel;
                self.lyrics_scroll_vel += acc * dt;
                self.lyrics_scroll_y += self.lyrics_scroll_vel * dt;
                animating_scroll = true;
            } else {
                self.lyrics_scroll_y = target_y;
                self.lyrics_scroll_vel = 0.0;
            }
        } else {
            self.lyrics_scroll_vel *= 0.86;
        }

        let mut clicked_seek_ts: Option<f64> = None;
        let line_count = self.active_lyrics.lines.len();
        let mut new_centers = vec![0.0_f32; line_count];

        let mut scroll_area = ScrollArea::vertical()
            .id_salt("soft_centered_lyrics")
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .auto_shrink([false, false]);

        if self.lyrics_manual_cooldown <= 0.0 && is_synced {
            scroll_area = scroll_area.vertical_scroll_offset(self.lyrics_scroll_y);
        }

        let scroll_out = scroll_area.show(ui, |ui| {
            let content_top = ui.cursor().top();
            ui.add_space(viewport_h * 0.38);

            let avail_w = ui.available_width();
            let max_col_w = (avail_w - if compact { 28.0 } else { 56.0 }).clamp(120.0, 760.0);
            let h_inset = if compact { 10.0_f32 } else { 18.0_f32 };
            let wrap_w = (max_col_w - h_inset * 2.0 - 12.0).max(80.0);
            let side_pad = ((avail_w - max_col_w) * 0.5).max(0.0);

            // Base scale matched to Spikerko SpicyLyrics (`clamp(1.85rem, 7cqw, 3.5rem)` + `IdleLyricsScale = 0.95`)
            let col_base_sz = (wrap_w * 0.068).clamp(
                if compact { 18.5 } else { 22.0 },
                if compact { 25.0 } else { 33.0 },
            ) * font_mul;

            for (i, line) in self.active_lyrics.lines.iter().enumerate() {
                // Render Spikerko `.dotGroup` animated musical interlude dots (`• • •`) during intro / instrumental breaks!
                if let Some((inter_line_idx, gap_s, gap_e)) = interlude_now {
                    if inter_line_idx == i {
                        let dot_row_h = (col_base_sz * 1.65).clamp(32.0, 56.0);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 0.0;
                            ui.add_space(side_pad);
                            let (d_rect, d_resp) = ui.allocate_exact_size(
                                Vec2::new(max_col_w, dot_row_h),
                                Sense::click(),
                            );
                            let edge_m = spicy_viewport_edge_mask(d_rect.center().y, viewport_rect);
                            paint_spicy_interlude_dots(
                                ui.painter(),
                                d_rect,
                                h_inset,
                                line.opposite_aligned,
                                col_base_sz,
                                adj_time,
                                gap_s,
                                gap_e,
                                now_sec,
                                ink_rgb,
                                accent,
                                bloom,
                                edge_m,
                            );
                            if d_resp.clicked() {
                                clicked_seek_ts =
                                    Some((gap_s + self.active_lyrics.user_offset_secs).max(0.0));
                            }
                        });
                        ui.add_space(4.0);
                    }
                }

                let is_active = active_idx == Some(i);
                let is_pure_dots_line = line.text.trim() == "• • •";
                let is_sung_line = is_synced && !is_active && adj_time >= line.time_secs;
                let dist = active_idx
                    .or_else(|| interlude_now.map(|(idx, _, _)| idx))
                    .map(|a| (i as isize - a as isize).unsigned_abs())
                    .unwrap_or(i.min(3));

                let focus_t = if is_synced {
                    ui.ctx().animate_bool_with_time_and_easing(
                        ui.make_persistent_id(("lrc_focus_t", i)),
                        is_active,
                        0.36,
                        egui::emath::easing::cubic_out,
                    )
                } else {
                    0.0
                };

                // Smooth optical scale hierarchy interpolating seamlessly via `focus_t`
                let rest_scale = if !is_synced {
                    1.0
                } else if dist <= 1 {
                    0.94
                } else {
                    0.90
                };
                let idle_scale = rest_scale + (1.05 - rest_scale) * focus_t;
                let eff_sz = (col_base_sz * idle_scale).clamp(13.0, 38.0);
                let font_id = FontId::proportional(eff_sz);
                let line_step_h = (eff_sz * 1.24).max(18.0);
                let bg_sz = (eff_sz * 0.74).clamp(11.5, 25.0);
                let bg_font_id = FontId::proportional(bg_sz);
                let bg_step_h = (bg_sz * 1.24).max(15.0);
                let v_pad = if compact { 12.0 } else { 18.0 };

                if is_active && is_synced && is_pure_dots_line {
                    let dot_row_h = (eff_sz * 1.55).clamp(32.0, 54.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        ui.add_space(side_pad);
                        let (row_rect, resp) = ui.allocate_exact_size(
                            Vec2::new(max_col_w, dot_row_h),
                            Sense::click(),
                        );
                        new_centers[i] = row_rect.center().y - content_top;
                        let edge_m = spicy_viewport_edge_mask(row_rect.center().y, viewport_rect);
                        paint_spicy_interlude_dots(
                            ui.painter(),
                            row_rect,
                            h_inset,
                            line.opposite_aligned,
                            eff_sz,
                            adj_time,
                            line.time_secs,
                            line.end_secs.max(line.time_secs + 1.5),
                            now_sec,
                            ink_rgb,
                            accent,
                            bloom,
                            edge_m,
                        );
                        if resp.clicked() {
                            clicked_seek_ts =
                                Some((line.time_secs + self.active_lyrics.user_offset_secs).max(0.0));
                        }
                    });
                } else if is_synced && !line.word_spans.is_empty() && (is_active || focus_t > 0.04) {
                    let lead_rows =
                        layout_spicy_span_rows(ui.painter(), &line.word_spans, &font_id, wrap_w);
                    let bg_rows = if !line.bg_spans.is_empty() {
                        layout_spicy_span_rows(ui.painter(), &line.bg_spans, &bg_font_id, wrap_w)
                    } else {
                        Vec::new()
                    };

                    let lead_h = (lead_rows.len().max(1) as f32) * line_step_h;
                    let bg_h = if bg_rows.is_empty() {
                        0.0
                    } else {
                        4.0 + (bg_rows.len() as f32) * bg_step_h
                    };
                    let block_h = lead_h + bg_h;
                    let row_h = (block_h + v_pad).max(34.0);

                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        ui.add_space(side_pad);
                        let (row_rect, resp) =
                            ui.allocate_exact_size(Vec2::new(max_col_w, row_h), Sense::click());
                        let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
                        new_centers[i] = row_rect.center().y - content_top;

                        let edge_m = spicy_viewport_edge_mask(row_rect.center().y, viewport_rect);
                        let painter = ui.painter();
                        let top_y = row_rect.center().y - block_h * 0.5;

                        paint_spicy_active_rows(
                            painter,
                            row_rect,
                            h_inset,
                            top_y,
                            line_step_h,
                            eff_sz,
                            line.opposite_aligned,
                            false,
                            &line.word_spans,
                            &lead_rows,
                            adj_time,
                            now_sec,
                            focus_t,
                            ink_rgb,
                            accent,
                            bloom,
                            edge_m,
                            perf_mode,
                        );

                        if !bg_rows.is_empty() {
                            paint_spicy_active_rows(
                                painter,
                                row_rect,
                                h_inset,
                                top_y + lead_h + 4.0,
                                bg_step_h,
                                bg_sz,
                                line.opposite_aligned,
                                true,
                                &line.bg_spans,
                                &bg_rows,
                                adj_time,
                                now_sec,
                                focus_t,
                                ink_rgb,
                                accent,
                                bloom,
                                edge_m,
                                perf_mode,
                            );
                        }

                        if resp.clicked() {
                            clicked_seek_ts =
                                Some((line.time_secs + self.active_lyrics.user_offset_secs).max(0.0));
                        }
                    });
                } else {
                    // Inactive (`Sung` / `NotSung`) or Static Lines:
                    // Translucent frosted white (`0.35` Sung, `0.45` NotSung) + soft optical depth-of-field blur,
                    // snapping to crisp `opacity = 0.96, blur = 0` on hover!
                    let sub_lines = wrap_string_into_lines(ui.painter(), &line.text, &font_id, wrap_w);
                    let bg_sub_lines = if !line.bg_text.is_empty() {
                        wrap_string_into_lines(ui.painter(), &line.bg_text, &bg_font_id, wrap_w)
                    } else {
                        Vec::new()
                    };
                    let lead_h = (sub_lines.len().max(1) as f32) * line_step_h;
                    let bg_h = if bg_sub_lines.is_empty() {
                        0.0
                    } else {
                        3.0 + (bg_sub_lines.len() as f32) * bg_step_h
                    };
                    let block_h = lead_h + bg_h;
                    let row_h = (block_h + v_pad * 0.88).max(30.0);

                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        ui.add_space(side_pad);
                        let sense = if is_synced {
                            Sense::click()
                        } else {
                            Sense::hover()
                        };
                        let (row_rect, resp) =
                            ui.allocate_exact_size(Vec2::new(max_col_w, row_h), sense);
                        let resp = if is_synced {
                            resp.on_hover_cursor(CursorIcon::PointingHand)
                        } else {
                            resp
                        };
                        new_centers[i] = row_rect.center().y - content_top;

                        let hover_t = ui.ctx().animate_bool_with_time_and_easing(
                            ui.make_persistent_id(("soft_lrc_h", i)),
                            resp.hovered(),
                            0.18,
                            egui::emath::easing::cubic_out,
                        );
                        let edge_m = spicy_viewport_edge_mask(row_rect.center().y, viewport_rect);

                        // Clean optical depth-of-field opacity hierarchy + anticipation on upcoming line
                        let mut base_alpha = if !is_synced {
                            0.84 + hover_t * 0.16
                        } else if is_active {
                            1.0
                        } else {
                            let d_alpha = match dist {
                                0 | 1 => 0.44,
                                2 => 0.29,
                                3 => 0.19,
                                _ => 0.12,
                            };
                            if is_sung_line {
                                d_alpha * 0.84
                            } else {
                                d_alpha
                            }
                        };
                        if !is_active
                            && is_synced
                            && active_idx.map(|a| a + 1 == i).unwrap_or(false)
                        {
                            let time_until = line.time_secs - adj_time;
                            if (0.0..=0.55).contains(&time_until) {
                                let ant = (1.0 - time_until / 0.55) as f32;
                                base_alpha = (base_alpha + 0.14 * ant).min(0.62);
                            }
                        }
                        let final_alpha =
                            ((base_alpha + (0.96 - base_alpha) * hover_t) * edge_m).clamp(0.0, 1.0);

                        let painter = ui.painter();
                        let top_y = row_rect.center().y - block_h * 0.5;
                        for (sl_i, (sub_txt, _)) in sub_lines.iter().enumerate() {
                            let yc = top_y + (sl_i as f32 + 0.5) * line_step_h;
                            let (anchor, align) = if line.opposite_aligned {
                                (Pos2::new(row_rect.right() - h_inset, yc), Align2::RIGHT_CENTER)
                            } else {
                                (Pos2::new(row_rect.left() + h_inset, yc), Align2::LEFT_CENTER)
                            };
                            paint_spicy_dof_text(
                                painter,
                                anchor,
                                align,
                                row_rect.left() + h_inset,
                                sub_txt,
                                &font_id,
                                ink_rgb,
                                final_alpha,
                            );
                        }
                        if !bg_sub_lines.is_empty() {
                            let bg_top = top_y + lead_h + 3.0;
                            for (b_i, (b_txt, _)) in bg_sub_lines.iter().enumerate() {
                                let yc = bg_top + (b_i as f32 + 0.5) * bg_step_h;
                                let (anchor, align) = if line.opposite_aligned {
                                    (Pos2::new(row_rect.right() - h_inset, yc), Align2::RIGHT_CENTER)
                                } else {
                                    (Pos2::new(row_rect.left() + h_inset, yc), Align2::LEFT_CENTER)
                                };
                                paint_spicy_dof_text(
                                    painter,
                                    anchor,
                                    align,
                                    row_rect.left() + h_inset,
                                    b_txt,
                                    &bg_font_id,
                                    ink_rgb,
                                    final_alpha * 0.72,
                                );
                            }
                        }

                        if is_synced && resp.clicked() {
                            clicked_seek_ts =
                                Some((line.time_secs + self.active_lyrics.user_offset_secs).max(0.0));
                        }
                    });
                }

                ui.add_space(if compact { 3.0 } else { 5.0 });
            }

            // Conditional SpicyLyrics Attribution Footer (strictly per developers.spicylyrics.org/docs/attribution)
            if let Some(ref attr) = self.active_lyrics.attribution.clone() {
                ui.add_space(20.0);
                ui.horizontal(|ui| {
                    ui.add_space(side_pad + h_inset);
                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new(format!("Lyrics • {}", attr.provider_label))
                                .size(11.0)
                                .color(TEXT_DIM),
                        );
                        if let Some((ref up_name, ref up_url)) = attr.uploader {
                            ui.horizontal(|ui| {
                                let _ = ui.hyperlink_to(
                                    RichText::new(format!("Uploaded by {up_name}"))
                                        .size(10.5)
                                        .color(TEXT_SECONDARY),
                                    up_url,
                                );
                                if let Some((ref mk_name, ref mk_url)) = attr.maker {
                                    ui.label(RichText::new("•").size(10.5).color(TEXT_DIM));
                                    let _ = ui.hyperlink_to(
                                        RichText::new(format!("Sync by {mk_name}"))
                                            .size(10.5)
                                            .color(TEXT_SECONDARY),
                                        mk_url,
                                    );
                                }
                            });
                        }
                    });
                });
            }

            ui.add_space(viewport_h * 0.46);
        });

        if self.lyrics_manual_cooldown > 0.0 {
            self.lyrics_scroll_y = scroll_out.state.offset.y;
        }
        self.lyrics_line_centers = new_centers;

        if is_synced && self.lyrics_manual_cooldown > 0.0 {
            let pill_rect = Rect::from_center_size(
                Pos2::new(viewport_rect.center().x, viewport_rect.bottom() - 20.0),
                Vec2::new(185.0, 30.0),
            );
            let mut overlay_ui = ui.new_child(egui::UiBuilder::new().max_rect(pill_rect));
            if soft_pill_button_accent(
                &mut overlay_ui,
                "snap_lrc_back",
                tr.snap_to_current_line,
                Vec2::new(185.0, 30.0),
                true,
                true,
                accent,
                bloom,
            )
            .clicked()
            {
                self.lyrics_manual_cooldown = 0.0;
            }
        }

        if let Some(ts) = clicked_seek_ts {
            self.seek_audio(ts);
        }

        animating_scroll || (is_synced && (active_idx.is_some() || interlude_now.is_some()))
    }

    /// Full-Height Split Karaoke Stage (Main & Fullscreen Modes ONLY):
    /// Replaces Sidebar + Bottom Deck with a draggable 2-pane split:
    /// - Controls Side (Left or Right, swappable in 1 click): Large Cover Art, Track Info, Live Wave Seek,
    ///   5 Transport Buttons, Favorite + Volume, and `.LRC` Offset / Attach controls.
    /// - Opposite Side: Full-Height Word-Synced `.LRC` Karaoke Lyrics!
    #[allow(clippy::too_many_arguments)]
    fn draw_karaoke_split_stage(
        &mut self,
        ui: &mut Ui,
        ctx: &Context,
        stage_base: Rect,
        now: f64,
        dt: f32,
        compact: bool,
        panel_alpha: u8,
        panel_border: Color32,
        use_diffuse: bool,
        fs_vis: f32,
    ) -> bool {
        let tr = self.config.language.tr();
        let accent = self.current_accent();
        let bloom = self.current_bloom();
        let blur_amt = self.current_blur_amt();

        let gap = if compact { 10.0_f32 } else { 14.0_f32 };
        let total_w = stage_base.width().max(320.0);
        let usable_w = (total_w - gap).max(300.0);
        let ratio = self.config.layout.karaoke_split_ratio.clamp(0.26, 0.62);
        let ctrl_w = (usable_w * ratio).clamp(245.0, (usable_w - 220.0).max(245.0));
        let lrc_w = (usable_w - ctrl_w).max(160.0);
        let on_right = self.config.layout.karaoke_controls_on_right;

        let (ctrl_rect, div_rect, lrc_rect) = if !on_right {
            let cr = Rect::from_min_size(stage_base.min, Vec2::new(ctrl_w, stage_base.height()));
            let dr = Rect::from_min_size(
                Pos2::new(cr.right(), stage_base.top()),
                Vec2::new(gap, stage_base.height()),
            );
            let lr = Rect::from_min_size(
                Pos2::new(dr.right(), stage_base.top()),
                Vec2::new(lrc_w, stage_base.height()),
            );
            (cr, dr, lr)
        } else {
            let lr = Rect::from_min_size(stage_base.min, Vec2::new(lrc_w, stage_base.height()));
            let dr = Rect::from_min_size(
                Pos2::new(lr.right(), stage_base.top()),
                Vec2::new(gap, stage_base.height()),
            );
            let cr = Rect::from_min_size(
                Pos2::new(dr.right(), stage_base.top()),
                Vec2::new(ctrl_w, stage_base.height()),
            );
            (cr, dr, lr)
        };

        // Interactive vertical splitter between Controls & Karaoke Lyrics panes
        let sp_resp = ui
            .interact(
                div_rect,
                ui.id().with("karaoke_split_divider"),
                Sense::click_and_drag(),
            )
            .on_hover_cursor(CursorIcon::ResizeHorizontal);
        if sp_resp.hovered() || sp_resp.dragged() {
            paint_splitter_highlight(ui.painter(), div_rect, false, accent);
        } else if fs_vis > 0.25 {
            paint_compartment_grip(ui.painter(), div_rect.center(), false, false, accent);
        }
        if sp_resp.double_clicked() {
            self.config.layout.karaoke_split_ratio = LayoutConfig::default().karaoke_split_ratio;
            self.config.save();
        } else if sp_resp.dragged() {
            let dx = sp_resp.drag_delta().x;
            let signed = if !on_right { dx } else { -dx };
            self.config.layout.karaoke_split_ratio =
                (self.config.layout.karaoke_split_ratio + signed / usable_w).clamp(0.26, 0.62);
        }
        if sp_resp.drag_stopped() {
            self.config.save();
        }
        sp_resp.context_menu(|ui| {
            if ui.button(tr.tip_swap_karaoke_sides).clicked() {
                self.config.layout.karaoke_controls_on_right = !on_right;
                self.config.save();
                ui.close_menu();
            }
            if ui
                .checkbox(
                    &mut self.config.ui_prefs.karaoke_show_extra_tools,
                    tr.opt_karaoke_extra,
                )
                .changed()
            {
                self.config.save();
            }
            ui.separator();
            if ui.button(tr.btn_exit_karaoke).clicked() {
                self.switch_center_mode(CenterMode::Library);
                ui.close_menu();
            }
        });

        // 1. Controls Card Side
        let slide_dx = self.view_slide_spring.pos * 0.45;
        let ctrl_card = ctrl_rect.translate(Vec2::new(slide_dx, 0.0));
        if panel_alpha > 0 {
            let cs = if use_diffuse {
                self.diffuse.current_palette.surface_tint(13, 0.16)
            } else {
                Color32::from_rgb(13, 13, 17)
            };
            ui.painter().rect_filled(
                ctrl_card,
                CornerRadius::same(18),
                Color32::from_rgba_unmultiplied(cs.r(), cs.g(), cs.b(), panel_alpha),
            );
            ui.painter().rect_stroke(
                ctrl_card,
                CornerRadius::same(18),
                Stroke::new(1.0_f32, panel_border),
                egui::StrokeKind::Inside,
            );
        }

        let ctrl_inner = ctrl_card.shrink2(Vec2::new(if compact { 12.0 } else { 16.0 }, 12.0));
        let mut ctrl_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(ctrl_inner)
                .layout(Layout::top_down(Align::Center)),
        );
        ctrl_ui.set_clip_rect(ctrl_card.shrink(2.0));

        // 50/50 Vertical Centering of Cover Art + Player Controls above the bottom "Далее" card!
        // (All top buttons above the cover art are removed; closing Karaoke uses the top-left Sidebar button.)
        let has_next_card = self.peek_next_track().is_some();
        let bottom_next_h: f32 = if has_next_card { 50.0 } else { 0.0 };
        let extra_tools_h: f32 =
            if self.config.ui_prefs.karaoke_show_extra_tools && fs_vis > 0.15 && self.current_track.is_some() {
                29.0
            } else {
                0.0
            };
        let controls_below_art_h: f32 = 165.0 + extra_tools_h;
        let avail_above_next = (ctrl_inner.height() - bottom_next_h).max(180.0);
        let max_art = (avail_above_next - controls_below_art_h - 16.0)
            .min(ctrl_inner.width() - 12.0)
            .clamp(88.0, 264.0);
        let total_stack_h = max_art + controls_below_art_h;
        let top_air = ((avail_above_next - total_stack_h) * 0.5).max(6.0);
        ctrl_ui.add_space(top_air);

        // Large Responsive Cover Art (+ Dynamic Moving Cover-Colored Border!)
        let skip_x = self.skip_spring.pos * 0.45;
        let skip_vel = Vec2::new(self.skip_spring.vel * 0.45, 0.0);
        let bounce = if self.config.ui_prefs.audio_reactive_bg {
            (self.spectrum.bass_energy() * 4.5 * self.config.ui_prefs.audio_react_strength).min(5.5)
        } else {
            0.0
        };
        let (art_base, art_ctx_resp) =
            ctrl_ui.allocate_exact_size(Vec2::splat(max_art), Sense::click());
        art_ctx_resp.context_menu(|ui| {
            if ui.button(tr.tip_swap_karaoke_sides).clicked() {
                self.config.layout.karaoke_controls_on_right = !on_right;
                self.view_slide_spring.pos = if !on_right { -28.0 } else { 28.0 };
                self.view_slide_spring.target = 0.0;
                self.config.save();
                ui.close_menu();
            }
            if ui
                .checkbox(
                    &mut self.config.ui_prefs.karaoke_show_extra_tools,
                    tr.opt_karaoke_extra,
                )
                .changed()
            {
                self.config.save();
            }
            ui.separator();
            if ui.button(tr.btn_exit_karaoke).clicked() {
                self.switch_center_mode(CenterMode::Library);
                ui.close_menu();
            }
        });
        let art_rect = art_base
            .translate(Vec2::new(skip_x, -bounce * 0.35))
            .expand(bounce * 0.25);

        if bloom.is_on() {
            paint_gaussian_bloom(
                ctrl_ui.painter(),
                bloom.tex,
                art_rect,
                accent,
                bloom.strength * (0.45 + self.spectrum.bass_energy() * 0.35),
            );
        }
        let dyn_border = !self.is_ultra_perf() && self.config.ui_prefs.enable_dynamic_cover_border;
        draw_motion_blurred_rect(
            ctrl_ui.painter(),
            art_rect,
            18,
            Color32::from_rgba_unmultiplied(18, 18, 23, 224),
            if dyn_border {
                Stroke::NONE
            } else {
                Stroke::new(1.0_f32, BORDER_SUBTLE)
            },
            skip_vel,
            blur_amt,
        );
        if let Some(ref tex) = self.artwork_texture {
            let inset = if dyn_border { 2.0 } else { 4.0 };
            paint_rounded_uv_image(
                ctrl_ui.painter(),
                tex.id(),
                art_rect.shrink(inset),
                15.5,
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                PURE_WHITE,
            );
        } else {
            let c = art_rect.center();
            let r = max_art * 0.34;
            ctrl_ui.painter().circle_stroke(
                c,
                r,
                Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 42)),
            );
            ctrl_ui.painter().circle_filled(c, r * 0.14, accent);
        }
        if dyn_border {
            paint_dynamic_cover_border(
                ctrl_ui.painter(),
                art_rect.shrink(1.0),
                17.0,
                &self.active_cover_palette(),
                now,
                self.spectrum.bass_energy(),
                bloom,
            );
        }

        ctrl_ui.add_space(10.0);

        // Track Title & Artist
        let (info_r, _) =
            ctrl_ui.allocate_exact_size(Vec2::new(ctrl_inner.width(), 42.0), Sense::hover());
        let ip = ctrl_ui.painter_at(info_r);
        if let Some(ref track) = self.current_track {
            draw_motion_blurred_text(
                &ip,
                Pos2::new(info_r.center().x + skip_x, info_r.top() + 11.0),
                Align2::CENTER_CENTER,
                &truncate_chars(&track.title, 34),
                FontId::proportional(if compact { 15.5 } else { 17.5 }),
                accent,
                skip_vel,
                blur_amt,
            );
            draw_motion_blurred_text(
                &ip,
                Pos2::new(info_r.center().x + skip_x * 0.7, info_r.bottom() - 8.0),
                Align2::CENTER_CENTER,
                &truncate_chars(&track.artist, 38),
                FontId::proportional(if compact { 12.0 } else { 13.0 }),
                TEXT_SECONDARY,
                skip_vel * 0.7,
                blur_amt,
            );
        } else {
            ip.text(
                info_r.center(),
                Align2::CENTER_CENTER,
                tr.select_track_prompt,
                FontId::proportional(13.5),
                TEXT_SECONDARY,
            );
        }

        ctrl_ui.add_space(4.0);

        // Live Frequency Wave Seek Bar
        let live_pos = self.audio.telemetry.position_secs();
        let dur = self.effective_duration();
        let seek_out = draw_live_frequency_seek_bar(
            &mut ctrl_ui,
            &self.spectrum,
            live_pos,
            dur,
            self.current_track.is_some(),
            !self.is_ultra_perf() && self.config.ui_prefs.enable_live_visualizer,
            self.config.ui_prefs.visualizer_style,
            self.config.ui_prefs.visualizer_height,
            self.config.ui_prefs.visualizer_sensitivity,
            self.config.ui_prefs.show_seek_dot,
            bloom,
            accent,
            true,
            now,
            self.seeking_drag_value,
        );
        if seek_out.is_dragging {
            self.seeking_drag_value = seek_out.drag_preview_secs;
        } else {
            self.seeking_drag_value = None;
        }
        if let Some(target_secs) = seek_out.seek_to_secs {
            self.seek_audio(target_secs);
        }

        ctrl_ui.add_space(6.0);

        // 5-Icon Transport Row
        ctrl_ui.horizontal(|ui| {
            let sp = ui.spacing().item_spacing.x;
            let btn_b = 32.0_f32;
            let play_b = 40.0_f32;
            let row_w = btn_b * 4.0 + play_b + sp * 4.0;
            ui.add_space(((ui.available_width() - row_w) * 0.5).max(0.0));

            let shuf = self.config.shuffle;
            if soft_icon_button_accent(
                ui,
                "kar_shuf",
                Icon::Shuffle,
                btn_b,
                14.5,
                shuf,
                false,
                accent,
                bloom,
            )
            .clicked()
            {
                self.config.shuffle = !self.config.shuffle;
                self.config.save();
                let anchor = self.current_track.as_ref().map(|t| t.path.clone());
                self.rebuild_shuffle_order(anchor.as_ref());
            }
            if soft_icon_button_accent(
                ui,
                "kar_prev",
                Icon::Prev,
                btn_b,
                14.5,
                false,
                false,
                accent,
                BloomCtx::off(),
            )
            .clicked()
            {
                self.step_track(false, false, ctx);
            }
            let playing = self.audio.telemetry.is_playing();
            if soft_icon_button_accent(
                ui,
                "kar_play",
                if playing { Icon::Pause } else { Icon::Play },
                play_b,
                16.5,
                true,
                true,
                accent,
                bloom,
            )
            .clicked()
            {
                if self.current_track.is_some() {
                    self.audio.toggle_pause();
                } else {
                    self.step_track(true, false, ctx);
                }
            }
            if soft_icon_button_accent(
                ui,
                "kar_next",
                Icon::Next,
                btn_b,
                14.5,
                false,
                false,
                accent,
                BloomCtx::off(),
            )
            .clicked()
            {
                self.step_track(true, false, ctx);
            }
            let rep = self.config.repeat_mode;
            if soft_icon_button_accent(
                ui,
                "kar_rep",
                if rep == RepeatMode::One {
                    Icon::RepeatOne
                } else {
                    Icon::Repeat
                },
                btn_b,
                15.0,
                rep != RepeatMode::Off,
                false,
                accent,
                bloom,
            )
            .clicked()
            {
                self.config.repeat_mode = rep.cycle();
                self.config.save();
            }
        });

        ctrl_ui.add_space(6.0);

        // Favorite + Speaker Mute + Smooth Volume Slider Row
        ctrl_ui.horizontal(|ui| {
            let tot_w = (ctrl_inner.width() - 12.0).clamp(160.0, 260.0);
            ui.add_space(((ui.available_width() - tot_w) * 0.5).max(0.0));

            if let Some(ref track) = self.current_track.clone() {
                let is_fav = self.config.is_favorite(&track.path);
                if soft_icon_button_accent(
                    ui,
                    "kar_fav",
                    if is_fav {
                        Icon::HeartFilled
                    } else {
                        Icon::HeartOutline
                    },
                    27.0,
                    13.5,
                    is_fav,
                    false,
                    accent,
                    bloom,
                )
                .clicked()
                {
                    self.toggle_favorite_path(&track.path);
                }
            }

            let spk_icon = if self.config.muted || self.config.volume <= 0.001 {
                Icon::VolumeMute
            } else if self.config.volume < 0.45 {
                Icon::VolumeLow
            } else {
                Icon::VolumeHigh
            };
            if soft_icon_button_accent(
                ui,
                "kar_mute",
                spk_icon,
                27.0,
                14.0,
                self.config.muted,
                false,
                accent,
                BloomCtx::off(),
            )
            .clicked()
            {
                self.config.muted = !self.config.muted;
                self.audio.set_muted(self.config.muted);
                self.config.save();
            }

            let vol_w = (tot_w - 66.0).max(60.0);
            let (v_rect, v_resp) =
                ui.allocate_exact_size(Vec2::new(vol_w, 24.0), Sense::click_and_drag());
            let v_resp = v_resp.on_hover_cursor(CursorIcon::PointingHand);
            if v_resp.clicked() || v_resp.dragged() {
                if let Some(p) = v_resp.interact_pointer_pos() {
                    let nv = ((p.x - v_rect.left()) / v_rect.width()).clamp(0.0, 1.0);
                    self.config.volume = nv;
                    if self.config.muted && nv > 0.01 {
                        self.config.muted = false;
                        self.audio.set_muted(false);
                    }
                    self.audio.set_volume(nv);
                    emit_slider_tick(ctx, nv);
                    self.config.save();
                }
            } else if v_resp.hovered() {
                let wy = ui.input(|i| i.raw_scroll_delta.y);
                if wy.abs() > 0.5 {
                    let nv = (self.config.volume + wy.signum() * 0.04).clamp(0.0, 1.0);
                    self.config.volume = nv;
                    if self.config.muted && wy > 0.0 {
                        self.config.muted = false;
                        self.audio.set_muted(false);
                    }
                    self.audio.set_volume(nv);
                    emit_slider_tick(ctx, nv);
                    self.config.save();
                }
            }
            let eff_vol = if self.config.muted {
                0.0
            } else {
                self.config.volume
            };
            let cy = v_rect.center().y;
            let fill_x = v_rect.left() + v_rect.width() * eff_vol;
            ui.painter().line_segment(
                [
                    Pos2::new(v_rect.left() + 3.0, cy),
                    Pos2::new(v_rect.right() - 3.0, cy),
                ],
                Stroke::new(2.0_f32, Color32::from_gray(56)),
            );
            if eff_vol > 0.002 {
                ui.painter().line_segment(
                    [
                        Pos2::new(v_rect.left() + 3.0, cy),
                        Pos2::new(fill_x.clamp(v_rect.left() + 3.0, v_rect.right() - 3.0), cy),
                    ],
                    Stroke::new(2.0_f32, accent),
                );
            }
            ui.painter().circle_filled(
                Pos2::new(fill_x.clamp(v_rect.left() + 3.0, v_rect.right() - 3.0), cy),
                3.0,
                PURE_WHITE,
            );
        });

        // Optional Timing Offset & .LRC / SpicyLyrics Tools (toggled via `±0.1s` or Settings!)
        if self.config.ui_prefs.karaoke_show_extra_tools && fs_vis > 0.15 {
            if let Some(track_path) = self.current_track.as_ref().map(|t| t.path.clone()) {
                ctrl_ui.add_space(5.0);
                ctrl_ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    if self.active_lyrics.is_synced {
                        if soft_pill_button_accent(
                            ui,
                            "kar_lrc_m",
                            "-0.1s",
                            Vec2::new(40.0, 22.0),
                            false,
                            false,
                            accent,
                            BloomCtx::off(),
                        )
                        .clicked()
                        {
                            self.active_lyrics.user_offset_secs -= 0.1;
                        }
                        if soft_pill_button_accent(
                            ui,
                            "kar_lrc_p",
                            "+0.1s",
                            Vec2::new(40.0, 22.0),
                            false,
                            false,
                            accent,
                            BloomCtx::off(),
                        )
                        .clicked()
                        {
                            self.active_lyrics.user_offset_secs += 0.1;
                        }
                    }
                    if soft_pill_button_accent(
                        ui,
                        "kar_attach_lrc",
                        ".LRC",
                        Vec2::new(48.0, 22.0),
                        false,
                        false,
                        accent,
                        BloomCtx::off(),
                    )
                    .on_hover_text(tr.attach_lrc)
                    .clicked()
                    {
                        self.attach_custom_lrc_for_track(track_path);
                    }
                    if soft_pill_button_accent(
                        ui,
                        "kar_fetch_spicy",
                        tr.btn_fetch_spicy,
                        Vec2::new(82.0, 22.0),
                        false,
                        false,
                        accent,
                        BloomCtx::off(),
                    )
                    .clicked()
                    {
                        self.trigger_manual_spicy_fetch(ctx);
                    }
                });
            }
        }

        // Bottom Docked "Up Next / Далее" Card inside Karaoke Side Panel!
        if let Some(next_track) = self.peek_next_track() {
            if !self.tile_thumbs.contains_key(&next_track.path) {
                self.request_track_thumb(&next_track, ctx);
            }
            ctrl_ui.with_layout(Layout::bottom_up(Align::Center), |ui| {
                let card_w = ctrl_inner.width().max(120.0);
                let (nx_rect, nx_resp) =
                    ui.allocate_exact_size(Vec2::new(card_w, 42.0), Sense::click());
                let nx_resp = nx_resp.on_hover_cursor(CursorIcon::PointingHand);
                let hov_t = ui.ctx().animate_bool_with_time_and_easing(
                    ui.make_persistent_id("kar_up_next_hov"),
                    nx_resp.hovered(),
                    0.15,
                    egui::emath::easing::cubic_out,
                );
                ui.painter().rect_filled(
                    nx_rect,
                    CornerRadius::same(11),
                    Color32::from_rgba_unmultiplied(18, 18, 24, (145.0 + hov_t * 65.0) as u8),
                );
                ui.painter().rect_stroke(
                    nx_rect,
                    CornerRadius::same(11),
                    Stroke::new(
                        1.0_f32,
                        Color32::from_rgba_unmultiplied(255, 255, 255, (18.0 + hov_t * 42.0) as u8),
                    ),
                    egui::StrokeKind::Inside,
                );

                let thumb_r = Rect::from_min_size(
                    Pos2::new(nx_rect.left() + 6.0, nx_rect.center().y - 15.0),
                    Vec2::splat(30.0),
                );
                if let Some(Some(ref tex)) = self.tile_thumbs.get(&next_track.path) {
                    paint_rounded_uv_image(
                        ui.painter(),
                        tex.id(),
                        thumb_r,
                        6.0,
                        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                        PURE_WHITE,
                    );
                } else {
                    paint_placeholder_mini_cover(ui.painter(), thumb_r, &next_track, 6);
                }

                let txt_clip = Rect::from_min_max(
                    Pos2::new(thumb_r.right() + 8.0, nx_rect.top() + 3.0),
                    Pos2::new((nx_rect.right() - 24.0).max(thumb_r.right() + 14.0), nx_rect.bottom() - 3.0),
                );
                let tp = ui.painter_at(txt_clip);
                tp.text(
                    Pos2::new(txt_clip.left(), txt_clip.top() + 2.0),
                    Align2::LEFT_TOP,
                    format!("{}: {}", tr.lbl_up_next, next_track.title),
                    FontId::proportional(11.5),
                    PEARL_WHITE,
                );
                tp.text(
                    Pos2::new(txt_clip.left(), txt_clip.bottom() - 2.0),
                    Align2::LEFT_BOTTOM,
                    &next_track.artist,
                    FontId::proportional(10.2),
                    TEXT_SECONDARY,
                );
                paint_icon(
                    ui.painter(),
                    Pos2::new(nx_rect.right() - 13.0, nx_rect.center().y),
                    11.0,
                    Icon::Next,
                    if hov_t > 0.1 { accent } else { TEXT_DIM },
                );

                if nx_resp.clicked() {
                    self.start_playing_path(&next_track.path, Some(ctx), 1.0);
                    emit_ui_sfx(ctx, UiSoundKind::SoftTap);
                }
            });
        }

        // 2. Opposite Side: Full-Height Word-Synced Karaoke Lyrics Stage!
        let mut lrc_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(lrc_rect.translate(Vec2::new(-slide_dx * 0.6, 0.0)))
                .layout(Layout::top_down(Align::Min)),
        );
        lrc_ui.set_clip_rect(lrc_rect);
        self.draw_centered_lyrics_stage(&mut lrc_ui, dt, compact)
    }

    fn draw_now_playing_stage(&mut self, ui: &mut Ui, extra_vx: f32, compact: bool) {
        let tr = self.config.language.tr();
        let blur_amt = self.current_blur_amt();
        let bloom = self.current_bloom();
        let accent = self.current_accent();

        let Some(track) = self.current_track.clone() else {
            ui.vertical_centered(|ui| {
                ui.add_space(ui.available_height() * 0.42);
                ui.label(
                    RichText::new(tr.select_track_prompt)
                        .size(15.0)
                        .color(TEXT_SECONDARY),
                );
            });
            return;
        };

        let skip_x = self.skip_spring.pos;
        let motion_vel = Vec2::new(self.skip_spring.vel + extra_vx, 0.0);
        let bass_bounce = if self.config.ui_prefs.audio_reactive_bg {
            self.spectrum.bass_energy() * 6.0 * self.config.ui_prefs.audio_react_strength
        } else {
            0.0
        };

        let (_, ink_sec, safe_acc) = self.stage_ink_colors();
        ui.vertical_centered(|ui| {
            ui.add_space((ui.available_height() * if compact { 0.05 } else { 0.08 }).max(4.0));

            let side = ui
                .available_width()
                .min(ui.available_height() - if compact { 88.0 } else { 125.0 })
                .clamp(110.0, 320.0);
            let (base_rect, _) = ui.allocate_exact_size(Vec2::splat(side), Sense::hover());
            let art_rect = base_rect
                .translate(Vec2::new(skip_x, -bass_bounce * 0.5))
                .expand(bass_bounce * 0.4);
            let painter = ui.painter();

            if bloom.is_on() {
                paint_gaussian_bloom(
                    painter,
                    bloom.tex,
                    art_rect,
                    accent,
                    bloom.strength * (0.55 + self.spectrum.bass_energy() * 0.45),
                );
            }

            let dyn_border = !self.is_ultra_perf() && self.config.ui_prefs.enable_dynamic_cover_border;
            draw_motion_blurred_rect(
                painter,
                art_rect,
                20,
                Color32::from_rgba_unmultiplied(20, 20, 24, 215),
                if dyn_border {
                    Stroke::NONE
                } else {
                    Stroke::new(1.0_f32, BORDER_SUBTLE)
                },
                motion_vel,
                blur_amt,
            );

            if let Some(ref tex) = self.artwork_texture {
                let inset = if dyn_border { 2.0 } else { 6.0 };
                paint_rounded_uv_image(
                    painter,
                    tex.id(),
                    art_rect.shrink(inset),
                    16.0,
                    Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                    PURE_WHITE,
                );
            } else {
                let c = art_rect.center();
                let r = side * 0.36;
                for ring in [1.0_f32, 0.72, 0.46] {
                    painter.circle_stroke(
                        c,
                        r * ring,
                        Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 38)),
                    );
                }
                painter.circle_filled(c, r * 0.13, accent);
            }
            if dyn_border {
                let t_now = ui.input(|i| i.time);
                paint_dynamic_cover_border(
                    painter,
                    art_rect.shrink(1.0),
                    18.5,
                    &self.active_cover_palette(),
                    t_now,
                    self.spectrum.bass_energy(),
                    bloom,
                );
            }

            ui.add_space(if compact { 8.0 } else { 14.0 });
            let (info_rect, _) = ui.allocate_exact_size(
                Vec2::new(ui.available_width().min(540.0), 48.0),
                Sense::hover(),
            );
            let info_p = ui.painter_at(info_rect);
            draw_motion_blurred_text(
                &info_p,
                Pos2::new(info_rect.center().x + skip_x, info_rect.top() + 10.0),
                Align2::CENTER_CENTER,
                &track.title,
                FontId::proportional(if compact { 17.0 } else { 20.0 }),
                safe_acc,
                motion_vel,
                blur_amt,
            );
            draw_motion_blurred_text(
                &info_p,
                Pos2::new(info_rect.center().x + skip_x * 0.7, info_rect.top() + 33.0),
                Align2::CENTER_CENTER,
                &format!("{}  •  {}", track.artist, track.genre),
                FontId::proportional(if compact { 12.0 } else { 13.5 }),
                ink_sec,
                motion_vel * 0.7,
                blur_amt,
            );

            if self.config.ui_prefs.show_signal_info {
                ui.add_space(4.0);
                ui.label(
                    RichText::new(self.audio.telemetry.signal_path_label())
                        .font(FontId::monospace(10.0))
                        .color(TEXT_DIM),
                );
            }
        });
    }

    /// Soft-styled 10-band Real-Time Biquad DSP Equalizer Stage with Scroll & Responsive Width!
    fn draw_equalizer_stage(&mut self, ui: &mut Ui, compact: bool) {
        let lang = self.config.language;
        let tr = lang.tr();
        let accent = self.current_accent();
        let bloom = self.current_bloom();
        let mut eq_changed = false;

        ScrollArea::vertical()
            .id_salt("eq_stage_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let max_w = ui.available_width().min(680.0);
                let pad_left = ((ui.available_width() - max_w) * 0.5).max(0.0);

                ui.horizontal(|ui| {
                    ui.add_space(pad_left);
                    ui.vertical(|ui| {
                        ui.set_max_width(max_w);
                        ui.add_space(if compact { 2.0 } else { 6.0 });

                        ui.horizontal(|ui| {
                            ui.label(RichText::new(tr.equalizer).size(20.0).color(accent));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if soft_pill_button_accent(
                                    ui,
                                    "eq_reset_flat",
                                    tr.eq_reset,
                                    Vec2::new(78.0, 27.0),
                                    false,
                                    false,
                                    accent,
                                    BloomCtx::off(),
                                )
                                .clicked()
                                {
                                    self.pending_confirm = Some(PendingConfirmAction::ResetEqualizer);
                                }
                            });
                        });

                        ui.add_space(6.0);

                        let mut preamp_norm =
                            ((self.config.eq_preamp_db + 12.0) / 18.0).clamp(0.0, 1.0);
                        if soft_param_row(
                            ui,
                            "eq_master_preamp",
                            &format!("{} ({:+.1} dB)", tr.eq_enable, self.config.eq_preamp_db),
                            &mut self.config.eq_enabled,
                            Some((&mut preamp_norm, 0.0, 1.0)),
                            accent,
                            bloom,
                        ) {
                            self.config.eq_preamp_db =
                                (-12.0 + preamp_norm * 18.0).clamp(-12.0, 6.0);
                            eq_changed = true;
                        }

                        ui.add_space(6.0);
                        ui.label(RichText::new(tr.eq_presets).size(11.5).color(TEXT_DIM));
                        ui.add_space(3.0);

                        ui.horizontal_wrapped(|ui| {
                            for preset in EqPreset::ALL {
                                let lbl = match lang {
                                    Language::Ru => preset.label_ru(),
                                    Language::En => preset.label_en(),
                                };
                                let pw = (lbl.chars().count() as f32 * 6.8 + 20.0).clamp(64.0, 130.0);
                                let sel = self.config.eq_preset == preset;
                                if soft_pill_button_accent(
                                    ui,
                                    ("eq_preset_pill", preset as u8),
                                    lbl,
                                    Vec2::new(pw, 26.0),
                                    sel,
                                    sel,
                                    accent,
                                    bloom,
                                )
                                .clicked()
                                {
                                    self.config.eq_preset = preset;
                                    if let Some(gains) = preset.gains_db() {
                                        self.config.eq_bands_db = gains;
                                    }
                                    self.config.eq_enabled = true;
                                    eq_changed = true;
                                }
                            }
                        });

                        ui.add_space(if compact { 6.0 } else { 10.0 });

                        let card_h = (ui.available_height() - 12.0).clamp(165.0, 300.0);
                        let (card_rect, _) =
                            ui.allocate_exact_size(Vec2::new(max_w, card_h), Sense::hover());
                        let painter = ui.painter_at(card_rect);
                        let eq_op = self.config.ui_prefs.panel_opacity.clamp(0.0, 1.0);
                        let eq_a = (eq_op * 222.0).round() as u8;
                        if eq_a > 0 {
                            painter.rect_filled(
                                card_rect,
                                CornerRadius::same(16),
                                Color32::from_rgba_unmultiplied(14, 14, 18, eq_a),
                            );
                            painter.rect_stroke(
                                card_rect,
                                CornerRadius::same(16),
                                Stroke::new(
                                    1.0_f32,
                                    Color32::from_rgba_unmultiplied(
                                        255,
                                        255,
                                        255,
                                        (8.0 + eq_op * 18.0) as u8,
                                    ),
                                ),
                                egui::StrokeKind::Inside,
                            );
                        }

                        let pad_x = (card_rect.width() * 0.048).clamp(16.0, 30.0);
                        let top_y = card_rect.top() + 26.0;
                        let bot_y = card_rect.bottom() - 28.0;
                        let zero_y = (top_y + bot_y) * 0.5;
                        let half_span = ((bot_y - top_y) * 0.5).max(30.0);

                        for frac in [-0.5_f32, 0.0, 0.5] {
                            let gy = zero_y - frac * half_span;
                            painter.line_segment(
                                [
                                    Pos2::new(card_rect.left() + 10.0, gy),
                                    Pos2::new(card_rect.right() - 10.0, gy),
                                ],
                                Stroke::new(
                                    1.0_f32,
                                    Color32::from_rgba_unmultiplied(
                                        255,
                                        255,
                                        255,
                                        if frac == 0.0 { 26 } else { 11 },
                                    ),
                                ),
                            );
                        }

                        let inner_w = (card_rect.width() - pad_x * 2.0).max(100.0);
                        let band_step = inner_w / ((EQ_BANDS - 1) as f32);
                        let active_mul = if self.config.eq_enabled { 1.0 } else { 0.38 };

                        let mut knob_pts = [Pos2::ZERO; EQ_BANDS];
                        for i in 0..EQ_BANDS {
                            let bx = card_rect.left() + pad_x + (i as f32) * band_step;
                            let anim_db = self.eq_springs[i].pos.clamp(-12.0, 12.0);
                            let by = zero_y - (anim_db / 12.0) * half_span;
                            knob_pts[i] = Pos2::new(bx, by);
                        }

                        let mut curve_pts = Vec::with_capacity(96);
                        for seg in 0..(EQ_BANDS - 1) {
                            let p0 = knob_pts[seg];
                            let p1 = knob_pts[seg + 1];
                            for s in 0..10 {
                                let t = s as f32 / 10.0;
                                let mu = (1.0 - (t * std::f32::consts::PI).cos()) * 0.5;
                                curve_pts.push(Pos2::new(
                                    p0.x + (p1.x - p0.x) * t,
                                    p0.y + (p1.y - p0.y) * mu,
                                ));
                            }
                        }
                        curve_pts.push(knob_pts[EQ_BANDS - 1]);

                        let curve_col = Color32::from_rgba_unmultiplied(
                            accent.r(),
                            accent.g(),
                            accent.b(),
                            (210.0 * active_mul) as u8,
                        );
                        painter.add(egui::Shape::line(curve_pts, Stroke::new(2.0_f32, curve_col)));

                        for i in 0..EQ_BANDS {
                            let bx = knob_pts[i].x;
                            let ky = knob_pts[i].y;
                            let hit_rect = Rect::from_min_max(
                                Pos2::new(bx - band_step * 0.42, top_y - 8.0),
                                Pos2::new(bx + band_step * 0.42, bot_y + 8.0),
                            );
                            let resp = ui
                                .interact(
                                    hit_rect,
                                    ui.id().with(("eq_band_fader", i)),
                                    Sense::click_and_drag(),
                                )
                                .on_hover_cursor(CursorIcon::ResizeVertical)
                                .on_hover_text(format!(
                                    "{:.0} Hz: {:+.1} dB",
                                    EQ_FREQS_HZ[i], self.config.eq_bands_db[i]
                                ));

                            if resp.double_clicked() {
                                self.config.eq_bands_db[i] = 0.0;
                                self.config.eq_preset = EqPreset::Custom;
                                emit_ui_sfx(ui.ctx(), UiSoundKind::SoftTap);
                                eq_changed = true;
                            } else if resp.dragged() || resp.clicked() {
                                if let Some(p) = resp.interact_pointer_pos() {
                                    let norm = ((zero_y - p.y) / half_span).clamp(-1.0, 1.0);
                                    self.config.eq_bands_db[i] = (norm * 12.0 * 2.0).round() * 0.5;
                                    self.config.eq_preset = EqPreset::Custom;
                                    if !self.config.eq_enabled {
                                        self.config.eq_enabled = true;
                                    }
                                    emit_slider_tick(ui.ctx(), (norm + 1.0) * 0.5);
                                    eq_changed = true;
                                }
                            } else if resp.hovered() {
                                let wy = ui.input(|inp| inp.raw_scroll_delta.y);
                                if wy.abs() > 0.5 {
                                    self.config.eq_bands_db[i] = (self.config.eq_bands_db[i]
                                        + wy.signum() * 0.5)
                                        .clamp(-12.0, 12.0);
                                    self.config.eq_preset = EqPreset::Custom;
                                    if !self.config.eq_enabled {
                                        self.config.eq_enabled = true;
                                    }
                                    emit_slider_tick(
                                        ui.ctx(),
                                        (self.config.eq_bands_db[i] + 12.0) / 24.0,
                                    );
                                    eq_changed = true;
                                }
                            }

                            let hov_t = ui.ctx().animate_bool_with_time_and_easing(
                                ui.make_persistent_id(("eq_b_hov", i)),
                                resp.hovered() || resp.dragged(),
                                0.15,
                                egui::emath::easing::cubic_out,
                            );

                            painter.line_segment(
                                [Pos2::new(bx, top_y), Pos2::new(bx, bot_y)],
                                Stroke::new(2.2_f32, Color32::from_gray(42)),
                            );
                            painter.line_segment(
                                [Pos2::new(bx, zero_y), Pos2::new(bx, ky)],
                                Stroke::new(2.8_f32, curve_col),
                            );

                            let kw = (band_step * 0.36).clamp(10.0, 14.0) + hov_t * 2.5;
                            let knob_rect = Rect::from_center_size(
                                Pos2::new(bx, ky),
                                Vec2::new(kw, 8.0 + hov_t * 2.0),
                            );
                            if bloom.is_on() && self.config.eq_enabled {
                                paint_gaussian_bloom(
                                    &painter,
                                    bloom.tex,
                                    knob_rect,
                                    accent,
                                    bloom.strength * (0.28 + hov_t * 0.25),
                                );
                            }
                            painter.rect_filled(
                                knob_rect,
                                CornerRadius::same(4),
                                if self.config.eq_enabled {
                                    PURE_WHITE
                                } else {
                                    TEXT_DIM
                                },
                            );

                            painter.text(
                                Pos2::new(bx, card_rect.top() + 12.0),
                                Align2::CENTER_CENTER,
                                format!("{:+.0}", self.config.eq_bands_db[i]),
                                FontId::monospace(9.5),
                                if hov_t > 0.1 { accent } else { TEXT_DIM },
                            );
                            painter.text(
                                Pos2::new(bx, card_rect.bottom() - 12.0),
                                Align2::CENTER_CENTER,
                                EQ_LABELS[i],
                                FontId::monospace(9.5),
                                TEXT_SECONDARY,
                            );
                        }
                    });
                });
            });

            if eq_changed {
            self.audio.eq_params.update(
                self.config.eq_enabled,
                self.config.eq_preamp_db,
                &self.config.eq_bands_db,
            );
            self.config.save();
        }
    }

    fn draw_stats_stage(&mut self, ui: &mut Ui, ctx: &Context, compact: bool) {
        let lang = self.config.language;
        let is_ru = lang == Language::Ru;
        let tr = lang.tr();
        let accent = self.current_accent();
        let bloom = self.current_bloom();
        let (stage_pri, stage_sec, _) = self.stage_ink_colors();
        let op = self.config.ui_prefs.panel_opacity.clamp(0.0, 1.0);
        let card_alpha = (op * 212.0).round() as u8;

        let mut play_path_req: Option<PathBuf> = None;
        let mut open_artist_req: Option<String> = None;
        let mut open_album_req: Option<String> = None;
        let mut open_genre_req: Option<String> = None;
        let mut reset_stats_req = false;

        let max_w = ui.available_width().min(960.0);
        ui.vertical_centered(|ui| {
            ui.allocate_ui(Vec2::new(max_w, ui.available_height()), |ui| {
                ui.add_space(4.0);
                // Header row: Title + Sort mode + Reset
                ui.horizontal(|ui| {
                    ui.label(RichText::new(tr.stats_nav).size(20.0).strong().color(stage_pri));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let has_any =
                            self.stats.total_listen_secs > 0.0 || self.stats.total_plays > 0;
                        if has_any
                            && soft_pill_button_accent(
                                ui,
                                "stats_reset_btn",
                                tr.stats_reset,
                                Vec2::new(78.0, 26.0),
                                false,
                                false,
                                accent,
                                BloomCtx::off(),
                            )
                            .clicked()
                        {
                            reset_stats_req = true;
                        }
                        if soft_pill_button_accent(
                            ui,
                            "stats_sort_plays",
                            tr.stats_sort_plays,
                            Vec2::new(98.0, 26.0),
                            self.stats_sort_by_plays,
                            self.stats_sort_by_plays,
                            accent,
                            bloom,
                        )
                        .clicked()
                        {
                            self.stats_sort_by_plays = true;
                            emit_ui_sfx(ctx, UiSoundKind::SoftTap);
                        }
                        if soft_pill_button_accent(
                            ui,
                            "stats_sort_time",
                            tr.stats_sort_time,
                            Vec2::new(98.0, 26.0),
                            !self.stats_sort_by_plays,
                            !self.stats_sort_by_plays,
                            accent,
                            bloom,
                        )
                        .clicked()
                        {
                            self.stats_sort_by_plays = false;
                            emit_ui_sfx(ctx, UiSoundKind::SoftTap);
                        }
                    });
                });

                ui.add_space(10.0);

                // 3 KPI summary cards
                let gap = 10.0_f32;
                let kpi_w = ((max_w - gap * 2.0) / 3.0).max(90.0);
                let kpi_h = if compact { 58.0_f32 } else { 66.0_f32 };
                let kpi_items = [
                    (
                        tr.stats_total_time,
                        format_listen_duration(self.stats.total_listen_secs, is_ru),
                    ),
                    (tr.stats_total_plays, self.stats.total_plays.to_string()),
                    (
                        tr.stats_unique_tracks,
                        format!(
                            "{} / {}",
                            self.stats.active_track_count(),
                            self.stats.unique_artist_count()
                        ),
                    ),
                ];
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    for (label, val) in kpi_items {
                        let (r, _) =
                            ui.allocate_exact_size(Vec2::new(kpi_w, kpi_h), Sense::hover());
                        let p = ui.painter_at(r);
                        if card_alpha > 0 {
                            p.rect_filled(
                                r,
                                CornerRadius::same(14),
                                Color32::from_rgba_unmultiplied(16, 16, 22, card_alpha),
                            );
                            p.rect_stroke(
                                r,
                                CornerRadius::same(14),
                                Stroke::new(1.0_f32, BORDER_SUBTLE),
                                egui::StrokeKind::Inside,
                            );
                        }
                        p.text(
                            Pos2::new(r.left() + 14.0, r.top() + 16.0),
                            Align2::LEFT_CENTER,
                            label,
                            FontId::proportional(11.0),
                            stage_sec,
                        );
                        p.text(
                            Pos2::new(r.left() + 14.0, r.bottom() - 20.0),
                            Align2::LEFT_CENTER,
                            val,
                            FontId::proportional(if compact { 16.0 } else { 18.5 }),
                            accent,
                        );
                    }
                });

                ui.add_space(10.0);

                // 4 sub-tabs: Tracks | Artists | Albums | Genres
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    let tabs = [
                        (0_u8, tr.stats_tab_tracks),
                        (1_u8, tr.stats_tab_artists),
                        (2_u8, tr.stats_tab_albums),
                        (3_u8, tr.stats_tab_genres),
                    ];
                    for (idx, lbl) in tabs {
                        let sel = self.stats_subtab == idx;
                        let w = (lbl.chars().count() as f32 * 7.6 + 22.0).clamp(72.0, 130.0);
                        if soft_pill_button_accent(
                            ui,
                            ("stats_subtab", idx),
                            lbl,
                            Vec2::new(w, 28.0),
                            sel,
                            sel,
                            accent,
                            bloom,
                        )
                        .clicked()
                        {
                            self.stats_subtab = idx;
                            emit_ui_sfx(ctx, UiSoundKind::TabSwitch);
                        }
                    }
                });

                ui.add_space(10.0);

                let row_h = if compact { 44.0_f32 } else { 48.0_f32 };
                ScrollArea::vertical()
                    .id_salt("stats_list_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let list_w = ui.available_width().max(200.0);
                        match self.stats_subtab {
                            0 => {
                                let items = self.stats.top_tracks(self.stats_sort_by_plays, 50);
                                if items.is_empty() {
                                    ui.add_space(60.0);
                                    ui.vertical_centered(|ui| {
                                        ui.label(
                                            RichText::new(tr.stats_empty_hint)
                                                .size(13.5)
                                                .color(stage_sec),
                                        );
                                    });
                                    return;
                                }
                                let max_metric = items
                                    .iter()
                                    .map(|t| {
                                        if self.stats_sort_by_plays {
                                            t.play_count as f64
                                        } else {
                                            t.listen_secs
                                        }
                                    })
                                    .fold(1.0_f64, f64::max)
                                    .max(1.0);

                                for (idx, item) in items.iter().enumerate() {
                                    let val = if self.stats_sort_by_plays {
                                        item.play_count as f64
                                    } else {
                                        item.listen_secs
                                    };
                                    let frac = (val / max_metric).clamp(0.0, 1.0) as f32;
                                    let sub = if item.album.is_empty() {
                                        item.artist.clone()
                                    } else {
                                        format!("{} — {}", item.artist, item.album)
                                    };
                                    let right_lbl = format!(
                                        "{} {} · {}",
                                        item.play_count,
                                        tr.stats_plays_unit,
                                        format_listen_duration(item.listen_secs, is_ru)
                                    );
                                    if paint_stat_rank_row(
                                        ui,
                                        ("st_tr", idx),
                                        idx + 1,
                                        list_w,
                                        row_h,
                                        &item.title,
                                        &sub,
                                        &right_lbl,
                                        frac,
                                        card_alpha,
                                        accent,
                                        stage_pri,
                                        stage_sec,
                                    )
                                    .clicked()
                                    {
                                        play_path_req = Some(item.path.clone());
                                    }
                                    ui.add_space(4.0);
                                }
                            }
                            subtab => {
                                let items = match subtab {
                                    1 => self.stats.top_artists(self.stats_sort_by_plays, 50),
                                    2 => self.stats.top_albums(self.stats_sort_by_plays, 50),
                                    _ => self.stats.top_genres(self.stats_sort_by_plays, 50),
                                };
                                if items.is_empty() {
                                    ui.add_space(60.0);
                                    ui.vertical_centered(|ui| {
                                        ui.label(
                                            RichText::new(tr.stats_empty_hint)
                                                .size(13.5)
                                                .color(stage_sec),
                                        );
                                    });
                                    return;
                                }
                                let max_metric = items
                                    .iter()
                                    .map(|a| {
                                        if self.stats_sort_by_plays {
                                            a.play_count as f64
                                        } else {
                                            a.listen_secs
                                        }
                                    })
                                    .fold(1.0_f64, f64::max)
                                    .max(1.0);

                                for (idx, item) in items.iter().enumerate() {
                                    let val = if self.stats_sort_by_plays {
                                        item.play_count as f64
                                    } else {
                                        item.listen_secs
                                    };
                                    let frac = (val / max_metric).clamp(0.0, 1.0) as f32;
                                    let sub = if item.subtitle.is_empty() {
                                        format!("{} {}", item.track_count, tr.stats_tracks_unit)
                                    } else {
                                        format!(
                                            "{} · {} {}",
                                            item.subtitle, item.track_count, tr.stats_tracks_unit
                                        )
                                    };
                                    let right_lbl = format!(
                                        "{} {} · {}",
                                        item.play_count,
                                        tr.stats_plays_unit,
                                        format_listen_duration(item.listen_secs, is_ru)
                                    );
                                    if paint_stat_rank_row(
                                        ui,
                                        ("st_agg", subtab, idx),
                                        idx + 1,
                                        list_w,
                                        row_h,
                                        &item.name,
                                        &sub,
                                        &right_lbl,
                                        frac,
                                        card_alpha,
                                        accent,
                                        stage_pri,
                                        stage_sec,
                                    )
                                    .clicked()
                                    {
                                        match subtab {
                                            1 => open_artist_req = Some(item.name.clone()),
                                            2 => open_album_req = Some(item.name.clone()),
                                            _ => open_genre_req = Some(item.name.clone()),
                                        }
                                    }
                                    ui.add_space(4.0);
                                }
                            }
                        }
                    });
            });
        });

        if reset_stats_req {
            self.pending_confirm = Some(PendingConfirmAction::ResetStats);
        }
        if let Some(path) = play_path_req {
            if self.tracks.iter().any(|t| t.path == path) {
                let q: Vec<PathBuf> = self.tracks.iter().map(|t| t.path.clone()).collect();
                self.play_track_from_queue(&path, q, Some(ctx), 1.0);
            }
        }
        if let Some(artist) = open_artist_req {
            self.push_nav_history();
            self.nav_tab = NavTab::Artists;
            self.selected_artist_filter = Some(artist);
            self.selected_artist_album = None;
            self.switch_center_mode(CenterMode::Library);
        }
        if let Some(album) = open_album_req {
            self.push_nav_history();
            self.nav_tab = NavTab::AllTracks;
            self.search_query = album;
            self.search_expanded = true;
            self.switch_center_mode(CenterMode::Library);
        }
        if let Some(genre) = open_genre_req {
            self.push_nav_history();
            self.nav_tab = NavTab::Genres;
            self.selected_genre_filter = Some(genre);
            self.switch_center_mode(CenterMode::Library);
        }
    }

    fn spawn_ytmusic_search(&mut self, query: String, ctx: &Context) {
        let q = query.trim().to_string();
        if q.is_empty() {
            return;
        }
        self.ytm_feed_ticket = self.ytm_feed_ticket.wrapping_add(1);
        let ticket = self.ytm_feed_ticket;
        let is_url = q.starts_with("https://") || q.starts_with("http://");
        self.ytm_feed_source = if is_url {
            YtmFeedSource::PlaylistUrl(q.clone())
        } else {
            YtmFeedSource::Search(q.clone())
        };
        self.ytm_next_start = 1;
        self.ytm_has_more = true;
        self.ytm_loading_more = false;
        self.ytm_search_continuation = None;
        self.ytm_loading = true;
        self.ytm_status = None;
        let auth = self.config.ytmusic_auth.clone();
        let tx = self.track_assets_tx.clone();
        let ctx_wake = ctx.clone();
        let page_size = ytmusic::YTM_PAGE_SIZE;
        std::thread::Builder::new()
            .name("void-ytm-search".to_string())
            .spawn(move || {
                if is_url {
                    let result = ytmusic::search_ytmusic_page(&q, &auth, 1, page_size);
                    let _ = tx.send(TrackAsyncEvent::StreamSearchDone {
                        ticket,
                        append: false,
                        requested_count: page_size,
                        next_continuation: None,
                        continuation_driven: false,
                        result,
                    });
                } else {
                    match ytmusic::search_ytmusic_songs_batch(&q, None, 40, &auth, 1) {
                        Ok(page) => {
                            let _ = tx.send(TrackAsyncEvent::StreamSearchDone {
                                ticket,
                                append: false,
                                requested_count: 40,
                                next_continuation: page.continuation,
                                continuation_driven: page.from_innertube,
                                result: Ok(page.tracks),
                            });
                        }
                        Err(e) => {
                            let _ = tx.send(TrackAsyncEvent::StreamSearchDone {
                                ticket,
                                append: false,
                                requested_count: 40,
                                next_continuation: None,
                                continuation_driven: false,
                                result: Err(e),
                            });
                        }
                    }
                }
                ctx_wake.request_repaint();
            })
            .ok();
    }

    fn spawn_ytmusic_liked(&mut self, ctx: &Context) {
        let tr = self.config.language.tr();
        if matches!(self.config.ytmusic_auth, YtMusicAuthMode::Guest) {
            self.ytm_status = Some((tr.stream_need_auth_liked.to_string(), true));
            return;
        }
        self.ytm_feed_ticket = self.ytm_feed_ticket.wrapping_add(1);
        let ticket = self.ytm_feed_ticket;
        self.ytm_feed_source = YtmFeedSource::LikedMusic;
        self.ytm_next_start = 1;
        self.ytm_has_more = true;
        self.ytm_loading_more = false;
        self.ytm_search_continuation = None;
        self.ytm_loading = true;
        self.ytm_status = None;
        let auth = self.config.ytmusic_auth.clone();
        let tx = self.track_assets_tx.clone();
        let ctx_wake = ctx.clone();
        let page_size = ytmusic::YTM_PAGE_SIZE;
        std::thread::Builder::new()
            .name("void-ytm-liked".to_string())
            .spawn(move || {
                let result = ytmusic::fetch_liked_music_page(&auth, 1, page_size);
                let _ = tx.send(TrackAsyncEvent::StreamSearchDone {
                    ticket,
                    append: false,
                    requested_count: page_size,
                    next_continuation: None,
                    continuation_driven: false,
                    result,
                });
                ctx_wake.request_repaint();
            })
            .ok();
    }

    fn spawn_ytmusic_load_more(&mut self, ctx: &Context) {
        if self.ytm_loading
            || self.ytm_loading_more
            || !self.ytm_has_more
            || self.ytm_feed_source == YtmFeedSource::None
        {
            return;
        }
        self.ytm_loading_more = true;
        let ticket = self.ytm_feed_ticket;
        let start = self.ytm_next_start;
        let page_size = ytmusic::YTM_PAGE_SIZE;
        let source = self.ytm_feed_source.clone();
        let cont = self.ytm_search_continuation.clone();
        let auth = self.config.ytmusic_auth.clone();
        let tx = self.track_assets_tx.clone();
        let ctx_wake = ctx.clone();
        std::thread::Builder::new()
            .name("void-ytm-more".to_string())
            .spawn(move || {
                match source {
                    YtmFeedSource::None => {}
                    YtmFeedSource::LikedMusic => {
                        let result = ytmusic::fetch_liked_music_page(&auth, start, page_size);
                        let _ = tx.send(TrackAsyncEvent::StreamSearchDone {
                            ticket,
                            append: true,
                            requested_count: page_size,
                            next_continuation: None,
                            continuation_driven: false,
                            result,
                        });
                    }
                    YtmFeedSource::PlaylistUrl(q) => {
                        let result = ytmusic::search_ytmusic_page(&q, &auth, start, page_size);
                        let _ = tx.send(TrackAsyncEvent::StreamSearchDone {
                            ticket,
                            append: true,
                            requested_count: page_size,
                            next_continuation: None,
                            continuation_driven: false,
                            result,
                        });
                    }
                    YtmFeedSource::Search(q) => {
                        match ytmusic::search_ytmusic_songs_batch(
                            &q,
                            cont.as_deref(),
                            40,
                            &auth,
                            start,
                        ) {
                            Ok(page) => {
                                let _ = tx.send(TrackAsyncEvent::StreamSearchDone {
                                    ticket,
                                    append: true,
                                    requested_count: 40,
                                    next_continuation: page.continuation,
                                    continuation_driven: page.from_innertube,
                                    result: Ok(page.tracks),
                                });
                            }
                            Err(e) => {
                                let _ = tx.send(TrackAsyncEvent::StreamSearchDone {
                                    ticket,
                                    append: true,
                                    requested_count: 40,
                                    next_continuation: None,
                                    continuation_driven: false,
                                    result: Err(e),
                                });
                            }
                        }
                    }
                }
                ctx_wake.request_repaint();
            })
            .ok();
    }

    fn spawn_stream_tools_check(&mut self, ctx_opt: Option<&Context>) {
        if self.ytm_tools_checked.is_some() || self.ytm_tools_checking {
            return;
        }
        self.ytm_tools_checking = true;
        let tx = self.track_assets_tx.clone();
        let ctx_wake = ctx_opt.cloned();
        std::thread::Builder::new()
            .name("void-tools-check".to_string())
            .spawn(move || {
                let (has_ytdlp, has_ffmpeg) = ytmusic::check_tools_available();
                let _ = tx.send(TrackAsyncEvent::StreamToolsChecked {
                    has_ytdlp,
                    has_ffmpeg,
                });
                if let Some(c) = ctx_wake {
                    c.request_repaint();
                }
            })
            .ok();
    }

    fn spawn_spotify_oauth_login(&mut self, ctx: &Context) {
        if self.spotify_oauth_running {
            return;
        }
        let tr = self.config.language.tr();
        let cid = self.config.spotify.client_id.trim().to_string();
        if cid.is_empty() {
            self.spotify_login_feedback = Some(("Client ID required".to_string(), true));
            return;
        }
        let redir = if self.config.spotify.redirect_uri.trim().is_empty() {
            spotify::DEFAULT_REDIRECT_URI.to_string()
        } else {
            self.config.spotify.redirect_uri.trim().to_string()
        };
        self.spotify_oauth_running = true;
        self.spotify_login_feedback = Some((tr.stream_spotify_oauth_waiting.to_string(), false));
        let tx = self.track_assets_tx.clone();
        let ctx_wake = ctx.clone();
        std::thread::Builder::new()
            .name("void-spotify-oauth".to_string())
            .spawn(move || {
                let result = spotify::run_pkce_oauth_login(&cid, &redir);
                let _ = tx.send(TrackAsyncEvent::SpotifyOAuthDone { result });
                ctx_wake.request_repaint();
            })
            .ok();
    }

    fn spawn_spotify_search(&mut self, query: String, ctx: &Context) {
        let q = query.trim().to_string();
        if q.is_empty() {
            return;
        }
        self.spotify_feed_ticket = self.spotify_feed_ticket.wrapping_add(1);
        let ticket = self.spotify_feed_ticket;
        let parsed_entity = spotify::parse_spotify_url_or_uri(&q);
        self.spotify_feed_source = match parsed_entity {
            Some((ref kind, ref id)) => SpotifyFeedSource::EntityUrl(kind.clone(), id.clone()),
            None => SpotifyFeedSource::Search(q.clone()),
        };
        self.spotify_next_offset = 0;
        self.spotify_has_more = true;
        self.spotify_loading_more = false;
        self.spotify_loading = true;
        self.spotify_status = None;

        let sp_cfg = self.config.spotify.clone();
        let tx = self.track_assets_tx.clone();
        let ctx_wake = ctx.clone();
        let page_size = spotify::SPOTIFY_PAGE_SIZE;

        std::thread::Builder::new()
            .name("void-spotify-search".to_string())
            .spawn(move || {
                if let Some((kind, id)) = parsed_entity {
                    if kind == "playlist" && sp_cfg.is_connected() {
                        if let Ok((tok, refreshed)) = spotify::ensure_valid_token(&sp_cfg) {
                            match spotify::fetch_spotify_playlist_api_page(&tok, &id, 0, page_size)
                            {
                                Ok((tracks, has_more)) => {
                                    let _ = tx.send(TrackAsyncEvent::SpotifySearchDone {
                                        ticket,
                                        append: false,
                                        requested_count: page_size,
                                        has_more,
                                        refreshed_tokens: refreshed,
                                        result: Ok(tracks),
                                    });
                                    ctx_wake.request_repaint();
                                    return;
                                }
                                Err(_) => {}
                            }
                        }
                    }
                    let result = spotify::fetch_spotify_embed_tracks(&kind, &id);
                    let _ = tx.send(TrackAsyncEvent::SpotifySearchDone {
                        ticket,
                        append: false,
                        requested_count: page_size,
                        has_more: false,
                        refreshed_tokens: None,
                        result,
                    });
                } else {
                    let mut refreshed_tokens = None;
                    if sp_cfg.is_connected() {
                        if let Ok((tok, refreshed)) = spotify::ensure_valid_token(&sp_cfg) {
                            refreshed_tokens = refreshed;
                            if let Ok((tracks, has_more)) =
                                spotify::search_spotify_api_page(&tok, &q, 0, page_size)
                            {
                                let _ = tx.send(TrackAsyncEvent::SpotifySearchDone {
                                    ticket,
                                    append: false,
                                    requested_count: page_size,
                                    has_more,
                                    refreshed_tokens,
                                    result: Ok(tracks),
                                });
                                ctx_wake.request_repaint();
                                return;
                            }
                        }
                    }
                    match spotify::search_spotify_guest_page(&q, 0, page_size) {
                        Ok((tracks, has_more)) => {
                            let _ = tx.send(TrackAsyncEvent::SpotifySearchDone {
                                ticket,
                                append: false,
                                requested_count: page_size,
                                has_more,
                                refreshed_tokens,
                                result: Ok(tracks),
                            });
                        }
                        Err(e) => {
                            let _ = tx.send(TrackAsyncEvent::SpotifySearchDone {
                                ticket,
                                append: false,
                                requested_count: page_size,
                                has_more: false,
                                refreshed_tokens,
                                result: Err(e),
                            });
                        }
                    }
                }
                ctx_wake.request_repaint();
            })
            .ok();
    }

    fn spawn_spotify_liked(&mut self, ctx: &Context) {
        let tr = self.config.language.tr();
        if !self.config.spotify.is_connected() {
            self.spotify_status = Some((tr.stream_spotify_need_auth_liked.to_string(), true));
            return;
        }
        self.spotify_feed_ticket = self.spotify_feed_ticket.wrapping_add(1);
        let ticket = self.spotify_feed_ticket;
        self.spotify_feed_source = SpotifyFeedSource::LikedSongs;
        self.spotify_next_offset = 0;
        self.spotify_has_more = true;
        self.spotify_loading_more = false;
        self.spotify_loading = true;
        self.spotify_status = None;

        let sp_cfg = self.config.spotify.clone();
        let tx = self.track_assets_tx.clone();
        let ctx_wake = ctx.clone();
        let page_size = spotify::SPOTIFY_PAGE_SIZE;

        std::thread::Builder::new()
            .name("void-spotify-liked".to_string())
            .spawn(move || {
                match spotify::ensure_valid_token(&sp_cfg) {
                    Ok((tok, refreshed)) => match spotify::fetch_spotify_liked_page(&tok, 0, page_size) {
                        Ok((tracks, has_more)) => {
                            let _ = tx.send(TrackAsyncEvent::SpotifySearchDone {
                                ticket,
                                append: false,
                                requested_count: page_size,
                                has_more,
                                refreshed_tokens: refreshed,
                                result: Ok(tracks),
                            });
                        }
                        Err(e) => {
                            let _ = tx.send(TrackAsyncEvent::SpotifySearchDone {
                                ticket,
                                append: false,
                                requested_count: page_size,
                                has_more: false,
                                refreshed_tokens: refreshed,
                                result: Err(e),
                            });
                        }
                    },
                    Err(e) => {
                        let _ = tx.send(TrackAsyncEvent::SpotifySearchDone {
                            ticket,
                            append: false,
                            requested_count: page_size,
                            has_more: false,
                            refreshed_tokens: None,
                            result: Err(e),
                        });
                    }
                }
                ctx_wake.request_repaint();
            })
            .ok();
    }

    fn spawn_spotify_load_more(&mut self, ctx: &Context) {
        if self.spotify_loading
            || self.spotify_loading_more
            || !self.spotify_has_more
            || self.spotify_feed_source == SpotifyFeedSource::None
        {
            return;
        }
        self.spotify_loading_more = true;
        let ticket = self.spotify_feed_ticket;
        let offset = self.spotify_next_offset;
        let page_size = spotify::SPOTIFY_PAGE_SIZE;
        let source = self.spotify_feed_source.clone();
        let sp_cfg = self.config.spotify.clone();
        let tx = self.track_assets_tx.clone();
        let ctx_wake = ctx.clone();

        std::thread::Builder::new()
            .name("void-spotify-more".to_string())
            .spawn(move || {
                match source {
                    SpotifyFeedSource::None => {}
                    SpotifyFeedSource::LikedSongs => match spotify::ensure_valid_token(&sp_cfg) {
                        Ok((tok, refreshed)) => {
                            match spotify::fetch_spotify_liked_page(&tok, offset, page_size) {
                                Ok((tracks, has_more)) => {
                                    let _ = tx.send(TrackAsyncEvent::SpotifySearchDone {
                                        ticket,
                                        append: true,
                                        requested_count: page_size,
                                        has_more,
                                        refreshed_tokens: refreshed,
                                        result: Ok(tracks),
                                    });
                                }
                                Err(e) => {
                                    let _ = tx.send(TrackAsyncEvent::SpotifySearchDone {
                                        ticket,
                                        append: true,
                                        requested_count: page_size,
                                        has_more: false,
                                        refreshed_tokens: refreshed,
                                        result: Err(e),
                                    });
                                }
                            }
                        }
                        Err(e) => {
                            let _ = tx.send(TrackAsyncEvent::SpotifySearchDone {
                                ticket,
                                append: true,
                                requested_count: page_size,
                                has_more: false,
                                refreshed_tokens: None,
                                result: Err(e),
                            });
                        }
                    },
                    SpotifyFeedSource::EntityUrl(kind, id) => {
                        if kind == "playlist" && sp_cfg.is_connected() {
                            if let Ok((tok, refreshed)) = spotify::ensure_valid_token(&sp_cfg) {
                                match spotify::fetch_spotify_playlist_api_page(
                                    &tok, &id, offset, page_size,
                                ) {
                                    Ok((tracks, has_more)) => {
                                        let _ = tx.send(TrackAsyncEvent::SpotifySearchDone {
                                            ticket,
                                            append: true,
                                            requested_count: page_size,
                                            has_more,
                                            refreshed_tokens: refreshed,
                                            result: Ok(tracks),
                                        });
                                        ctx_wake.request_repaint();
                                        return;
                                    }
                                    Err(e) => {
                                        let _ = tx.send(TrackAsyncEvent::SpotifySearchDone {
                                            ticket,
                                            append: true,
                                            requested_count: page_size,
                                            has_more: false,
                                            refreshed_tokens: refreshed,
                                            result: Err(e),
                                        });
                                        ctx_wake.request_repaint();
                                        return;
                                    }
                                }
                            }
                        }
                        let _ = tx.send(TrackAsyncEvent::SpotifySearchDone {
                            ticket,
                            append: true,
                            requested_count: page_size,
                            has_more: false,
                            refreshed_tokens: None,
                            result: Ok(Vec::new()),
                        });
                    }
                    SpotifyFeedSource::Search(q) => {
                        let mut refreshed_tokens = None;
                        if sp_cfg.is_connected() {
                            if let Ok((tok, refreshed)) = spotify::ensure_valid_token(&sp_cfg) {
                                refreshed_tokens = refreshed;
                                if let Ok((tracks, has_more)) =
                                    spotify::search_spotify_api_page(&tok, &q, offset, page_size)
                                {
                                    let _ = tx.send(TrackAsyncEvent::SpotifySearchDone {
                                        ticket,
                                        append: true,
                                        requested_count: page_size,
                                        has_more,
                                        refreshed_tokens,
                                        result: Ok(tracks),
                                    });
                                    ctx_wake.request_repaint();
                                    return;
                                }
                            }
                        }
                        match spotify::search_spotify_guest_page(&q, offset, page_size) {
                            Ok((tracks, has_more)) => {
                                let _ = tx.send(TrackAsyncEvent::SpotifySearchDone {
                                    ticket,
                                    append: true,
                                    requested_count: page_size,
                                    has_more,
                                    refreshed_tokens,
                                    result: Ok(tracks),
                                });
                            }
                            Err(e) => {
                                let _ = tx.send(TrackAsyncEvent::SpotifySearchDone {
                                    ticket,
                                    append: true,
                                    requested_count: page_size,
                                    has_more: false,
                                    refreshed_tokens,
                                    result: Err(e),
                                });
                            }
                        }
                    }
                }
                ctx_wake.request_repaint();
            })
            .ok();
    }

    fn spawn_ytm_auto_detect(&mut self, ctx: &Context) {
        if self.ytm_auto_detecting {
            return;
        }
        self.ytm_auto_detecting = true;
        self.ytm_login_feedback = None;
        let tx = self.track_assets_tx.clone();
        let ctx_wake = ctx.clone();
        std::thread::Builder::new()
            .name("void-ytm-autodetect".to_string())
            .spawn(move || {
                let result = ytmusic::auto_detect_ytmusic_browser();
                let _ = tx.send(TrackAsyncEvent::YtmAutoDetectDone { result });
                ctx_wake.request_repaint();
            })
            .ok();
    }

    fn spawn_provider_search(
        &mut self,
        provider: StreamProvider,
        query: String,
        ctx: &Context,
    ) {
        let q = query.trim().to_string();
        if q.is_empty() {
            return;
        }
        let ticket = {
            let st = self.provider_state_mut(provider);
            st.feed_ticket = st.feed_ticket.wrapping_add(1);
            st.feed_source = ProviderFeedSource::Search(q.clone());
            st.next_offset = 0;
            st.has_more = true;
            st.loading_more = false;
            st.loading = true;
            st.status = None;
            st.feed_ticket
        };
        let ym_cfg = self.config.yandex_music.clone();
        let tidal_cfg = self.config.tidal.clone();
        let qobuz_cfg = self.config.qobuz.clone();
        let tx = self.track_assets_tx.clone();
        let ctx_wake = ctx.clone();
        let page_size = providers::PROVIDER_PAGE_SIZE;
        std::thread::Builder::new()
            .name("void-provider-search".to_string())
            .spawn(move || {
                let res = match provider {
                    StreamProvider::YandexMusic => {
                        providers::search_yandex_page(&ym_cfg, &q, 0, page_size)
                    }
                    StreamProvider::Tidal => {
                        providers::search_tidal_page(&tidal_cfg, &q, 0, page_size)
                    }
                    StreamProvider::Qobuz => {
                        providers::search_qobuz_page(&qobuz_cfg, &q, 0, page_size)
                    }
                };
                match res {
                    Ok((tracks, has_more)) => {
                        let _ = tx.send(TrackAsyncEvent::ProviderSearchDone {
                            provider,
                            ticket,
                            append: false,
                            requested_count: page_size,
                            has_more,
                            result: Ok(tracks),
                        });
                    }
                    Err(e) => {
                        let _ = tx.send(TrackAsyncEvent::ProviderSearchDone {
                            provider,
                            ticket,
                            append: false,
                            requested_count: page_size,
                            has_more: false,
                            result: Err(e),
                        });
                    }
                }
                ctx_wake.request_repaint();
            })
            .ok();
    }

    fn spawn_provider_liked(&mut self, provider: StreamProvider, ctx: &Context) {
        let connected = match provider {
            StreamProvider::YandexMusic => self.config.yandex_music.is_connected(),
            StreamProvider::Tidal => self.config.tidal.is_connected(),
            StreamProvider::Qobuz => self.config.qobuz.is_connected(),
        };
        if !connected {
            let msg = self.config.language.tr().stream_need_auth_liked.to_string();
            self.provider_state_mut(provider).status = Some((msg, true));
            return;
        }
        let ticket = {
            let st = self.provider_state_mut(provider);
            st.feed_ticket = st.feed_ticket.wrapping_add(1);
            st.feed_source = ProviderFeedSource::LikedSongs;
            st.next_offset = 0;
            st.has_more = true;
            st.loading_more = false;
            st.loading = true;
            st.status = None;
            st.feed_ticket
        };
        let ym_cfg = self.config.yandex_music.clone();
        let tidal_cfg = self.config.tidal.clone();
        let qobuz_cfg = self.config.qobuz.clone();
        let tx = self.track_assets_tx.clone();
        let ctx_wake = ctx.clone();
        let page_size = providers::PROVIDER_PAGE_SIZE;
        std::thread::Builder::new()
            .name("void-provider-liked".to_string())
            .spawn(move || {
                let res = match provider {
                    StreamProvider::YandexMusic => {
                        providers::fetch_yandex_liked_page(&ym_cfg, 0, page_size)
                    }
                    StreamProvider::Tidal => {
                        providers::fetch_tidal_liked_page(&tidal_cfg, 0, page_size)
                    }
                    StreamProvider::Qobuz => {
                        providers::fetch_qobuz_liked_page(&qobuz_cfg, 0, page_size)
                    }
                };
                match res {
                    Ok((tracks, has_more)) => {
                        let _ = tx.send(TrackAsyncEvent::ProviderSearchDone {
                            provider,
                            ticket,
                            append: false,
                            requested_count: page_size,
                            has_more,
                            result: Ok(tracks),
                        });
                    }
                    Err(e) => {
                        let _ = tx.send(TrackAsyncEvent::ProviderSearchDone {
                            provider,
                            ticket,
                            append: false,
                            requested_count: page_size,
                            has_more: false,
                            result: Err(e),
                        });
                    }
                }
                ctx_wake.request_repaint();
            })
            .ok();
    }

    fn spawn_provider_load_more(&mut self, provider: StreamProvider, ctx: &Context) {
        let (ticket, offset, source) = {
            let st = self.provider_state_mut(provider);
            if st.loading
                || st.loading_more
                || !st.has_more
                || st.feed_source == ProviderFeedSource::None
            {
                return;
            }
            st.loading_more = true;
            (st.feed_ticket, st.next_offset, st.feed_source.clone())
        };
        let ym_cfg = self.config.yandex_music.clone();
        let tidal_cfg = self.config.tidal.clone();
        let qobuz_cfg = self.config.qobuz.clone();
        let tx = self.track_assets_tx.clone();
        let ctx_wake = ctx.clone();
        let page_size = providers::PROVIDER_PAGE_SIZE;
        std::thread::Builder::new()
            .name("void-provider-more".to_string())
            .spawn(move || {
                let res = match source {
                    ProviderFeedSource::None => Ok((Vec::new(), false)),
                    ProviderFeedSource::LikedSongs => match provider {
                        StreamProvider::YandexMusic => {
                            providers::fetch_yandex_liked_page(&ym_cfg, offset, page_size)
                        }
                        StreamProvider::Tidal => {
                            providers::fetch_tidal_liked_page(&tidal_cfg, offset, page_size)
                        }
                        StreamProvider::Qobuz => {
                            providers::fetch_qobuz_liked_page(&qobuz_cfg, offset, page_size)
                        }
                    },
                    ProviderFeedSource::Search(q) => match provider {
                        StreamProvider::YandexMusic => {
                            providers::search_yandex_page(&ym_cfg, &q, offset, page_size)
                        }
                        StreamProvider::Tidal => {
                            providers::search_tidal_page(&tidal_cfg, &q, offset, page_size)
                        }
                        StreamProvider::Qobuz => {
                            providers::search_qobuz_page(&qobuz_cfg, &q, offset, page_size)
                        }
                    },
                };
                match res {
                    Ok((tracks, has_more)) => {
                        let _ = tx.send(TrackAsyncEvent::ProviderSearchDone {
                            provider,
                            ticket,
                            append: true,
                            requested_count: page_size,
                            has_more,
                            result: Ok(tracks),
                        });
                    }
                    Err(e) => {
                        let _ = tx.send(TrackAsyncEvent::ProviderSearchDone {
                            provider,
                            ticket,
                            append: true,
                            requested_count: page_size,
                            has_more: false,
                            result: Err(e),
                        });
                    }
                }
                ctx_wake.request_repaint();
            })
            .ok();
    }

    fn spawn_yandex_connect(&mut self, ctx: &Context) {
        let tok = self.config.yandex_music.oauth_token.trim().to_string();
        if self.ym_state.auth_busy || tok.is_empty() {
            return;
        }
        self.ym_state.auth_busy = true;
        self.ym_state.auth_feedback = None;
        let tx = self.track_assets_tx.clone();
        let ctx_wake = ctx.clone();
        std::thread::Builder::new()
            .name("void-ym-auth".to_string())
            .spawn(move || {
                let result = providers::connect_yandex_music(&tok)
                    .map(|(uid, display_name)| ProviderAuthOutcome::Yandex { uid, display_name });
                let _ = tx.send(TrackAsyncEvent::ProviderAuthDone {
                    provider: StreamProvider::YandexMusic,
                    result,
                });
                ctx_wake.request_repaint();
            })
            .ok();
    }

    fn spawn_tidal_connect_token(&mut self, ctx: &Context) {
        let tok = self.tidal_token_input.trim().to_string();
        if self.tidal_state.auth_busy || tok.is_empty() {
            return;
        }
        self.tidal_state.auth_busy = true;
        self.tidal_state.auth_feedback = None;
        let tx = self.track_assets_tx.clone();
        let ctx_wake = ctx.clone();
        std::thread::Builder::new()
            .name("void-tidal-auth".to_string())
            .spawn(move || {
                let result = providers::connect_tidal_token(&tok).map(
                    |(user_id, country_code, display_name)| ProviderAuthOutcome::Tidal {
                        access_token: tok,
                        refresh_token: None,
                        user_id,
                        country_code,
                        display_name,
                    },
                );
                let _ = tx.send(TrackAsyncEvent::ProviderAuthDone {
                    provider: StreamProvider::Tidal,
                    result,
                });
                ctx_wake.request_repaint();
            })
            .ok();
    }

    fn spawn_tidal_device_oauth(&mut self, ctx: &Context) {
        let cid = self.config.tidal.client_id.trim().to_string();
        if self.tidal_state.auth_busy || cid.is_empty() {
            return;
        }
        self.tidal_state.auth_busy = true;
        self.tidal_state.auth_feedback =
            Some((self.config.language.tr().stream_spotify_oauth_waiting.to_string(), false));
        let tx = self.track_assets_tx.clone();
        let ctx_wake = ctx.clone();
        std::thread::Builder::new()
            .name("void-tidal-oauth".to_string())
            .spawn(move || {
                let result = providers::run_tidal_device_oauth(&cid).map(
                    |(access_token, refresh_token, user_id, country_code, display_name)| {
                        ProviderAuthOutcome::Tidal {
                            access_token,
                            refresh_token,
                            user_id,
                            country_code,
                            display_name,
                        }
                    },
                );
                let _ = tx.send(TrackAsyncEvent::ProviderAuthDone {
                    provider: StreamProvider::Tidal,
                    result,
                });
                ctx_wake.request_repaint();
            })
            .ok();
    }

    fn spawn_qobuz_connect(&mut self, use_email: bool, ctx: &Context) {
        if self.qobuz_state.auth_busy {
            return;
        }
        let app_id = self.config.qobuz.app_id.trim().to_string();
        let email = self.qobuz_email_input.trim().to_string();
        let pw = self.qobuz_pw_input.clone();
        let tok = self.config.qobuz.user_auth_token.trim().to_string();
        self.qobuz_state.auth_busy = true;
        self.qobuz_state.auth_feedback = None;
        let tx = self.track_assets_tx.clone();
        let ctx_wake = ctx.clone();
        std::thread::Builder::new()
            .name("void-qobuz-auth".to_string())
            .spawn(move || {
                let result = if use_email {
                    providers::login_qobuz_credentials(&app_id, &email, &pw).map(
                        |(user_auth_token, display_name)| ProviderAuthOutcome::Qobuz {
                            user_auth_token,
                            display_name,
                        },
                    )
                } else {
                    providers::verify_qobuz_token(&app_id, &tok).map(|display_name| {
                        ProviderAuthOutcome::Qobuz {
                            user_auth_token: tok,
                            display_name,
                        }
                    })
                };
                let _ = tx.send(TrackAsyncEvent::ProviderAuthDone {
                    provider: StreamProvider::Qobuz,
                    result,
                });
                ctx_wake.request_repaint();
            })
            .ok();
    }

    fn draw_streaming_hub_stage(&mut self, ui: &mut Ui, ctx: &Context, compact: bool) {
        let tr = self.config.language.tr();
        let accent = self.current_accent();
        let bloom = self.current_bloom();
        let (stage_pri, stage_sec, _) = self.stage_ink_colors();
        let op = self.config.ui_prefs.panel_opacity.clamp(0.0, 1.0);
        let card_alpha = (op * 218.0).round() as u8;

        self.spawn_stream_tools_check(Some(ctx));
        let (has_ytdlp, has_ffmpeg) = self.ytm_tools_checked.unwrap_or((true, true));

        let mut auth_changed = false;
        let mut open_ytm = false;
        let mut toggle_pin_ytm = false;
        let mut start_autodetect = false;
        let mut open_spotify = false;
        let mut toggle_pin_spotify = false;
        let mut start_spotify_oauth = false;

        let mut open_provider: Option<StreamProvider> = None;
        let mut toggle_pin_provider: Option<StreamProvider> = None;
        let mut connect_ym = false;
        let mut connect_tidal_tok = false;
        let mut connect_tidal_dev = false;
        let mut connect_qobuz_email = false;
        let mut connect_qobuz_tok = false;

        let max_w = ui.available_width().min(960.0);
        ScrollArea::vertical()
            .id_salt("streaming_hub_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.vertical_centered(|ui| {
                    ui.allocate_ui(Vec2::new(max_w, ui.available_height()), |ui| {
                        ui.add_space(6.0);
                        ui.label(
                            RichText::new(tr.streaming_nav)
                                .size(22.0)
                                .strong()
                                .color(stage_pri),
                        );
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(tr.stream_hub_subtitle)
                                .size(12.5)
                                .color(stage_sec),
                        );
                        if !has_ytdlp || !has_ffmpeg {
                            ui.add_space(6.0);
                            ui.label(
                                RichText::new(tr.stream_missing_tools)
                                    .size(12.0)
                                    .color(Color32::from_rgb(240, 125, 125)),
                            );
                        }
                        ui.add_space(14.0);

                        // YouTube Music Provider & Account Card
                        let is_guest = matches!(self.config.ytmusic_auth, YtMusicAuthMode::Guest);
                        let is_pinned = self.config.is_sidebar_tab_visible(SidebarTabId::YouTubeMusic);
                        let auth_badge = match &self.config.ytmusic_auth {
                            YtMusicAuthMode::Guest => tr.stream_status_guest.to_string(),
                            _ => format!(
                                "{} ({})",
                                tr.stream_status_connected,
                                ytmusic::auth_display_label(&self.config.ytmusic_auth)
                            ),
                        };

                        egui::Frame::NONE
                            .fill(Color32::from_rgba_unmultiplied(16, 16, 22, card_alpha))
                            .corner_radius(CornerRadius::same(16))
                            .stroke(Stroke::new(
                                1.0_f32,
                                Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 85),
                            ))
                            .inner_margin(Margin::same(if compact { 14 } else { 18 }))
                            .show(ui, |ui| {
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing.x = 12.0;
                                    let (ic_r, _) =
                                        ui.allocate_exact_size(Vec2::splat(34.0), Sense::hover());
                                    ui.painter().circle_filled(
                                        ic_r.center(),
                                        17.0,
                                        Color32::from_rgba_unmultiplied(
                                            accent.r(),
                                            accent.g(),
                                            accent.b(),
                                            34,
                                        ),
                                    );
                                    paint_icon(
                                        ui.painter(),
                                        ic_r.center(),
                                        18.0,
                                        Icon::YouTubeMusic,
                                        accent,
                                    );
                                    ui.vertical(|ui| {
                                        ui.label(
                                            RichText::new("YouTube Music")
                                                .size(16.0)
                                                .strong()
                                                .color(stage_pri),
                                        );
                                        ui.label(
                                            RichText::new(&auth_badge).size(12.0).color(
                                                if is_guest { stage_sec } else { accent },
                                            ),
                                        );
                                    });
                                });

                                ui.add_space(12.0);
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
                                    if soft_pill_button_accent(
                                        ui,
                                        "hub_ytm_open",
                                        tr.stream_btn_open,
                                        Vec2::new(104.0, 30.0),
                                        true,
                                        true,
                                        accent,
                                        bloom,
                                    )
                                    .clicked()
                                    {
                                        open_ytm = true;
                                    }

                                    let pin_lbl = if is_pinned {
                                        tr.stream_btn_unpin_sidebar
                                    } else {
                                        tr.stream_btn_pin_sidebar
                                    };
                                    let pin_w = (pin_lbl.chars().count() as f32 * 7.2 + 24.0)
                                        .clamp(140.0, 196.0);
                                    if soft_pill_button_accent(
                                        ui,
                                        "hub_ytm_pin",
                                        pin_lbl,
                                        Vec2::new(pin_w, 30.0),
                                        is_pinned,
                                        false,
                                        accent,
                                        BloomCtx::off(),
                                    )
                                    .clicked()
                                    {
                                        toggle_pin_ytm = true;
                                    }

                                    if is_guest {
                                        if soft_pill_button_accent(
                                            ui,
                                            "hub_ytm_signin_toggle",
                                            tr.stream_btn_sign_in,
                                            Vec2::new(146.0, 30.0),
                                            self.ytm_login_drawer_open,
                                            false,
                                            accent,
                                            BloomCtx::off(),
                                        )
                                        .clicked()
                                        {
                                            self.ytm_login_drawer_open =
                                                !self.ytm_login_drawer_open;
                                        }
                                    } else if soft_pill_button_accent(
                                        ui,
                                        "hub_ytm_signout",
                                        tr.stream_btn_sign_out,
                                        Vec2::new(140.0, 30.0),
                                        false,
                                        false,
                                        accent,
                                        BloomCtx::off(),
                                    )
                                    .clicked()
                                    {
                                        self.config.ytmusic_auth = YtMusicAuthMode::Guest;
                                        self.ytm_login_drawer_open = false;
                                        self.ytm_login_feedback = None;
                                        auth_changed = true;
                                    }
                                });

                                if self.ytm_login_drawer_open {
                                    ui.add_space(12.0);
                                    ui.separator();
                                    ui.add_space(8.0);
                                    ui.label(
                                        RichText::new(tr.stream_login_hint)
                                            .size(12.0)
                                            .color(stage_sec),
                                    );
                                    ui.add_space(10.0);
                                    ui.horizontal_wrapped(|ui| {
                                        ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
                                        if soft_pill_button_accent(
                                            ui,
                                            "hub_ytm_web",
                                            tr.stream_btn_open_ytm_web,
                                            Vec2::new(205.0, 28.0),
                                            false,
                                            false,
                                            accent,
                                            BloomCtx::off(),
                                        )
                                        .clicked()
                                        {
                                            updater::open_external_url("https://music.youtube.com");
                                        }
                                        let auto_lbl = if self.ytm_auto_detecting {
                                            tr.stream_auto_detecting
                                        } else {
                                            tr.stream_btn_auto_connect
                                        };
                                        let auto_w = (auto_lbl.chars().count() as f32 * 7.0 + 24.0)
                                            .clamp(210.0, 280.0);
                                        if soft_pill_button_accent(
                                            ui,
                                            "hub_ytm_autodetect",
                                            auto_lbl,
                                            Vec2::new(auto_w, 28.0),
                                            true,
                                            true,
                                            accent,
                                            bloom,
                                        )
                                        .clicked()
                                            && !self.ytm_auto_detecting
                                        {
                                            start_autodetect = true;
                                        }
                                        if soft_pill_button_accent(
                                            ui,
                                            "hub_ytm_stay_guest",
                                            tr.stream_btn_stay_guest,
                                            Vec2::new(182.0, 28.0),
                                            false,
                                            false,
                                            accent,
                                            BloomCtx::off(),
                                        )
                                        .clicked()
                                        {
                                            self.config.ytmusic_auth = YtMusicAuthMode::Guest;
                                            self.ytm_login_drawer_open = false;
                                            auth_changed = true;
                                        }
                                    });

                                    ui.add_space(8.0);
                                    if ui
                                        .selectable_label(
                                            self.ytm_login_advanced_open,
                                            tr.stream_advanced_toggle,
                                        )
                                        .clicked()
                                    {
                                        self.ytm_login_advanced_open =
                                            !self.ytm_login_advanced_open;
                                    }

                                    if self.ytm_login_advanced_open {
                                        ui.add_space(6.0);
                                        ui.horizontal_wrapped(|ui| {
                                            ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                                            for (b_id, b_lbl) in [
                                                ("zen", "Zen"),
                                                ("chrome", "Chrome"),
                                                ("edge", "Edge"),
                                                ("firefox", "Firefox"),
                                                ("brave", "Brave"),
                                                ("opera", "Opera"),
                                                ("vivaldi", "Vivaldi"),
                                            ] {
                                                let sel = matches!(
                                                    &self.config.ytmusic_auth,
                                                    YtMusicAuthMode::Browser(b)
                                                        if b == b_id || (b_id == "zen" && b.starts_with("zen:"))
                                                );
                                                if soft_pill_button_accent(
                                                    ui,
                                                    ("hub_ytm_br", b_id),
                                                    b_lbl,
                                                    Vec2::new(68.0, 25.0),
                                                    sel,
                                                    sel,
                                                    accent,
                                                    bloom,
                                                )
                                                .clicked()
                                                {
                                                    self.config.ytmusic_auth =
                                                        YtMusicAuthMode::Browser(b_id.to_string());
                                                    self.ytm_login_drawer_open = false;
                                                    auth_changed = true;
                                                }
                                            }
                                            let is_cookie_file = matches!(
                                                self.config.ytmusic_auth,
                                                YtMusicAuthMode::CookieFile(_)
                                            );
                                            if soft_pill_button_accent(
                                                ui,
                                                "hub_ytm_cookie_file",
                                                tr.stream_auth_cookie_file,
                                                Vec2::new(134.0, 25.0),
                                                is_cookie_file,
                                                is_cookie_file,
                                                accent,
                                                bloom,
                                            )
                                            .clicked()
                                            {
                                                if let Some(p) = rfd::FileDialog::new()
                                                    .add_filter("Cookies", &["txt"])
                                                    .pick_file()
                                                {
                                                    self.config.ytmusic_auth =
                                                        YtMusicAuthMode::CookieFile(p);
                                                    self.ytm_login_drawer_open = false;
                                                    auth_changed = true;
                                                }
                                            }
                                        });
                                    }
                                }

                                if let Some((ref msg, is_err)) = self.ytm_login_feedback {
                                    ui.add_space(8.0);
                                    ui.label(
                                        RichText::new(msg).size(12.0).color(if is_err {
                                            Color32::from_rgb(240, 125, 125)
                                        } else {
                                            accent
                                        }),
                                    );
                                }
                            });

                        ui.add_space(12.0);

                        // Spotify Card (OAuth2 PKCE + Guest Mode + Sidebar Pinning)
                        let spotify_connected = self.config.spotify.is_connected();
                        let spotify_configured = self.config.spotify.is_configured();
                        let spotify_pinned = self.config.is_sidebar_tab_visible(SidebarTabId::Spotify);
                        let spotify_green = Color32::from_rgb(30, 215, 96);
                        let spotify_status_txt = if spotify_connected {
                            format!(
                                "{} ({})",
                                tr.stream_status_connected,
                                self.config
                                    .spotify
                                    .connected_user
                                    .as_deref()
                                    .unwrap_or("Spotify")
                            )
                        } else if spotify_configured {
                            tr.stream_spotify_status_cfg.to_string()
                        } else {
                            tr.stream_status_guest.to_string()
                        };
                        let mut save_spotify_cfg = false;
                        egui::Frame::NONE
                            .fill(Color32::from_rgba_unmultiplied(16, 16, 22, card_alpha))
                            .corner_radius(CornerRadius::same(16))
                            .stroke(Stroke::new(
                                1.0_f32,
                                Color32::from_rgba_unmultiplied(
                                    spotify_green.r(),
                                    spotify_green.g(),
                                    spotify_green.b(),
                                    if spotify_connected { 125 } else { 75 },
                                ),
                            ))
                            .inner_margin(Margin::same(if compact { 14 } else { 18 }))
                            .show(ui, |ui| {
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing.x = 12.0;
                                    let (ic_r, _) =
                                        ui.allocate_exact_size(Vec2::splat(34.0), Sense::hover());
                                    ui.painter().circle_filled(
                                        ic_r.center(),
                                        17.0,
                                        Color32::from_rgba_unmultiplied(
                                            spotify_green.r(),
                                            spotify_green.g(),
                                            spotify_green.b(),
                                            34,
                                        ),
                                    );
                                    paint_icon(
                                        ui.painter(),
                                        ic_r.center(),
                                        18.0,
                                        Icon::Spotify,
                                        spotify_green,
                                    );
                                    ui.vertical(|ui| {
                                        ui.label(
                                            RichText::new("Spotify")
                                                .size(16.0)
                                                .strong()
                                                .color(stage_pri),
                                        );
                                        ui.label(
                                            RichText::new(&spotify_status_txt).size(12.0).color(
                                                if spotify_connected {
                                                    spotify_green
                                                } else {
                                                    stage_sec
                                                },
                                            ),
                                        );
                                    });
                                });

                                ui.add_space(12.0);
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
                                    if soft_pill_button_accent(
                                        ui,
                                        "hub_spotify_open",
                                        tr.stream_btn_open,
                                        Vec2::new(104.0, 30.0),
                                        true,
                                        true,
                                        spotify_green,
                                        bloom,
                                    )
                                    .clicked()
                                    {
                                        open_spotify = true;
                                    }

                                    let pin_lbl = if spotify_pinned {
                                        tr.stream_btn_unpin_sidebar
                                    } else {
                                        tr.stream_btn_pin_sidebar
                                    };
                                    let pin_w = (pin_lbl.chars().count() as f32 * 7.2 + 24.0)
                                        .clamp(140.0, 196.0);
                                    if soft_pill_button_accent(
                                        ui,
                                        "hub_spotify_pin",
                                        pin_lbl,
                                        Vec2::new(pin_w, 30.0),
                                        spotify_pinned,
                                        false,
                                        spotify_green,
                                        BloomCtx::off(),
                                    )
                                    .clicked()
                                    {
                                        toggle_pin_spotify = true;
                                    }

                                    if !spotify_connected {
                                        if soft_pill_button_accent(
                                            ui,
                                            "hub_spotify_setup_btn",
                                            tr.stream_btn_sign_in,
                                            Vec2::new(146.0, 30.0),
                                            self.spotify_setup_open,
                                            false,
                                            spotify_green,
                                            BloomCtx::off(),
                                        )
                                        .clicked()
                                        {
                                            self.spotify_setup_open = !self.spotify_setup_open;
                                        }
                                    } else if soft_pill_button_accent(
                                        ui,
                                        "hub_spotify_signout",
                                        tr.stream_btn_sign_out,
                                        Vec2::new(140.0, 30.0),
                                        false,
                                        false,
                                        spotify_green,
                                        BloomCtx::off(),
                                    )
                                    .clicked()
                                    {
                                        self.config.spotify.clear_session();
                                        self.spotify_setup_open = false;
                                        self.spotify_login_feedback = None;
                                        auth_changed = true;
                                    }
                                });

                                if self.spotify_setup_open {
                                    ui.add_space(10.0);
                                    ui.separator();
                                    ui.add_space(8.0);
                                    ui.label(
                                        RichText::new(tr.stream_spotify_hint)
                                            .size(12.0)
                                            .color(stage_sec),
                                    );
                                    ui.add_space(8.0);
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new(tr.stream_spotify_client_id)
                                                .size(12.0)
                                                .color(stage_sec),
                                        );
                                        ui.add_sized(
                                            Vec2::new(
                                                (ui.available_width() - 10.0).clamp(160.0, 360.0),
                                                26.0,
                                            ),
                                            egui::TextEdit::singleline(
                                                &mut self.config.spotify.client_id,
                                            )
                                            .hint_text("32-char Client ID..."),
                                        );
                                    });
                                    ui.add_space(6.0);
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new(tr.stream_spotify_redirect_uri)
                                                .size(12.0)
                                                .color(stage_sec),
                                        );
                                        ui.add_sized(
                                            Vec2::new(
                                                (ui.available_width() - 10.0).clamp(160.0, 360.0),
                                                26.0,
                                            ),
                                            egui::TextEdit::singleline(
                                                &mut self.config.spotify.redirect_uri,
                                            )
                                            .hint_text(spotify::DEFAULT_REDIRECT_URI),
                                        );
                                    });
                                    ui.add_space(8.0);
                                    ui.horizontal_wrapped(|ui| {
                                        ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
                                        if soft_pill_button_accent(
                                            ui,
                                            "hub_spotify_dash",
                                            tr.stream_spotify_open_dev,
                                            Vec2::new(196.0, 28.0),
                                            false,
                                            false,
                                            spotify_green,
                                            BloomCtx::off(),
                                        )
                                        .clicked()
                                        {
                                            updater::open_external_url(
                                                spotify::SPOTIFY_DASHBOARD_URL,
                                            );
                                        }
                                        let oauth_lbl = if self.spotify_oauth_running {
                                            tr.stream_spotify_oauth_waiting
                                        } else {
                                            tr.stream_spotify_btn_login_oauth
                                        };
                                        let oauth_w = (oauth_lbl.chars().count() as f32 * 7.0
                                            + 24.0)
                                            .clamp(200.0, 280.0);
                                        if soft_pill_button_accent(
                                            ui,
                                            "hub_spotify_oauth",
                                            oauth_lbl,
                                            Vec2::new(oauth_w, 28.0),
                                            true,
                                            true,
                                            spotify_green,
                                            bloom,
                                        )
                                        .clicked()
                                            && !self.spotify_oauth_running
                                        {
                                            if self.config.spotify.redirect_uri.trim().is_empty() {
                                                self.config.spotify.redirect_uri =
                                                    spotify::DEFAULT_REDIRECT_URI.to_string();
                                            }
                                            self.config.save();
                                            start_spotify_oauth = true;
                                        }
                                        if soft_pill_button_accent(
                                            ui,
                                            "hub_spotify_save",
                                            tr.stream_spotify_save,
                                            Vec2::new(168.0, 28.0),
                                            false,
                                            false,
                                            spotify_green,
                                            BloomCtx::off(),
                                        )
                                        .clicked()
                                        {
                                            save_spotify_cfg = true;
                                        }
                                        if soft_pill_button_accent(
                                            ui,
                                            "hub_spotify_guest",
                                            tr.stream_btn_stay_guest,
                                            Vec2::new(178.0, 28.0),
                                            false,
                                            false,
                                            spotify_green,
                                            BloomCtx::off(),
                                        )
                                        .clicked()
                                        {
                                            self.config.spotify.clear_session();
                                            self.spotify_setup_open = false;
                                            auth_changed = true;
                                        }
                                    });
                                }

                                if let Some((ref msg, is_err)) = self.spotify_login_feedback {
                                    ui.add_space(8.0);
                                    ui.label(
                                        RichText::new(msg).size(12.0).color(if is_err {
                                            Color32::from_rgb(240, 125, 125)
                                        } else {
                                            spotify_green
                                        }),
                                    );
                                }
                            });
                        if save_spotify_cfg {
                            if self.config.spotify.redirect_uri.trim().is_empty() {
                                self.config.spotify.redirect_uri =
                                    spotify::DEFAULT_REDIRECT_URI.to_string();
                            }
                            self.config.save();
                            self.action_toast =
                                Some((tr.stream_spotify_saved_toast.to_string(), 2.5));
                            emit_ui_sfx(ctx, UiSoundKind::SoftTap);
                        }

                        ui.add_space(12.0);

                        // Interactive Cards for Яндекс Музыка, Tidal, Qobuz
                        for prov in StreamProvider::ALL {
                            let (r, g, b) = prov.accent_rgb();
                            let p_col = Color32::from_rgb(r, g, b);
                            let p_icon = match prov {
                                StreamProvider::YandexMusic => Icon::YandexMusic,
                                StreamProvider::Tidal => Icon::Tidal,
                                StreamProvider::Qobuz => Icon::Qobuz,
                            };
                            let is_conn = match prov {
                                StreamProvider::YandexMusic => self.config.yandex_music.is_connected(),
                                StreamProvider::Tidal => self.config.tidal.is_connected(),
                                StreamProvider::Qobuz => self.config.qobuz.is_connected(),
                            };
                            let conn_user = match prov {
                                StreamProvider::YandexMusic => {
                                    self.config.yandex_music.connected_user.clone()
                                }
                                StreamProvider::Tidal => self.config.tidal.connected_user.clone(),
                                StreamProvider::Qobuz => self.config.qobuz.connected_user.clone(),
                            };
                            let is_pinned = self.config.is_sidebar_tab_visible(prov.sidebar_tab());
                            let drawer_open = self.provider_state_ref(prov).auth_drawer_open;
                            let auth_busy = self.provider_state_ref(prov).auth_busy;
                            let feedback = self.provider_state_ref(prov).auth_feedback.clone();
                            let status_lbl = if is_conn {
                                format!(
                                    "{} ({})",
                                    tr.stream_status_connected,
                                    conn_user.as_deref().unwrap_or(prov.display_name())
                                )
                            } else {
                                tr.stream_status_guest.to_string()
                            };

                            egui::Frame::NONE
                                .fill(Color32::from_rgba_unmultiplied(16, 16, 22, card_alpha))
                                .corner_radius(CornerRadius::same(16))
                                .stroke(Stroke::new(
                                    1.0_f32,
                                    Color32::from_rgba_unmultiplied(
                                        p_col.r(),
                                        p_col.g(),
                                        p_col.b(),
                                        if is_conn { 125 } else { 70 },
                                    ),
                                ))
                                .inner_margin(Margin::same(if compact { 14 } else { 18 }))
                                .show(ui, |ui| {
                                    ui.horizontal_wrapped(|ui| {
                                        ui.spacing_mut().item_spacing.x = 12.0;
                                        let (ic_r, _) =
                                            ui.allocate_exact_size(Vec2::splat(34.0), Sense::hover());
                                        ui.painter().circle_filled(
                                            ic_r.center(),
                                            17.0,
                                            Color32::from_rgba_unmultiplied(
                                                p_col.r(),
                                                p_col.g(),
                                                p_col.b(),
                                                32,
                                            ),
                                        );
                                        paint_icon(ui.painter(), ic_r.center(), 17.5, p_icon, p_col);
                                        ui.vertical(|ui| {
                                            ui.label(
                                                RichText::new(prov.display_name())
                                                    .size(16.0)
                                                    .strong()
                                                    .color(stage_pri),
                                            );
                                            ui.label(
                                                RichText::new(&status_lbl).size(12.0).color(
                                                    if is_conn { p_col } else { stage_sec },
                                                ),
                                            );
                                        });
                                    });

                                    ui.add_space(12.0);
                                    ui.horizontal_wrapped(|ui| {
                                        ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
                                        if soft_pill_button_accent(
                                            ui,
                                            ("hub_prov_open", prov.prefix()),
                                            tr.stream_btn_open,
                                            Vec2::new(104.0, 30.0),
                                            true,
                                            true,
                                            p_col,
                                            bloom,
                                        )
                                        .clicked()
                                        {
                                            open_provider = Some(prov);
                                        }

                                        let pin_lbl = if is_pinned {
                                            tr.stream_btn_unpin_sidebar
                                        } else {
                                            tr.stream_btn_pin_sidebar
                                        };
                                        let pin_w = (pin_lbl.chars().count() as f32 * 7.2 + 24.0)
                                            .clamp(140.0, 196.0);
                                        if soft_pill_button_accent(
                                            ui,
                                            ("hub_prov_pin", prov.prefix()),
                                            pin_lbl,
                                            Vec2::new(pin_w, 30.0),
                                            is_pinned,
                                            false,
                                            p_col,
                                            BloomCtx::off(),
                                        )
                                        .clicked()
                                        {
                                            toggle_pin_provider = Some(prov);
                                        }

                                        if !is_conn {
                                            if soft_pill_button_accent(
                                                ui,
                                                ("hub_prov_signin", prov.prefix()),
                                                tr.stream_btn_sign_in,
                                                Vec2::new(146.0, 30.0),
                                                drawer_open,
                                                false,
                                                p_col,
                                                BloomCtx::off(),
                                            )
                                            .clicked()
                                            {
                                                let st = self.provider_state_mut(prov);
                                                st.auth_drawer_open = !st.auth_drawer_open;
                                            }
                                        } else if soft_pill_button_accent(
                                            ui,
                                            ("hub_prov_signout", prov.prefix()),
                                            tr.stream_btn_sign_out,
                                            Vec2::new(140.0, 30.0),
                                            false,
                                            false,
                                            p_col,
                                            BloomCtx::off(),
                                        )
                                        .clicked()
                                        {
                                            match prov {
                                                StreamProvider::YandexMusic => {
                                                    self.config.yandex_music.clear_session();
                                                }
                                                StreamProvider::Tidal => {
                                                    self.config.tidal.clear_session();
                                                    self.tidal_token_input.clear();
                                                }
                                                StreamProvider::Qobuz => {
                                                    self.config.qobuz.clear_session();
                                                }
                                            }
                                            let st = self.provider_state_mut(prov);
                                            st.auth_drawer_open = false;
                                            st.auth_feedback = None;
                                            auth_changed = true;
                                        }
                                    });

                                    if drawer_open {
                                        ui.add_space(10.0);
                                        ui.separator();
                                        ui.add_space(8.0);
                                        match prov {
                                            StreamProvider::YandexMusic => {
                                                ui.horizontal(|ui| {
                                                    ui.label(
                                                        RichText::new("OAuth Token:")
                                                            .size(12.0)
                                                            .color(stage_sec),
                                                    );
                                                    ui.add_sized(
                                                        Vec2::new(
                                                            (ui.available_width() - 10.0)
                                                                .clamp(160.0, 360.0),
                                                            26.0,
                                                        ),
                                                        egui::TextEdit::singleline(
                                                            &mut self.config.yandex_music.oauth_token,
                                                        )
                                                        .password(true)
                                                        .hint_text("y0_AgAAAA..."),
                                                    );
                                                });
                                                ui.add_space(6.0);
                                                if soft_pill_button_accent(
                                                    ui,
                                                    "hub_ym_connect",
                                                    tr.stream_btn_connect_token,
                                                    Vec2::new(186.0, 28.0),
                                                    true,
                                                    true,
                                                    p_col,
                                                    bloom,
                                                )
                                                .clicked()
                                                    && !auth_busy
                                                {
                                                    connect_ym = true;
                                                }
                                            }
                                            StreamProvider::Tidal => {
                                                ui.horizontal(|ui| {
                                                    ui.label(
                                                        RichText::new("Client ID:")
                                                            .size(12.0)
                                                            .color(stage_sec),
                                                    );
                                                    ui.add_sized(
                                                        Vec2::new(
                                                            (ui.available_width() - 10.0)
                                                                .clamp(140.0, 260.0),
                                                            26.0,
                                                        ),
                                                        egui::TextEdit::singleline(
                                                            &mut self.config.tidal.client_id,
                                                        )
                                                        .hint_text("Tidal Client ID..."),
                                                    );
                                                });
                                                ui.add_space(6.0);
                                                ui.horizontal(|ui| {
                                                    ui.label(
                                                        RichText::new("Bearer Token:")
                                                            .size(12.0)
                                                            .color(stage_sec),
                                                    );
                                                    ui.add_sized(
                                                        Vec2::new(
                                                            (ui.available_width() - 10.0)
                                                                .clamp(160.0, 360.0),
                                                            26.0,
                                                        ),
                                                        egui::TextEdit::singleline(
                                                            &mut self.tidal_token_input,
                                                        )
                                                        .password(true)
                                                        .hint_text("eyJhbGciOi..."),
                                                    );
                                                });
                                                ui.add_space(6.0);
                                                ui.horizontal_wrapped(|ui| {
                                                    ui.spacing_mut().item_spacing =
                                                        Vec2::new(8.0, 6.0);
                                                    if soft_pill_button_accent(
                                                        ui,
                                                        "hub_tidal_dev",
                                                        tr.stream_btn_device_oauth,
                                                        Vec2::new(225.0, 28.0),
                                                        true,
                                                        true,
                                                        p_col,
                                                        bloom,
                                                    )
                                                    .clicked()
                                                        && !auth_busy
                                                    {
                                                        self.config.save();
                                                        connect_tidal_dev = true;
                                                    }
                                                    if soft_pill_button_accent(
                                                        ui,
                                                        "hub_tidal_tok",
                                                        tr.stream_btn_connect_token,
                                                        Vec2::new(186.0, 28.0),
                                                        false,
                                                        false,
                                                        p_col,
                                                        BloomCtx::off(),
                                                    )
                                                    .clicked()
                                                        && !auth_busy
                                                    {
                                                        connect_tidal_tok = true;
                                                    }
                                                });
                                            }
                                            StreamProvider::Qobuz => {
                                                ui.horizontal_wrapped(|ui| {
                                                    ui.spacing_mut().item_spacing =
                                                        Vec2::new(8.0, 6.0);
                                                    ui.label(
                                                        RichText::new("App ID:")
                                                            .size(12.0)
                                                            .color(stage_sec),
                                                    );
                                                    ui.add_sized(
                                                        Vec2::new(130.0, 26.0),
                                                        egui::TextEdit::singleline(
                                                            &mut self.config.qobuz.app_id,
                                                        )
                                                        .hint_text("App ID"),
                                                    );
                                                    ui.label(
                                                        RichText::new("Secret:")
                                                            .size(12.0)
                                                            .color(stage_sec),
                                                    );
                                                    ui.add_sized(
                                                        Vec2::new(180.0, 26.0),
                                                        egui::TextEdit::singleline(
                                                            &mut self.config.qobuz.app_secret,
                                                        )
                                                        .password(true)
                                                        .hint_text("App Secret"),
                                                    );
                                                });
                                                ui.add_space(6.0);
                                                ui.horizontal_wrapped(|ui| {
                                                    ui.spacing_mut().item_spacing =
                                                        Vec2::new(8.0, 6.0);
                                                    ui.add_sized(
                                                        Vec2::new(170.0, 26.0),
                                                        egui::TextEdit::singleline(
                                                            &mut self.qobuz_email_input,
                                                        )
                                                        .hint_text("Email"),
                                                    );
                                                    ui.add_sized(
                                                        Vec2::new(150.0, 26.0),
                                                        egui::TextEdit::singleline(
                                                            &mut self.qobuz_pw_input,
                                                        )
                                                        .password(true)
                                                        .hint_text("Password"),
                                                    );
                                                    ui.add_sized(
                                                        Vec2::new(170.0, 26.0),
                                                        egui::TextEdit::singleline(
                                                            &mut self
                                                                .config
                                                                .qobuz
                                                                .user_auth_token,
                                                        )
                                                        .password(true)
                                                        .hint_text("or User Auth Token"),
                                                    );
                                                });
                                                ui.add_space(6.0);
                                                ui.horizontal_wrapped(|ui| {
                                                    ui.spacing_mut().item_spacing =
                                                        Vec2::new(8.0, 6.0);
                                                    if soft_pill_button_accent(
                                                        ui,
                                                        "hub_qobuz_email",
                                                        tr.stream_btn_login_email,
                                                        Vec2::new(196.0, 28.0),
                                                        true,
                                                        true,
                                                        p_col,
                                                        bloom,
                                                    )
                                                    .clicked()
                                                        && !auth_busy
                                                    {
                                                        self.config.save();
                                                        connect_qobuz_email = true;
                                                    }
                                                    if soft_pill_button_accent(
                                                        ui,
                                                        "hub_qobuz_tok",
                                                        tr.stream_btn_connect_token,
                                                        Vec2::new(186.0, 28.0),
                                                        false,
                                                        false,
                                                        p_col,
                                                        BloomCtx::off(),
                                                    )
                                                    .clicked()
                                                        && !auth_busy
                                                    {
                                                        self.config.save();
                                                        connect_qobuz_tok = true;
                                                    }
                                                });
                                            }
                                        }
                                    }

                                    if let Some((ref msg, is_err)) = feedback {
                                        ui.add_space(6.0);
                                        ui.label(
                                            RichText::new(msg).size(12.0).color(if is_err {
                                                Color32::from_rgb(240, 125, 125)
                                            } else {
                                                p_col
                                            }),
                                        );
                                    }
                                });
                            ui.add_space(10.0);
                        }
                    });
                });
            });

        if auth_changed {
            self.config.save();
            emit_ui_sfx(ctx, UiSoundKind::SoftTap);
        }
        if start_autodetect {
            self.spawn_ytm_auto_detect(ctx);
        }
        if toggle_pin_ytm {
            let currently_pinned = self.config.is_sidebar_tab_visible(SidebarTabId::YouTubeMusic);
            self.config
                .set_sidebar_tab_visible(SidebarTabId::YouTubeMusic, !currently_pinned);
            emit_ui_sfx(ctx, UiSoundKind::ToggleOn);
        }
        if open_ytm {
            self.switch_center_mode(CenterMode::YouTubeMusic);
            emit_ui_sfx(ctx, UiSoundKind::TabSwitch);
        }
        if start_spotify_oauth {
            self.spawn_spotify_oauth_login(ctx);
        }
        if toggle_pin_spotify {
            let currently_pinned = self.config.is_sidebar_tab_visible(SidebarTabId::Spotify);
            self.config
                .set_sidebar_tab_visible(SidebarTabId::Spotify, !currently_pinned);
            emit_ui_sfx(ctx, UiSoundKind::ToggleOn);
        }
        if open_spotify {
            self.switch_center_mode(CenterMode::Spotify);
            emit_ui_sfx(ctx, UiSoundKind::TabSwitch);
        }
        if connect_ym {
            self.spawn_yandex_connect(ctx);
        }
        if connect_tidal_tok {
            self.spawn_tidal_connect_token(ctx);
        }
        if connect_tidal_dev {
            self.spawn_tidal_device_oauth(ctx);
        }
        if connect_qobuz_email {
            self.spawn_qobuz_connect(true, ctx);
        }
        if connect_qobuz_tok {
            self.spawn_qobuz_connect(false, ctx);
        }
        if let Some(prov) = toggle_pin_provider {
            let tab = prov.sidebar_tab();
            let currently_pinned = self.config.is_sidebar_tab_visible(tab);
            self.config.set_sidebar_tab_visible(tab, !currently_pinned);
            emit_ui_sfx(ctx, UiSoundKind::ToggleOn);
        }
        if let Some(prov) = open_provider {
            self.switch_center_mode(prov.center_mode());
            emit_ui_sfx(ctx, UiSoundKind::TabSwitch);
        }
    }

    fn draw_ytmusic_stage(&mut self, ui: &mut Ui, ctx: &Context, compact: bool) {
        let tr = self.config.language.tr();
        let accent = self.current_accent();
        let bloom = self.current_bloom();
        let blur_amt = self.current_blur_amt();
        let (stage_pri, stage_sec, _) = self.stage_ink_colors();
        let op = self.config.ui_prefs.panel_opacity.clamp(0.0, 1.0);
        let bar_alpha = (op * 208.0).round() as u8;

        self.spawn_stream_tools_check(Some(ctx));
        let (has_ytdlp, has_ffmpeg) = self.ytm_tools_checked.unwrap_or((true, true));

        let is_guest = matches!(self.config.ytmusic_auth, YtMusicAuthMode::Guest);
        let is_pinned = self.config.is_sidebar_tab_visible(SidebarTabId::YouTubeMusic);
        let track_count = self.ytm_tracks.len();
        let is_playing_ytm = self.audio.telemetry.is_playing()
            && self
                .current_track
                .as_ref()
                .and_then(|ct| is_ytm_virtual_path(&ct.path))
                .is_some();

        let mut search_trigger = false;
        let mut liked_trigger = false;
        let mut refresh_trigger = false;
        let mut open_hub_login = false;
        let mut toggle_pin = false;
        let mut play_all_clicked = false;
        let mut shuffle_clicked = false;

        ui.add_space(2.0);
        // Row 1: VOID Hero Header
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;

            let (badge_r, _) = ui.allocate_exact_size(Vec2::splat(30.0), Sense::hover());
            ui.painter().circle_filled(
                badge_r.center(),
                15.0,
                Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 36),
            );
            paint_icon(
                ui.painter(),
                badge_r.center(),
                16.0,
                Icon::YouTubeMusic,
                accent,
            );

            ui.label(
                RichText::new("YouTube Music")
                    .size(if compact { 17.5 } else { 20.0 })
                    .strong()
                    .color(stage_pri),
            );

            if track_count > 0 {
                let count_txt = if self.ytm_has_more {
                    format!("{track_count}+ {}", tr.stream_tracks_word)
                } else {
                    format!("{track_count} {}", tr.stream_tracks_word)
                };
                egui::Frame::NONE
                    .fill(Color32::from_rgba_unmultiplied(24, 24, 30, bar_alpha))
                    .corner_radius(CornerRadius::same(9))
                    .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                    .inner_margin(Margin::symmetric(8, 3))
                    .show(ui, |ui| {
                        ui.label(RichText::new(count_txt).size(11.0).color(stage_sec));
                    });
            }

            let acc_lbl = if is_guest {
                tr.stream_auth_guest.to_string()
            } else {
                ytmusic::auth_display_label(&self.config.ytmusic_auth)
            };
            let acc_w = (acc_lbl.chars().count() as f32 * 7.2 + 22.0).clamp(64.0, 140.0);
            if soft_pill_button_accent(
                ui,
                "ytm_view_acc",
                &acc_lbl,
                Vec2::new(acc_w, 26.0),
                !is_guest,
                false,
                accent,
                BloomCtx::off(),
            )
            .on_hover_text(tr.stream_auth_label)
            .clicked()
            {
                open_hub_login = true;
            }

            if self.ytm_resolving_stream {
                ui.label(
                    RichText::new(tr.stream_resolving)
                        .size(11.5)
                        .color(accent),
                );
            } else if !has_ytdlp || !has_ffmpeg {
                ui.label(
                    RichText::new(tr.stream_missing_tools)
                        .size(11.5)
                        .color(Color32::from_rgb(240, 125, 125)),
                );
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;

                // Pin/Unpin Sidebar button
                let pin_lbl = if compact {
                    if is_pinned {
                        "✓"
                    } else {
                        "+"
                    }
                } else if is_pinned {
                    tr.stream_btn_unpin_sidebar
                } else {
                    tr.stream_btn_pin_sidebar
                };
                let pin_w = if compact {
                    28.0
                } else {
                    (pin_lbl.chars().count() as f32 * 7.0 + 20.0).clamp(124.0, 178.0)
                };
                if soft_pill_button_accent(
                    ui,
                    "ytm_view_pin",
                    pin_lbl,
                    Vec2::new(pin_w, 28.0),
                    is_pinned,
                    false,
                    accent,
                    BloomCtx::off(),
                )
                .on_hover_text(if is_pinned {
                    tr.stream_btn_unpin_sidebar
                } else {
                    tr.stream_btn_pin_sidebar
                })
                .clicked()
                {
                    toggle_pin = true;
                }

                // Animated 3-way View Switcher (List | Tiles | Compact)
                let slot_w = if compact { 29.0_f32 } else { 32.0_f32 };
                let cap_h = 28.0_f32;
                let cap_w = slot_w * 3.0 + 6.0;
                let (vm_rect, _) =
                    ui.allocate_exact_size(Vec2::new(cap_w, cap_h), Sense::hover());
                let vm_target = match self.config.stream_view_mode {
                    LibraryViewMode::List => 0.0,
                    LibraryViewMode::Tiles => 1.0,
                    LibraryViewMode::Compact => 2.0,
                };
                self.stream_view_mode_spring.target = vm_target;

                ui.painter().rect_filled(
                    vm_rect,
                    CornerRadius::same(11),
                    Color32::from_rgba_unmultiplied(20, 20, 24, 195),
                );
                ui.painter().rect_stroke(
                    vm_rect,
                    CornerRadius::same(11),
                    Stroke::new(1.0_f32, BORDER_SUBTLE),
                    egui::StrokeKind::Inside,
                );
                let v_pos = self.stream_view_mode_spring.pos;
                let v_pill = Rect::from_min_size(
                    Pos2::new(vm_rect.left() + 3.0 + v_pos * slot_w, vm_rect.top() + 2.5),
                    Vec2::new(slot_w, cap_h - 5.0),
                );
                if bloom.is_on() {
                    paint_gaussian_bloom(
                        ui.painter(),
                        bloom.tex,
                        v_pill,
                        accent,
                        bloom.strength * 0.35,
                    );
                }
                draw_motion_blurred_rect(
                    ui.painter(),
                    v_pill,
                    9,
                    accent,
                    Stroke::NONE,
                    Vec2::new(self.stream_view_mode_spring.vel * slot_w, 0.0),
                    blur_amt,
                );
                let vm_modes = [
                    (LibraryViewMode::List, Icon::ViewList, tr.tip_view_list),
                    (LibraryViewMode::Tiles, Icon::ViewTiles, tr.tip_view_tiles),
                    (LibraryViewMode::Compact, Icon::ViewCompact, tr.tip_view_compact),
                ];
                let on_fg = contrast_fg(accent);
                for (i, (vm, ic, tip)) in vm_modes.into_iter().enumerate() {
                    let sr = Rect::from_min_size(
                        Pos2::new(vm_rect.left() + 3.0 + (i as f32) * slot_w, vm_rect.top()),
                        Vec2::new(slot_w, cap_h),
                    );
                    let r_resp = ui
                        .interact(sr, ui.id().with(("ytm_vm", i)), Sense::click())
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_text(tip);
                    let dist = (v_pos - i as f32).abs().clamp(0.0, 1.0);
                    let off_c = if r_resp.hovered() {
                        PEARL_WHITE
                    } else {
                        TEXT_SECONDARY
                    };
                    paint_icon(
                        ui.painter(),
                        sr.center(),
                        13.5,
                        ic,
                        lerp_color32(on_fg, off_c, dist),
                    );
                    if r_resp.clicked() {
                        self.config.stream_view_mode = vm;
                        self.config.save();
                        emit_ui_sfx(ctx, UiSoundKind::SoftTap);
                    }
                }

                // Cover thumbnails toggle for List / Compact
                if self.config.stream_view_mode != LibraryViewMode::Tiles {
                    if soft_icon_button_accent(
                        ui,
                        "ytm_cov_toggle",
                        Icon::Disc,
                        28.0,
                        13.5,
                        self.config.stream_show_covers,
                        false,
                        accent,
                        bloom,
                    )
                    .on_hover_text(tr.stream_tip_covers)
                    .clicked()
                    {
                        self.config.stream_show_covers = !self.config.stream_show_covers;
                        self.config.save();
                        emit_ui_sfx(ctx, UiSoundKind::SoftTap);
                    }
                }

                // Save All, Play All & Shuffle when tracks are loaded
                if track_count > 0 {
                    let save_all_resp = soft_icon_button_accent(
                        ui,
                        "ytm_hero_save_all",
                        Icon::FolderPlus,
                        28.0,
                        13.5,
                        false,
                        false,
                        accent,
                        bloom,
                    )
                    .on_hover_text(tr.ctx_save_all_to_playlist);
                    let save_all_popup_id = ui.make_persistent_id("ytm_save_all_popup");
                    if save_all_resp.clicked() {
                        emit_ui_sfx(ctx, UiSoundKind::SoftTap);
                        ui.memory_mut(|m| m.toggle_popup(save_all_popup_id));
                    }
                    let mut save_all_pick: Option<Option<String>> = None;
                    egui::popup::popup_below_widget(
                        ui,
                        save_all_popup_id,
                        &save_all_resp,
                        egui::PopupCloseBehavior::CloseOnClickOutside,
                        |ui| {
                            ui.set_min_width(175.0);
                            draw_playlist_picker_submenu(
                                ui,
                                &self.config.playlists,
                                tr.ctx_new_playlist_with_track,
                                &mut save_all_pick,
                            );
                        },
                    );
                    if let Some(pl_opt) = save_all_pick {
                        let items: Vec<(Track, Option<String>)> = self
                            .ytm_tracks
                            .iter()
                            .map(|yt| (yt.to_track(), yt.thumbnail_url.clone()))
                            .collect();
                        self.save_stream_tracks_to_playlist(
                            pl_opt,
                            items,
                            tr.toast_tracks_saved,
                            ctx,
                        );
                    }

                    if soft_icon_button_accent(
                        ui,
                        "ytm_hero_shuffle",
                        Icon::Shuffle,
                        28.0,
                        13.5,
                        self.config.shuffle,
                        false,
                        accent,
                        bloom,
                    )
                    .on_hover_text(tr.tip_shuffle)
                    .clicked()
                    {
                        shuffle_clicked = true;
                    }

                    if soft_icon_button_accent(
                        ui,
                        "ytm_hero_play",
                        if is_playing_ytm {
                            Icon::Pause
                        } else {
                            Icon::Play
                        },
                        30.0,
                        14.0,
                        true,
                        true,
                        accent,
                        bloom,
                    )
                    .on_hover_text(tr.stream_btn_play_all)
                    .clicked()
                    {
                        play_all_clicked = true;
                    }
                }
            });
        });

        ui.add_space(8.0);

        // Row 2: Smoked-Glass Feed & Search Rail
        let liked_active = self.ytm_feed_source == YtmFeedSource::LikedMusic;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;

            let liked_w = if compact { 92.0 } else { 108.0 };
            if soft_pill_button_accent(
                ui,
                "ytm_liked_btn",
                tr.stream_btn_liked,
                Vec2::new(liked_w, 30.0),
                liked_active,
                liked_active,
                accent,
                bloom,
            )
            .clicked()
            {
                liked_trigger = true;
            }

            let has_feed = self.ytm_feed_source != YtmFeedSource::None;
            if has_feed
                && soft_icon_button_accent(
                    ui,
                    "ytm_refresh_btn",
                    Icon::Refresh,
                    30.0,
                    13.5,
                    false,
                    false,
                    accent,
                    BloomCtx::off(),
                )
                .on_hover_text(tr.stream_btn_refresh)
                .clicked()
            {
                refresh_trigger = true;
            }

            let search_btn_w = if compact { 72.0 } else { 86.0 };
            let input_w = (ui.available_width() - search_btn_w - 8.0).max(120.0);
            let mut enter_pressed = false;
            egui::Frame::NONE
                .fill(Color32::from_rgba_unmultiplied(18, 18, 24, bar_alpha))
                .corner_radius(CornerRadius::same(11))
                .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                .inner_margin(Margin::symmetric(10, 4))
                .show(ui, |ui| {
                    ui.set_width((input_w - 20.0).max(80.0));
                    ui.set_height(22.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        let (ic_r, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                        paint_icon(ui.painter(), ic_r.center(), 13.0, Icon::Search, stage_sec);

                        let has_clear = !self.ytm_search_query.is_empty();
                        let edit_w =
                            (ui.available_width() - if has_clear { 22.0 } else { 2.0 }).max(60.0);
                        let te = ui.add_sized(
                            Vec2::new(edit_w, 20.0),
                            egui::TextEdit::singleline(&mut self.ytm_search_query)
                                .frame(false)
                                .hint_text(tr.stream_ytm_search_hint),
                        );
                        if te.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                            enter_pressed = true;
                        }
                        if has_clear {
                            let (cl_r, cl_resp) =
                                ui.allocate_exact_size(Vec2::splat(18.0), Sense::click());
                            let cl_resp = cl_resp.on_hover_cursor(CursorIcon::PointingHand);
                            paint_icon(
                                ui.painter(),
                                cl_r.center(),
                                10.5,
                                Icon::Close,
                                if cl_resp.hovered() {
                                    PEARL_WHITE
                                } else {
                                    stage_sec
                                },
                            );
                            if cl_resp.clicked() {
                                self.ytm_search_query.clear();
                            }
                        }
                    });
                });
            if enter_pressed {
                search_trigger = true;
            }

            if soft_pill_button_accent(
                ui,
                "ytm_search_btn",
                tr.stream_btn_search,
                Vec2::new(search_btn_w, 30.0),
                true,
                true,
                accent,
                bloom,
            )
            .clicked()
            {
                search_trigger = true;
            }
        });

        if self.ytm_loading {
            ui.add_space(6.0);
            ui.label(RichText::new(tr.stream_loading).size(12.0).color(accent));
        } else if let Some((ref msg, is_err)) = self.ytm_status {
            ui.add_space(6.0);
            ui.label(
                RichText::new(msg)
                    .size(12.0)
                    .color(if is_err {
                        Color32::from_rgb(240, 125, 125)
                    } else {
                        stage_sec
                    }),
            );
        }

        ui.add_space(8.0);

        if self.ytm_tracks.is_empty() && !self.ytm_loading {
            ui.vertical_centered(|ui| {
                ui.add_space(ui.available_height() * 0.28);
                paint_icon(
                    ui.painter(),
                    ui.cursor().min + Vec2::new(0.0, -16.0),
                    28.0,
                    Icon::YouTubeMusic,
                    Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 150),
                );
                ui.add_space(8.0);
                ui.label(
                    RichText::new(tr.stream_empty_hint)
                        .size(13.5)
                        .color(stage_sec),
                );
            });
        } else {
            match self.config.stream_view_mode {
                LibraryViewMode::Tiles => self.draw_ytm_tiles_view(ui, ctx, compact),
                LibraryViewMode::List => self.draw_ytm_rows_view(ui, ctx, compact, false),
                LibraryViewMode::Compact => self.draw_ytm_rows_view(ui, ctx, true, true),
            }
        }

        if toggle_pin {
            self.config
                .set_sidebar_tab_visible(SidebarTabId::YouTubeMusic, !is_pinned);
            emit_ui_sfx(ctx, UiSoundKind::ToggleOn);
        }
        if open_hub_login {
            self.ytm_login_drawer_open = true;
            self.switch_center_mode(CenterMode::Streaming);
            emit_ui_sfx(ctx, UiSoundKind::TabSwitch);
        }
        if search_trigger {
            let q = self.ytm_search_query.trim().to_string();
            if !q.is_empty() {
                self.spawn_ytmusic_search(q, ctx);
            }
        }
        if liked_trigger {
            if is_guest {
                self.ytm_login_drawer_open = true;
                self.switch_center_mode(CenterMode::Streaming);
            } else {
                self.spawn_ytmusic_liked(ctx);
            }
        }
        if refresh_trigger {
            match self.ytm_feed_source.clone() {
                YtmFeedSource::LikedMusic => self.spawn_ytmusic_liked(ctx),
                YtmFeedSource::Search(q) | YtmFeedSource::PlaylistUrl(q) => {
                    self.spawn_ytmusic_search(q, ctx);
                }
                YtmFeedSource::None => {}
            }
        }
        if play_all_clicked && !self.ytm_tracks.is_empty() {
            if is_playing_ytm {
                self.audio.toggle_pause();
            } else if let Some(ref ct) = self.current_track.clone() {
                if is_ytm_virtual_path(&ct.path).is_some() {
                    self.audio.toggle_pause();
                } else {
                    let q: Vec<PathBuf> = self
                        .ytm_tracks
                        .iter()
                        .map(YtMusicTrack::virtual_path)
                        .collect();
                    if let Some(first) = q.first().cloned() {
                        self.play_track_from_queue(&first, q, Some(ctx), 1.0);
                    }
                }
            } else {
                let q: Vec<PathBuf> = self
                    .ytm_tracks
                    .iter()
                    .map(YtMusicTrack::virtual_path)
                    .collect();
                if let Some(first) = q.first().cloned() {
                    self.play_track_from_queue(&first, q, Some(ctx), 1.0);
                }
            }
        }
        if shuffle_clicked {
            self.config.shuffle = !self.config.shuffle;
            self.config.save();
            let anchor = self.current_track.as_ref().map(|t| t.path.clone());
            self.rebuild_shuffle_order(anchor.as_ref());
            if self.config.shuffle && !self.ytm_tracks.is_empty() && !is_playing_ytm {
                let pick_idx =
                    ((ctx.input(|i| i.time) * 997.0) as usize) % self.ytm_tracks.len();
                let q: Vec<PathBuf> = self
                    .ytm_tracks
                    .iter()
                    .map(YtMusicTrack::virtual_path)
                    .collect();
                let p = q[pick_idx].clone();
                self.play_track_from_queue(&p, q, Some(ctx), 1.0);
            }
        }
    }

    fn draw_ytm_pagination_footer(
        &self,
        ui: &mut Ui,
        rect: Rect,
        accent: Color32,
        stage_sec: Color32,
        bloom: BloomCtx,
    ) -> bool {
        let tr = self.config.language.tr();
        let mut load_more_clicked = false;
        if self.ytm_loading_more {
            let t = ui.input(|i| i.time) as f32;
            let pulse = 0.60 + 0.40 * (t * 4.2).sin().abs();
            let col = Color32::from_rgba_unmultiplied(
                accent.r(),
                accent.g(),
                accent.b(),
                (pulse * 255.0) as u8,
            );
            ui.painter().text(
                rect.center(),
                Align2::CENTER_CENTER,
                tr.stream_loading_more,
                FontId::proportional(12.5),
                col,
            );
        } else if self.ytm_has_more {
            let btn_w = 210.0_f32;
            let btn_h = 30.0_f32;
            let btn_rect = Rect::from_center_size(rect.center(), Vec2::new(btn_w, btn_h));
            let mut btn_ui = ui.new_child(egui::UiBuilder::new().max_rect(btn_rect));
            let lbl = format!("{} (+{})", tr.stream_btn_load_more, ytmusic::YTM_PAGE_SIZE);
            if soft_pill_button_accent(
                &mut btn_ui,
                "ytm_load_more_btn",
                &lbl,
                Vec2::new(btn_w, btn_h),
                false,
                false,
                accent,
                bloom,
            )
            .clicked()
            {
                load_more_clicked = true;
            }
        } else {
            let msg = format!("{} · {}", tr.stream_all_loaded, self.ytm_tracks.len());
            ui.painter().text(
                rect.center(),
                Align2::CENTER_CENTER,
                msg,
                FontId::proportional(11.5),
                stage_sec,
            );
        }
        load_more_clicked
    }

    fn draw_ytm_rows_view(
        &mut self,
        ui: &mut Ui,
        ctx: &Context,
        compact: bool,
        dense_single_line: bool,
    ) {
        let tr = self.config.language.tr();
        let prefs = self.config.ui_prefs.clone();
        let show_covers = self.config.stream_show_covers;
        let accent = self.current_accent();
        let bloom = self.current_bloom();
        let (stage_pri, stage_sec, _) = self.stage_ink_colors();
        let cur_path = self.current_track.as_ref().map(|t| t.path.clone());
        let is_audio_playing = self.audio.telemetry.is_playing();

        let base_h = if dense_single_line {
            if show_covers { 34.0 } else { 28.0 }
        } else if compact {
            if show_covers { 40.0 } else { 36.0 }
        } else if show_covers {
            46.0
        } else {
            42.0
        };
        let row_h = (base_h * prefs.row_scale.clamp(0.80, 1.35)).max(24.0);

        let track_count = self.ytm_tracks.len();
        let show_footer =
            self.ytm_loading_more || self.ytm_has_more || track_count >= ytmusic::YTM_PAGE_SIZE;
        let total_rows = track_count + usize::from(show_footer);

        let mut play_req: Option<PathBuf> = None;
        let mut play_next_req: Option<PathBuf> = None;
        let mut add_queue_req: Option<PathBuf> = None;
        let mut fav_req: Option<PathBuf> = None;
        let mut save_track_req: Option<(Option<String>, PathBuf)> = None;
        let mut save_album_req: Option<(Option<String>, String, String)> = None;
        let mut open_browser_vid: Option<String> = None;
        let mut load_more_clicked = false;
        let mut thumbs_to_request: Vec<Track> = Vec::new();
        let playlists_snap = self.config.playlists.clone();
        let favs_snap = self.config.favorites.clone();

        let scroll_out = ScrollArea::vertical()
            .id_salt(("ytm_rows_scroll", dense_single_line))
            .auto_shrink([false, false])
            .show_rows(ui, row_h, total_rows, |ui, row_range| {
                for idx in row_range {
                    let full_w = ui.available_width().max(180.0);
                    if idx >= track_count {
                        let (footer_rect, _) =
                            ui.allocate_exact_size(Vec2::new(full_w, row_h), Sense::hover());
                        if self.draw_ytm_pagination_footer(
                            ui,
                            footer_rect,
                            accent,
                            stage_sec,
                            bloom,
                        ) {
                            load_more_clicked = true;
                        }
                        continue;
                    }

                    let item = &self.ytm_tracks[idx];
                    let vpath = item.virtual_path();
                    let is_current = cur_path.as_ref() == Some(&vpath);

                    let (row_rect, _) =
                        ui.allocate_exact_size(Vec2::new(full_w, row_h - 2.0), Sense::hover());
                    let plus_rect = Rect::from_center_size(
                        Pos2::new(row_rect.right() - 14.0, row_rect.center().y),
                        Vec2::splat(24.0),
                    );
                    let body_rect = Rect::from_min_max(
                        Pos2::new(row_rect.left() + 4.0, row_rect.top()),
                        Pos2::new(plus_rect.left() - 2.0, row_rect.bottom()),
                    );

                    let body_resp = ui
                        .interact(
                            body_rect,
                            ui.id().with(("ytm_row_b", &item.video_id)),
                            Sense::click(),
                        )
                        .on_hover_cursor(CursorIcon::PointingHand);
                    let hover_t = ui.ctx().animate_bool_with_time_and_easing(
                        ui.make_persistent_id(("ytm_row_h", &item.video_id)),
                        body_resp.hovered(),
                        0.15,
                        egui::emath::easing::cubic_out,
                    );

                    let painter = ui.painter();
                    if is_current {
                        if bloom.is_on() {
                            paint_gaussian_bloom(
                                painter,
                                bloom.tex,
                                row_rect,
                                accent,
                                bloom.strength * 0.25,
                            );
                        }
                        painter.rect_filled(
                            row_rect,
                            CornerRadius::same(10),
                            Color32::from_rgba_unmultiplied(
                                (accent.r() as f32 * 0.22) as u8,
                                (accent.g() as f32 * 0.22) as u8,
                                (accent.b() as f32 * 0.22) as u8,
                                200,
                            ),
                        );
                        painter.rect_stroke(
                            row_rect,
                            CornerRadius::same(10),
                            Stroke::new(
                                1.0_f32,
                                Color32::from_rgba_unmultiplied(
                                    accent.r(),
                                    accent.g(),
                                    accent.b(),
                                    70,
                                ),
                            ),
                            egui::StrokeKind::Inside,
                        );
                    } else if hover_t > 0.01 {
                        painter.rect_filled(
                            row_rect,
                            CornerRadius::same(9),
                            Color32::from_rgba_unmultiplied(255, 255, 255, (hover_t * 15.0) as u8),
                        );
                    }

                    let mut left_x = body_rect.left() + 8.0;
                    let tag_cy = body_rect.center().y;

                    if is_current {
                        paint_icon(
                            painter,
                            Pos2::new(left_x + 7.0, tag_cy),
                            11.5,
                            if is_audio_playing {
                                Icon::Play
                            } else {
                                Icon::Pause
                            },
                            accent,
                        );
                    } else {
                        painter.text(
                            Pos2::new(left_x + 7.0, tag_cy),
                            Align2::CENTER_CENTER,
                            format!("{:02}", idx + 1),
                            FontId::monospace(10.5),
                            TEXT_DIM,
                        );
                    }
                    left_x += 24.0;

                    if show_covers {
                        let cov_sz = (row_rect.height() - 6.0).clamp(20.0, 44.0);
                        let cov_rect = Rect::from_min_size(
                            Pos2::new(left_x, tag_cy - cov_sz * 0.5),
                            Vec2::splat(cov_sz),
                        );
                        if let Some(cached) = self.tile_thumbs.get(&vpath) {
                            if let Some(ref tex) = cached {
                                paint_rounded_uv_image(
                                    painter,
                                    tex.id(),
                                    cov_rect,
                                    6.0,
                                    Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                                    PURE_WHITE,
                                );
                            } else {
                                paint_placeholder_cover_meta(
                                    painter,
                                    cov_rect,
                                    &item.title,
                                    &item.artist,
                                    "YouTube Music",
                                    6,
                                );
                            }
                        } else {
                            thumbs_to_request.push(item.to_track());
                            paint_placeholder_cover_meta(
                                painter,
                                cov_rect,
                                &item.title,
                                &item.artist,
                                "YouTube Music",
                                6,
                            );
                        }
                        left_x += cov_sz + 9.0;
                    }

                    let mut right_cursor = body_rect.right() - 4.0;
                    if prefs.show_duration_column && right_cursor > left_x + 80.0 {
                        let dur_str = format_time(item.duration_secs);
                        let g = painter.layout_no_wrap(
                            dur_str,
                            FontId::monospace(10.5),
                            stage_sec,
                        );
                        right_cursor -= g.size().x;
                        painter.galley(
                            Pos2::new(right_cursor, tag_cy - g.size().y * 0.5),
                            g,
                            stage_sec,
                        );
                        right_cursor -= 8.0;
                    }

                    if prefs.show_badges && right_cursor > left_x + 120.0 {
                        right_cursor = paint_inline_tag_rtl(
                            painter,
                            Pos2::new(right_cursor, tag_cy),
                            "YT",
                            accent,
                            false,
                        );
                    }

                    let text_clip = Rect::from_min_max(
                        Pos2::new(left_x, body_rect.top()),
                        Pos2::new((right_cursor - 6.0).max(left_x + 36.0), body_rect.bottom()),
                    );
                    let text_painter = ui.painter_at(text_clip);
                    let title_col = if is_current {
                        accent
                    } else {
                        lerp_color32(stage_pri, PURE_WHITE, hover_t * 0.35)
                    };

                    if dense_single_line {
                        text_painter.text(
                            Pos2::new(left_x, tag_cy),
                            Align2::LEFT_CENTER,
                            format!("{}  —  {}", item.title, item.artist),
                            FontId::proportional(12.5),
                            title_col,
                        );
                    } else {
                        let title_sz = if compact { 13.0 } else { 14.0 };
                        let sub_sz = if compact { 10.5 } else { 11.5 };
                        text_painter.text(
                            Pos2::new(left_x, body_rect.top() + if compact { 3.0 } else { 4.5 }),
                            Align2::LEFT_TOP,
                            &item.title,
                            FontId::proportional(title_sz),
                            title_col,
                        );
                        let sub = if item.album.is_empty() {
                            item.artist.clone()
                        } else {
                            format!("{} • {}", item.artist, item.album)
                        };
                        text_painter.text(
                            Pos2::new(
                                left_x,
                                body_rect.bottom() - if compact { 3.0 } else { 4.5 },
                            ),
                            Align2::LEFT_BOTTOM,
                            sub,
                            FontId::proportional(sub_sz),
                            stage_sec,
                        );
                    }

                    if body_resp.clicked() {
                        play_req = Some(vpath.clone());
                    }

                    let is_fav_row = favs_snap.contains(&vpath);
                    body_resp.context_menu(|ui| {
                        if ui.button(tr.ctx_play).clicked() {
                            play_req = Some(vpath.clone());
                            ui.close_menu();
                        }
                        if ui.button(tr.ctx_play_next).clicked() {
                            play_next_req = Some(vpath.clone());
                            ui.close_menu();
                        }
                        if ui.button(tr.ctx_add_to_queue).clicked() {
                            add_queue_req = Some(vpath.clone());
                            ui.close_menu();
                        }
                        ui.separator();
                        draw_stream_save_menu_items(
                            ui,
                            tr,
                            is_fav_row,
                            &playlists_snap,
                            &vpath,
                            &item.album,
                            &item.artist,
                            &mut fav_req,
                            &mut save_track_req,
                            &mut save_album_req,
                        );
                        ui.separator();
                        if ui.button(tr.stream_ctx_open_browser).clicked() {
                            open_browser_vid = Some(item.video_id.clone());
                            ui.close_menu();
                        }
                    });

                    let plus_resp = ui
                        .interact(
                            plus_rect,
                            ui.id().with(("ytm_row_plus", &item.video_id)),
                            Sense::click(),
                        )
                        .on_hover_cursor(CursorIcon::PointingHand);
                    let plus_hov = ui.ctx().animate_bool_with_time_and_easing(
                        ui.make_persistent_id(("ytm_row_ph", &item.video_id)),
                        plus_resp.hovered(),
                        0.15,
                        egui::emath::easing::cubic_out,
                    );
                    let plus_vis = (hover_t * 0.75 + plus_hov * 0.9 + 0.22).clamp(0.0, 1.0);
                    if plus_hov > 0.02 {
                        ui.painter().circle_filled(
                            plus_rect.center(),
                            11.0,
                            Color32::from_rgba_unmultiplied(255, 255, 255, (plus_hov * 26.0) as u8),
                        );
                    }
                    paint_icon(
                        ui.painter(),
                        plus_rect.center(),
                        11.5,
                        Icon::Plus,
                        Color32::from_rgba_unmultiplied(220, 220, 230, (plus_vis * 215.0) as u8),
                    );
                    let popup_id = ui.make_persistent_id(("ytm_q_popup", &item.video_id));
                    if plus_resp.clicked() {
                        emit_ui_sfx(ui.ctx(), UiSoundKind::SoftTap);
                        ui.memory_mut(|mem| mem.toggle_popup(popup_id));
                    }
                    egui::popup::popup_below_widget(
                        ui,
                        popup_id,
                        &plus_resp,
                        egui::PopupCloseBehavior::CloseOnClickOutside,
                        |ui| {
                            ui.set_min_width(170.0);
                            if ui.button(tr.ctx_play_next).clicked() {
                                play_next_req = Some(vpath.clone());
                                ui.memory_mut(|m| m.close_popup());
                            }
                            if ui.button(tr.ctx_add_to_queue).clicked() {
                                add_queue_req = Some(vpath.clone());
                                ui.memory_mut(|m| m.close_popup());
                            }
                            ui.separator();
                            draw_stream_save_menu_items(
                                ui,
                                tr,
                                is_fav_row,
                                &playlists_snap,
                                &vpath,
                                &item.album,
                                &item.artist,
                                &mut fav_req,
                                &mut save_track_req,
                                &mut save_album_req,
                            );
                            ui.separator();
                            if ui.button(tr.stream_ctx_open_browser).clicked() {
                                open_browser_vid = Some(item.video_id.clone());
                                ui.memory_mut(|m| m.close_popup());
                            }
                        },
                    );
                }
            });

        for t in thumbs_to_request {
            self.request_track_thumb(&t, ctx);
        }

        let near_bottom = scroll_out.content_size.y > scroll_out.inner_rect.height() + 20.0
            && scroll_out.state.offset.y + scroll_out.inner_rect.height()
                >= scroll_out.content_size.y - 200.0;
        if (load_more_clicked || near_bottom)
            && !self.ytm_loading
            && !self.ytm_loading_more
            && self.ytm_has_more
        {
            self.spawn_ytmusic_load_more(ctx);
        }

        if let Some(vid) = open_browser_vid {
            updater::open_external_url(&format!("https://music.youtube.com/watch?v={vid}"));
        }
        if let Some(p) = fav_req {
            self.toggle_favorite_path(&p);
        }
        if let Some((pl_opt, p)) = save_track_req {
            if let Some(yt) = self.ytm_tracks.iter().find(|y| y.virtual_path() == p).cloned() {
                self.save_stream_tracks_to_playlist(
                    pl_opt,
                    vec![(yt.to_track(), yt.thumbnail_url)],
                    tr.toast_added_to_playlist,
                    ctx,
                );
            }
        }
        if let Some((pl_opt, alb, art)) = save_album_req {
            let feed_matches: Vec<(Track, Option<String>)> = self
                .ytm_tracks
                .iter()
                .filter(|y| y.album.trim().eq_ignore_ascii_case(alb.trim()))
                .map(|y| (y.to_track(), y.thumbnail_url.clone()))
                .collect();
            self.save_stream_album_to_playlist(
                pl_opt,
                "ytm://",
                "YouTube Music",
                alb,
                art,
                feed_matches,
                ctx,
            );
        }
        if play_req.is_some() || play_next_req.is_some() || add_queue_req.is_some() {
            let vis_tracks: Vec<Track> =
                self.ytm_tracks.iter().map(YtMusicTrack::to_track).collect();
            if let Some(p) = play_next_req {
                self.enqueue_track(p, true, &vis_tracks, ctx);
            }
            if let Some(p) = add_queue_req {
                self.enqueue_track(p, false, &vis_tracks, ctx);
            }
            if let Some(p) = play_req {
                let q: Vec<PathBuf> = vis_tracks.iter().map(|t| t.path.clone()).collect();
                self.play_track_from_queue(&p, q, Some(ctx), 1.0);
            }
        }
    }

    fn draw_ytm_tiles_view(&mut self, ui: &mut Ui, ctx: &Context, compact: bool) {
        let tr = self.config.language.tr();
        let prefs = self.config.ui_prefs.clone();
        let accent = self.current_accent();
        let bloom = self.current_bloom();
        let (stage_pri, stage_sec, _) = self.stage_ink_colors();
        let cur_path = self.current_track.as_ref().map(|t| t.path.clone());
        let is_audio_playing = self.audio.telemetry.is_playing();

        let avail_w = (ui.available_width() - 8.0).max(200.0);
        let target_w =
            (if compact { 142.0_f32 } else { 174.0_f32 }) * prefs.row_scale.clamp(0.80, 1.35);
        let gap = if compact { 10.0_f32 } else { 14.0_f32 };
        let cols = ((avail_w + gap) / (target_w + gap)).floor().max(2.0) as usize;
        let tile_w = ((avail_w - gap * ((cols - 1) as f32)) / (cols as f32)).max(100.0);
        let tile_h = tile_w + if compact { 44.0 } else { 52.0 };

        let track_count = self.ytm_tracks.len();
        let grid_rows = track_count.div_ceil(cols);
        let show_footer =
            self.ytm_loading_more || self.ytm_has_more || track_count >= ytmusic::YTM_PAGE_SIZE;
        let total_rows = grid_rows + usize::from(show_footer);

        let mut play_req: Option<PathBuf> = None;
        let mut play_next_req: Option<PathBuf> = None;
        let mut add_queue_req: Option<PathBuf> = None;
        let mut fav_req: Option<PathBuf> = None;
        let mut save_track_req: Option<(Option<String>, PathBuf)> = None;
        let mut save_album_req: Option<(Option<String>, String, String)> = None;
        let mut open_browser_vid: Option<String> = None;
        let mut load_more_clicked = false;
        let mut thumbs_to_request: Vec<Track> = Vec::new();
        let playlists_snap = self.config.playlists.clone();
        let favs_snap = self.config.favorites.clone();

        let scroll_out = ScrollArea::vertical()
            .id_salt("ytm_tiles_scroll")
            .auto_shrink([false, false])
            .show_rows(ui, tile_h + gap, total_rows, |ui, row_range| {
                for row_idx in row_range {
                    if row_idx >= grid_rows {
                        let (footer_rect, _) = ui.allocate_exact_size(
                            Vec2::new(ui.available_width().max(180.0), 46.0),
                            Sense::hover(),
                        );
                        if self.draw_ytm_pagination_footer(
                            ui,
                            footer_rect,
                            accent,
                            stage_sec,
                            bloom,
                        ) {
                            load_more_clicked = true;
                        }
                        continue;
                    }

                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = gap;
                        for col_idx in 0..cols {
                            let idx = row_idx * cols + col_idx;
                            if idx >= track_count {
                                break;
                            }
                            let item = &self.ytm_tracks[idx];
                            let vpath = item.virtual_path();
                            let is_current = cur_path.as_ref() == Some(&vpath);

                            if !self.tile_thumbs.contains_key(&vpath) {
                                thumbs_to_request.push(item.to_track());
                            }

                            let (card_rect, card_resp) = ui.allocate_exact_size(
                                Vec2::new(tile_w, tile_h),
                                Sense::click(),
                            );
                            let card_resp = card_resp.on_hover_cursor(CursorIcon::PointingHand);
                            let hover_t = ui.ctx().animate_bool_with_time_and_easing(
                                ui.make_persistent_id(("ytm_tile_h", &item.video_id)),
                                card_resp.hovered(),
                                0.18,
                                egui::emath::easing::cubic_out,
                            );

                            let draw_rect = card_rect.expand(hover_t * 2.0);
                            let painter = ui.painter();

                            if bloom.is_on() && (is_current || hover_t > 0.05) {
                                paint_gaussian_bloom(
                                    painter,
                                    bloom.tex,
                                    draw_rect,
                                    accent,
                                    bloom.strength
                                        * if is_current {
                                            0.38 + hover_t * 0.20
                                        } else {
                                            hover_t * 0.24
                                        },
                                );
                            }

                            let card_bg = if is_current {
                                Color32::from_rgba_unmultiplied(
                                    accent.r(),
                                    accent.g(),
                                    accent.b(),
                                    34,
                                )
                            } else {
                                Color32::from_rgba_unmultiplied(
                                    22,
                                    22,
                                    27,
                                    (190.0 + hover_t * 45.0) as u8,
                                )
                            };
                            painter.rect_filled(draw_rect, CornerRadius::same(14), card_bg);
                            painter.rect_stroke(
                                draw_rect,
                                CornerRadius::same(14),
                                Stroke::new(
                                    1.0_f32,
                                    if is_current {
                                        Color32::from_rgba_unmultiplied(
                                            accent.r(),
                                            accent.g(),
                                            accent.b(),
                                            135,
                                        )
                                    } else {
                                        BORDER_SUBTLE
                                    },
                                ),
                                egui::StrokeKind::Inside,
                            );

                            let art_pad = 7.0;
                            let art_side = tile_w - art_pad * 2.0;
                            let art_rect = Rect::from_min_size(
                                Pos2::new(card_rect.left() + art_pad, card_rect.top() + art_pad),
                                Vec2::splat(art_side),
                            );

                            if let Some(Some(ref tex)) = self.tile_thumbs.get(&vpath) {
                                paint_rounded_uv_image(
                                    painter,
                                    tex.id(),
                                    art_rect,
                                    10.0,
                                    Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                                    PURE_WHITE,
                                );
                            } else {
                                paint_placeholder_cover_meta(
                                    painter,
                                    art_rect,
                                    &item.title,
                                    &item.artist,
                                    "YouTube Music",
                                    10,
                                );
                            }

                            if item.duration_secs > 0.0 {
                                let dur_str = format_time(item.duration_secs);
                                let dg = painter.layout_no_wrap(
                                    dur_str,
                                    FontId::monospace(10.0),
                                    PEARL_WHITE,
                                );
                                let badge_w = dg.size().x + 10.0;
                                let badge_rect = Rect::from_min_size(
                                    Pos2::new(art_rect.right() - badge_w - 6.0, art_rect.top() + 6.0),
                                    Vec2::new(badge_w, 17.0),
                                );
                                painter.rect_filled(
                                    badge_rect,
                                    CornerRadius::same(6),
                                    Color32::from_rgba_unmultiplied(10, 10, 14, 175),
                                );
                                painter.galley(
                                    Pos2::new(
                                        badge_rect.left() + 5.0,
                                        badge_rect.center().y - dg.size().y * 0.5,
                                    ),
                                    dg,
                                    PEARL_WHITE,
                                );
                            }

                            let plus_rect = Rect::from_center_size(
                                Pos2::new(art_rect.left() + 14.0, art_rect.top() + 14.0),
                                Vec2::splat(22.0),
                            );
                            let plus_resp = ui
                                .interact(
                                    plus_rect,
                                    ui.id().with(("ytm_tile_plus", &item.video_id)),
                                    Sense::click(),
                                )
                                .on_hover_cursor(CursorIcon::PointingHand);
                            if hover_t > 0.05 || plus_resp.hovered() {
                                painter.circle_filled(
                                    plus_rect.center(),
                                    10.5,
                                    Color32::from_rgba_unmultiplied(10, 10, 12, 175),
                                );
                                paint_icon(
                                    painter,
                                    plus_rect.center(),
                                    11.0,
                                    Icon::Plus,
                                    if plus_resp.hovered() {
                                        accent
                                    } else {
                                        PEARL_WHITE
                                    },
                                );
                            }
                            if plus_resp.clicked() {
                                add_queue_req = Some(vpath.clone());
                            } else if card_resp.clicked() {
                                play_req = Some(vpath.clone());
                            }

                            if hover_t > 0.04 || is_current {
                                let play_c =
                                    Pos2::new(art_rect.right() - 18.0, art_rect.bottom() - 18.0);
                                let a = ((if is_current { 0.95 } else { hover_t }) * 240.0) as u8;
                                painter.circle_filled(
                                    play_c,
                                    14.0,
                                    Color32::from_rgba_unmultiplied(
                                        accent.r(),
                                        accent.g(),
                                        accent.b(),
                                        a,
                                    ),
                                );
                                let ic = if is_current && is_audio_playing {
                                    Icon::Pause
                                } else {
                                    Icon::Play
                                };
                                paint_icon(painter, play_c, 12.0, ic, contrast_fg(accent));
                            }

                            let txt_clip = Rect::from_min_max(
                                Pos2::new(card_rect.left() + 8.0, art_rect.bottom() + 4.0),
                                Pos2::new(card_rect.right() - 8.0, card_rect.bottom() - 4.0),
                            );
                            let tp = ui.painter_at(txt_clip);
                            tp.text(
                                Pos2::new(txt_clip.left(), txt_clip.top() + 1.0),
                                Align2::LEFT_TOP,
                                &item.title,
                                FontId::proportional(if compact { 12.0 } else { 13.0 }),
                                if is_current { accent } else { stage_pri },
                            );
                            tp.text(
                                Pos2::new(txt_clip.left(), txt_clip.bottom() - 2.0),
                                Align2::LEFT_BOTTOM,
                                &item.artist,
                                FontId::proportional(if compact { 10.5 } else { 11.0 }),
                                stage_sec,
                            );

                            let is_fav_tile = favs_snap.contains(&vpath);
                            card_resp.context_menu(|ui| {
                                if ui.button(tr.ctx_play).clicked() {
                                    play_req = Some(vpath.clone());
                                    ui.close_menu();
                                }
                                if ui.button(tr.ctx_play_next).clicked() {
                                    play_next_req = Some(vpath.clone());
                                    ui.close_menu();
                                }
                                if ui.button(tr.ctx_add_to_queue).clicked() {
                                    add_queue_req = Some(vpath.clone());
                                    ui.close_menu();
                                }
                                ui.separator();
                                draw_stream_save_menu_items(
                                    ui,
                                    tr,
                                    is_fav_tile,
                                    &playlists_snap,
                                    &vpath,
                                    &item.album,
                                    &item.artist,
                                    &mut fav_req,
                                    &mut save_track_req,
                                    &mut save_album_req,
                                );
                                ui.separator();
                                if ui.button(tr.stream_ctx_open_browser).clicked() {
                                    open_browser_vid = Some(item.video_id.clone());
                                    ui.close_menu();
                                }
                            });
                        }
                    });
                }
            });

        for t in thumbs_to_request {
            self.request_track_thumb(&t, ctx);
        }

        let near_bottom = scroll_out.content_size.y > scroll_out.inner_rect.height() + 20.0
            && scroll_out.state.offset.y + scroll_out.inner_rect.height()
                >= scroll_out.content_size.y - 220.0;
        if (load_more_clicked || near_bottom)
            && !self.ytm_loading
            && !self.ytm_loading_more
            && self.ytm_has_more
        {
            self.spawn_ytmusic_load_more(ctx);
        }

        if let Some(vid) = open_browser_vid {
            updater::open_external_url(&format!("https://music.youtube.com/watch?v={vid}"));
        }
        if let Some(p) = fav_req {
            self.toggle_favorite_path(&p);
        }
        if let Some((pl_opt, p)) = save_track_req {
            if let Some(yt) = self.ytm_tracks.iter().find(|y| y.virtual_path() == p).cloned() {
                self.save_stream_tracks_to_playlist(
                    pl_opt,
                    vec![(yt.to_track(), yt.thumbnail_url)],
                    tr.toast_added_to_playlist,
                    ctx,
                );
            }
        }
        if let Some((pl_opt, alb, art)) = save_album_req {
            let feed_matches: Vec<(Track, Option<String>)> = self
                .ytm_tracks
                .iter()
                .filter(|y| y.album.trim().eq_ignore_ascii_case(alb.trim()))
                .map(|y| (y.to_track(), y.thumbnail_url.clone()))
                .collect();
            self.save_stream_album_to_playlist(
                pl_opt,
                "ytm://",
                "YouTube Music",
                alb,
                art,
                feed_matches,
                ctx,
            );
        }
        if play_req.is_some() || play_next_req.is_some() || add_queue_req.is_some() {
            let vis_tracks: Vec<Track> =
                self.ytm_tracks.iter().map(YtMusicTrack::to_track).collect();
            if let Some(p) = play_next_req {
                self.enqueue_track(p, true, &vis_tracks, ctx);
            }
            if let Some(p) = add_queue_req {
                self.enqueue_track(p, false, &vis_tracks, ctx);
            }
            if let Some(p) = play_req {
                let q: Vec<PathBuf> = vis_tracks.iter().map(|t| t.path.clone()).collect();
                self.play_track_from_queue(&p, q, Some(ctx), 1.0);
            }
        }
    }

    fn draw_spotify_stage(&mut self, ui: &mut Ui, ctx: &Context, compact: bool) {
        let tr = self.config.language.tr();
        let accent = Color32::from_rgb(30, 215, 96);
        let bloom = self.current_bloom();
        let blur_amt = self.current_blur_amt();
        let (stage_pri, stage_sec, _) = self.stage_ink_colors();
        let op = self.config.ui_prefs.panel_opacity.clamp(0.0, 1.0);
        let bar_alpha = (op * 208.0).round() as u8;

        self.spawn_stream_tools_check(Some(ctx));
        let (has_ytdlp, has_ffmpeg) = self.ytm_tools_checked.unwrap_or((true, true));

        let is_connected = self.config.spotify.is_connected();
        let is_pinned = self.config.is_sidebar_tab_visible(SidebarTabId::Spotify);
        let track_count = self.spotify_tracks.len();
        let is_playing_sp = self.audio.telemetry.is_playing()
            && self
                .current_track
                .as_ref()
                .and_then(|ct| spotify::is_spotify_virtual_path(&ct.path))
                .is_some();

        let mut search_trigger = false;
        let mut liked_trigger = false;
        let mut refresh_trigger = false;
        let mut open_hub_login = false;
        let mut toggle_pin = false;
        let mut play_all_clicked = false;
        let mut shuffle_clicked = false;

        ui.add_space(2.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;

            let (badge_r, _) = ui.allocate_exact_size(Vec2::splat(30.0), Sense::hover());
            ui.painter().circle_filled(
                badge_r.center(),
                15.0,
                Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 36),
            );
            paint_icon(ui.painter(), badge_r.center(), 16.0, Icon::Spotify, accent);

            ui.label(
                RichText::new("Spotify")
                    .size(if compact { 17.5 } else { 20.0 })
                    .strong()
                    .color(stage_pri),
            );

            if track_count > 0 {
                let count_txt = if self.spotify_has_more {
                    format!("{track_count}+ {}", tr.stream_tracks_word)
                } else {
                    format!("{track_count} {}", tr.stream_tracks_word)
                };
                egui::Frame::NONE
                    .fill(Color32::from_rgba_unmultiplied(24, 24, 30, bar_alpha))
                    .corner_radius(CornerRadius::same(9))
                    .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                    .inner_margin(Margin::symmetric(8, 3))
                    .show(ui, |ui| {
                        ui.label(RichText::new(count_txt).size(11.0).color(stage_sec));
                    });
            }

            let acc_lbl = if is_connected {
                self.config
                    .spotify
                    .connected_user
                    .clone()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| "Spotify".to_string())
            } else {
                tr.stream_auth_guest.to_string()
            };
            let acc_w = (acc_lbl.chars().count() as f32 * 7.2 + 22.0).clamp(64.0, 150.0);
            if soft_pill_button_accent(
                ui,
                "sp_view_acc",
                &acc_lbl,
                Vec2::new(acc_w, 26.0),
                is_connected,
                false,
                accent,
                BloomCtx::off(),
            )
            .on_hover_text("Spotify")
            .clicked()
            {
                open_hub_login = true;
            }

            if self.spotify_resolving_stream {
                ui.label(
                    RichText::new(tr.stream_spotify_resolving)
                        .size(11.5)
                        .color(accent),
                );
            } else if !has_ytdlp || !has_ffmpeg {
                ui.label(
                    RichText::new(tr.stream_missing_tools)
                        .size(11.5)
                        .color(Color32::from_rgb(240, 125, 125)),
                );
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;

                let pin_lbl = if compact {
                    if is_pinned {
                        "✓"
                    } else {
                        "+"
                    }
                } else if is_pinned {
                    tr.stream_btn_unpin_sidebar
                } else {
                    tr.stream_btn_pin_sidebar
                };
                let pin_w = if compact {
                    28.0
                } else {
                    (pin_lbl.chars().count() as f32 * 7.0 + 20.0).clamp(124.0, 178.0)
                };
                if soft_pill_button_accent(
                    ui,
                    "sp_view_pin",
                    pin_lbl,
                    Vec2::new(pin_w, 28.0),
                    is_pinned,
                    false,
                    accent,
                    BloomCtx::off(),
                )
                .clicked()
                {
                    toggle_pin = true;
                }

                let slot_w = if compact { 29.0_f32 } else { 32.0_f32 };
                let cap_h = 28.0_f32;
                let cap_w = slot_w * 3.0 + 6.0;
                let (vm_rect, _) =
                    ui.allocate_exact_size(Vec2::new(cap_w, cap_h), Sense::hover());
                let vm_target = match self.config.stream_view_mode {
                    LibraryViewMode::List => 0.0,
                    LibraryViewMode::Tiles => 1.0,
                    LibraryViewMode::Compact => 2.0,
                };
                self.stream_view_mode_spring.target = vm_target;

                ui.painter().rect_filled(
                    vm_rect,
                    CornerRadius::same(11),
                    Color32::from_rgba_unmultiplied(20, 20, 24, 195),
                );
                ui.painter().rect_stroke(
                    vm_rect,
                    CornerRadius::same(11),
                    Stroke::new(1.0_f32, BORDER_SUBTLE),
                    egui::StrokeKind::Inside,
                );
                let v_pos = self.stream_view_mode_spring.pos;
                let v_pill = Rect::from_min_size(
                    Pos2::new(vm_rect.left() + 3.0 + v_pos * slot_w, vm_rect.top() + 2.5),
                    Vec2::new(slot_w, cap_h - 5.0),
                );
                if bloom.is_on() {
                    paint_gaussian_bloom(
                        ui.painter(),
                        bloom.tex,
                        v_pill,
                        accent,
                        bloom.strength * 0.35,
                    );
                }
                draw_motion_blurred_rect(
                    ui.painter(),
                    v_pill,
                    9,
                    accent,
                    Stroke::NONE,
                    Vec2::new(self.stream_view_mode_spring.vel * slot_w, 0.0),
                    blur_amt,
                );
                let vm_modes = [
                    (LibraryViewMode::List, Icon::ViewList, tr.tip_view_list),
                    (LibraryViewMode::Tiles, Icon::ViewTiles, tr.tip_view_tiles),
                    (LibraryViewMode::Compact, Icon::ViewCompact, tr.tip_view_compact),
                ];
                let on_fg = contrast_fg(accent);
                for (i, (vm, ic, tip)) in vm_modes.into_iter().enumerate() {
                    let sr = Rect::from_min_size(
                        Pos2::new(vm_rect.left() + 3.0 + (i as f32) * slot_w, vm_rect.top()),
                        Vec2::new(slot_w, cap_h),
                    );
                    let r_resp = ui
                        .interact(sr, ui.id().with(("sp_vm", i)), Sense::click())
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_text(tip);
                    let dist = (v_pos - i as f32).abs().clamp(0.0, 1.0);
                    let off_c = if r_resp.hovered() {
                        PEARL_WHITE
                    } else {
                        TEXT_SECONDARY
                    };
                    paint_icon(
                        ui.painter(),
                        sr.center(),
                        13.5,
                        ic,
                        lerp_color32(on_fg, off_c, dist),
                    );
                    if r_resp.clicked() {
                        self.config.stream_view_mode = vm;
                        self.config.save();
                        emit_ui_sfx(ctx, UiSoundKind::SoftTap);
                    }
                }

                if self.config.stream_view_mode != LibraryViewMode::Tiles {
                    if soft_icon_button_accent(
                        ui,
                        "sp_cov_toggle",
                        Icon::Disc,
                        28.0,
                        13.5,
                        self.config.stream_show_covers,
                        false,
                        accent,
                        bloom,
                    )
                    .on_hover_text(tr.stream_tip_covers)
                    .clicked()
                    {
                        self.config.stream_show_covers = !self.config.stream_show_covers;
                        self.config.save();
                        emit_ui_sfx(ctx, UiSoundKind::SoftTap);
                    }
                }

                if track_count > 0 {
                    let save_all_resp = soft_icon_button_accent(
                        ui,
                        "sp_hero_save_all",
                        Icon::FolderPlus,
                        28.0,
                        13.5,
                        false,
                        false,
                        accent,
                        bloom,
                    )
                    .on_hover_text(tr.ctx_save_all_to_playlist);
                    let save_all_popup_id = ui.make_persistent_id("sp_save_all_popup");
                    if save_all_resp.clicked() {
                        emit_ui_sfx(ctx, UiSoundKind::SoftTap);
                        ui.memory_mut(|m| m.toggle_popup(save_all_popup_id));
                    }
                    let mut save_all_pick: Option<Option<String>> = None;
                    egui::popup::popup_below_widget(
                        ui,
                        save_all_popup_id,
                        &save_all_resp,
                        egui::PopupCloseBehavior::CloseOnClickOutside,
                        |ui| {
                            ui.set_min_width(175.0);
                            draw_playlist_picker_submenu(
                                ui,
                                &self.config.playlists,
                                tr.ctx_new_playlist_with_track,
                                &mut save_all_pick,
                            );
                        },
                    );
                    if let Some(pl_opt) = save_all_pick {
                        let items: Vec<(Track, Option<String>)> = self
                            .spotify_tracks
                            .iter()
                            .map(|sp| (sp.to_track(), sp.cover_url.clone()))
                            .collect();
                        self.save_stream_tracks_to_playlist(
                            pl_opt,
                            items,
                            tr.toast_tracks_saved,
                            ctx,
                        );
                    }

                    if soft_icon_button_accent(
                        ui,
                        "sp_hero_shuffle",
                        Icon::Shuffle,
                        28.0,
                        13.5,
                        self.config.shuffle,
                        false,
                        accent,
                        bloom,
                    )
                    .on_hover_text(tr.tip_shuffle)
                    .clicked()
                    {
                        shuffle_clicked = true;
                    }

                    if soft_icon_button_accent(
                        ui,
                        "sp_hero_play",
                        if is_playing_sp {
                            Icon::Pause
                        } else {
                            Icon::Play
                        },
                        30.0,
                        14.0,
                        true,
                        true,
                        accent,
                        bloom,
                    )
                    .on_hover_text(tr.stream_btn_play_all)
                    .clicked()
                    {
                        play_all_clicked = true;
                    }
                }
            });
        });

        ui.add_space(8.0);

        let liked_active = self.spotify_feed_source == SpotifyFeedSource::LikedSongs;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;

            let liked_w = if compact { 92.0 } else { 108.0 };
            if soft_pill_button_accent(
                ui,
                "sp_liked_btn",
                tr.stream_btn_liked,
                Vec2::new(liked_w, 30.0),
                liked_active,
                liked_active,
                accent,
                bloom,
            )
            .clicked()
            {
                liked_trigger = true;
            }

            let has_feed = self.spotify_feed_source != SpotifyFeedSource::None;
            if has_feed
                && soft_icon_button_accent(
                    ui,
                    "sp_refresh_btn",
                    Icon::Refresh,
                    30.0,
                    13.5,
                    false,
                    false,
                    accent,
                    BloomCtx::off(),
                )
                .on_hover_text(tr.stream_btn_refresh)
                .clicked()
            {
                refresh_trigger = true;
            }

            let search_btn_w = if compact { 72.0 } else { 86.0 };
            let input_w = (ui.available_width() - search_btn_w - 8.0).max(120.0);
            let mut enter_pressed = false;
            egui::Frame::NONE
                .fill(Color32::from_rgba_unmultiplied(18, 18, 24, bar_alpha))
                .corner_radius(CornerRadius::same(11))
                .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                .inner_margin(Margin::symmetric(10, 4))
                .show(ui, |ui| {
                    ui.set_width((input_w - 20.0).max(80.0));
                    ui.set_height(22.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        let (ic_r, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                        paint_icon(ui.painter(), ic_r.center(), 13.0, Icon::Search, stage_sec);

                        let has_clear = !self.spotify_search_query.is_empty();
                        let edit_w =
                            (ui.available_width() - if has_clear { 22.0 } else { 2.0 }).max(60.0);
                        let te = ui.add_sized(
                            Vec2::new(edit_w, 20.0),
                            egui::TextEdit::singleline(&mut self.spotify_search_query)
                                .frame(false)
                                .hint_text(tr.stream_spotify_search_hint),
                        );
                        if te.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                            enter_pressed = true;
                        }
                        if has_clear {
                            let (cl_r, cl_resp) =
                                ui.allocate_exact_size(Vec2::splat(18.0), Sense::click());
                            let cl_resp = cl_resp.on_hover_cursor(CursorIcon::PointingHand);
                            paint_icon(
                                ui.painter(),
                                cl_r.center(),
                                10.5,
                                Icon::Close,
                                if cl_resp.hovered() {
                                    PEARL_WHITE
                                } else {
                                    stage_sec
                                },
                            );
                            if cl_resp.clicked() {
                                self.spotify_search_query.clear();
                            }
                        }
                    });
                });
            if enter_pressed {
                search_trigger = true;
            }

            if soft_pill_button_accent(
                ui,
                "sp_search_btn",
                tr.stream_btn_search,
                Vec2::new(search_btn_w, 30.0),
                true,
                true,
                accent,
                bloom,
            )
            .clicked()
            {
                search_trigger = true;
            }
        });

        if self.spotify_loading {
            ui.add_space(6.0);
            ui.label(RichText::new(tr.stream_loading).size(12.0).color(accent));
        } else if let Some((ref msg, is_err)) = self.spotify_status {
            ui.add_space(6.0);
            ui.label(
                RichText::new(msg)
                    .size(12.0)
                    .color(if is_err {
                        Color32::from_rgb(240, 125, 125)
                    } else {
                        stage_sec
                    }),
            );
        }

        ui.add_space(8.0);

        if self.spotify_tracks.is_empty() && !self.spotify_loading {
            ui.vertical_centered(|ui| {
                ui.add_space(ui.available_height() * 0.28);
                paint_icon(
                    ui.painter(),
                    ui.cursor().min + Vec2::new(0.0, -16.0),
                    28.0,
                    Icon::Spotify,
                    Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 150),
                );
                ui.add_space(8.0);
                ui.label(
                    RichText::new(tr.stream_spotify_empty_hint)
                        .size(13.5)
                        .color(stage_sec),
                );
            });
        } else {
            match self.config.stream_view_mode {
                LibraryViewMode::Tiles => self.draw_spotify_tiles_view(ui, ctx, compact),
                LibraryViewMode::List => self.draw_spotify_rows_view(ui, ctx, compact, false),
                LibraryViewMode::Compact => self.draw_spotify_rows_view(ui, ctx, true, true),
            }
        }

        if toggle_pin {
            self.config
                .set_sidebar_tab_visible(SidebarTabId::Spotify, !is_pinned);
            emit_ui_sfx(ctx, UiSoundKind::ToggleOn);
        }
        if open_hub_login {
            self.spotify_setup_open = true;
            self.switch_center_mode(CenterMode::Streaming);
            emit_ui_sfx(ctx, UiSoundKind::TabSwitch);
        }
        if search_trigger {
            let q = self.spotify_search_query.trim().to_string();
            if !q.is_empty() {
                self.spawn_spotify_search(q, ctx);
            }
        }
        if liked_trigger {
            if !is_connected {
                self.spotify_setup_open = true;
                self.switch_center_mode(CenterMode::Streaming);
            } else {
                self.spawn_spotify_liked(ctx);
            }
        }
        if refresh_trigger {
            match self.spotify_feed_source.clone() {
                SpotifyFeedSource::LikedSongs => self.spawn_spotify_liked(ctx),
                SpotifyFeedSource::Search(q) => self.spawn_spotify_search(q, ctx),
                SpotifyFeedSource::EntityUrl(kind, id) => {
                    self.spawn_spotify_search(format!("https://open.spotify.com/{kind}/{id}"), ctx);
                }
                SpotifyFeedSource::None => {}
            }
        }
        if play_all_clicked && !self.spotify_tracks.is_empty() {
            if is_playing_sp {
                self.audio.toggle_pause();
            } else if let Some(ref ct) = self.current_track.clone() {
                if spotify::is_spotify_virtual_path(&ct.path).is_some() {
                    self.audio.toggle_pause();
                } else {
                    let q: Vec<PathBuf> = self
                        .spotify_tracks
                        .iter()
                        .map(SpotifyTrack::virtual_path)
                        .collect();
                    if let Some(first) = q.first().cloned() {
                        self.play_track_from_queue(&first, q, Some(ctx), 1.0);
                    }
                }
            } else {
                let q: Vec<PathBuf> = self
                    .spotify_tracks
                    .iter()
                    .map(SpotifyTrack::virtual_path)
                    .collect();
                if let Some(first) = q.first().cloned() {
                    self.play_track_from_queue(&first, q, Some(ctx), 1.0);
                }
            }
        }
        if shuffle_clicked {
            self.config.shuffle = !self.config.shuffle;
            self.config.save();
            let anchor = self.current_track.as_ref().map(|t| t.path.clone());
            self.rebuild_shuffle_order(anchor.as_ref());
            if self.config.shuffle && !self.spotify_tracks.is_empty() && !is_playing_sp {
                let pick_idx =
                    ((ctx.input(|i| i.time) * 997.0) as usize) % self.spotify_tracks.len();
                let q: Vec<PathBuf> = self
                    .spotify_tracks
                    .iter()
                    .map(SpotifyTrack::virtual_path)
                    .collect();
                let p = q[pick_idx].clone();
                self.play_track_from_queue(&p, q, Some(ctx), 1.0);
            }
        }
    }

    fn draw_spotify_pagination_footer(
        &self,
        ui: &mut Ui,
        rect: Rect,
        accent: Color32,
        stage_sec: Color32,
        bloom: BloomCtx,
    ) -> bool {
        let tr = self.config.language.tr();
        let mut load_more_clicked = false;
        if self.spotify_loading_more {
            let t = ui.input(|i| i.time) as f32;
            let pulse = 0.60 + 0.40 * (t * 4.2).sin().abs();
            let col = Color32::from_rgba_unmultiplied(
                accent.r(),
                accent.g(),
                accent.b(),
                (pulse * 255.0) as u8,
            );
            ui.painter().text(
                rect.center(),
                Align2::CENTER_CENTER,
                tr.stream_loading_more,
                FontId::proportional(12.5),
                col,
            );
        } else if self.spotify_has_more {
            let btn_w = 210.0_f32;
            let btn_h = 30.0_f32;
            let btn_rect = Rect::from_center_size(rect.center(), Vec2::new(btn_w, btn_h));
            let mut btn_ui = ui.new_child(egui::UiBuilder::new().max_rect(btn_rect));
            let lbl = format!(
                "{} (+{})",
                tr.stream_btn_load_more,
                spotify::SPOTIFY_PAGE_SIZE
            );
            if soft_pill_button_accent(
                &mut btn_ui,
                "sp_load_more_btn",
                &lbl,
                Vec2::new(btn_w, btn_h),
                false,
                false,
                accent,
                bloom,
            )
            .clicked()
            {
                load_more_clicked = true;
            }
        } else {
            let msg = format!("{} · {}", tr.stream_all_loaded, self.spotify_tracks.len());
            ui.painter().text(
                rect.center(),
                Align2::CENTER_CENTER,
                msg,
                FontId::proportional(11.5),
                stage_sec,
            );
        }
        load_more_clicked
    }

    fn draw_spotify_rows_view(
        &mut self,
        ui: &mut Ui,
        ctx: &Context,
        compact: bool,
        dense_single_line: bool,
    ) {
        let tr = self.config.language.tr();
        let prefs = self.config.ui_prefs.clone();
        let show_covers = self.config.stream_show_covers;
        let accent = Color32::from_rgb(30, 215, 96);
        let bloom = self.current_bloom();
        let (stage_pri, stage_sec, _) = self.stage_ink_colors();
        let cur_path = self.current_track.as_ref().map(|t| t.path.clone());
        let is_audio_playing = self.audio.telemetry.is_playing();

        let base_h = if dense_single_line {
            if show_covers { 34.0 } else { 28.0 }
        } else if compact {
            if show_covers { 40.0 } else { 36.0 }
        } else if show_covers {
            46.0
        } else {
            42.0
        };
        let row_h = (base_h * prefs.row_scale.clamp(0.80, 1.35)).max(24.0);

        let track_count = self.spotify_tracks.len();
        let show_footer = self.spotify_loading_more
            || self.spotify_has_more
            || track_count >= spotify::SPOTIFY_PAGE_SIZE;
        let total_rows = track_count + usize::from(show_footer);

        let mut play_req: Option<PathBuf> = None;
        let mut play_next_req: Option<PathBuf> = None;
        let mut add_queue_req: Option<PathBuf> = None;
        let mut fav_req: Option<PathBuf> = None;
        let mut save_track_req: Option<(Option<String>, PathBuf)> = None;
        let mut save_album_req: Option<(Option<String>, String, String)> = None;
        let mut open_browser_id: Option<String> = None;
        let mut load_more_clicked = false;
        let mut thumbs_to_request: Vec<Track> = Vec::new();
        let playlists_snap = self.config.playlists.clone();
        let favs_snap = self.config.favorites.clone();

        let scroll_out = ScrollArea::vertical()
            .id_salt(("sp_rows_scroll", dense_single_line))
            .auto_shrink([false, false])
            .show_rows(ui, row_h, total_rows, |ui, row_range| {
                for idx in row_range {
                    let full_w = ui.available_width().max(180.0);
                    if idx >= track_count {
                        let (footer_rect, _) =
                            ui.allocate_exact_size(Vec2::new(full_w, row_h), Sense::hover());
                        if self.draw_spotify_pagination_footer(
                            ui,
                            footer_rect,
                            accent,
                            stage_sec,
                            bloom,
                        ) {
                            load_more_clicked = true;
                        }
                        continue;
                    }

                    let item = &self.spotify_tracks[idx];
                    let vpath = item.virtual_path();
                    let is_current = cur_path.as_ref() == Some(&vpath);

                    let (row_rect, _) =
                        ui.allocate_exact_size(Vec2::new(full_w, row_h - 2.0), Sense::hover());
                    let plus_rect = Rect::from_center_size(
                        Pos2::new(row_rect.right() - 14.0, row_rect.center().y),
                        Vec2::splat(24.0),
                    );
                    let body_rect = Rect::from_min_max(
                        Pos2::new(row_rect.left() + 4.0, row_rect.top()),
                        Pos2::new(plus_rect.left() - 2.0, row_rect.bottom()),
                    );

                    let body_resp = ui
                        .interact(
                            body_rect,
                            ui.id().with(("sp_row_b", &item.id)),
                            Sense::click(),
                        )
                        .on_hover_cursor(CursorIcon::PointingHand);
                    let hover_t = ui.ctx().animate_bool_with_time_and_easing(
                        ui.make_persistent_id(("sp_row_h", &item.id)),
                        body_resp.hovered(),
                        0.15,
                        egui::emath::easing::cubic_out,
                    );

                    let painter = ui.painter();
                    if is_current {
                        if bloom.is_on() {
                            paint_gaussian_bloom(
                                painter,
                                bloom.tex,
                                row_rect,
                                accent,
                                bloom.strength * 0.25,
                            );
                        }
                        painter.rect_filled(
                            row_rect,
                            CornerRadius::same(10),
                            Color32::from_rgba_unmultiplied(
                                (accent.r() as f32 * 0.22) as u8,
                                (accent.g() as f32 * 0.22) as u8,
                                (accent.b() as f32 * 0.22) as u8,
                                200,
                            ),
                        );
                        painter.rect_stroke(
                            row_rect,
                            CornerRadius::same(10),
                            Stroke::new(
                                1.0_f32,
                                Color32::from_rgba_unmultiplied(
                                    accent.r(),
                                    accent.g(),
                                    accent.b(),
                                    70,
                                ),
                            ),
                            egui::StrokeKind::Inside,
                        );
                    } else if hover_t > 0.01 {
                        painter.rect_filled(
                            row_rect,
                            CornerRadius::same(9),
                            Color32::from_rgba_unmultiplied(255, 255, 255, (hover_t * 15.0) as u8),
                        );
                    }

                    let mut left_x = body_rect.left() + 8.0;
                    let tag_cy = body_rect.center().y;

                    if is_current {
                        paint_icon(
                            painter,
                            Pos2::new(left_x + 7.0, tag_cy),
                            11.5,
                            if is_audio_playing {
                                Icon::Play
                            } else {
                                Icon::Pause
                            },
                            accent,
                        );
                    } else {
                        painter.text(
                            Pos2::new(left_x + 7.0, tag_cy),
                            Align2::CENTER_CENTER,
                            format!("{:02}", idx + 1),
                            FontId::monospace(10.5),
                            TEXT_DIM,
                        );
                    }
                    left_x += 24.0;

                    if show_covers {
                        let cov_sz = (row_rect.height() - 6.0).clamp(20.0, 44.0);
                        let cov_rect = Rect::from_min_size(
                            Pos2::new(left_x, tag_cy - cov_sz * 0.5),
                            Vec2::splat(cov_sz),
                        );
                        if let Some(cached) = self.tile_thumbs.get(&vpath) {
                            if let Some(ref tex) = cached {
                                paint_rounded_uv_image(
                                    painter,
                                    tex.id(),
                                    cov_rect,
                                    6.0,
                                    Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                                    PURE_WHITE,
                                );
                            } else {
                                paint_placeholder_cover_meta(
                                    painter,
                                    cov_rect,
                                    &item.title,
                                    &item.artist,
                                    "Spotify",
                                    6,
                                );
                            }
                        } else {
                            if item.cover_url.is_some() {
                                thumbs_to_request.push(item.to_track());
                            }
                            paint_placeholder_cover_meta(
                                painter,
                                cov_rect,
                                &item.title,
                                &item.artist,
                                "Spotify",
                                6,
                            );
                        }
                        left_x += cov_sz + 9.0;
                    }

                    let mut right_cursor = body_rect.right() - 4.0;
                    if prefs.show_duration_column && right_cursor > left_x + 80.0 {
                        let dur_str = format_time(item.duration_secs);
                        let g = painter.layout_no_wrap(
                            dur_str,
                            FontId::monospace(10.5),
                            stage_sec,
                        );
                        right_cursor -= g.size().x;
                        painter.galley(
                            Pos2::new(right_cursor, tag_cy - g.size().y * 0.5),
                            g,
                            stage_sec,
                        );
                        right_cursor -= 8.0;
                    }

                    if prefs.show_badges && right_cursor > left_x + 120.0 {
                        right_cursor = paint_inline_tag_rtl(
                            painter,
                            Pos2::new(right_cursor, tag_cy),
                            "SPOTIFY",
                            accent,
                            false,
                        );
                    }

                    let text_clip = Rect::from_min_max(
                        Pos2::new(left_x, body_rect.top()),
                        Pos2::new((right_cursor - 6.0).max(left_x + 36.0), body_rect.bottom()),
                    );
                    let text_painter = ui.painter_at(text_clip);
                    let title_col = if is_current {
                        accent
                    } else {
                        lerp_color32(stage_pri, PURE_WHITE, hover_t * 0.35)
                    };

                    if dense_single_line {
                        text_painter.text(
                            Pos2::new(left_x, tag_cy),
                            Align2::LEFT_CENTER,
                            format!("{}  —  {}", item.title, item.artist),
                            FontId::proportional(12.5),
                            title_col,
                        );
                    } else {
                        let title_sz = if compact { 13.0 } else { 14.0 };
                        let sub_sz = if compact { 10.5 } else { 11.5 };
                        text_painter.text(
                            Pos2::new(left_x, body_rect.top() + if compact { 3.0 } else { 4.5 }),
                            Align2::LEFT_TOP,
                            &item.title,
                            FontId::proportional(title_sz),
                            title_col,
                        );
                        let sub = if item.album.is_empty() {
                            item.artist.clone()
                        } else {
                            format!("{} • {}", item.artist, item.album)
                        };
                        text_painter.text(
                            Pos2::new(
                                left_x,
                                body_rect.bottom() - if compact { 3.0 } else { 4.5 },
                            ),
                            Align2::LEFT_BOTTOM,
                            sub,
                            FontId::proportional(sub_sz),
                            stage_sec,
                        );
                    }

                    if body_resp.clicked() {
                        play_req = Some(vpath.clone());
                    }

                    body_resp.context_menu(|ui| {
                        if ui.button(tr.ctx_play).clicked() {
                            play_req = Some(vpath.clone());
                            ui.close_menu();
                        }
                        if ui.button(tr.ctx_play_next).clicked() {
                            play_next_req = Some(vpath.clone());
                            ui.close_menu();
                        }
                        if ui.button(tr.ctx_add_to_queue).clicked() {
                            add_queue_req = Some(vpath.clone());
                            ui.close_menu();
                        }
                        ui.separator();
                        draw_stream_save_menu_items(
                            ui,
                            tr,
                            favs_snap.contains(&vpath),
                            &playlists_snap,
                            &vpath,
                            &item.album,
                            &item.artist,
                            &mut fav_req,
                            &mut save_track_req,
                            &mut save_album_req,
                        );
                        if !item.id.starts_with("it_") {
                            ui.separator();
                            if ui.button(tr.stream_spotify_ctx_open_browser).clicked() {
                                open_browser_id = Some(item.id.clone());
                                ui.close_menu();
                            }
                        }
                    });

                    let plus_resp = ui
                        .interact(
                            plus_rect,
                            ui.id().with(("sp_row_plus", &item.id)),
                            Sense::click(),
                        )
                        .on_hover_cursor(CursorIcon::PointingHand);
                    let plus_hov = ui.ctx().animate_bool_with_time_and_easing(
                        ui.make_persistent_id(("sp_row_ph", &item.id)),
                        plus_resp.hovered(),
                        0.15,
                        egui::emath::easing::cubic_out,
                    );
                    let plus_vis = (hover_t * 0.75 + plus_hov * 0.9 + 0.22).clamp(0.0, 1.0);
                    if plus_hov > 0.02 {
                        ui.painter().circle_filled(
                            plus_rect.center(),
                            11.0,
                            Color32::from_rgba_unmultiplied(255, 255, 255, (plus_hov * 26.0) as u8),
                        );
                    }
                    paint_icon(
                        ui.painter(),
                        plus_rect.center(),
                        11.5,
                        Icon::Plus,
                        Color32::from_rgba_unmultiplied(220, 220, 230, (plus_vis * 215.0) as u8),
                    );
                    let popup_id = ui.make_persistent_id(("sp_q_popup", &item.id));
                    if plus_resp.clicked() {
                        emit_ui_sfx(ui.ctx(), UiSoundKind::SoftTap);
                        ui.memory_mut(|mem| mem.toggle_popup(popup_id));
                    }
                    egui::popup::popup_below_widget(
                        ui,
                        popup_id,
                        &plus_resp,
                        egui::PopupCloseBehavior::CloseOnClickOutside,
                        |ui| {
                            ui.set_min_width(170.0);
                            if ui.button(tr.ctx_play_next).clicked() {
                                play_next_req = Some(vpath.clone());
                                ui.memory_mut(|m| m.close_popup());
                            }
                            if ui.button(tr.ctx_add_to_queue).clicked() {
                                add_queue_req = Some(vpath.clone());
                                ui.memory_mut(|m| m.close_popup());
                            }
                            ui.separator();
                            draw_stream_save_menu_items(
                                ui,
                                tr,
                                favs_snap.contains(&vpath),
                                &playlists_snap,
                                &vpath,
                                &item.album,
                                &item.artist,
                                &mut fav_req,
                                &mut save_track_req,
                                &mut save_album_req,
                            );
                            if !item.id.starts_with("it_") {
                                ui.separator();
                                if ui.button(tr.stream_spotify_ctx_open_browser).clicked() {
                                    open_browser_id = Some(item.id.clone());
                                    ui.memory_mut(|m| m.close_popup());
                                }
                            }
                        },
                    );
                }
            });

        for t in thumbs_to_request {
            self.request_track_thumb(&t, ctx);
        }

        let near_bottom = scroll_out.content_size.y > scroll_out.inner_rect.height() + 20.0
            && scroll_out.state.offset.y + scroll_out.inner_rect.height()
                >= scroll_out.content_size.y - 200.0;
        if (load_more_clicked || near_bottom)
            && !self.spotify_loading
            && !self.spotify_loading_more
            && self.spotify_has_more
        {
            self.spawn_spotify_load_more(ctx);
        }

        if let Some(id) = open_browser_id {
            updater::open_external_url(&format!("https://open.spotify.com/track/{id}"));
        }
        if let Some(p) = fav_req {
            self.toggle_favorite_path(&p);
        }
        if let Some((pl_opt, p)) = save_track_req {
            if let Some(sp) = self.spotify_tracks.iter().find(|s| s.virtual_path() == p).cloned() {
                self.save_stream_tracks_to_playlist(
                    pl_opt,
                    vec![(sp.to_track(), sp.cover_url)],
                    tr.toast_added_to_playlist,
                    ctx,
                );
            }
        }
        if let Some((pl_opt, alb, art)) = save_album_req {
            let feed_matches: Vec<(Track, Option<String>)> = self
                .spotify_tracks
                .iter()
                .filter(|s| s.album.trim().eq_ignore_ascii_case(alb.trim()))
                .map(|s| (s.to_track(), s.cover_url.clone()))
                .collect();
            self.save_stream_album_to_playlist(
                pl_opt,
                "spotify://",
                "Spotify",
                alb,
                art,
                feed_matches,
                ctx,
            );
        }
        if play_req.is_some() || play_next_req.is_some() || add_queue_req.is_some() {
            let vis_tracks: Vec<Track> =
                self.spotify_tracks.iter().map(SpotifyTrack::to_track).collect();
            if let Some(p) = play_next_req {
                self.enqueue_track(p, true, &vis_tracks, ctx);
            }
            if let Some(p) = add_queue_req {
                self.enqueue_track(p, false, &vis_tracks, ctx);
            }
            if let Some(p) = play_req {
                let q: Vec<PathBuf> = vis_tracks.iter().map(|t| t.path.clone()).collect();
                self.play_track_from_queue(&p, q, Some(ctx), 1.0);
            }
        }
    }

    fn draw_spotify_tiles_view(&mut self, ui: &mut Ui, ctx: &Context, compact: bool) {
        let tr = self.config.language.tr();
        let prefs = self.config.ui_prefs.clone();
        let accent = Color32::from_rgb(30, 215, 96);
        let bloom = self.current_bloom();
        let (stage_pri, stage_sec, _) = self.stage_ink_colors();
        let cur_path = self.current_track.as_ref().map(|t| t.path.clone());
        let is_audio_playing = self.audio.telemetry.is_playing();

        let avail_w = (ui.available_width() - 8.0).max(200.0);
        let target_w =
            (if compact { 142.0_f32 } else { 174.0_f32 }) * prefs.row_scale.clamp(0.80, 1.35);
        let gap = if compact { 10.0_f32 } else { 14.0_f32 };
        let cols = ((avail_w + gap) / (target_w + gap)).floor().max(2.0) as usize;
        let tile_w = ((avail_w - gap * ((cols - 1) as f32)) / (cols as f32)).max(100.0);
        let tile_h = tile_w + if compact { 44.0 } else { 52.0 };

        let track_count = self.spotify_tracks.len();
        let grid_rows = track_count.div_ceil(cols);
        let show_footer = self.spotify_loading_more
            || self.spotify_has_more
            || track_count >= spotify::SPOTIFY_PAGE_SIZE;
        let total_rows = grid_rows + usize::from(show_footer);

        let mut play_req: Option<PathBuf> = None;
        let mut play_next_req: Option<PathBuf> = None;
        let mut add_queue_req: Option<PathBuf> = None;
        let mut fav_req: Option<PathBuf> = None;
        let mut save_track_req: Option<(Option<String>, PathBuf)> = None;
        let mut save_album_req: Option<(Option<String>, String, String)> = None;
        let mut open_browser_id: Option<String> = None;
        let mut load_more_clicked = false;
        let mut thumbs_to_request: Vec<Track> = Vec::new();
        let playlists_snap = self.config.playlists.clone();
        let favs_snap = self.config.favorites.clone();

        let scroll_out = ScrollArea::vertical()
            .id_salt("sp_tiles_scroll")
            .auto_shrink([false, false])
            .show_rows(ui, tile_h + gap, total_rows, |ui, row_range| {
                for row_idx in row_range {
                    if row_idx >= grid_rows {
                        let (footer_rect, _) = ui.allocate_exact_size(
                            Vec2::new(ui.available_width().max(180.0), 46.0),
                            Sense::hover(),
                        );
                        if self.draw_spotify_pagination_footer(
                            ui,
                            footer_rect,
                            accent,
                            stage_sec,
                            bloom,
                        ) {
                            load_more_clicked = true;
                        }
                        continue;
                    }

                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = gap;
                        for col_idx in 0..cols {
                            let idx = row_idx * cols + col_idx;
                            if idx >= track_count {
                                break;
                            }
                            let item = &self.spotify_tracks[idx];
                            let vpath = item.virtual_path();
                            let is_current = cur_path.as_ref() == Some(&vpath);

                            if !self.tile_thumbs.contains_key(&vpath) && item.cover_url.is_some() {
                                thumbs_to_request.push(item.to_track());
                            }

                            let (card_rect, card_resp) = ui.allocate_exact_size(
                                Vec2::new(tile_w, tile_h),
                                Sense::click(),
                            );
                            let card_resp = card_resp.on_hover_cursor(CursorIcon::PointingHand);
                            let hover_t = ui.ctx().animate_bool_with_time_and_easing(
                                ui.make_persistent_id(("sp_tile_h", &item.id)),
                                card_resp.hovered(),
                                0.18,
                                egui::emath::easing::cubic_out,
                            );

                            let draw_rect = card_rect.expand(hover_t * 2.0);
                            let painter = ui.painter();

                            if bloom.is_on() && (is_current || hover_t > 0.05) {
                                paint_gaussian_bloom(
                                    painter,
                                    bloom.tex,
                                    draw_rect,
                                    accent,
                                    bloom.strength
                                        * if is_current {
                                            0.38 + hover_t * 0.20
                                        } else {
                                            hover_t * 0.24
                                        },
                                );
                            }

                            let card_bg = if is_current {
                                Color32::from_rgba_unmultiplied(
                                    accent.r(),
                                    accent.g(),
                                    accent.b(),
                                    34,
                                )
                            } else {
                                Color32::from_rgba_unmultiplied(
                                    22,
                                    22,
                                    27,
                                    (190.0 + hover_t * 45.0) as u8,
                                )
                            };
                            painter.rect_filled(draw_rect, CornerRadius::same(14), card_bg);
                            painter.rect_stroke(
                                draw_rect,
                                CornerRadius::same(14),
                                Stroke::new(
                                    1.0_f32,
                                    if is_current {
                                        Color32::from_rgba_unmultiplied(
                                            accent.r(),
                                            accent.g(),
                                            accent.b(),
                                            135,
                                        )
                                    } else {
                                        BORDER_SUBTLE
                                    },
                                ),
                                egui::StrokeKind::Inside,
                            );

                            let art_pad = 7.0;
                            let art_side = tile_w - art_pad * 2.0;
                            let art_rect = Rect::from_min_size(
                                Pos2::new(card_rect.left() + art_pad, card_rect.top() + art_pad),
                                Vec2::splat(art_side),
                            );

                            if let Some(Some(ref tex)) = self.tile_thumbs.get(&vpath) {
                                paint_rounded_uv_image(
                                    painter,
                                    tex.id(),
                                    art_rect,
                                    10.0,
                                    Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                                    PURE_WHITE,
                                );
                            } else {
                                paint_placeholder_cover_meta(
                                    painter,
                                    art_rect,
                                    &item.title,
                                    &item.artist,
                                    "Spotify",
                                    10,
                                );
                            }

                            if item.duration_secs > 0.0 {
                                let dur_str = format_time(item.duration_secs);
                                let dg = painter.layout_no_wrap(
                                    dur_str,
                                    FontId::monospace(10.0),
                                    PEARL_WHITE,
                                );
                                let badge_w = dg.size().x + 10.0;
                                let badge_rect = Rect::from_min_size(
                                    Pos2::new(art_rect.right() - badge_w - 6.0, art_rect.top() + 6.0),
                                    Vec2::new(badge_w, 17.0),
                                );
                                painter.rect_filled(
                                    badge_rect,
                                    CornerRadius::same(6),
                                    Color32::from_rgba_unmultiplied(10, 10, 14, 175),
                                );
                                painter.galley(
                                    Pos2::new(
                                        badge_rect.left() + 5.0,
                                        badge_rect.center().y - dg.size().y * 0.5,
                                    ),
                                    dg,
                                    PEARL_WHITE,
                                );
                            }

                            let plus_rect = Rect::from_center_size(
                                Pos2::new(art_rect.left() + 14.0, art_rect.top() + 14.0),
                                Vec2::splat(22.0),
                            );
                            let plus_resp = ui
                                .interact(
                                    plus_rect,
                                    ui.id().with(("sp_tile_plus", &item.id)),
                                    Sense::click(),
                                )
                                .on_hover_cursor(CursorIcon::PointingHand);
                            if hover_t > 0.05 || plus_resp.hovered() {
                                painter.circle_filled(
                                    plus_rect.center(),
                                    10.5,
                                    Color32::from_rgba_unmultiplied(10, 10, 12, 175),
                                );
                                paint_icon(
                                    painter,
                                    plus_rect.center(),
                                    11.0,
                                    Icon::Plus,
                                    if plus_resp.hovered() {
                                        accent
                                    } else {
                                        PEARL_WHITE
                                    },
                                );
                            }
                            if plus_resp.clicked() {
                                add_queue_req = Some(vpath.clone());
                            } else if card_resp.clicked() {
                                play_req = Some(vpath.clone());
                            }

                            if hover_t > 0.04 || is_current {
                                let play_c =
                                    Pos2::new(art_rect.right() - 18.0, art_rect.bottom() - 18.0);
                                let a = ((if is_current { 0.95 } else { hover_t }) * 240.0) as u8;
                                painter.circle_filled(
                                    play_c,
                                    14.0,
                                    Color32::from_rgba_unmultiplied(
                                        accent.r(),
                                        accent.g(),
                                        accent.b(),
                                        a,
                                    ),
                                );
                                let ic = if is_current && is_audio_playing {
                                    Icon::Pause
                                } else {
                                    Icon::Play
                                };
                                paint_icon(painter, play_c, 12.0, ic, contrast_fg(accent));
                            }

                            let txt_clip = Rect::from_min_max(
                                Pos2::new(card_rect.left() + 8.0, art_rect.bottom() + 4.0),
                                Pos2::new(card_rect.right() - 8.0, card_rect.bottom() - 4.0),
                            );
                            let tp = ui.painter_at(txt_clip);
                            tp.text(
                                Pos2::new(txt_clip.left(), txt_clip.top() + 1.0),
                                Align2::LEFT_TOP,
                                &item.title,
                                FontId::proportional(if compact { 12.0 } else { 13.0 }),
                                if is_current { accent } else { stage_pri },
                            );
                            tp.text(
                                Pos2::new(txt_clip.left(), txt_clip.bottom() - 2.0),
                                Align2::LEFT_BOTTOM,
                                &item.artist,
                                FontId::proportional(if compact { 10.5 } else { 11.0 }),
                                stage_sec,
                            );

                            card_resp.context_menu(|ui| {
                                if ui.button(tr.ctx_play).clicked() {
                                    play_req = Some(vpath.clone());
                                    ui.close_menu();
                                }
                                if ui.button(tr.ctx_play_next).clicked() {
                                    play_next_req = Some(vpath.clone());
                                    ui.close_menu();
                                }
                                if ui.button(tr.ctx_add_to_queue).clicked() {
                                    add_queue_req = Some(vpath.clone());
                                    ui.close_menu();
                                }
                                ui.separator();
                                draw_stream_save_menu_items(
                                    ui,
                                    tr,
                                    favs_snap.contains(&vpath),
                                    &playlists_snap,
                                    &vpath,
                                    &item.album,
                                    &item.artist,
                                    &mut fav_req,
                                    &mut save_track_req,
                                    &mut save_album_req,
                                );
                                if !item.id.starts_with("it_") {
                                    ui.separator();
                                    if ui.button(tr.stream_spotify_ctx_open_browser).clicked() {
                                        open_browser_id = Some(item.id.clone());
                                        ui.close_menu();
                                    }
                                }
                            });
                        }
                    });
                }
            });

        for t in thumbs_to_request {
            self.request_track_thumb(&t, ctx);
        }

        let near_bottom = scroll_out.content_size.y > scroll_out.inner_rect.height() + 20.0
            && scroll_out.state.offset.y + scroll_out.inner_rect.height()
                >= scroll_out.content_size.y - 220.0;
        if (load_more_clicked || near_bottom)
            && !self.spotify_loading
            && !self.spotify_loading_more
            && self.spotify_has_more
        {
            self.spawn_spotify_load_more(ctx);
        }

        if let Some(id) = open_browser_id {
            updater::open_external_url(&format!("https://open.spotify.com/track/{id}"));
        }
        if let Some(p) = fav_req {
            self.toggle_favorite_path(&p);
        }
        if let Some((pl_opt, p)) = save_track_req {
            if let Some(sp) = self.spotify_tracks.iter().find(|s| s.virtual_path() == p).cloned() {
                self.save_stream_tracks_to_playlist(
                    pl_opt,
                    vec![(sp.to_track(), sp.cover_url)],
                    tr.toast_added_to_playlist,
                    ctx,
                );
            }
        }
        if let Some((pl_opt, alb, art)) = save_album_req {
            let feed_matches: Vec<(Track, Option<String>)> = self
                .spotify_tracks
                .iter()
                .filter(|s| s.album.trim().eq_ignore_ascii_case(alb.trim()))
                .map(|s| (s.to_track(), s.cover_url.clone()))
                .collect();
            self.save_stream_album_to_playlist(
                pl_opt,
                "spotify://",
                "Spotify",
                alb,
                art,
                feed_matches,
                ctx,
            );
        }
        if play_req.is_some() || play_next_req.is_some() || add_queue_req.is_some() {
            let vis_tracks: Vec<Track> =
                self.spotify_tracks.iter().map(SpotifyTrack::to_track).collect();
            if let Some(p) = play_next_req {
                self.enqueue_track(p, true, &vis_tracks, ctx);
            }
            if let Some(p) = add_queue_req {
                self.enqueue_track(p, false, &vis_tracks, ctx);
            }
            if let Some(p) = play_req {
                let q: Vec<PathBuf> = vis_tracks.iter().map(|t| t.path.clone()).collect();
                self.play_track_from_queue(&p, q, Some(ctx), 1.0);
            }
        }
    }

    fn draw_provider_stage(
        &mut self,
        provider: StreamProvider,
        ui: &mut Ui,
        ctx: &Context,
        compact: bool,
    ) {
        let tr = self.config.language.tr();
        let (r, g, b) = provider.accent_rgb();
        let accent = Color32::from_rgb(r, g, b);
        let bloom = self.current_bloom();
        let blur_amt = self.current_blur_amt();
        let (stage_pri, stage_sec, _) = self.stage_ink_colors();
        let op = self.config.ui_prefs.panel_opacity.clamp(0.0, 1.0);
        let bar_alpha = (op * 208.0).round() as u8;

        self.spawn_stream_tools_check(Some(ctx));
        let (has_ytdlp, has_ffmpeg) = self.ytm_tools_checked.unwrap_or((true, true));

        let is_connected = match provider {
            StreamProvider::YandexMusic => self.config.yandex_music.is_connected(),
            StreamProvider::Tidal => self.config.tidal.is_connected(),
            StreamProvider::Qobuz => self.config.qobuz.is_connected(),
        };
        let conn_user = match provider {
            StreamProvider::YandexMusic => self.config.yandex_music.connected_user.clone(),
            StreamProvider::Tidal => self.config.tidal.connected_user.clone(),
            StreamProvider::Qobuz => self.config.qobuz.connected_user.clone(),
        };
        let p_icon = match provider {
            StreamProvider::YandexMusic => Icon::YandexMusic,
            StreamProvider::Tidal => Icon::Tidal,
            StreamProvider::Qobuz => Icon::Qobuz,
        };
        let is_pinned = self.config.is_sidebar_tab_visible(provider.sidebar_tab());
        let is_playing_prov = self.audio.telemetry.is_playing()
            && self
                .current_track
                .as_ref()
                .and_then(|ct| providers::parse_provider_virtual_path(&ct.path))
                .is_some_and(|(p, _)| p == provider);

        let (track_count, has_more, resolving, is_loading, status_msg, feed_src) = {
            let st = self.provider_state_ref(provider);
            (
                st.tracks.len(),
                st.has_more,
                st.resolving_stream,
                st.loading,
                st.status.clone(),
                st.feed_source.clone(),
            )
        };

        let mut search_trigger = false;
        let mut liked_trigger = false;
        let mut refresh_trigger = false;
        let mut open_hub_login = false;
        let mut toggle_pin = false;
        let mut play_all_clicked = false;
        let mut shuffle_clicked = false;

        ui.add_space(2.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;

            let (badge_r, _) = ui.allocate_exact_size(Vec2::splat(30.0), Sense::hover());
            ui.painter().circle_filled(
                badge_r.center(),
                15.0,
                Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 36),
            );
            paint_icon(ui.painter(), badge_r.center(), 16.0, p_icon, accent);

            ui.label(
                RichText::new(provider.display_name())
                    .size(if compact { 17.5 } else { 20.0 })
                    .strong()
                    .color(stage_pri),
            );

            if track_count > 0 {
                let count_txt = if has_more {
                    format!("{track_count}+ {}", tr.stream_tracks_word)
                } else {
                    format!("{track_count} {}", tr.stream_tracks_word)
                };
                egui::Frame::NONE
                    .fill(Color32::from_rgba_unmultiplied(24, 24, 30, bar_alpha))
                    .corner_radius(CornerRadius::same(9))
                    .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                    .inner_margin(Margin::symmetric(8, 3))
                    .show(ui, |ui| {
                        ui.label(RichText::new(count_txt).size(11.0).color(stage_sec));
                    });
            }

            let acc_lbl = if is_connected {
                conn_user
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| provider.display_name().to_string())
            } else {
                tr.stream_auth_guest.to_string()
            };
            let acc_w = (acc_lbl.chars().count() as f32 * 7.2 + 22.0).clamp(64.0, 150.0);
            if soft_pill_button_accent(
                ui,
                ("prov_acc", provider.prefix()),
                &acc_lbl,
                Vec2::new(acc_w, 26.0),
                is_connected,
                false,
                accent,
                BloomCtx::off(),
            )
            .clicked()
            {
                open_hub_login = true;
            }

            if resolving {
                ui.label(
                    RichText::new(tr.stream_provider_resolving)
                        .size(11.5)
                        .color(accent),
                );
            } else if !has_ytdlp || !has_ffmpeg {
                ui.label(
                    RichText::new(tr.stream_missing_tools)
                        .size(11.5)
                        .color(Color32::from_rgb(240, 125, 125)),
                );
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;

                let pin_lbl = if compact {
                    if is_pinned {
                        "✓"
                    } else {
                        "+"
                    }
                } else if is_pinned {
                    tr.stream_btn_unpin_sidebar
                } else {
                    tr.stream_btn_pin_sidebar
                };
                let pin_w = if compact {
                    28.0
                } else {
                    (pin_lbl.chars().count() as f32 * 7.0 + 20.0).clamp(124.0, 178.0)
                };
                if soft_pill_button_accent(
                    ui,
                    ("prov_pin", provider.prefix()),
                    pin_lbl,
                    Vec2::new(pin_w, 28.0),
                    is_pinned,
                    false,
                    accent,
                    BloomCtx::off(),
                )
                .clicked()
                {
                    toggle_pin = true;
                }

                let slot_w = if compact { 29.0_f32 } else { 32.0_f32 };
                let cap_h = 28.0_f32;
                let cap_w = slot_w * 3.0 + 6.0;
                let (vm_rect, _) =
                    ui.allocate_exact_size(Vec2::new(cap_w, cap_h), Sense::hover());
                let vm_target = match self.config.stream_view_mode {
                    LibraryViewMode::List => 0.0,
                    LibraryViewMode::Tiles => 1.0,
                    LibraryViewMode::Compact => 2.0,
                };
                self.stream_view_mode_spring.target = vm_target;

                ui.painter().rect_filled(
                    vm_rect,
                    CornerRadius::same(11),
                    Color32::from_rgba_unmultiplied(20, 20, 24, 195),
                );
                ui.painter().rect_stroke(
                    vm_rect,
                    CornerRadius::same(11),
                    Stroke::new(1.0_f32, BORDER_SUBTLE),
                    egui::StrokeKind::Inside,
                );
                let v_pos = self.stream_view_mode_spring.pos;
                let v_pill = Rect::from_min_size(
                    Pos2::new(vm_rect.left() + 3.0 + v_pos * slot_w, vm_rect.top() + 2.5),
                    Vec2::new(slot_w, cap_h - 5.0),
                );
                if bloom.is_on() {
                    paint_gaussian_bloom(
                        ui.painter(),
                        bloom.tex,
                        v_pill,
                        accent,
                        bloom.strength * 0.35,
                    );
                }
                draw_motion_blurred_rect(
                    ui.painter(),
                    v_pill,
                    9,
                    accent,
                    Stroke::NONE,
                    Vec2::new(self.stream_view_mode_spring.vel * slot_w, 0.0),
                    blur_amt,
                );
                let vm_modes = [
                    (LibraryViewMode::List, Icon::ViewList, tr.tip_view_list),
                    (LibraryViewMode::Tiles, Icon::ViewTiles, tr.tip_view_tiles),
                    (LibraryViewMode::Compact, Icon::ViewCompact, tr.tip_view_compact),
                ];
                let on_fg = contrast_fg(accent);
                for (i, (vm, ic, tip)) in vm_modes.into_iter().enumerate() {
                    let sr = Rect::from_min_size(
                        Pos2::new(vm_rect.left() + 3.0 + (i as f32) * slot_w, vm_rect.top()),
                        Vec2::new(slot_w, cap_h),
                    );
                    let r_resp = ui
                        .interact(sr, ui.id().with(("prov_vm", provider.prefix(), i)), Sense::click())
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_text(tip);
                    let dist = (v_pos - i as f32).abs().clamp(0.0, 1.0);
                    let off_c = if r_resp.hovered() {
                        PEARL_WHITE
                    } else {
                        TEXT_SECONDARY
                    };
                    paint_icon(
                        ui.painter(),
                        sr.center(),
                        13.5,
                        ic,
                        lerp_color32(on_fg, off_c, dist),
                    );
                    if r_resp.clicked() {
                        self.config.stream_view_mode = vm;
                        self.config.save();
                        emit_ui_sfx(ctx, UiSoundKind::SoftTap);
                    }
                }

                if self.config.stream_view_mode != LibraryViewMode::Tiles {
                    if soft_icon_button_accent(
                        ui,
                        ("prov_cov", provider.prefix()),
                        Icon::Disc,
                        28.0,
                        13.5,
                        self.config.stream_show_covers,
                        false,
                        accent,
                        bloom,
                    )
                    .on_hover_text(tr.stream_tip_covers)
                    .clicked()
                    {
                        self.config.stream_show_covers = !self.config.stream_show_covers;
                        self.config.save();
                        emit_ui_sfx(ctx, UiSoundKind::SoftTap);
                    }
                }

                if track_count > 0 {
                    let save_all_resp = soft_icon_button_accent(
                        ui,
                        ("prov_save_all", provider.prefix()),
                        Icon::FolderPlus,
                        28.0,
                        13.5,
                        false,
                        false,
                        accent,
                        bloom,
                    )
                    .on_hover_text(tr.ctx_save_all_to_playlist);
                    let save_all_popup_id =
                        ui.make_persistent_id(("prov_save_all_popup", provider.prefix()));
                    if save_all_resp.clicked() {
                        emit_ui_sfx(ctx, UiSoundKind::SoftTap);
                        ui.memory_mut(|m| m.toggle_popup(save_all_popup_id));
                    }
                    let mut save_all_pick: Option<Option<String>> = None;
                    egui::popup::popup_below_widget(
                        ui,
                        save_all_popup_id,
                        &save_all_resp,
                        egui::PopupCloseBehavior::CloseOnClickOutside,
                        |ui| {
                            ui.set_min_width(175.0);
                            draw_playlist_picker_submenu(
                                ui,
                                &self.config.playlists,
                                tr.ctx_new_playlist_with_track,
                                &mut save_all_pick,
                            );
                        },
                    );
                    if let Some(pl_opt) = save_all_pick {
                        let items: Vec<(Track, Option<String>)> = self
                            .provider_state_ref(provider)
                            .tracks
                            .iter()
                            .map(|pt| (pt.to_track(), pt.cover_url.clone()))
                            .collect();
                        self.save_stream_tracks_to_playlist(
                            pl_opt,
                            items,
                            tr.toast_tracks_saved,
                            ctx,
                        );
                    }

                    if soft_icon_button_accent(
                        ui,
                        ("prov_shuf", provider.prefix()),
                        Icon::Shuffle,
                        28.0,
                        13.5,
                        self.config.shuffle,
                        false,
                        accent,
                        bloom,
                    )
                    .on_hover_text(tr.tip_shuffle)
                    .clicked()
                    {
                        shuffle_clicked = true;
                    }

                    if soft_icon_button_accent(
                        ui,
                        ("prov_play", provider.prefix()),
                        if is_playing_prov {
                            Icon::Pause
                        } else {
                            Icon::Play
                        },
                        30.0,
                        14.0,
                        true,
                        true,
                        accent,
                        bloom,
                    )
                    .on_hover_text(tr.stream_btn_play_all)
                    .clicked()
                    {
                        play_all_clicked = true;
                    }
                }
            });
        });

        ui.add_space(8.0);

        let liked_active = feed_src == ProviderFeedSource::LikedSongs;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let liked_w = if compact { 92.0 } else { 108.0 };
            if soft_pill_button_accent(
                ui,
                ("prov_liked", provider.prefix()),
                tr.stream_btn_liked,
                Vec2::new(liked_w, 30.0),
                liked_active,
                liked_active,
                accent,
                bloom,
            )
            .clicked()
            {
                liked_trigger = true;
            }

            if feed_src != ProviderFeedSource::None
                && soft_icon_button_accent(
                    ui,
                    ("prov_ref", provider.prefix()),
                    Icon::Refresh,
                    30.0,
                    13.5,
                    false,
                    false,
                    accent,
                    BloomCtx::off(),
                )
                .on_hover_text(tr.stream_btn_refresh)
                .clicked()
            {
                refresh_trigger = true;
            }

            let search_btn_w = if compact { 72.0 } else { 86.0 };
            let input_w = (ui.available_width() - search_btn_w - 8.0).max(120.0);
            let mut enter_pressed = false;
            egui::Frame::NONE
                .fill(Color32::from_rgba_unmultiplied(18, 18, 24, bar_alpha))
                .corner_radius(CornerRadius::same(11))
                .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                .inner_margin(Margin::symmetric(10, 4))
                .show(ui, |ui| {
                    ui.set_width((input_w - 20.0).max(80.0));
                    ui.set_height(22.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        let (ic_r, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                        paint_icon(ui.painter(), ic_r.center(), 13.0, Icon::Search, stage_sec);

                        let query_ref = &mut self.provider_state_mut(provider).search_query;
                        let has_clear = !query_ref.is_empty();
                        let edit_w =
                            (ui.available_width() - if has_clear { 22.0 } else { 2.0 }).max(60.0);
                        let te = ui.add_sized(
                            Vec2::new(edit_w, 20.0),
                            egui::TextEdit::singleline(query_ref)
                                .frame(false)
                                .hint_text(tr.stream_provider_search_hint),
                        );
                        if te.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                            enter_pressed = true;
                        }
                        if has_clear {
                            let (cl_r, cl_resp) =
                                ui.allocate_exact_size(Vec2::splat(18.0), Sense::click());
                            let cl_resp = cl_resp.on_hover_cursor(CursorIcon::PointingHand);
                            paint_icon(
                                ui.painter(),
                                cl_r.center(),
                                10.5,
                                Icon::Close,
                                if cl_resp.hovered() {
                                    PEARL_WHITE
                                } else {
                                    stage_sec
                                },
                            );
                            if cl_resp.clicked() {
                                self.provider_state_mut(provider).search_query.clear();
                            }
                        }
                    });
                });
            if enter_pressed {
                search_trigger = true;
            }

            if soft_pill_button_accent(
                ui,
                ("prov_sbtn", provider.prefix()),
                tr.stream_btn_search,
                Vec2::new(search_btn_w, 30.0),
                true,
                true,
                accent,
                bloom,
            )
            .clicked()
            {
                search_trigger = true;
            }
        });

        if is_loading {
            ui.add_space(6.0);
            ui.label(RichText::new(tr.stream_loading).size(12.0).color(accent));
        } else if let Some((ref msg, is_err)) = status_msg {
            ui.add_space(6.0);
            ui.label(
                RichText::new(msg)
                    .size(12.0)
                    .color(if is_err {
                        Color32::from_rgb(240, 125, 125)
                    } else {
                        stage_sec
                    }),
            );
        }

        ui.add_space(8.0);

        if track_count == 0 && !is_loading {
            ui.vertical_centered(|ui| {
                ui.add_space(ui.available_height() * 0.28);
                paint_icon(
                    ui.painter(),
                    ui.cursor().min + Vec2::new(0.0, -16.0),
                    28.0,
                    p_icon,
                    Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 150),
                );
                ui.add_space(8.0);
                ui.label(
                    RichText::new(tr.stream_provider_empty_hint)
                        .size(13.5)
                        .color(stage_sec),
                );
            });
        } else {
            match self.config.stream_view_mode {
                LibraryViewMode::Tiles => self.draw_provider_tiles_view(provider, ui, ctx, compact),
                LibraryViewMode::List => {
                    self.draw_provider_rows_view(provider, ui, ctx, compact, false)
                }
                LibraryViewMode::Compact => {
                    self.draw_provider_rows_view(provider, ui, ctx, true, true)
                }
            }
        }

        if toggle_pin {
            self.config
                .set_sidebar_tab_visible(provider.sidebar_tab(), !is_pinned);
            emit_ui_sfx(ctx, UiSoundKind::ToggleOn);
        }
        if open_hub_login {
            self.provider_state_mut(provider).auth_drawer_open = true;
            self.switch_center_mode(CenterMode::Streaming);
            emit_ui_sfx(ctx, UiSoundKind::TabSwitch);
        }
        if search_trigger {
            let q = self.provider_state_ref(provider).search_query.trim().to_string();
            if !q.is_empty() {
                self.spawn_provider_search(provider, q, ctx);
            }
        }
        if liked_trigger {
            if !is_connected {
                self.provider_state_mut(provider).auth_drawer_open = true;
                self.switch_center_mode(CenterMode::Streaming);
            } else {
                self.spawn_provider_liked(provider, ctx);
            }
        }
        if refresh_trigger {
            match feed_src {
                ProviderFeedSource::LikedSongs => self.spawn_provider_liked(provider, ctx),
                ProviderFeedSource::Search(q) => self.spawn_provider_search(provider, q, ctx),
                ProviderFeedSource::None => {}
            }
        }
        if play_all_clicked && track_count > 0 {
            if is_playing_prov {
                self.audio.toggle_pause();
            } else if let Some(ref ct) = self.current_track.clone() {
                if providers::parse_provider_virtual_path(&ct.path)
                    .is_some_and(|(p, _)| p == provider)
                {
                    self.audio.toggle_pause();
                } else {
                    let q: Vec<PathBuf> = self
                        .provider_state_ref(provider)
                        .tracks
                        .iter()
                        .map(ProviderTrack::virtual_path)
                        .collect();
                    if let Some(first) = q.first().cloned() {
                        self.play_track_from_queue(&first, q, Some(ctx), 1.0);
                    }
                }
            } else {
                let q: Vec<PathBuf> = self
                    .provider_state_ref(provider)
                    .tracks
                    .iter()
                    .map(ProviderTrack::virtual_path)
                    .collect();
                if let Some(first) = q.first().cloned() {
                    self.play_track_from_queue(&first, q, Some(ctx), 1.0);
                }
            }
        }
        if shuffle_clicked {
            self.config.shuffle = !self.config.shuffle;
            self.config.save();
            let anchor = self.current_track.as_ref().map(|t| t.path.clone());
            self.rebuild_shuffle_order(anchor.as_ref());
            if self.config.shuffle && track_count > 0 && !is_playing_prov {
                let pick_idx = ((ctx.input(|i| i.time) * 997.0) as usize) % track_count;
                let q: Vec<PathBuf> = self
                    .provider_state_ref(provider)
                    .tracks
                    .iter()
                    .map(ProviderTrack::virtual_path)
                    .collect();
                let p = q[pick_idx].clone();
                self.play_track_from_queue(&p, q, Some(ctx), 1.0);
            }
        }
    }

    fn draw_provider_pagination_footer(
        &self,
        provider: StreamProvider,
        ui: &mut Ui,
        rect: Rect,
        accent: Color32,
        stage_sec: Color32,
        bloom: BloomCtx,
    ) -> bool {
        let tr = self.config.language.tr();
        let st = self.provider_state_ref(provider);
        let mut load_more_clicked = false;
        if st.loading_more {
            let t = ui.input(|i| i.time) as f32;
            let pulse = 0.60 + 0.40 * (t * 4.2).sin().abs();
            let col = Color32::from_rgba_unmultiplied(
                accent.r(),
                accent.g(),
                accent.b(),
                (pulse * 255.0) as u8,
            );
            ui.painter().text(
                rect.center(),
                Align2::CENTER_CENTER,
                tr.stream_loading_more,
                FontId::proportional(12.5),
                col,
            );
        } else if st.has_more {
            let btn_w = 210.0_f32;
            let btn_h = 30.0_f32;
            let btn_rect = Rect::from_center_size(rect.center(), Vec2::new(btn_w, btn_h));
            let mut btn_ui = ui.new_child(egui::UiBuilder::new().max_rect(btn_rect));
            let lbl = format!(
                "{} (+{})",
                tr.stream_btn_load_more,
                providers::PROVIDER_PAGE_SIZE
            );
            if soft_pill_button_accent(
                &mut btn_ui,
                ("prov_load_more", provider.prefix()),
                &lbl,
                Vec2::new(btn_w, btn_h),
                false,
                false,
                accent,
                bloom,
            )
            .clicked()
            {
                load_more_clicked = true;
            }
        } else {
            let msg = format!("{} · {}", tr.stream_all_loaded, st.tracks.len());
            ui.painter().text(
                rect.center(),
                Align2::CENTER_CENTER,
                msg,
                FontId::proportional(11.5),
                stage_sec,
            );
        }
        load_more_clicked
    }

    fn draw_provider_rows_view(
        &mut self,
        provider: StreamProvider,
        ui: &mut Ui,
        ctx: &Context,
        compact: bool,
        dense_single_line: bool,
    ) {
        let tr = self.config.language.tr();
        let prefs = self.config.ui_prefs.clone();
        let show_covers = self.config.stream_show_covers;
        let (r, g, b) = provider.accent_rgb();
        let accent = Color32::from_rgb(r, g, b);
        let bloom = self.current_bloom();
        let (stage_pri, stage_sec, _) = self.stage_ink_colors();
        let cur_path = self.current_track.as_ref().map(|t| t.path.clone());
        let is_audio_playing = self.audio.telemetry.is_playing();

        let base_h = if dense_single_line {
            if show_covers { 34.0 } else { 28.0 }
        } else if compact {
            if show_covers { 40.0 } else { 36.0 }
        } else if show_covers {
            46.0
        } else {
            42.0
        };
        let row_h = (base_h * prefs.row_scale.clamp(0.80, 1.35)).max(24.0);

        let (track_count, show_footer) = {
            let st = self.provider_state_ref(provider);
            (
                st.tracks.len(),
                st.loading_more || st.has_more || st.tracks.len() >= providers::PROVIDER_PAGE_SIZE,
            )
        };
        let total_rows = track_count + usize::from(show_footer);

        let mut play_req: Option<PathBuf> = None;
        let mut play_next_req: Option<PathBuf> = None;
        let mut add_queue_req: Option<PathBuf> = None;
        let mut fav_req: Option<PathBuf> = None;
        let mut save_track_req: Option<(Option<String>, PathBuf)> = None;
        let mut save_album_req: Option<(Option<String>, String, String)> = None;
        let mut open_web_url: Option<String> = None;
        let mut load_more_clicked = false;
        let mut thumbs_to_request: Vec<Track> = Vec::new();
        let playlists_snap = self.config.playlists.clone();
        let favs_snap = self.config.favorites.clone();

        let scroll_out = ScrollArea::vertical()
            .id_salt(("prov_rows", provider.prefix(), dense_single_line))
            .auto_shrink([false, false])
            .show_rows(ui, row_h, total_rows, |ui, row_range| {
                for idx in row_range {
                    let full_w = ui.available_width().max(180.0);
                    if idx >= track_count {
                        let (footer_rect, _) =
                            ui.allocate_exact_size(Vec2::new(full_w, row_h), Sense::hover());
                        if self.draw_provider_pagination_footer(
                            provider,
                            ui,
                            footer_rect,
                            accent,
                            stage_sec,
                            bloom,
                        ) {
                            load_more_clicked = true;
                        }
                        continue;
                    }

                    let item = &self.provider_state_ref(provider).tracks[idx];
                    let vpath = item.virtual_path();
                    let is_current = cur_path.as_ref() == Some(&vpath);

                    let (row_rect, _) =
                        ui.allocate_exact_size(Vec2::new(full_w, row_h - 2.0), Sense::hover());
                    let plus_rect = Rect::from_center_size(
                        Pos2::new(row_rect.right() - 14.0, row_rect.center().y),
                        Vec2::splat(24.0),
                    );
                    let body_rect = Rect::from_min_max(
                        Pos2::new(row_rect.left() + 4.0, row_rect.top()),
                        Pos2::new(plus_rect.left() - 2.0, row_rect.bottom()),
                    );

                    let body_resp = ui
                        .interact(
                            body_rect,
                            ui.id().with(("prov_rb", provider.prefix(), &item.id)),
                            Sense::click(),
                        )
                        .on_hover_cursor(CursorIcon::PointingHand);
                    let hover_t = ui.ctx().animate_bool_with_time_and_easing(
                        ui.make_persistent_id(("prov_rh", provider.prefix(), &item.id)),
                        body_resp.hovered(),
                        0.15,
                        egui::emath::easing::cubic_out,
                    );

                    let painter = ui.painter();
                    if is_current {
                        if bloom.is_on() {
                            paint_gaussian_bloom(
                                painter,
                                bloom.tex,
                                row_rect,
                                accent,
                                bloom.strength * 0.25,
                            );
                        }
                        painter.rect_filled(
                            row_rect,
                            CornerRadius::same(10),
                            Color32::from_rgba_unmultiplied(
                                (accent.r() as f32 * 0.22) as u8,
                                (accent.g() as f32 * 0.22) as u8,
                                (accent.b() as f32 * 0.22) as u8,
                                200,
                            ),
                        );
                        painter.rect_stroke(
                            row_rect,
                            CornerRadius::same(10),
                            Stroke::new(
                                1.0_f32,
                                Color32::from_rgba_unmultiplied(
                                    accent.r(),
                                    accent.g(),
                                    accent.b(),
                                    70,
                                ),
                            ),
                            egui::StrokeKind::Inside,
                        );
                    } else if hover_t > 0.01 {
                        painter.rect_filled(
                            row_rect,
                            CornerRadius::same(9),
                            Color32::from_rgba_unmultiplied(255, 255, 255, (hover_t * 15.0) as u8),
                        );
                    }

                    let mut left_x = body_rect.left() + 8.0;
                    let tag_cy = body_rect.center().y;

                    if is_current {
                        paint_icon(
                            painter,
                            Pos2::new(left_x + 7.0, tag_cy),
                            11.5,
                            if is_audio_playing {
                                Icon::Play
                            } else {
                                Icon::Pause
                            },
                            accent,
                        );
                    } else {
                        painter.text(
                            Pos2::new(left_x + 7.0, tag_cy),
                            Align2::CENTER_CENTER,
                            format!("{:02}", idx + 1),
                            FontId::monospace(10.5),
                            TEXT_DIM,
                        );
                    }
                    left_x += 24.0;

                    if show_covers {
                        let cov_sz = (row_rect.height() - 6.0).clamp(20.0, 44.0);
                        let cov_rect = Rect::from_min_size(
                            Pos2::new(left_x, tag_cy - cov_sz * 0.5),
                            Vec2::splat(cov_sz),
                        );
                        if let Some(cached) = self.tile_thumbs.get(&vpath) {
                            if let Some(ref tex) = cached {
                                paint_rounded_uv_image(
                                    painter,
                                    tex.id(),
                                    cov_rect,
                                    6.0,
                                    Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                                    PURE_WHITE,
                                );
                            } else {
                                paint_placeholder_cover_meta(
                                    painter,
                                    cov_rect,
                                    &item.title,
                                    &item.artist,
                                    provider.display_name(),
                                    6,
                                );
                            }
                        } else {
                            if item.cover_url.is_some() {
                                thumbs_to_request.push(item.to_track());
                            }
                            paint_placeholder_cover_meta(
                                painter,
                                cov_rect,
                                &item.title,
                                &item.artist,
                                provider.display_name(),
                                6,
                            );
                        }
                        left_x += cov_sz + 9.0;
                    }

                    let mut right_cursor = body_rect.right() - 4.0;
                    if prefs.show_duration_column && right_cursor > left_x + 80.0 {
                        let dur_str = format_time(item.duration_secs);
                        let g = painter.layout_no_wrap(
                            dur_str,
                            FontId::monospace(10.5),
                            stage_sec,
                        );
                        right_cursor -= g.size().x;
                        painter.galley(
                            Pos2::new(right_cursor, tag_cy - g.size().y * 0.5),
                            g,
                            stage_sec,
                        );
                        right_cursor -= 8.0;
                    }

                    if prefs.show_badges && right_cursor > left_x + 120.0 {
                        right_cursor = paint_inline_tag_rtl(
                            painter,
                            Pos2::new(right_cursor, tag_cy),
                            provider.codec_badge(),
                            accent,
                            item.is_lossless,
                        );
                    }

                    let text_clip = Rect::from_min_max(
                        Pos2::new(left_x, body_rect.top()),
                        Pos2::new((right_cursor - 6.0).max(left_x + 36.0), body_rect.bottom()),
                    );
                    let text_painter = ui.painter_at(text_clip);
                    let title_col = if is_current {
                        accent
                    } else {
                        lerp_color32(stage_pri, PURE_WHITE, hover_t * 0.35)
                    };

                    if dense_single_line {
                        text_painter.text(
                            Pos2::new(left_x, tag_cy),
                            Align2::LEFT_CENTER,
                            format!("{}  —  {}", item.title, item.artist),
                            FontId::proportional(12.5),
                            title_col,
                        );
                    } else {
                        let title_sz = if compact { 13.0 } else { 14.0 };
                        let sub_sz = if compact { 10.5 } else { 11.5 };
                        text_painter.text(
                            Pos2::new(left_x, body_rect.top() + if compact { 3.0 } else { 4.5 }),
                            Align2::LEFT_TOP,
                            &item.title,
                            FontId::proportional(title_sz),
                            title_col,
                        );
                        let sub = if item.album.is_empty() {
                            item.artist.clone()
                        } else {
                            format!("{} • {}", item.artist, item.album)
                        };
                        text_painter.text(
                            Pos2::new(
                                left_x,
                                body_rect.bottom() - if compact { 3.0 } else { 4.5 },
                            ),
                            Align2::LEFT_BOTTOM,
                            sub,
                            FontId::proportional(sub_sz),
                            stage_sec,
                        );
                    }

                    if body_resp.clicked() {
                        play_req = Some(vpath.clone());
                    }

                    let web_u = provider.web_track_url(&item.id);
                    body_resp.context_menu(|ui| {
                        if ui.button(tr.ctx_play).clicked() {
                            play_req = Some(vpath.clone());
                            ui.close_menu();
                        }
                        if ui.button(tr.ctx_play_next).clicked() {
                            play_next_req = Some(vpath.clone());
                            ui.close_menu();
                        }
                        if ui.button(tr.ctx_add_to_queue).clicked() {
                            add_queue_req = Some(vpath.clone());
                            ui.close_menu();
                        }
                        ui.separator();
                        draw_stream_save_menu_items(
                            ui,
                            tr,
                            favs_snap.contains(&vpath),
                            &playlists_snap,
                            &vpath,
                            &item.album,
                            &item.artist,
                            &mut fav_req,
                            &mut save_track_req,
                            &mut save_album_req,
                        );
                        if let Some(ref u) = web_u {
                            ui.separator();
                            if ui.button(tr.stream_ctx_open_web).clicked() {
                                open_web_url = Some(u.clone());
                                ui.close_menu();
                            }
                        }
                    });

                    let plus_resp = ui
                        .interact(
                            plus_rect,
                            ui.id().with(("prov_rp", provider.prefix(), &item.id)),
                            Sense::click(),
                        )
                        .on_hover_cursor(CursorIcon::PointingHand);
                    let plus_hov = ui.ctx().animate_bool_with_time_and_easing(
                        ui.make_persistent_id(("prov_rph", provider.prefix(), &item.id)),
                        plus_resp.hovered(),
                        0.15,
                        egui::emath::easing::cubic_out,
                    );
                    let plus_vis = (hover_t * 0.75 + plus_hov * 0.9 + 0.22).clamp(0.0, 1.0);
                    if plus_hov > 0.02 {
                        ui.painter().circle_filled(
                            plus_rect.center(),
                            11.0,
                            Color32::from_rgba_unmultiplied(255, 255, 255, (plus_hov * 26.0) as u8),
                        );
                    }
                    paint_icon(
                        ui.painter(),
                        plus_rect.center(),
                        11.5,
                        Icon::Plus,
                        Color32::from_rgba_unmultiplied(220, 220, 230, (plus_vis * 215.0) as u8),
                    );
                    let popup_id = ui.make_persistent_id(("prov_qp", provider.prefix(), &item.id));
                    if plus_resp.clicked() {
                        emit_ui_sfx(ui.ctx(), UiSoundKind::SoftTap);
                        ui.memory_mut(|mem| mem.toggle_popup(popup_id));
                    }
                    egui::popup::popup_below_widget(
                        ui,
                        popup_id,
                        &plus_resp,
                        egui::PopupCloseBehavior::CloseOnClickOutside,
                        |ui| {
                            ui.set_min_width(170.0);
                            if ui.button(tr.ctx_play_next).clicked() {
                                play_next_req = Some(vpath.clone());
                                ui.memory_mut(|m| m.close_popup());
                            }
                            if ui.button(tr.ctx_add_to_queue).clicked() {
                                add_queue_req = Some(vpath.clone());
                                ui.memory_mut(|m| m.close_popup());
                            }
                            ui.separator();
                            draw_stream_save_menu_items(
                                ui,
                                tr,
                                favs_snap.contains(&vpath),
                                &playlists_snap,
                                &vpath,
                                &item.album,
                                &item.artist,
                                &mut fav_req,
                                &mut save_track_req,
                                &mut save_album_req,
                            );
                            if let Some(ref u) = web_u {
                                ui.separator();
                                if ui.button(tr.stream_ctx_open_web).clicked() {
                                    open_web_url = Some(u.clone());
                                    ui.memory_mut(|m| m.close_popup());
                                }
                            }
                        },
                    );
                }
            });

        for t in thumbs_to_request {
            self.request_track_thumb(&t, ctx);
        }

        let near_bottom = scroll_out.content_size.y > scroll_out.inner_rect.height() + 20.0
            && scroll_out.state.offset.y + scroll_out.inner_rect.height()
                >= scroll_out.content_size.y - 200.0;
        let can_more = {
            let st = self.provider_state_ref(provider);
            !st.loading && !st.loading_more && st.has_more
        };
        if (load_more_clicked || near_bottom) && can_more {
            self.spawn_provider_load_more(provider, ctx);
        }

        if let Some(u) = open_web_url {
            updater::open_external_url(&u);
        }
        if let Some(p) = fav_req {
            self.toggle_favorite_path(&p);
        }
        if let Some((pl_opt, p)) = save_track_req {
            if let Some(pt) = self
                .provider_state_ref(provider)
                .tracks
                .iter()
                .find(|t| t.virtual_path() == p)
                .cloned()
            {
                self.save_stream_tracks_to_playlist(
                    pl_opt,
                    vec![(pt.to_track(), pt.cover_url)],
                    tr.toast_added_to_playlist,
                    ctx,
                );
            }
        }
        if let Some((pl_opt, alb, art)) = save_album_req {
            let feed_matches: Vec<(Track, Option<String>)> = self
                .provider_state_ref(provider)
                .tracks
                .iter()
                .filter(|t| t.album.trim().eq_ignore_ascii_case(alb.trim()))
                .map(|t| (t.to_track(), t.cover_url.clone()))
                .collect();
            self.save_stream_album_to_playlist(
                pl_opt,
                provider.prefix(),
                provider.display_name(),
                alb,
                art,
                feed_matches,
                ctx,
            );
        }
        if play_req.is_some() || play_next_req.is_some() || add_queue_req.is_some() {
            let vis_tracks: Vec<Track> = self
                .provider_state_ref(provider)
                .tracks
                .iter()
                .map(ProviderTrack::to_track)
                .collect();
            if let Some(p) = play_next_req {
                self.enqueue_track(p, true, &vis_tracks, ctx);
            }
            if let Some(p) = add_queue_req {
                self.enqueue_track(p, false, &vis_tracks, ctx);
            }
            if let Some(p) = play_req {
                let q: Vec<PathBuf> = vis_tracks.iter().map(|t| t.path.clone()).collect();
                self.play_track_from_queue(&p, q, Some(ctx), 1.0);
            }
        }
    }

    fn draw_provider_tiles_view(
        &mut self,
        provider: StreamProvider,
        ui: &mut Ui,
        ctx: &Context,
        compact: bool,
    ) {
        let tr = self.config.language.tr();
        let prefs = self.config.ui_prefs.clone();
        let (r, g, b) = provider.accent_rgb();
        let accent = Color32::from_rgb(r, g, b);
        let bloom = self.current_bloom();
        let (stage_pri, stage_sec, _) = self.stage_ink_colors();
        let cur_path = self.current_track.as_ref().map(|t| t.path.clone());
        let is_audio_playing = self.audio.telemetry.is_playing();

        let avail_w = (ui.available_width() - 8.0).max(200.0);
        let target_w =
            (if compact { 142.0_f32 } else { 174.0_f32 }) * prefs.row_scale.clamp(0.80, 1.35);
        let gap = if compact { 10.0_f32 } else { 14.0_f32 };
        let cols = ((avail_w + gap) / (target_w + gap)).floor().max(2.0) as usize;
        let tile_w = ((avail_w - gap * ((cols - 1) as f32)) / (cols as f32)).max(100.0);
        let tile_h = tile_w + if compact { 44.0 } else { 52.0 };

        let (track_count, show_footer) = {
            let st = self.provider_state_ref(provider);
            (
                st.tracks.len(),
                st.loading_more || st.has_more || st.tracks.len() >= providers::PROVIDER_PAGE_SIZE,
            )
        };
        let grid_rows = track_count.div_ceil(cols);
        let total_rows = grid_rows + usize::from(show_footer);

        let mut play_req: Option<PathBuf> = None;
        let mut play_next_req: Option<PathBuf> = None;
        let mut add_queue_req: Option<PathBuf> = None;
        let mut fav_req: Option<PathBuf> = None;
        let mut save_track_req: Option<(Option<String>, PathBuf)> = None;
        let mut save_album_req: Option<(Option<String>, String, String)> = None;
        let mut open_web_url: Option<String> = None;
        let mut load_more_clicked = false;
        let mut thumbs_to_request: Vec<Track> = Vec::new();
        let playlists_snap = self.config.playlists.clone();
        let favs_snap = self.config.favorites.clone();

        let scroll_out = ScrollArea::vertical()
            .id_salt(("prov_tiles", provider.prefix()))
            .auto_shrink([false, false])
            .show_rows(ui, tile_h + gap, total_rows, |ui, row_range| {
                for row_idx in row_range {
                    if row_idx >= grid_rows {
                        let (footer_rect, _) = ui.allocate_exact_size(
                            Vec2::new(ui.available_width().max(180.0), 46.0),
                            Sense::hover(),
                        );
                        if self.draw_provider_pagination_footer(
                            provider,
                            ui,
                            footer_rect,
                            accent,
                            stage_sec,
                            bloom,
                        ) {
                            load_more_clicked = true;
                        }
                        continue;
                    }

                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = gap;
                        for col_idx in 0..cols {
                            let idx = row_idx * cols + col_idx;
                            if idx >= track_count {
                                break;
                            }
                            let item = &self.provider_state_ref(provider).tracks[idx];
                            let vpath = item.virtual_path();
                            let is_current = cur_path.as_ref() == Some(&vpath);

                            if !self.tile_thumbs.contains_key(&vpath) && item.cover_url.is_some() {
                                thumbs_to_request.push(item.to_track());
                            }

                            let (card_rect, card_resp) = ui.allocate_exact_size(
                                Vec2::new(tile_w, tile_h),
                                Sense::click(),
                            );
                            let card_resp = card_resp.on_hover_cursor(CursorIcon::PointingHand);
                            let hover_t = ui.ctx().animate_bool_with_time_and_easing(
                                ui.make_persistent_id(("prov_th", provider.prefix(), &item.id)),
                                card_resp.hovered(),
                                0.18,
                                egui::emath::easing::cubic_out,
                            );

                            let draw_rect = card_rect.expand(hover_t * 2.0);
                            let painter = ui.painter();

                            if bloom.is_on() && (is_current || hover_t > 0.05) {
                                paint_gaussian_bloom(
                                    painter,
                                    bloom.tex,
                                    draw_rect,
                                    accent,
                                    bloom.strength
                                        * if is_current {
                                            0.38 + hover_t * 0.20
                                        } else {
                                            hover_t * 0.24
                                        },
                                );
                            }

                            let card_bg = if is_current {
                                Color32::from_rgba_unmultiplied(
                                    accent.r(),
                                    accent.g(),
                                    accent.b(),
                                    34,
                                )
                            } else {
                                Color32::from_rgba_unmultiplied(
                                    22,
                                    22,
                                    27,
                                    (190.0 + hover_t * 45.0) as u8,
                                )
                            };
                            painter.rect_filled(draw_rect, CornerRadius::same(14), card_bg);
                            painter.rect_stroke(
                                draw_rect,
                                CornerRadius::same(14),
                                Stroke::new(
                                    1.0_f32,
                                    if is_current {
                                        Color32::from_rgba_unmultiplied(
                                            accent.r(),
                                            accent.g(),
                                            accent.b(),
                                            135,
                                        )
                                    } else {
                                        BORDER_SUBTLE
                                    },
                                ),
                                egui::StrokeKind::Inside,
                            );

                            let art_pad = 7.0;
                            let art_side = tile_w - art_pad * 2.0;
                            let art_rect = Rect::from_min_size(
                                Pos2::new(card_rect.left() + art_pad, card_rect.top() + art_pad),
                                Vec2::splat(art_side),
                            );

                            if let Some(Some(ref tex)) = self.tile_thumbs.get(&vpath) {
                                paint_rounded_uv_image(
                                    painter,
                                    tex.id(),
                                    art_rect,
                                    10.0,
                                    Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                                    PURE_WHITE,
                                );
                            } else {
                                paint_placeholder_cover_meta(
                                    painter,
                                    art_rect,
                                    &item.title,
                                    &item.artist,
                                    provider.display_name(),
                                    10,
                                );
                            }

                            if item.duration_secs > 0.0 {
                                let dur_str = format_time(item.duration_secs);
                                let dg = painter.layout_no_wrap(
                                    dur_str,
                                    FontId::monospace(10.0),
                                    PEARL_WHITE,
                                );
                                let badge_w = dg.size().x + 10.0;
                                let badge_rect = Rect::from_min_size(
                                    Pos2::new(art_rect.right() - badge_w - 6.0, art_rect.top() + 6.0),
                                    Vec2::new(badge_w, 17.0),
                                );
                                painter.rect_filled(
                                    badge_rect,
                                    CornerRadius::same(6),
                                    Color32::from_rgba_unmultiplied(10, 10, 14, 175),
                                );
                                painter.galley(
                                    Pos2::new(
                                        badge_rect.left() + 5.0,
                                        badge_rect.center().y - dg.size().y * 0.5,
                                    ),
                                    dg,
                                    PEARL_WHITE,
                                );
                            }

                            let plus_rect = Rect::from_center_size(
                                Pos2::new(art_rect.left() + 14.0, art_rect.top() + 14.0),
                                Vec2::splat(22.0),
                            );
                            let plus_resp = ui
                                .interact(
                                    plus_rect,
                                    ui.id().with(("prov_tp", provider.prefix(), &item.id)),
                                    Sense::click(),
                                )
                                .on_hover_cursor(CursorIcon::PointingHand);
                            if hover_t > 0.05 || plus_resp.hovered() {
                                painter.circle_filled(
                                    plus_rect.center(),
                                    10.5,
                                    Color32::from_rgba_unmultiplied(10, 10, 12, 175),
                                );
                                paint_icon(
                                    painter,
                                    plus_rect.center(),
                                    11.0,
                                    Icon::Plus,
                                    if plus_resp.hovered() {
                                        accent
                                    } else {
                                        PEARL_WHITE
                                    },
                                );
                            }
                            if plus_resp.clicked() {
                                add_queue_req = Some(vpath.clone());
                            } else if card_resp.clicked() {
                                play_req = Some(vpath.clone());
                            }

                            if hover_t > 0.04 || is_current {
                                let play_c =
                                    Pos2::new(art_rect.right() - 18.0, art_rect.bottom() - 18.0);
                                let a = ((if is_current { 0.95 } else { hover_t }) * 240.0) as u8;
                                painter.circle_filled(
                                    play_c,
                                    14.0,
                                    Color32::from_rgba_unmultiplied(
                                        accent.r(),
                                        accent.g(),
                                        accent.b(),
                                        a,
                                    ),
                                );
                                let ic = if is_current && is_audio_playing {
                                    Icon::Pause
                                } else {
                                    Icon::Play
                                };
                                paint_icon(painter, play_c, 12.0, ic, contrast_fg(accent));
                            }

                            let txt_clip = Rect::from_min_max(
                                Pos2::new(card_rect.left() + 8.0, art_rect.bottom() + 4.0),
                                Pos2::new(card_rect.right() - 8.0, card_rect.bottom() - 4.0),
                            );
                            let tp = ui.painter_at(txt_clip);
                            tp.text(
                                Pos2::new(txt_clip.left(), txt_clip.top() + 1.0),
                                Align2::LEFT_TOP,
                                &item.title,
                                FontId::proportional(if compact { 12.0 } else { 13.0 }),
                                if is_current { accent } else { stage_pri },
                            );
                            tp.text(
                                Pos2::new(txt_clip.left(), txt_clip.bottom() - 2.0),
                                Align2::LEFT_BOTTOM,
                                &item.artist,
                                FontId::proportional(if compact { 10.5 } else { 11.0 }),
                                stage_sec,
                            );

                            let web_u = provider.web_track_url(&item.id);
                            card_resp.context_menu(|ui| {
                                if ui.button(tr.ctx_play).clicked() {
                                    play_req = Some(vpath.clone());
                                    ui.close_menu();
                                }
                                if ui.button(tr.ctx_play_next).clicked() {
                                    play_next_req = Some(vpath.clone());
                                    ui.close_menu();
                                }
                                if ui.button(tr.ctx_add_to_queue).clicked() {
                                    add_queue_req = Some(vpath.clone());
                                    ui.close_menu();
                                }
                                ui.separator();
                                draw_stream_save_menu_items(
                                    ui,
                                    tr,
                                    favs_snap.contains(&vpath),
                                    &playlists_snap,
                                    &vpath,
                                    &item.album,
                                    &item.artist,
                                    &mut fav_req,
                                    &mut save_track_req,
                                    &mut save_album_req,
                                );
                                if let Some(ref u) = web_u {
                                    ui.separator();
                                    if ui.button(tr.stream_ctx_open_web).clicked() {
                                        open_web_url = Some(u.clone());
                                        ui.close_menu();
                                    }
                                }
                            });
                        }
                    });
                }
            });

        for t in thumbs_to_request {
            self.request_track_thumb(&t, ctx);
        }

        let near_bottom = scroll_out.content_size.y > scroll_out.inner_rect.height() + 20.0
            && scroll_out.state.offset.y + scroll_out.inner_rect.height()
                >= scroll_out.content_size.y - 220.0;
        let can_more = {
            let st = self.provider_state_ref(provider);
            !st.loading && !st.loading_more && st.has_more
        };
        if (load_more_clicked || near_bottom) && can_more {
            self.spawn_provider_load_more(provider, ctx);
        }

        if let Some(u) = open_web_url {
            updater::open_external_url(&u);
        }
        if let Some(p) = fav_req {
            self.toggle_favorite_path(&p);
        }
        if let Some((pl_opt, p)) = save_track_req {
            if let Some(pt) = self
                .provider_state_ref(provider)
                .tracks
                .iter()
                .find(|t| t.virtual_path() == p)
                .cloned()
            {
                self.save_stream_tracks_to_playlist(
                    pl_opt,
                    vec![(pt.to_track(), pt.cover_url)],
                    tr.toast_added_to_playlist,
                    ctx,
                );
            }
        }
        if let Some((pl_opt, alb, art)) = save_album_req {
            let feed_matches: Vec<(Track, Option<String>)> = self
                .provider_state_ref(provider)
                .tracks
                .iter()
                .filter(|t| t.album.trim().eq_ignore_ascii_case(alb.trim()))
                .map(|t| (t.to_track(), t.cover_url.clone()))
                .collect();
            self.save_stream_album_to_playlist(
                pl_opt,
                provider.prefix(),
                provider.display_name(),
                alb,
                art,
                feed_matches,
                ctx,
            );
        }
        if play_req.is_some() || play_next_req.is_some() || add_queue_req.is_some() {
            let vis_tracks: Vec<Track> = self
                .provider_state_ref(provider)
                .tracks
                .iter()
                .map(ProviderTrack::to_track)
                .collect();
            if let Some(p) = play_next_req {
                self.enqueue_track(p, true, &vis_tracks, ctx);
            }
            if let Some(p) = add_queue_req {
                self.enqueue_track(p, false, &vis_tracks, ctx);
            }
            if let Some(p) = play_req {
                let q: Vec<PathBuf> = vis_tracks.iter().map(|t| t.path.clone()).collect();
                self.play_track_from_queue(&p, q, Some(ctx), 1.0);
            }
        }
    }

    fn draw_settings_stage(&mut self, ui: &mut Ui, ctx: &Context) {
        let lang = self.config.language;
        let tr = lang.tr();
        let accent = self.current_accent();
        let bloom = self.current_bloom();
        let mut changed = false;
        let mut font_updated = false;
        let mut pick_bg_clicked = false;

        ScrollArea::vertical()
            .id_salt("soft_settings_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let col_w = ui.available_width().min(620.0);
                let pad_left = ((ui.available_width() - col_w) * 0.5).max(0.0);

                ui.horizontal(|ui| {
                    ui.add_space(pad_left);
                    ui.vertical(|ui| {
                        ui.set_max_width(col_w);
                        ui.add_space(4.0);
                        ui.label(RichText::new(tr.settings_title).size(20.0).color(accent));
                        ui.add_space(12.0);

                        // 1. Language, Scale & Typography
                        ui.label(RichText::new(tr.sec_appearance).size(11.5).color(TEXT_DIM));
                        ui.add_space(6.0);

                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(tr.lbl_language)
                                    .size(13.0)
                                    .color(TEXT_PRIMARY),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let is_en = self.config.language == Language::En;
                                if soft_pill_button_accent(
                                    ui,
                                    "lang_en",
                                    "English",
                                    Vec2::new(82.0, 28.0),
                                    is_en,
                                    is_en,
                                    accent,
                                    bloom,
                                )
                                .clicked()
                                {
                                    self.config.language = Language::En;
                                    changed = true;
                                }
                                let is_ru = self.config.language == Language::Ru;
                                if soft_pill_button_accent(
                                    ui,
                                    "lang_ru",
                                    "Русский",
                                    Vec2::new(82.0, 28.0),
                                    is_ru,
                                    is_ru,
                                    accent,
                                    bloom,
                                )
                                .clicked()
                                {
                                    self.config.language = Language::Ru;
                                    changed = true;
                                }
                            });
                        });

                        ui.add_space(4.0);
                        let (scale_tg_changed, scale_committed) = soft_param_row_deferred(
                            ui,
                            "prm_ui_scale",
                            tr.lbl_ui_scale,
                            &mut self.config.ui_scale_enabled,
                            &mut self.pending_ui_scale,
                            0.75,
                            1.35,
                            accent,
                            bloom,
                        );
                        if scale_committed {
                            self.config.ui_scale = self.pending_ui_scale.clamp(0.75, 1.35);
                            changed = true;
                        } else if scale_tg_changed {
                            self.pending_ui_scale = self.config.ui_scale;
                            changed = true;
                        }

                        ui.add_space(6.0);
                        ui.label(RichText::new(tr.lbl_font).size(13.0).color(TEXT_PRIMARY));
                        ui.add_space(4.0);

                        ui.horizontal_wrapped(|ui| {
                            for (idx, fc) in FontChoice::ALL.into_iter().enumerate() {
                                let sel = self.config.font_choice == fc;
                                let lbl = fc.label(lang);
                                let fw = (lbl.chars().count() as f32 * 6.8 + 20.0).clamp(120.0, 215.0);
                                if soft_pill_button_accent(
                                    ui,
                                    ("font_opt", idx),
                                    lbl,
                                    Vec2::new(fw, 30.0),
                                    sel,
                                    sel,
                                    accent,
                                    bloom,
                                )
                                .clicked()
                                {
                                    self.config.font_choice = fc;
                                    font_updated = true;
                                    changed = true;
                                }
                            }
                        });

                        ui.add_space(16.0);

                        // 1B. Compartments & Layout (Move Sidebar Left/Right, Deck Bottom/Top, Reset Sizes)
                        ui.label(RichText::new(tr.sec_layout).size(11.5).color(TEXT_DIM));
                        ui.add_space(6.0);

                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(tr.lbl_sidebar_pos)
                                    .size(13.0)
                                    .color(TEXT_PRIMARY),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let on_r = self.config.layout.sidebar_on_right;
                                if soft_pill_button_accent(
                                    ui,
                                    "sb_pos_right",
                                    tr.lbl_pos_right,
                                    Vec2::new(82.0, 27.0),
                                    on_r,
                                    on_r,
                                    accent,
                                    bloom,
                                )
                                .clicked()
                                {
                                    self.config.layout.sidebar_on_right = true;
                                    changed = true;
                                }
                                if soft_pill_button_accent(
                                    ui,
                                    "sb_pos_left",
                                    tr.lbl_pos_left,
                                    Vec2::new(82.0, 27.0),
                                    !on_r,
                                    !on_r,
                                    accent,
                                    bloom,
                                )
                                .clicked()
                                {
                                    self.config.layout.sidebar_on_right = false;
                                    changed = true;
                                }
                            });
                        });

                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(tr.lbl_deck_pos)
                                    .size(13.0)
                                    .color(TEXT_PRIMARY),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let on_t = self.config.layout.deck_on_top;
                                if soft_pill_button_accent(
                                    ui,
                                    "deck_pos_top",
                                    tr.lbl_pos_top,
                                    Vec2::new(82.0, 27.0),
                                    on_t,
                                    on_t,
                                    accent,
                                    bloom,
                                )
                                .clicked()
                                {
                                    self.config.layout.deck_on_top = true;
                                    changed = true;
                                }
                                if soft_pill_button_accent(
                                    ui,
                                    "deck_pos_bot",
                                    tr.lbl_pos_bottom,
                                    Vec2::new(82.0, 27.0),
                                    !on_t,
                                    !on_t,
                                    accent,
                                    bloom,
                                )
                                .clicked()
                                {
                                    self.config.layout.deck_on_top = false;
                                    changed = true;
                                }
                            });
                        });

                        ui.add_space(4.0);
                        if soft_pill_button_accent(
                            ui,
                            "btn_reset_compartments",
                            tr.btn_reset_layout,
                            Vec2::new(205.0, 27.0),
                            false,
                            false,
                            accent,
                            BloomCtx::off(),
                        )
                        .clicked()
                        {
                            self.pending_confirm = Some(PendingConfirmAction::ResetLayout);
                        }

                        ui.add_space(16.0);

                        // 1C. Audio Output Device & Tactile UI Click Sounds
                        ui.label(RichText::new(tr.sec_audio_device).size(11.5).color(TEXT_DIM));
                        ui.add_space(6.0);

                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(tr.lbl_output_device)
                                    .size(13.0)
                                    .color(TEXT_PRIMARY),
                            );
                            if soft_icon_button_accent(
                                ui,
                                "refresh_audio_devs",
                                Icon::Refresh,
                                24.0,
                                12.0,
                                false,
                                false,
                                accent,
                                BloomCtx::off(),
                            )
                            .clicked()
                            {
                                self.available_output_devices = list_output_devices();
                            }
                        });
                        ui.add_space(3.0);
                        ui.horizontal_wrapped(|ui| {
                            let is_def = self.config.output_device_name.is_none();
                            if soft_pill_button_accent(
                                ui,
                                "out_dev_default",
                                tr.lbl_default_device,
                                Vec2::new(155.0, 27.0),
                                is_def,
                                is_def,
                                accent,
                                bloom,
                            )
                            .clicked()
                            {
                                self.config.output_device_name = None;
                                self.audio.set_output_device(None);
                                changed = true;
                            }
                            let devs_snap = self.available_output_devices.clone();
                            for (di, dev_name) in devs_snap.into_iter().enumerate() {
                                let sel = self.config.output_device_name.as_deref()
                                    == Some(dev_name.as_str());
                                let short = truncate_chars(&dev_name, 30);
                                let dw = (short.chars().count() as f32 * 6.8 + 20.0).clamp(110.0, 230.0);
                                if soft_pill_button_accent(
                                    ui,
                                    ("out_dev_item", di),
                                    &short,
                                    Vec2::new(dw, 27.0),
                                    sel,
                                    sel,
                                    accent,
                                    bloom,
                                )
                                .on_hover_text(&dev_name)
                                .clicked()
                                {
                                    self.config.output_device_name = Some(dev_name.clone());
                                    self.audio.set_output_device(Some(dev_name));
                                    changed = true;
                                }
                            }
                        });
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            let ac_ic = match self.config.acoustic_mode {
                                OutputAcousticMode::Direct => Icon::Disc,
                                OutputAcousticMode::Headphones => Icon::Headphones,
                                OutputAcousticMode::Speakers => Icon::Speakers,
                            };
                            let (ic_r, _) =
                                ui.allocate_exact_size(Vec2::new(18.0, 18.0), Sense::hover());
                            paint_icon(ui.painter(), ic_r.center(), 14.0, ac_ic, accent);
                            ui.label(
                                RichText::new(tr.lbl_acoustic_mode)
                                    .size(13.0)
                                    .color(TEXT_PRIMARY),
                            );
                        });
                        ui.add_space(3.0);
                        ui.horizontal_wrapped(|ui| {
                            let ac_modes = [
                                (OutputAcousticMode::Direct, tr.lbl_ac_direct, None),
                                (
                                    OutputAcousticMode::Headphones,
                                    tr.lbl_ac_headphones,
                                    Some(tr.tip_ac_headphones),
                                ),
                                (
                                    OutputAcousticMode::Speakers,
                                    tr.lbl_ac_speakers,
                                    Some(tr.tip_ac_speakers),
                                ),
                            ];
                            for (mi, (mode, lbl, tip_opt)) in ac_modes.into_iter().enumerate() {
                                let sel = self.config.acoustic_mode == mode;
                                let mw =
                                    (lbl.chars().count() as f32 * 6.9 + 22.0).clamp(112.0, 196.0);
                                let mut resp = soft_pill_button_accent(
                                    ui,
                                    ("ac_dsp_mode", mi),
                                    lbl,
                                    Vec2::new(mw, 28.0),
                                    sel,
                                    sel,
                                    accent,
                                    bloom,
                                );
                                if let Some(tip) = tip_opt {
                                    resp = resp.on_hover_text(tip);
                                }
                                if resp.clicked() {
                                    self.config.acoustic_mode = mode;
                                    self.audio.spatial_params.set_mode(mode);
                                    changed = true;
                                }
                            }
                        });

                        ui.add_space(6.0);
                        if soft_param_row(
                            ui,
                            "prm_ui_sfx",
                            tr.opt_ui_sounds,
                            &mut self.config.ui_prefs.enable_ui_sounds,
                            Some((&mut self.config.ui_prefs.ui_sound_volume, 0.05, 1.0)),
                            accent,
                            bloom,
                        ) {
                            self.audio.ui_sfx.update(
                                self.config.ui_prefs.enable_ui_sounds,
                                self.config.ui_prefs.mute_ui_sounds_during_playback,
                                self.config.ui_prefs.ui_sound_volume,
                            );
                            changed = true;
                        }
                        if soft_param_row(
                            ui,
                            "prm_mute_sfx_play",
                            tr.opt_mute_sfx_playing,
                            &mut self.config.ui_prefs.mute_ui_sounds_during_playback,
                            None,
                            accent,
                            bloom,
                        ) {
                            self.audio.ui_sfx.update(
                                self.config.ui_prefs.enable_ui_sounds,
                                self.config.ui_prefs.mute_ui_sounds_during_playback,
                                self.config.ui_prefs.ui_sound_volume,
                            );
                            changed = true;
                        }

                        ui.add_space(16.0);

                        // 2. Track List Elements & Resizable Bottom Deck Cover Art
                        ui.label(RichText::new(tr.sec_columns).size(11.5).color(TEXT_DIM));
                        ui.add_space(6.0);

                        let mut custom_deck_cov =
                            (self.config.ui_prefs.deck_cover_size - 40.0).abs() > 1.5;
                        if soft_param_row(
                            ui,
                            "prm_deck_cov_sz",
                            tr.opt_deck_cover_size,
                            &mut custom_deck_cov,
                            Some((&mut self.config.ui_prefs.deck_cover_size, 28.0, 116.0)),
                            accent,
                            bloom,
                        ) {
                            if !custom_deck_cov {
                                self.config.ui_prefs.deck_cover_size = 40.0;
                            } else if (self.config.ui_prefs.deck_cover_size - 40.0).abs() <= 1.5 {
                                self.config.ui_prefs.deck_cover_size = 68.0;
                            }
                            changed = true;
                        }

                        changed |= soft_param_row(
                            ui,
                            "tg_lcov",
                            tr.opt_show_list_covers,
                            &mut self.config.ui_prefs.show_list_covers,
                            None,
                            accent,
                            bloom,
                        );

                        let mut custom_rows_on =
                            (self.config.ui_prefs.row_scale - 1.0).abs() > 0.02;
                        if soft_param_row(
                            ui,
                            "prm_row_sc",
                            tr.opt_row_scale,
                            &mut custom_rows_on,
                            Some((&mut self.config.ui_prefs.row_scale, 0.80, 1.35)),
                            accent,
                            bloom,
                        ) {
                            if !custom_rows_on {
                                self.config.ui_prefs.row_scale = 1.0;
                            }
                            changed = true;
                        }

                        changed |= soft_param_row(
                            ui,
                            "tg_sbar",
                            tr.opt_show_sort_bar,
                            &mut self.config.ui_prefs.show_sort_bar,
                            None,
                            accent,
                            bloom,
                        );
                        changed |= soft_param_row(
                            ui,
                            "tg_num",
                            tr.opt_show_numbers,
                            &mut self.config.ui_prefs.show_track_numbers,
                            None,
                            accent,
                            bloom,
                        );
                        changed |= soft_param_row(
                            ui,
                            "tg_gen",
                            tr.opt_show_genre,
                            &mut self.config.ui_prefs.show_genre_column,
                            None,
                            accent,
                            bloom,
                        );
                        changed |= soft_param_row(
                            ui,
                            "tg_alb",
                            tr.opt_show_album,
                            &mut self.config.ui_prefs.show_album_subtitle,
                            None,
                            accent,
                            bloom,
                        );
                        changed |= soft_param_row(
                            ui,
                            "tg_qual",
                            tr.opt_show_quality,
                            &mut self.config.ui_prefs.show_quality_column,
                            None,
                            accent,
                            bloom,
                        );
                        changed |= soft_param_row(
                            ui,
                            "tg_dur",
                            tr.opt_show_duration,
                            &mut self.config.ui_prefs.show_duration_column,
                            None,
                            accent,
                            bloom,
                        );
                        changed |= soft_param_row(
                            ui,
                            "tg_bdg",
                            tr.opt_show_badges,
                            &mut self.config.ui_prefs.show_badges,
                            None,
                            accent,
                            bloom,
                        );
                        changed |= soft_param_row(
                            ui,
                            "tg_sig",
                            tr.opt_signal_info,
                            &mut self.config.ui_prefs.show_signal_info,
                            None,
                            accent,
                            bloom,
                        );

                        ui.add_space(16.0);

                        // 3. Authentic Diffuse Configuration
                        ui.label(RichText::new(tr.sec_diffuse_cfg).size(11.5).color(TEXT_DIM));
                        ui.add_space(6.0);

                        changed |= soft_param_row(
                            ui,
                            "prm_diffuse_fluid",
                            tr.opt_fluid,
                            &mut self.config.ui_prefs.dynamic_cover_theme,
                            Some((&mut self.config.ui_prefs.fluid_scale, 0.15, 1.45)),
                            accent,
                            bloom,
                        );
                        changed |= soft_dual_range_row(
                            ui,
                            "prm_fluid_speed_minmax",
                            tr.lbl_fluid_speed,
                            &mut self.config.ui_prefs.fluid_speed_min,
                            &mut self.config.ui_prefs.fluid_speed_max,
                            0.05,
                            1.80,
                            accent,
                        );

                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(tr.lbl_graphics)
                                    .size(13.0)
                                    .color(TEXT_PRIMARY),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let is_fluted = self.config.ui_prefs.graphics_mode
                                    == DiffuseGraphicsMode::FlutedGlass;
                                if soft_pill_button_accent(
                                    ui,
                                    "gfx_fluted",
                                    tr.lbl_fluted,
                                    Vec2::new(124.0, 27.0),
                                    is_fluted,
                                    is_fluted,
                                    accent,
                                    bloom,
                                )
                                .clicked()
                                {
                                    self.config.ui_prefs.graphics_mode =
                                        DiffuseGraphicsMode::FlutedGlass;
                                    changed = true;
                                }
                                let is_blur = self.config.ui_prefs.graphics_mode
                                    == DiffuseGraphicsMode::Blur;
                                if soft_pill_button_accent(
                                    ui,
                                    "gfx_blur",
                                    tr.lbl_blur,
                                    Vec2::new(98.0, 27.0),
                                    is_blur,
                                    is_blur,
                                    accent,
                                    bloom,
                                )
                                .clicked()
                                {
                                    self.config.ui_prefs.graphics_mode =
                                        DiffuseGraphicsMode::Blur;
                                    changed = true;
                                }
                            });
                        });

                        changed |= soft_param_row(
                            ui,
                            "prm_react_bg",
                            tr.opt_live_beats,
                            &mut self.config.ui_prefs.audio_reactive_bg,
                            Some((&mut self.config.ui_prefs.audio_react_strength, 0.1, 1.4)),
                            accent,
                            bloom,
                        );
                        changed |= soft_param_row(
                            ui,
                            "prm_preserve_pause",
                            tr.opt_preserve_pause,
                            &mut self.config.ui_prefs.preserve_after_pause,
                            None,
                            accent,
                            bloom,
                        );

                        ui.label(
                            RichText::new(tr.lbl_default_palette)
                                .size(12.5)
                                .color(TEXT_PRIMARY),
                        );
                        ui.horizontal_wrapped(|ui| {
                            for (pi, pal) in DefaultFluidPalette::ALL.into_iter().enumerate() {
                                let lbl = match lang {
                                    Language::Ru => pal.label_ru(),
                                    Language::En => pal.label_en(),
                                };
                                let sel = self.config.ui_prefs.default_palette == pal;
                                let pw =
                                    (lbl.chars().count() as f32 * 6.8 + 20.0).clamp(96.0, 146.0);
                                let pal_acc = pal.to_cover_palette().accent_color();
                                if soft_pill_button_accent(
                                    ui,
                                    ("def_pal_pill", pi),
                                    lbl,
                                    Vec2::new(pw, 26.0),
                                    sel,
                                    sel,
                                    if sel { accent } else { pal_acc },
                                    bloom,
                                )
                                .clicked()
                                {
                                    self.config.ui_prefs.default_palette = pal;
                                    self.diffuse.trigger_palette_preview(pal);
                                    if self.current_track.is_none()
                                        || !self.current_track_has_cover
                                        || self.config.ui_prefs.lock_default_palette
                                    {
                                        self.diffuse.reset_to_default(pal);
                                    }
                                    if pal != DefaultFluidPalette::ObsidianMist
                                        && !self.config.ui_prefs.dynamic_cover_theme
                                    {
                                        self.config.ui_prefs.dynamic_cover_theme = true;
                                    }
                                    changed = true;
                                }
                            }
                        });
                        changed |= soft_param_row(
                            ui,
                            "prm_lock_def_pal",
                            tr.opt_lock_palette,
                            &mut self.config.ui_prefs.lock_default_palette,
                            None,
                            accent,
                            bloom,
                        );

                        changed |= soft_param_row(
                            ui,
                            "prm_perf_mode",
                            tr.opt_performance,
                            &mut self.config.ui_prefs.performance_mode,
                            None,
                            accent,
                            bloom,
                        );
                        if soft_param_row(
                            ui,
                            "prm_ultra_perf_mode",
                            tr.opt_ultra_performance,
                            &mut self.config.ui_prefs.ultra_performance_mode,
                            None,
                            accent,
                            bloom,
                        ) {
                            if self.config.ui_prefs.ultra_performance_mode {
                                self.tile_thumbs.clear();
                                self.pending_thumbs.clear();
                            }
                            changed = true;
                        }
                        ui.horizontal(|ui| {
                            ui.add_space(8.0);
                            ui.label(
                                RichText::new(tr.tip_ultra_performance)
                                    .size(11.0)
                                    .color(TEXT_DIM),
                            );
                        });
                        changed |= soft_param_row(
                            ui,
                            "prm_adaptive_fps",
                            tr.opt_adaptive_fps,
                            &mut self.config.ui_prefs.adaptive_fps,
                            None,
                            accent,
                            bloom,
                        );
                        ui.horizontal(|ui| {
                            ui.add_space(8.0);
                            ui.label(
                                RichText::new(tr.tip_adaptive_fps)
                                    .size(11.0)
                                    .color(TEXT_DIM),
                            );
                        });
                        changed |= soft_param_row(
                            ui,
                            "prm_legib_scrim",
                            tr.opt_legibility,
                            &mut self.config.ui_prefs.legibility_scrim,
                            Some((&mut self.config.ui_prefs.legibility_strength, 0.15, 1.0)),
                            accent,
                            bloom,
                        );
                        changed |= soft_param_row(
                            ui,
                            "prm_bloom",
                            tr.opt_bloom,
                            &mut self.config.ui_prefs.enable_bloom,
                            Some((&mut self.config.ui_prefs.bloom_strength, 0.05, 1.25)),
                            accent,
                            bloom,
                        );
                        changed |= soft_param_row(
                            ui,
                            "prm_custom_bg",
                            tr.lbl_custom_bg,
                            &mut self.config.ui_prefs.enable_custom_bg,
                            Some((&mut self.config.ui_prefs.custom_bg_dim, 0.10, 0.90)),
                            accent,
                            bloom,
                        );

                        ui.horizontal(|ui| {
                            if soft_pill_button_accent(
                                ui,
                                "btn_sel_bg",
                                tr.btn_pick_bg,
                                Vec2::new(118.0, 26.0),
                                self.config.ui_prefs.custom_background_path.is_some(),
                                false,
                                accent,
                                bloom,
                            )
                            .clicked()
                            {
                                pick_bg_clicked = true;
                            }
                            if self.config.ui_prefs.custom_background_path.is_some()
                                && soft_pill_button_accent(
                                    ui,
                                    "btn_clr_bg",
                                    tr.btn_clear_bg,
                                    Vec2::new(82.0, 26.0),
                                    false,
                                    false,
                                    accent,
                                    BloomCtx::off(),
                                )
                                .clicked()
                            {
                                self.config.ui_prefs.custom_background_path = None;
                                self.config.ui_prefs.enable_custom_bg = false;
                                changed = true;
                            }
                        });

                        ui.add_space(16.0);

                        // 4. Animations & Live Visualizer
                        ui.label(RichText::new(tr.sec_effects).size(11.5).color(TEXT_DIM));
                        ui.add_space(6.0);

                        changed |= soft_param_row(
                            ui,
                            "prm_stars",
                            tr.opt_starfield,
                            &mut self.config.ui_prefs.enable_starfield,
                            Some((&mut self.config.ui_prefs.starfield_intensity, 0.1, 1.3)),
                            accent,
                            bloom,
                        );
                        changed |= soft_param_row(
                            ui,
                            "prm_mblur",
                            tr.opt_motion_blur,
                            &mut self.config.ui_prefs.enable_motion_blur,
                            Some((&mut self.config.ui_prefs.motion_blur_amount, 0.1, 1.3)),
                            accent,
                            bloom,
                        );
                        changed |= soft_param_row(
                            ui,
                            "prm_viz",
                            tr.opt_live_visualizer,
                            &mut self.config.ui_prefs.enable_live_visualizer,
                            Some((&mut self.config.ui_prefs.visualizer_height, 0.1, 1.4)),
                            accent,
                            bloom,
                        );

                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                RichText::new(tr.lbl_viz_style)
                                    .size(12.5)
                                    .color(TEXT_PRIMARY),
                            );
                            for (vi, style) in VisualizerStyle::ALL.into_iter().enumerate() {
                                let lbl = match lang {
                                    Language::Ru => style.label_ru(),
                                    Language::En => style.label_en(),
                                };
                                let sel = self.config.ui_prefs.visualizer_style == style;
                                let vw =
                                    (lbl.chars().count() as f32 * 6.8 + 20.0).clamp(84.0, 142.0);
                                if soft_pill_button_accent(
                                    ui,
                                    ("viz_style_pill", vi),
                                    lbl,
                                    Vec2::new(vw, 26.0),
                                    sel,
                                    sel,
                                    accent,
                                    bloom,
                                )
                                .clicked()
                                {
                                    self.config.ui_prefs.visualizer_style = style;
                                    if !self.config.ui_prefs.enable_live_visualizer {
                                        self.config.ui_prefs.enable_live_visualizer = true;
                                    }
                                    changed = true;
                                }
                            }
                        });

                        let mut custom_sens_on =
                            (self.config.ui_prefs.visualizer_sensitivity - 1.0).abs() > 0.03;
                        if soft_param_row(
                            ui,
                            "prm_viz_sens",
                            tr.lbl_viz_sensitivity,
                            &mut custom_sens_on,
                            Some((&mut self.config.ui_prefs.visualizer_sensitivity, 0.25, 2.80)),
                            accent,
                            bloom,
                        ) {
                            if !custom_sens_on {
                                self.config.ui_prefs.visualizer_sensitivity = 1.0;
                            } else if (self.config.ui_prefs.visualizer_sensitivity - 1.0).abs()
                                <= 0.03
                            {
                                self.config.ui_prefs.visualizer_sensitivity = 1.40;
                            }
                            changed = true;
                        }

                        changed |= soft_param_row(
                            ui,
                            "prm_show_seek_dot",
                            tr.opt_show_seek_dot,
                            &mut self.config.ui_prefs.show_seek_dot,
                            None,
                            accent,
                            bloom,
                        );
                        changed |= soft_param_row(
                            ui,
                            "prm_dyn_cov_border",
                            tr.opt_dynamic_cover_border,
                            &mut self.config.ui_prefs.enable_dynamic_cover_border,
                            None,
                            accent,
                            bloom,
                        );
                        changed |= soft_param_row(
                            ui,
                            "prm_kar_extra",
                            tr.opt_karaoke_extra,
                            &mut self.config.ui_prefs.karaoke_show_extra_tools,
                            None,
                            accent,
                            bloom,
                        );

                        changed |= soft_param_row(
                            ui,
                            "prm_lrc",
                            tr.opt_auto_lyrics,
                            &mut self.config.ui_prefs.auto_switch_to_lyrics,
                            Some((&mut self.config.ui_prefs.lyrics_font_scale, 0.75, 1.40)),
                            accent,
                            bloom,
                        );

                        // Full 0% .. 100% panel opacity range!
                        let mut panel_op_on = self.config.ui_prefs.panel_opacity > 0.02;
                        if soft_param_row(
                            ui,
                            "prm_pop",
                            &format!(
                                "{} ({:.0}%)",
                                tr.opt_panel_opacity,
                                self.config.ui_prefs.panel_opacity.clamp(0.0, 1.0) * 100.0
                            ),
                            &mut panel_op_on,
                            Some((&mut self.config.ui_prefs.panel_opacity, 0.0, 1.0)),
                            accent,
                            bloom,
                        ) {
                            if !panel_op_on {
                                self.config.ui_prefs.panel_opacity = 0.0;
                            } else if self.config.ui_prefs.panel_opacity <= 0.02 {
                                self.config.ui_prefs.panel_opacity = 0.90;
                            }
                            changed = true;
                        }

                        ui.add_space(16.0);

                        // 5. SpicyLyrics (spicylyrics.org) Built-in Word-Synced Karaoke Integration
                        ui.label(RichText::new(tr.sec_spicy_lyrics).size(11.5).color(TEXT_DIM));
                        ui.add_space(6.0);

                        if soft_param_row(
                            ui,
                            "prm_enable_spicy",
                            tr.opt_enable_spicy,
                            &mut self.config.ui_prefs.enable_spicy_lyrics,
                            None,
                            accent,
                            bloom,
                        ) {
                            changed = true;
                            if self.config.ui_prefs.enable_spicy_lyrics {
                                self.spawn_spicy_library_autoscanner(Some(ctx));
                            }
                        }
                        ui.horizontal(|ui| {
                            ui.add_space(8.0);
                            ui.label(
                                RichText::new(tr.lbl_spicy_credit)
                                    .size(11.0)
                                    .color(TEXT_DIM),
                            );
                        });

                        ui.add_space(16.0);

                        // 6. Automatic & Manual GitHub Releases Update Checker
                        ui.label(RichText::new(tr.sec_updates).size(11.5).color(TEXT_DIM));
                        ui.add_space(6.0);

                        if soft_param_row(
                            ui,
                            "prm_auto_updates",
                            tr.opt_auto_updates,
                            &mut self.config.auto_check_updates,
                            None,
                            accent,
                            bloom,
                        ) {
                            changed = true;
                        }

                        ui.add_space(6.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 10.0;
                            ui.label(
                                RichText::new(format!("VOID v{CURRENT_VERSION}"))
                                    .size(12.0)
                                    .monospace()
                                    .color(TEXT_SECONDARY),
                            );
                            let check_lbl = if self.checking_updates {
                                tr.lbl_checking_updates
                            } else {
                                tr.btn_check_updates
                            };
                            if soft_pill_button_accent(
                                ui,
                                "btn_manual_upd_check",
                                check_lbl,
                                Vec2::new(186.0, 28.0),
                                false,
                                false,
                                accent,
                                BloomCtx::off(),
                            )
                            .clicked()
                                && !self.checking_updates
                            {
                                self.spawn_update_check(true, Some(ctx));
                            }
                            if let Some(ref info) = self.available_update.clone() {
                                let dl_lbl =
                                    format!("{} v{}", tr.btn_download_update, info.version_clean);
                                if soft_pill_button_accent(
                                    ui,
                                    "btn_settings_dl_upd",
                                    &dl_lbl,
                                    Vec2::new(138.0, 28.0),
                                    true,
                                    true,
                                    accent,
                                    bloom,
                                )
                                .clicked()
                                {
                                    updater::open_external_url(&info.html_url);
                                }
                            }
                            if let Some((ref msg, is_err)) = self.update_status_msg {
                                let col = if is_err {
                                    Color32::from_rgb(240, 125, 125)
                                } else if self.available_update.is_some() {
                                    accent
                                } else {
                                    TEXT_SECONDARY
                                };
                                ui.label(RichText::new(msg).size(12.0).color(col));
                            }
                        });

                        ui.add_space(16.0);

                        // 6b. Error Logs & Diagnostics
                        ui.label(RichText::new(tr.sec_error_logs).size(11.5).color(TEXT_DIM));
                        ui.add_space(6.0);
                        if soft_param_row(
                            ui,
                            "prm_error_logging",
                            tr.opt_enable_error_logging,
                            &mut self.config.enable_error_logging,
                            None,
                            accent,
                            bloom,
                        ) {
                            error_log::configure(
                                self.config.enable_error_logging,
                                self.config.auto_send_error_reports,
                                self.config.error_report_webhook_url.clone(),
                            );
                            changed = true;
                        }
                        if soft_param_row(
                            ui,
                            "prm_auto_send_errors",
                            tr.opt_auto_send_errors,
                            &mut self.config.auto_send_error_reports,
                            None,
                            accent,
                            bloom,
                        ) {
                            error_log::configure(
                                self.config.enable_error_logging,
                                self.config.auto_send_error_reports,
                                self.config.error_report_webhook_url.clone(),
                            );
                            changed = true;
                        }
                        ui.add_space(4.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
                            ui.label(
                                RichText::new(tr.lbl_error_webhook)
                                    .size(12.0)
                                    .color(TEXT_SECONDARY),
                            );
                            ui.add_sized(
                                Vec2::new(230.0, 26.0),
                                egui::TextEdit::singleline(
                                    &mut self.config.error_report_webhook_url,
                                )
                                .hint_text("https://discord.com/api/webhooks/..."),
                            );
                            if soft_pill_button_accent(
                                ui,
                                "btn_error_webhook_apply",
                                tr.btn_apply,
                                Vec2::new(104.0, 26.0),
                                false,
                                false,
                                accent,
                                BloomCtx::off(),
                            )
                            .clicked()
                            {
                                error_log::configure(
                                    self.config.enable_error_logging,
                                    self.config.auto_send_error_reports,
                                    self.config.error_report_webhook_url.clone(),
                                );
                                changed = true;
                            }
                        });
                        ui.add_space(6.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
                            if soft_pill_button_accent(
                                ui,
                                "btn_err_github_issue",
                                tr.btn_send_github_issue,
                                Vec2::new(164.0, 28.0),
                                true,
                                true,
                                accent,
                                bloom,
                            )
                            .clicked()
                            {
                                let url = error_log::build_github_issue_url(CURRENT_VERSION);
                                updater::open_external_url(&url);
                            }
                            if !self.config.error_report_webhook_url.trim().is_empty()
                                && soft_pill_button_accent(
                                    ui,
                                    "btn_err_send_webhook",
                                    tr.btn_send_webhook_now,
                                    Vec2::new(146.0, 28.0),
                                    false,
                                    false,
                                    accent,
                                    BloomCtx::off(),
                                )
                                .clicked()
                                && !self.error_report_sending
                            {
                                self.error_report_sending = true;
                                let webhook_url = self.config.error_report_webhook_url.clone();
                                let tx = self.track_assets_tx.clone();
                                let ctx_clone = ctx.clone();
                                std::thread::spawn(move || {
                                    let result =
                                        error_log::send_report_now(CURRENT_VERSION, &webhook_url);
                                    let _ = tx.send(TrackAsyncEvent::ErrorReportSent { result });
                                    ctx_clone.request_repaint();
                                });
                            }
                            if soft_pill_button_accent(
                                ui,
                                "btn_err_copy_log",
                                tr.btn_copy_error_log,
                                Vec2::new(138.0, 28.0),
                                false,
                                false,
                                accent,
                                BloomCtx::off(),
                            )
                            .clicked()
                            {
                                let report = error_log::build_diagnostic_report(CURRENT_VERSION);
                                ctx.copy_text(report);
                                self.action_toast = Some((tr.toast_log_copied.to_string(), 2.2));
                            }
                            if soft_pill_button_accent(
                                ui,
                                "btn_err_open_folder",
                                tr.btn_open_log_folder,
                                Vec2::new(162.0, 28.0),
                                false,
                                false,
                                accent,
                                BloomCtx::off(),
                            )
                            .clicked()
                            {
                                open_log_location();
                            }
                            if error_log::entry_count() > 0
                                && soft_pill_button_accent(
                                    ui,
                                    "btn_err_clear_logs",
                                    tr.btn_clear_error_logs,
                                    Vec2::new(124.0, 28.0),
                                    false,
                                    false,
                                    Color32::from_rgb(235, 92, 92),
                                    BloomCtx::off(),
                                )
                                .clicked()
                            {
                                self.pending_confirm = Some(PendingConfirmAction::ClearErrorLogs);
                            }
                        });
                        ui.add_space(6.0);
                        let recent_errs = error_log::recent_entries();
                        ui.label(
                            RichText::new(format!(
                                "{}: {}",
                                tr.lbl_logged_errors_count,
                                recent_errs.len()
                            ))
                            .size(11.5)
                            .color(TEXT_SECONDARY),
                        );
                        ui.add_space(4.0);
                        egui::Frame::NONE
                            .fill(Color32::from_rgba_unmultiplied(8, 9, 13, 195))
                            .corner_radius(CornerRadius::same(10))
                            .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                            .inner_margin(Margin::symmetric(10, 8))
                            .show(ui, |ui| {
                                if recent_errs.is_empty() {
                                    ui.label(
                                        RichText::new(tr.lbl_no_errors_yet)
                                            .size(11.0)
                                            .color(TEXT_DIM),
                                    );
                                } else {
                                    let skip = recent_errs.len().saturating_sub(6);
                                    for entry in recent_errs.iter().skip(skip) {
                                        let col = if entry.level == "PANIC" {
                                            Color32::from_rgb(245, 110, 110)
                                        } else {
                                            Color32::from_rgb(235, 165, 120)
                                        };
                                        let preview: String =
                                            entry.message.chars().take(120).collect();
                                        ui.label(
                                            RichText::new(format!(
                                                "[{}] [{}] {}",
                                                entry.timestamp_utc, entry.category, preview
                                            ))
                                            .size(10.5)
                                            .monospace()
                                            .color(col),
                                        );
                                    }
                                }
                            });
                        ui.add_space(4.0);
                        ui.label(RichText::new(tr.hint_error_logs).size(11.0).color(TEXT_DIM));

                        ui.add_space(16.0);

                        // 7. Sidebar Tab Visibility & Order Manager
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(tr.sec_sidebar_tabs).size(11.5).color(TEXT_DIM));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if soft_pill_button_accent(
                                    ui,
                                    "btn_reset_sb_tabs",
                                    tr.btn_reset_tabs,
                                    Vec2::new(138.0, 24.0),
                                    false,
                                    false,
                                    accent,
                                    BloomCtx::off(),
                                )
                                .clicked()
                                {
                                    self.config.reset_sidebar_tabs();
                                }
                            });
                        });
                        ui.add_space(6.0);
                        let tab_snapshot = self.config.sidebar_tabs.clone();
                        let vis_cnt = tab_snapshot.iter().filter(|e| e.visible).count();
                        let mut move_tab_req: Option<(SidebarTabId, isize)> = None;
                        let mut toggle_tab_req: Option<(SidebarTabId, bool)> = None;
                        for (idx, entry) in tab_snapshot.iter().enumerate() {
                            let (_, lbl) = sidebar_tab_meta(entry.id, tr);
                            let mut vis = entry.visible;
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                if soft_param_row(
                                    ui,
                                    ("prm_sb_tab_vis", entry.id),
                                    lbl,
                                    &mut vis,
                                    None,
                                    accent,
                                    bloom,
                                ) {
                                    if vis || vis_cnt > 1 {
                                        toggle_tab_req = Some((entry.id, vis));
                                    }
                                }
                                if idx > 0
                                    && soft_pill_button_accent(
                                        ui,
                                        ("sb_tab_up", entry.id),
                                        "↑",
                                        Vec2::new(28.0, 24.0),
                                        false,
                                        false,
                                        accent,
                                        BloomCtx::off(),
                                    )
                                    .clicked()
                                {
                                    move_tab_req = Some((entry.id, -1));
                                }
                                if idx + 1 < tab_snapshot.len()
                                    && soft_pill_button_accent(
                                        ui,
                                        ("sb_tab_dn", entry.id),
                                        "↓",
                                        Vec2::new(28.0, 24.0),
                                        false,
                                        false,
                                        accent,
                                        BloomCtx::off(),
                                    )
                                    .clicked()
                                {
                                    move_tab_req = Some((entry.id, 1));
                                }
                            });
                        }
                        if let Some((id, delta)) = move_tab_req {
                            self.config.move_sidebar_tab(id, delta);
                        }
                        if let Some((id, vis)) = toggle_tab_req {
                            self.config.set_sidebar_tab_visible(id, vis);
                        }

                        ui.add_space(24.0);
                    });
                });
            });

        if pick_bg_clicked {
            self.pick_custom_background();
        }
        if font_updated {
            apply_font_choice(ctx, self.config.font_choice);
        }
        if changed {
            self.config.save();
        }
    }

    fn draw_onboarding_modal(&mut self, ctx: &Context) {
        let tr = self.config.language.tr();
        let accent = self.current_accent();
        let bloom = self.current_bloom();
        let screen = ctx.screen_rect();
        let dim_painter = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::new("soft_onboarding_dim"),
        ));
        dim_painter.rect_filled(
            screen.shrink(4.0),
            CornerRadius::same(22),
            Color32::from_rgba_unmultiplied(4, 4, 6, 210),
        );

        egui::Window::new("soft_first_run_modal")
            .title_bar(false)
            .collapsible(false)
            .resizable(false)
            .order(egui::Order::Tooltip)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .fixed_size(Vec2::new(410.0, 230.0))
            .frame(
                egui::Frame::NONE
                    .fill(Color32::from_rgb(14, 14, 18))
                    .corner_radius(CornerRadius::same(20))
                    .stroke(Stroke::new(1.0_f32, BORDER_SOFT))
                    .inner_margin(Margin::same(24)),
            )
            .show(ctx, |ui| {
                ui.vertical_centered(|ui| {
                    ui.label(RichText::new("VOID").size(15.0).color(TEXT_SECONDARY));
                    ui.add_space(8.0);
                    ui.label(
                        RichText::new(tr.choose_music_folder)
                            .size(19.0)
                            .color(PEARL_WHITE),
                    );
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(tr.welcome_subtitle)
                            .size(12.0)
                            .color(TEXT_SECONDARY),
                    );
                    ui.add_space(18.0);

                    if soft_pill_button_accent(
                        ui,
                        "modal_choose_dir",
                        tr.choose_music_folder,
                        Vec2::new(260.0, 38.0),
                        true,
                        true,
                        accent,
                        bloom,
                    )
                    .clicked()
                    {
                        self.pick_primary_music_folder(true);
                    }

                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        let pair_w = 110.0 * 2.0 + ui.spacing().item_spacing.x;
                        let pad = ((ui.available_width() - pair_w) * 0.5).max(0.0);
                        ui.add_space(pad);
                        if soft_pill_button_accent(
                            ui,
                            "modal_open_f",
                            tr.open_single_file,
                            Vec2::new(110.0, 28.0),
                            false,
                            false,
                            accent,
                            BloomCtx::off(),
                        )
                        .clicked()
                        {
                            self.pick_single_media_file();
                        }
                        if soft_pill_button_accent(
                            ui,
                            "modal_skip_now",
                            tr.skip_for_now,
                            Vec2::new(110.0, 28.0),
                            false,
                            false,
                            accent,
                            BloomCtx::off(),
                        )
                        .clicked()
                        {
                            self.config.first_launch_completed = true;
                            self.config.save();
                            self.show_folder_onboarding = false;
                        }
                    });
                });
            });
    }

    fn draw_bottom_deck(
        &mut self,
        ui: &mut Ui,
        ctx: &Context,
        deck_card: Rect,
        now: f64,
        compact: bool,
    ) {
        let tr = self.config.language.tr();
        let blur_amt = self.current_blur_amt();
        let bloom = self.current_bloom();
        let accent = self.current_accent();

        let deck_bounds = ui.max_rect();
        let has_art = self.current_track.is_some();
        let cfg_art = self.config.ui_prefs.deck_cover_size.clamp(28.0, 116.0);
        let max_fit_art = (deck_card.height() - 12.0).clamp(28.0, 116.0);
        let art_s = cfg_art.min(max_fit_art);
        // When the user enlarges the deck cover past 44px, it spans both deck rows cleanly on the far left!
        let span_both_rows = has_art && art_s > 44.0;
        let lift_t = if has_art && !span_both_rows {
            self.cover_lift_spring.pos.clamp(0.0, 1.0)
        } else {
            0.0
        };

        // Row 1: Seek Bar
        let mut top_left_art_anchor = Pos2::ZERO;
        let live_pos = self.audio.telemetry.position_secs();
        let dur = self.effective_duration();

        if span_both_rows {
            let v_pad = ((deck_bounds.height() - 68.0) * 0.5).max(0.0);
            if v_pad > 1.0 {
                ui.add_space(v_pad);
            }
        }

        let seek_out = ui
            .horizontal(|ui| {
                top_left_art_anchor = Pos2::new(ui.cursor().left(), ui.cursor().top());
                if span_both_rows {
                    ui.add_space(art_s + 12.0);
                } else if lift_t > 0.005 {
                    ui.add_space((art_s + 10.0) * lift_t);
                }
                draw_live_frequency_seek_bar(
                    ui,
                    &self.spectrum,
                    live_pos,
                    dur,
                    self.current_track.is_some(),
                    !self.is_ultra_perf() && self.config.ui_prefs.enable_live_visualizer,
                    self.config.ui_prefs.visualizer_style,
                    self.config.ui_prefs.visualizer_height,
                    self.config.ui_prefs.visualizer_sensitivity,
                    self.config.ui_prefs.show_seek_dot,
                    bloom,
                    accent,
                    compact,
                    now,
                    self.seeking_drag_value,
                )
            })
            .inner;

        if seek_out.is_dragging {
            self.seeking_drag_value = seek_out.drag_preview_secs;
        } else {
            self.seeking_drag_value = None;
        }
        if let Some(target_secs) = seek_out.seek_to_secs {
            self.seek_audio(target_secs);
        }

        // Row 2: Explicit 3-Zone Non-Overlapping Layout
        let row_h = (if compact { 34.0_f32 } else { 40.0_f32 }).min(ui.available_height().max(32.0));
        let (row_rect, _) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), row_h), Sense::hover());

        let very_narrow = row_rect.width() < 560.0;
        let btn_box = if very_narrow {
            27.0
        } else if compact {
            30.0
        } else {
            34.0
        };
        let play_box = if very_narrow {
            31.0
        } else if compact {
            34.0
        } else {
            40.0
        };
        let sp = ui.spacing().item_spacing.x;
        let controls_w = btn_box * 4.0 + play_box + sp * 4.0 + 4.0;

        let center_rect = Rect::from_center_size(
            row_rect.center(),
            Vec2::new(controls_w.min(row_rect.width()), row_h),
        );
        let left_rect = Rect::from_min_max(
            row_rect.min,
            Pos2::new((center_rect.left() - 6.0).max(row_rect.left()), row_rect.bottom()),
        );
        let right_rect = Rect::from_min_max(
            Pos2::new((center_rect.right() + 6.0).min(row_rect.right()), row_rect.top()),
            row_rect.max,
        );

        let bot_left_art_anchor = Pos2::new(
            left_rect.left(),
            left_rect.center().y - art_s * 0.5,
        );

        // LEFT ZONE: Cover Indent + Favorite + Track Title & Artist (strictly clipped!)
        if left_rect.width() > 28.0 {
            let mut left_ui = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(left_rect)
                    .layout(Layout::left_to_right(Align::Center)),
            );
            left_ui.set_clip_rect(left_rect);

            let skip_x = self.skip_spring.pos * 0.40;
            let skip_vel = Vec2::new(self.skip_spring.vel * 0.40, 0.0);

            if let Some(ref track) = self.current_track.clone() {
                if span_both_rows {
                    left_ui.add_space(art_s + 12.0);
                } else if lift_t < 0.995 {
                    left_ui.add_space((art_s + 6.0) * (1.0 - lift_t));
                }

                if left_ui.available_width() >= btn_box {
                    let is_fav = self.config.is_favorite(&track.path);
                    let heart_ic = if is_fav {
                        Icon::HeartFilled
                    } else {
                        Icon::HeartOutline
                    };
                    if soft_icon_button_accent(
                        &mut left_ui,
                        "deck_fav_btn",
                        heart_ic,
                        btn_box,
                        14.0,
                        is_fav,
                        false,
                        accent,
                        bloom,
                    )
                    .clicked()
                    {
                        self.toggle_favorite_path(&track.path);
                    }
                }

                let avail_w = left_ui.available_width();
                if avail_w > 18.0 {
                    let info_h = if compact { 30.0 } else { 36.0 };
                    let (info_rect, info_resp) =
                        left_ui.allocate_exact_size(Vec2::new(avail_w, info_h), Sense::click());
                    let info_resp = info_resp.on_hover_cursor(CursorIcon::PointingHand);
                    let painter = left_ui.painter_at(info_rect.intersect(left_rect));

                    if let Some(ref ghost) = self.outgoing_ghost {
                        let t_rem = (self.skip_spring.pos.abs() / 82.0).clamp(0.0, 1.0);
                        let out_x = -ghost.direction * (1.0 - t_rem) * 40.0;
                        let ghost_a = (t_rem * 85.0) as u8;
                        if ghost_a > 5 {
                            painter.text(
                                Pos2::new(info_rect.left() + out_x, info_rect.top() + 1.0),
                                Align2::LEFT_TOP,
                                &ghost.title,
                                FontId::proportional(if compact { 12.5 } else { 13.5 }),
                                Color32::from_rgba_unmultiplied(236, 236, 240, ghost_a),
                            );
                        }
                    }

                    draw_motion_blurred_text(
                        &painter,
                        Pos2::new(info_rect.left() + skip_x, info_rect.top() + 1.0),
                        Align2::LEFT_TOP,
                        &track.title,
                        FontId::proportional(if compact { 12.5 } else { 13.5 }),
                        accent,
                        skip_vel,
                        blur_amt,
                    );
                    draw_motion_blurred_text(
                        &painter,
                        Pos2::new(info_rect.left() + skip_x * 0.7, info_rect.bottom() - 1.0),
                        Align2::LEFT_BOTTOM,
                        &track.artist,
                        FontId::proportional(if compact { 10.5 } else { 11.5 }),
                        TEXT_SECONDARY,
                        skip_vel * 0.7,
                        blur_amt,
                    );

                    if info_resp.clicked() {
                        self.switch_center_mode(CenterMode::NowPlaying);
                    }
                }
            }
        }

        // CENTER ZONE: 5 Transport Buttons (Shuffle, Prev, Play/Pause, Next, Repeat)
        {
            let mut center_ui = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(center_rect)
                    .layout(Layout::left_to_right(Align::Center)),
            );
            let inner_pad = ((center_rect.width() - (btn_box * 4.0 + play_box + sp * 4.0)) * 0.5)
                .max(0.0);
            center_ui.add_space(inner_pad);

            let shuf = self.config.shuffle;
            if soft_icon_button_accent(
                &mut center_ui,
                "tr_shuf",
                Icon::Shuffle,
                btn_box,
                14.5,
                shuf,
                false,
                accent,
                bloom,
            )
            .on_hover_text(tr.tip_shuffle)
            .clicked()
            {
                self.config.shuffle = !self.config.shuffle;
                self.config.save();
                let anchor = self.current_track.as_ref().map(|t| t.path.clone());
                self.rebuild_shuffle_order(anchor.as_ref());
            }

            if soft_icon_button_accent(
                &mut center_ui,
                "tr_prev",
                Icon::Prev,
                btn_box,
                14.0,
                false,
                false,
                accent,
                BloomCtx::off(),
            )
            .on_hover_text(tr.tip_prev)
            .clicked()
            {
                self.step_track(false, false, ctx);
            }

            let playing = self.audio.telemetry.is_playing();
            let play_ic = if playing { Icon::Pause } else { Icon::Play };
            if soft_icon_button_accent(
                &mut center_ui,
                "tr_play",
                play_ic,
                play_box,
                15.5,
                true,
                true,
                accent,
                bloom,
            )
            .on_hover_text(tr.tip_play_pause)
            .clicked()
            {
                if self.current_track.is_some() {
                    self.audio.toggle_pause();
                } else {
                    self.step_track(true, false, ctx);
                }
            }

            if soft_icon_button_accent(
                &mut center_ui,
                "tr_next",
                Icon::Next,
                btn_box,
                14.0,
                false,
                false,
                accent,
                BloomCtx::off(),
            )
            .on_hover_text(tr.tip_next)
            .clicked()
            {
                self.step_track(true, false, ctx);
            }

            let rep = self.config.repeat_mode;
            let rep_ic = if rep == RepeatMode::One {
                Icon::RepeatOne
            } else {
                Icon::Repeat
            };
            let rep_tip = match rep {
                RepeatMode::Off => tr.tip_repeat_off,
                RepeatMode::All => tr.tip_repeat_all,
                RepeatMode::One => tr.tip_repeat_one,
            };
            if soft_icon_button_accent(
                &mut center_ui,
                "tr_rep",
                rep_ic,
                btn_box,
                15.0,
                rep != RepeatMode::Off,
                false,
                accent,
                bloom,
            )
            .on_hover_text(rep_tip)
            .clicked()
            {
                self.config.repeat_mode = rep.cycle();
                self.config.save();
            }
        }

        // RIGHT ZONE: Adaptive Volume Slider + Mute + Lyrics (.LRC) Button (strictly clipped!)
        if right_rect.width() > 34.0 {
            let mut right_ui = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(right_rect)
                    .layout(Layout::right_to_left(Align::Center)),
            );
            right_ui.set_clip_rect(right_rect);

            let max_vol_w = if compact { 72.0 } else { 94.0 };
            let vol_w = (right_rect.width() - btn_box * 3.0 - sp * 3.0 - 8.0)
                .clamp(28.0, max_vol_w);

            if right_rect.width() >= btn_box + 36.0 {
                let (v_rect, v_resp) = right_ui
                    .allocate_exact_size(Vec2::new(vol_w, 24.0), Sense::click_and_drag());
                let v_resp = v_resp.on_hover_cursor(CursorIcon::PointingHand);
                if v_resp.clicked() || v_resp.dragged() {
                    if let Some(p) = v_resp.interact_pointer_pos() {
                        let new_v = ((p.x - v_rect.left()) / v_rect.width()).clamp(0.0, 1.0);
                        self.config.volume = new_v;
                        if self.config.muted && new_v > 0.01 {
                            self.config.muted = false;
                            self.audio.set_muted(false);
                        }
                        self.audio.set_volume(new_v);
                        emit_slider_tick(right_ui.ctx(), new_v);
                        self.config.save();
                    }
                } else if v_resp.hovered() {
                    let wy = right_ui.input(|i| i.raw_scroll_delta.y);
                    if wy.abs() > 0.5 {
                        let step = (wy.signum() * 0.04).clamp(-0.08, 0.08);
                        let new_v = (self.config.volume + step).clamp(0.0, 1.0);
                        self.config.volume = new_v;
                        if self.config.muted && step > 0.0 {
                            self.config.muted = false;
                            self.audio.set_muted(false);
                        }
                        self.audio.set_volume(new_v);
                        emit_slider_tick(right_ui.ctx(), new_v);
                        self.config.save();
                    }
                }

                let eff_vol = if self.config.muted {
                    0.0
                } else {
                    self.config.volume
                };
                let v_hover = right_ui.ctx().animate_bool_with_time_and_easing(
                    right_ui.make_persistent_id("soft_vol_h"),
                    v_resp.hovered() || v_resp.dragged(),
                    0.16,
                    egui::emath::easing::cubic_out,
                );
                let cy = v_rect.center().y;
                let fill_x = v_rect.left() + v_rect.width() * eff_vol;
                right_ui.painter().line_segment(
                    [
                        Pos2::new(v_rect.left() + 3.0, cy),
                        Pos2::new(v_rect.right() - 3.0, cy),
                    ],
                    Stroke::new(2.0_f32, Color32::from_gray(56)),
                );
                if eff_vol > 0.002 {
                    right_ui.painter().line_segment(
                        [
                            Pos2::new(v_rect.left() + 3.0, cy),
                            Pos2::new(fill_x.clamp(v_rect.left() + 3.0, v_rect.right() - 3.0), cy),
                        ],
                        Stroke::new(2.0_f32, accent),
                    );
                }
                right_ui.painter().circle_filled(
                    Pos2::new(fill_x.clamp(v_rect.left() + 3.0, v_rect.right() - 3.0), cy),
                    2.2 + v_hover * 1.1,
                    PURE_WHITE,
                );
            }

            if right_ui.available_width() >= btn_box {
                let spk_icon = if self.config.muted || self.config.volume <= 0.001 {
                    Icon::VolumeMute
                } else if self.config.volume < 0.45 {
                    Icon::VolumeLow
                } else {
                    Icon::VolumeHigh
                };
                let mute_resp = soft_icon_button_accent(
                    &mut right_ui,
                    "deck_mute_ic",
                    spk_icon,
                    btn_box,
                    14.5,
                    self.config.muted,
                    false,
                    accent,
                    BloomCtx::off(),
                )
                .on_hover_text(tr.tip_mute);
                if mute_resp.clicked() {
                    self.config.muted = !self.config.muted;
                    self.audio.set_muted(self.config.muted);
                    self.config.save();
                } else if mute_resp.hovered() {
                    let wy = right_ui.input(|i| i.raw_scroll_delta.y);
                    if wy.abs() > 0.5 {
                        let new_v = (self.config.volume + wy.signum() * 0.04).clamp(0.0, 1.0);
                        self.config.volume = new_v;
                        if self.config.muted && wy > 0.0 {
                            self.config.muted = false;
                            self.audio.set_muted(false);
                        }
                        self.audio.set_volume(new_v);
                        emit_slider_tick(right_ui.ctx(), new_v);
                        self.config.save();
                    }
                }
            }

            if right_ui.available_width() >= btn_box {
                let lrc_active = self.center_mode == CenterMode::Lyrics;
                if soft_icon_button_accent(
                    &mut right_ui,
                    "deck_lyrics_btn",
                    Icon::Lyrics,
                    btn_box,
                    14.5,
                    lrc_active,
                    false,
                    accent,
                    bloom,
                )
                .on_hover_text(tr.tip_lyrics_btn)
                .clicked()
                {
                    if lrc_active {
                        self.switch_center_mode(CenterMode::Library);
                    } else {
                        self.switch_center_mode(CenterMode::Lyrics);
                    }
                    emit_ui_sfx(right_ui.ctx(), UiSoundKind::TabSwitch);
                }
            }

            // Split Karaoke View Button (Main & Fullscreen Modes ONLY)
            if !self.mini_player_mode && right_ui.available_width() >= btn_box {
                let kar_active = self.center_mode == CenterMode::Karaoke;
                if soft_icon_button_accent(
                    &mut right_ui,
                    "deck_karaoke_btn",
                    Icon::Karaoke,
                    btn_box,
                    14.5,
                    kar_active,
                    kar_active,
                    accent,
                    bloom,
                )
                .on_hover_text(tr.tip_karaoke_btn)
                .clicked()
                {
                    if kar_active {
                        self.switch_center_mode(CenterMode::Library);
                    } else {
                        self.switch_center_mode(CenterMode::Karaoke);
                    }
                    emit_ui_sfx(right_ui.ctx(), UiSoundKind::TabSwitch);
                }
            }
        }

        // Draggable + Resizable (Mouse Wheel!) + Clickable Rounded Cover Art
        if self.current_track.is_some()
            && (left_rect.width() >= art_s || lift_t > 0.5 || span_both_rows)
        {
            let anim_pos = if span_both_rows {
                Pos2::new(
                    deck_bounds.left(),
                    deck_card.center().y - art_s * 0.5,
                )
            } else {
                let seek_bar_h = if compact { 24.0 } else { 30.0 };
                let lifted_pos = Pos2::new(
                    top_left_art_anchor.x,
                    top_left_art_anchor.y + (seek_bar_h - art_s) * 0.5,
                );
                let docked_pos = bot_left_art_anchor;
                Pos2::new(
                    docked_pos.x + (lifted_pos.x - docked_pos.x) * lift_t,
                    docked_pos.y
                        + (lifted_pos.y - docked_pos.y) * lift_t
                        + self.cover_drag_dy.clamp(-24.0, 24.0) * 0.35,
                )
            };
            let art_rect = Rect::from_min_size(anim_pos, Vec2::splat(art_s));

            let art_resp = ui
                .interact(
                    art_rect,
                    ui.id().with("deck_draggable_art"),
                    Sense::click_and_drag(),
                )
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text(format!("{} (Ctrl+Wheel: {:.0}px)", tr.tip_cover_drag, cfg_art));

            // Allow resizing bottom deck cover art live with Ctrl + Mouse Wheel (or direct wheel on cover)!
            if art_resp.hovered() {
                let wy = ui.input(|i| i.raw_scroll_delta.y);
                if wy.abs() > 0.5 {
                    let next_sz = (self.config.ui_prefs.deck_cover_size + wy.signum() * 6.0)
                        .clamp(28.0, 116.0);
                    if (next_sz - self.config.ui_prefs.deck_cover_size).abs() > 0.1 {
                        self.config.ui_prefs.deck_cover_size = next_sz;
                        emit_slider_tick(ui.ctx(), (next_sz - 28.0) / 88.0);
                        self.config.save();
                    }
                }
            }

            if !span_both_rows && art_resp.dragged() {
                self.cover_drag_dy += art_resp.drag_delta().y;
                if self.cover_drag_dy < -10.0 && !self.config.cover_dock_lifted {
                    self.config.cover_dock_lifted = true;
                    self.cover_drag_dy = 0.0;
                    emit_ui_sfx(ui.ctx(), UiSoundKind::ToggleOn);
                    self.config.save();
                } else if self.cover_drag_dy > 10.0 && self.config.cover_dock_lifted {
                    self.config.cover_dock_lifted = false;
                    self.cover_drag_dy = 0.0;
                    emit_ui_sfx(ui.ctx(), UiSoundKind::ToggleOff);
                    self.config.save();
                }
            } else {
                self.cover_drag_dy = 0.0;
            }

            if art_resp.clicked() {
                if self.center_mode == CenterMode::NowPlaying {
                    self.switch_center_mode(CenterMode::Library);
                } else {
                    self.switch_center_mode(CenterMode::NowPlaying);
                }
                emit_ui_sfx(ui.ctx(), UiSoundKind::SoftTap);
            }

            let hov_t = ui.ctx().animate_bool_with_time_and_easing(
                ui.make_persistent_id("deck_art_hov"),
                art_resp.hovered() || art_resp.dragged(),
                0.16,
                egui::emath::easing::cubic_out,
            );
            let draw_r = art_rect.expand(hov_t * 1.2);
            let corner_r = (art_s * 0.20).clamp(8.0, 14.0);

            if bloom.is_on() && hov_t > 0.05 {
                paint_gaussian_bloom(
                    ui.painter(),
                    bloom.tex,
                    draw_r,
                    accent,
                    bloom.strength * hov_t * 0.35,
                );
            }

            ui.painter().rect_filled(
                draw_r,
                CornerRadius::same(corner_r as u8),
                Color32::from_rgba_unmultiplied(22, 22, 28, 230),
            );
            if let Some(ref tex) = self.artwork_texture {
                paint_rounded_uv_image(
                    ui.painter(),
                    tex.id(),
                    draw_r,
                    corner_r,
                    Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                    PURE_WHITE,
                );
            } else {
                paint_icon(
                    ui.painter(),
                    draw_r.center(),
                    art_s * 0.55,
                    Icon::Disc,
                    accent,
                );
            }
            if !self.is_ultra_perf() && self.config.ui_prefs.enable_dynamic_cover_border {
                paint_dynamic_cover_border(
                    ui.painter(),
                    draw_r,
                    corner_r,
                    &self.active_cover_palette(),
                    now,
                    self.spectrum.bass_energy(),
                    bloom,
                );
            } else {
                ui.painter().rect_stroke(
                    draw_r,
                    CornerRadius::same(corner_r as u8),
                    Stroke::new(
                        1.0_f32,
                        Color32::from_rgba_unmultiplied(
                            255,
                            255,
                            255,
                            (28.0 + hov_t * 50.0) as u8,
                        ),
                    ),
                    egui::StrokeKind::Inside,
                );
            }
        }
    }
}

struct SpicyVisualRow {
    indices: Vec<usize>,
    galleys: Vec<std::sync::Arc<egui::Galley>>,
    xs: Vec<f32>,
    ws: Vec<f32>,
    row_w: f32,
}

#[inline]
fn spicy_ink(rgb: [u8; 3], alpha_01: f32) -> Color32 {
    let a = (alpha_01.clamp(0.0, 1.0) * 255.0).round() as u8;
    Color32::from_rgba_unmultiplied(rgb[0], rgb[1], rgb[2], a)
}

#[inline]
fn paint_placeholder_galley(
    painter: &egui::Painter,
    pos: Pos2,
    galley: std::sync::Arc<egui::Galley>,
    color: Color32,
) {
    let mut shape = egui::epaint::TextShape::new(pos, galley, color);
    shape.override_text_color = Some(color);
    painter.add(shape);
}

/// Top & bottom scroll container edge fade (`--ImageMask` in `spikerko/spicy-lyrics/src/css/Lyrics/main.css`).
fn spicy_viewport_edge_mask(y: f32, viewport: Rect) -> f32 {
    let fade = (viewport.height() * 0.16).clamp(22.0, 60.0);
    let top_t = ((y - viewport.top() - 6.0) / fade).clamp(0.0, 1.0);
    let bot_t = ((viewport.bottom() - 6.0 - y) / fade).clamp(0.0, 1.0);
    let t = top_t.min(bot_t);
    t * t * (3.0 - 2.0 * t)
}

/// Exact port of `getRefreshedLift` (`Omega = 5, Damping = 0.93`) from `spikerko/spicy-lyrics`.
fn spicy_refreshed_lift(elapsed_secs: f64) -> f32 {
    if elapsed_secs <= 0.0 {
        return 0.0;
    }
    let w = 5.0_f64;
    let z = 0.93_f64;
    let decay = (-z * w * elapsed_secs).exp();
    if decay < 1e-4 {
        return 1.0;
    }
    let wd = w * (1.0 - z * z).sqrt();
    (1.0 - decay * ((wd * elapsed_secs).cos() + (z * w / wd) * (wd * elapsed_secs).sin()))
        .clamp(0.0, 1.08) as f32
}

#[inline]
fn spicy_emphasis_ease(u: f32) -> f32 {
    let t = u.clamp(0.0, 1.0);
    // Smooth fast-out ease matching `cubicBezier(0.25, 0.1, 0.25, 1)`
    1.0 - (1.0 - t).powi(3) * (1.0 - 0.35 * t)
}

/// Lays out `LyricWordSpan`s with `Color32::PLACEHOLDER` into wrapped rows without splitting multi-syllable words!
fn layout_spicy_span_rows(
    painter: &egui::Painter,
    spans: &[crate::lyrics::LyricWordSpan],
    font_id: &FontId,
    wrap_w: f32,
) -> Vec<SpicyVisualRow> {
    let all_galleys: Vec<std::sync::Arc<egui::Galley>> = spans
        .iter()
        .map(|s| painter.layout_no_wrap(s.text.clone(), font_id.clone(), Color32::PLACEHOLDER))
        .collect();

    // Group connected syllables (`is_part_of_word == true`) into atomic word units for line wrapping
    let mut word_groups: Vec<Vec<usize>> = Vec::new();
    let mut cur_grp: Vec<usize> = Vec::new();
    for (idx, sp) in spans.iter().enumerate() {
        cur_grp.push(idx);
        if !sp.is_part_of_word {
            word_groups.push(std::mem::take(&mut cur_grp));
        }
    }
    if !cur_grp.is_empty() {
        word_groups.push(cur_grp);
    }

    let mut raw_rows: Vec<Vec<usize>> = Vec::new();
    let mut cur_row: Vec<usize> = Vec::new();
    let mut cur_w = 0.0_f32;

    for grp in word_groups {
        let grp_w: f32 = grp.iter().map(|&i| all_galleys[i].size().x).sum();
        if !cur_row.is_empty() && cur_w + grp_w > wrap_w {
            raw_rows.push(std::mem::take(&mut cur_row));
            cur_w = 0.0;
        }
        cur_row.extend(grp);
        cur_w += grp_w;
    }
    if !cur_row.is_empty() {
        raw_rows.push(cur_row);
    }

    raw_rows
        .into_iter()
        .map(|indices| {
            let mut xs = Vec::with_capacity(indices.len());
            let mut ws = Vec::with_capacity(indices.len());
            let mut galleys = Vec::with_capacity(indices.len());
            let mut x = 0.0_f32;
            for &si in &indices {
                let g = std::sync::Arc::clone(&all_galleys[si]);
                let w = g.size().x;
                xs.push(x);
                ws.push(w);
                galleys.push(g);
                x += w;
            }
            SpicyVisualRow {
                indices,
                galleys,
                xs,
                ws,
                row_w: x,
            }
        })
        .collect()
}

/// Paints a single `Galley` with Spikerko's continuous linear-gradient sweep (`alpha_lit -> alpha_dim` across `edge_x ± half_fade`)
/// using strictly non-overlapping clip slices so every glyph pixel is composited ONCE with zero muddy overdraw!
#[allow(clippy::too_many_arguments)]
fn paint_spicy_swept_galley(
    painter: &egui::Painter,
    draw_pos: Pos2,
    word_left: f32,
    word_right: f32,
    word_top: f32,
    word_bottom: f32,
    galley: std::sync::Arc<egui::Galley>,
    edge_x: f32,
    half_fade: f32,
    ink_rgb: [u8; 3],
    alpha_lit: f32,
    alpha_dim: f32,
) {
    let fade_l = edge_x - half_fade;
    let fade_r = edge_x + half_fade;

    if fade_l >= word_right + 1.0 {
        paint_placeholder_galley(painter, draw_pos, galley, spicy_ink(ink_rgb, alpha_lit));
        return;
    }
    if fade_r <= word_left - 1.0 {
        paint_placeholder_galley(painter, draw_pos, galley, spicy_ink(ink_rgb, alpha_dim));
        return;
    }

    let base_clip = painter.clip_rect();
    let y_min = word_top - 10.0;
    let y_max = word_bottom + 10.0;

    // 1. Fully-lit region left of the soft gradient band
    let left_end = fade_l.min(word_right + 2.0);
    if left_end > word_left - 2.0 {
        let c = Rect::from_min_max(Pos2::new(word_left - 2.0, y_min), Pos2::new(left_end, y_max))
            .intersect(base_clip);
        if c.width() > 0.05 {
            paint_placeholder_galley(
                &painter.with_clip_rect(c),
                draw_pos,
                std::sync::Arc::clone(&galley),
                spicy_ink(ink_rgb, alpha_lit),
            );
        }
    }

    // 2. Smooth 14-slice non-overlapping linear gradient inside `[fade_l .. fade_r]`
    let band_l = fade_l.max(word_left - 2.0);
    let band_r = fade_r.min(word_right + 2.0);
    if band_r > band_l + 0.05 {
        const SLICES: usize = 14;
        let step = (band_r - band_l) / (SLICES as f32);
        let fade_span = (fade_r - fade_l).max(1.0);
        for s in 0..SLICES {
            let x0 = band_l + (s as f32) * step;
            let x1 = if s + 1 == SLICES { band_r } else { x0 + step };
            let xm = (x0 + x1) * 0.5;
            let u = ((xm - fade_l) / fade_span).clamp(0.0, 1.0);
            let a = alpha_lit + (alpha_dim - alpha_lit) * u;
            let sc = Rect::from_min_max(Pos2::new(x0, y_min), Pos2::new(x1, y_max))
                .intersect(base_clip);
            if sc.width() > 0.02 {
                paint_placeholder_galley(
                    &painter.with_clip_rect(sc),
                    draw_pos,
                    std::sync::Arc::clone(&galley),
                    spicy_ink(ink_rgb, a),
                );
            }
        }
    }

    // 3. Unfilled translucent region right of the soft gradient band
    let right_start = fade_r.max(word_left - 2.0);
    if word_right + 2.0 > right_start {
        let c = Rect::from_min_max(
            Pos2::new(right_start, y_min),
            Pos2::new(word_right + 2.0, y_max),
        )
        .intersect(base_clip);
        if c.width() > 0.05 {
            paint_placeholder_galley(
                &painter.with_clip_rect(c),
                draw_pos,
                galley,
                spicy_ink(ink_rgb, alpha_dim),
            );
        }
    }
}

/// Kerning-preserving per-letter ("по буквам") smooth sweep, micro-lift, and optional held-syllable swell
/// with zero shifted-copy glyph artifacts.
#[allow(clippy::too_many_arguments)]
fn paint_spicy_letter_span(
    painter: &egui::Painter,
    span: &crate::lyrics::LyricWordSpan,
    word_origin_x: f32,
    y_center: f32,
    eff_sz: f32,
    adj_time: f64,
    now_sec: f64,
    focus_t: f32,
    edge_screen_x: f32,
    half_fade: f32,
    ink_rgb: [u8; 3],
    alpha_lit: f32,
    alpha_dim: f32,
    is_bg: bool,
) {
    let chars: Vec<char> = span.text.chars().collect();
    let n = chars.len();
    if n == 0 {
        return;
    }

    let base_font = FontId::proportional(eff_sz);
    let mut char_xs = Vec::with_capacity(n);
    let mut char_ws = Vec::with_capacity(n);
    let mut prev_x = 0.0_f32;
    let mut byte_end = 0usize;
    for &ch in &chars {
        byte_end += ch.len_utf8();
        let pref_g = painter.layout_no_wrap(
            span.text[..byte_end].to_string(),
            base_font.clone(),
            Color32::PLACEHOLDER,
        );
        let next_x = pref_g.size().x;
        let cw = (next_x - prev_x).max(if ch.is_whitespace() { eff_sz * 0.25 } else { 1.0 });
        char_xs.push(prev_x);
        char_ws.push(cw);
        prev_x = next_x;
    }

    let dur = (span.end_secs - span.start_secs).max(0.05);
    let non_space_cnt = chars.iter().filter(|c| !c.is_whitespace()).count().max(1);
    let held_emphasis = !is_bg && dur >= 0.65 && (2..=16).contains(&non_space_cnt);

    let mut scales = vec![1.0_f32; n];
    if held_emphasis {
        let phase = dur.min(3.0);
        let stagger = ((0.36 * dur) / (non_space_cnt as f64)).min(0.32);
        let hold_s = (1.85 * dur) / (non_space_cnt as f64);
        let strength = ((dur / 0.65).clamp(1.0, 2.2) - 1.0) as f32;
        let peak_scale = 0.09 * strength * focus_t;
        let held_peak = spicy_emphasis_ease((hold_s / phase).min(1.0) as f32);
        let elapsed = adj_time - span.start_secs;

        let mut vocal_idx = 0usize;
        for i in 0..n {
            if chars[i].is_whitespace() {
                continue;
            }
            let at = elapsed - (vocal_idx as f64) * stagger;
            vocal_idx += 1;
            let amount = if at > 0.0 && at < hold_s {
                spicy_emphasis_ease((at / phase).min(1.0) as f32)
            } else if at >= hold_s {
                held_peak * (1.0 - spicy_emphasis_ease(((at - hold_s) / phase).min(1.0) as f32))
            } else {
                0.0
            };
            scales[i] = 1.0 + peak_scale * amount;
        }
    }

    // Symmetrical outward push from word middle when held letters swell so glyphs never touch
    let mut push_x = vec![0.0_f32; n];
    if held_emphasis {
        let half_grow: Vec<f32> = (0..n).map(|i| (scales[i] - 1.0) * char_ws[i] * 0.5).collect();
        let mid = (n as f32 - 1.0) * 0.5;
        let left_start = mid.floor() as isize - if n % 2 == 1 { 1 } else { 0 };
        let right_start = mid.ceil() as usize + if n % 2 == 1 { 1 } else { 0 };
        for idx in (0..=left_start).rev() {
            let u = idx as usize;
            let mut p = half_grow[u];
            if (u + 1) as f32 <= mid {
                p += half_grow[u + 1];
            }
            if ((u + 1) as f32) < mid {
                p += push_x[u + 1].abs();
            }
            push_x[u] = -p * 0.45;
        }
        for u in right_start..n {
            let mut p = half_grow[u];
            if (u - 1) as f32 >= mid {
                p += half_grow[u - 1];
            }
            if (u - 1) as f32 > mid {
                p += push_x[u - 1].abs();
            }
            push_x[u] = p * 0.45;
        }
    }

    let fade_span = (half_fade * 2.0).max(1.0);
    for i in 0..n {
        if chars[i].is_whitespace() {
            continue;
        }
        let bw = char_ws[i];
        let cx = word_origin_x + char_xs[i] + bw * 0.5;
        let raw_u = ((edge_screen_x - (cx - half_fade)) / fade_span).clamp(0.0, 1.0);
        let fill_t = raw_u * raw_u * (3.0 - 2.0 * raw_u);
        let char_alpha = alpha_dim + (alpha_lit - alpha_dim) * fill_t;

        // Living buoyant arc + subtle breathing wave per letter
        let lift_curve = if fill_t <= 0.005 {
            0.0
        } else {
            let settle = (fill_t * 1.12).min(1.0);
            settle * settle * (3.0 - 2.0 * settle)
        };
        let crest = (fill_t * std::f32::consts::PI).sin();
        let breath = if fill_t > 0.15 && fill_t < 0.99 {
            ((now_sec as f32 * 3.1 + i as f32 * 0.45).sin()) * 0.55
        } else {
            0.0
        };
        let lift_px = (-0.052 * eff_sz * lift_curve - 0.022 * eff_sz * crest + breath) * focus_t;

        let crest_scale = 1.0 + 0.032 * crest * focus_t;
        let sc = scales[i] * crest_scale;
        let font = if (sc - 1.0).abs() > 0.004 {
            FontId::proportional(eff_sz * sc)
        } else {
            base_font.clone()
        };
        let lg = painter.layout_no_wrap(chars[i].to_string(), font, Color32::PLACEHOLDER);
        let lw = lg.size().x;
        let lh = lg.size().y;

        let draw_x = word_origin_x + char_xs[i] + (bw - lw) * 0.5 + push_x[i];
        let draw_y = y_center - lh * 0.5 + lift_px;
        let draw_pos = Pos2::new(draw_x, draw_y);

        if lw > 4.0 && fill_t > 0.03 && fill_t < 0.97 {
            paint_spicy_swept_galley(
                painter,
                draw_pos,
                draw_x,
                draw_x + lw,
                draw_y,
                draw_y + lh,
                lg,
                edge_screen_x,
                half_fade,
                ink_rgb,
                alpha_lit,
                alpha_dim,
            );
        } else {
            paint_placeholder_galley(painter, draw_pos, lg, spicy_ink(ink_rgb, char_alpha));
        }
    }
}

/// Renders all wrapped visual rows of an active vocal line (or `.bg-line` secondary vocal) using smooth
/// continuous per-letter `RefreshedSweep`, per-letter micro-lift, and dual-layer radial optical bloom.
#[allow(clippy::too_many_arguments)]
fn paint_spicy_active_rows(
    painter: &egui::Painter,
    row_rect: Rect,
    h_inset: f32,
    top_y: f32,
    line_step_h: f32,
    eff_sz: f32,
    opposite_aligned: bool,
    is_bg: bool,
    spans: &[crate::lyrics::LyricWordSpan],
    visual_rows: &[SpicyVisualRow],
    adj_time: f64,
    now_sec: f64,
    focus_t: f32,
    ink_rgb: [u8; 3],
    accent: Color32,
    bloom: BloomCtx,
    edge_mask: f32,
    perf_mode: bool,
) {
    let lit_peak = if is_bg { 0.64 } else { 1.0 };
    let lit_rest = if is_bg { 0.30 } else { 0.38 };
    let alpha_lit = (lit_rest + (lit_peak - lit_rest) * focus_t) * edge_mask;
    let alpha_dim = (if is_bg { 0.24 } else { 0.34 }) * edge_mask;
    let fade_w = (eff_sz * 1.45).max(20.0);
    let half_fade = fade_w * 0.5;

    for (vr_i, vrow) in visual_rows.iter().enumerate() {
        let m = vrow.indices.len();
        if m == 0 {
            continue;
        }
        let y_center = top_y + (vr_i as f32 + 0.5) * line_step_h;
        let row_start_x = if opposite_aligned {
            (row_rect.right() - h_inset - vrow.row_w).max(row_rect.left() + h_inset)
        } else {
            row_rect.left() + h_inset
        };

        // Pass 1: continuous per-word sweep edge
        let mut raw_edges = vec![-1.0e6_f32; m];
        let mut reached = -1.0e6_f32;
        let mut carried = -1.0e6_f32;

        for k in 0..m {
            let sp = &spans[vrow.indices[k]];
            let sx = vrow.xs[k];
            let sw = vrow.ws[k];
            let is_row_end = k + 1 == m;
            let char_len = sp.text.trim().chars().count();
            let reach = if is_row_end {
                1.0
            } else if char_len <= 2 {
                0.50
            } else {
                0.25
            };
            let start = sx - half_fade;
            let from = if k == 0 { start } else { start.max(carried) };
            let to = from.max(sx + sw + fade_w * reach - half_fade);
            carried = to;

            let at = if adj_time >= sp.end_secs {
                let lit_end = sx + sw + half_fade;
                if is_row_end && to < lit_end {
                    let rush = ((adj_time - sp.end_secs) / 0.50).clamp(0.0, 1.0) as f32;
                    to + (lit_end - to) * rush
                } else {
                    to
                }
            } else if adj_time > sp.start_secs {
                let share =
                    ((adj_time - sp.start_secs) / (sp.end_secs - sp.start_secs).max(0.025))
                        .clamp(0.0, 1.0) as f32;
                from + (to - from) * share
            } else {
                -1.0e6
            };
            raw_edges[k] = at;
            if at > reached {
                reached = at;
            }
        }

        // Pass 2: carry forward sung light & spill trailing fade smoothly onto next word
        let mut final_edges = vec![-1.0e6_f32; m];
        let mut before = -1.0e6_f32;
        for k in 0..m {
            let sp = &spans[vrow.indices[k]];
            let at = raw_edges[k];
            final_edges[k] = if adj_time >= sp.end_secs {
                reached
            } else if adj_time <= sp.start_secs {
                before
            } else {
                at
            };
            if at > before {
                before = at;
            }
        }

        // Render each word/syllable on the row
        for k in 0..m {
            let sp = &spans[vrow.indices[k]];
            let g = std::sync::Arc::clone(&vrow.galleys[k]);
            let w = vrow.ws[k];
            let h = g.size().y;
            let wx = row_start_x + vrow.xs[k];
            let edge_screen_x = row_start_x + final_edges[k];
            let dur = (sp.end_secs - sp.start_secs).max(0.03);

            // Real soft radial optical halo ONLY via dual-layer Gaussian bloom texture
            let singing_now = adj_time > sp.start_secs && adj_time < sp.end_secs + 0.14;
            if !perf_mode && singing_now && !sp.text.trim().is_empty() && bloom.is_on() {
                let u = ((adj_time - sp.start_secs) / dur).clamp(0.0, 1.0) as f32;
                let glow_env = if u < 0.18 {
                    u / 0.18
                } else if u < 0.65 {
                    1.0
                } else {
                    1.0 - (u - 0.65) / 0.35
                }
                .clamp(0.0, 1.0);

                if glow_env > 0.04 {
                    let front_x = edge_screen_x.clamp(wx, wx + w);
                    let halo_col = lerp_color32(PURE_WHITE, accent, 0.22);
                    let glow_rect = Rect::from_center_size(
                        Pos2::new(front_x, y_center),
                        Vec2::new((w * 0.72).clamp(24.0, 74.0), h * 1.15),
                    );
                    paint_gaussian_bloom(
                        painter,
                        bloom.tex,
                        glow_rect,
                        halo_col,
                        bloom.strength * (if is_bg { 0.16 } else { 0.28 }) * glow_env * focus_t * edge_mask,
                    );
                }
            }

            if !perf_mode {
                paint_spicy_letter_span(
                    painter,
                    sp,
                    wx,
                    y_center,
                    eff_sz,
                    adj_time,
                    now_sec,
                    focus_t,
                    edge_screen_x,
                    half_fade,
                    ink_rgb,
                    alpha_lit,
                    alpha_dim,
                    is_bg,
                );
            } else {
                let lift = spicy_refreshed_lift(adj_time - sp.start_secs);
                let lift_px = -0.055 * eff_sz * lift * focus_t;
                let draw_y = y_center - h * 0.5 + lift_px;
                let draw_pos = Pos2::new(wx, draw_y);
                paint_spicy_swept_galley(
                    painter,
                    draw_pos,
                    wx,
                    wx + w,
                    draw_y,
                    draw_y + h,
                    g,
                    edge_screen_x,
                    half_fade,
                    ink_rgb,
                    alpha_lit,
                    alpha_dim,
                );
            }
        }
    }
}

/// Paints inactive (`Sung` / `NotSung`) lyric rows cleanly in a single pass with left-edge clamping.
#[allow(clippy::too_many_arguments)]
fn paint_spicy_dof_text(
    painter: &egui::Painter,
    anchor: Pos2,
    align: Align2,
    min_left_x: f32,
    text: &str,
    font_id: &FontId,
    ink_rgb: [u8; 3],
    alpha: f32,
) {
    if text.is_empty() || alpha <= 0.005 {
        return;
    }
    let g = painter.layout_no_wrap(text.to_string(), font_id.clone(), Color32::PLACEHOLDER);
    let sz = g.size();
    let x = match align.x() {
        Align::Min => anchor.x,
        Align::Center => (anchor.x - sz.x * 0.5).max(min_left_x),
        Align::Max => (anchor.x - sz.x).max(min_left_x),
    };
    let y = anchor.y - sz.y * 0.5;
    paint_placeholder_galley(painter, Pos2::new(x, y), g, spicy_ink(ink_rgb, alpha));
}

/// Renders Spikerko's `.dotGroup` 3 animated musical interlude dots (`• • •`) during intros & instrumental solos.
#[allow(clippy::too_many_arguments)]
fn paint_spicy_interlude_dots(
    painter: &egui::Painter,
    rect: Rect,
    h_inset: f32,
    opposite_aligned: bool,
    eff_sz: f32,
    adj_time: f64,
    gap_start: f64,
    gap_end: f64,
    now_sec: f64,
    ink_rgb: [u8; 3],
    accent: Color32,
    bloom: BloomCtx,
    edge_mask: f32,
) {
    let total_dur = (gap_end - gap_start).max(0.6);
    let overall = ((adj_time - gap_start) / total_dur).clamp(0.0, 1.0) as f32;
    // Smooth appear/disappear envelope (`DotGroupAnimations.ScaleRange`)
    let appear = ((adj_time - gap_start) / 0.30).clamp(0.0, 1.0) as f32;
    let vanish = ((gap_end - adj_time) / 0.25).clamp(0.0, 1.0) as f32;
    let group_env = (appear * vanish).clamp(0.0, 1.0);
    if group_env <= 0.01 {
        return;
    }

    let base_r = (eff_sz * 0.20).clamp(3.6, 6.8) * (0.85 + 0.15 * group_env);
    let step_x = base_r * 3.15;
    let total_w = step_x * 2.0 + base_r * 2.0;
    let start_cx = if opposite_aligned {
        rect.right() - h_inset - total_w + base_r
    } else {
        rect.left() + h_inset + base_r
    };
    let cy = rect.center().y;

    for d in 0..3 {
        let seg_s = d as f32 / 3.0;
        let seg_p = ((overall - seg_s) * 3.0).clamp(0.0, 1.0);
        // `getDotOpacityRange(true)`: 0.27 resting -> 1.0 sung
        let dot_op = (0.27 + 0.73 * (seg_p / 0.65).clamp(0.0, 1.0)) * group_env * edge_mask;
        // `DotAnimations.ScaleRange`: 0.78 -> 1.12 -> 1.0 + gentle breathing wave
        let breathe = ((now_sec as f32 * 2.4 - d as f32 * 0.65).sin() * 0.05) + 1.0;
        let dot_sc = if seg_p <= 0.0 {
            0.78
        } else if seg_p < 0.7 {
            0.78 + (1.12 - 0.78) * (seg_p / 0.7)
        } else {
            1.12 - 0.12 * ((seg_p - 0.7) / 0.3)
        } * breathe;
        let bounce_y = if seg_p > 0.0 && seg_p < 1.0 {
            -(seg_p * std::f32::consts::PI).sin() * eff_sz * 0.12
        } else {
            0.0
        };
        let pos = Pos2::new(start_cx + (d as f32) * step_x, cy + bounce_y);
        if bloom.is_on() && seg_p > 0.05 {
            paint_gaussian_bloom(
                painter,
                bloom.tex,
                Rect::from_center_size(pos, Vec2::splat(base_r * 5.2)),
                accent,
                bloom.strength * 0.36 * seg_p * group_env * edge_mask,
            );
        }
        painter.circle_filled(pos, base_r * dot_sc, spicy_ink(ink_rgb, dot_op));
    }
}

/// Splits a lyric string into wrapped sub-lines guaranteed to fit within `max_width` ("в столбик").
fn wrap_string_into_lines(
    painter: &egui::Painter,
    text: &str,
    font: &FontId,
    max_width: f32,
) -> Vec<(String, f32)> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return vec![(String::new(), 0.0)];
    }
    let full_g = painter.layout_no_wrap(trimmed.to_string(), font.clone(), PURE_WHITE);
    if full_g.size().x <= max_width {
        return vec![(trimmed.to_string(), full_g.size().x)];
    }

    let mut rows: Vec<(String, f32)> = Vec::new();
    let mut cur = String::new();
    let mut cur_w = 0.0_f32;

    for word in trimmed.split_whitespace() {
        let candidate = if cur.is_empty() {
            word.to_string()
        } else {
            format!("{cur} {word}")
        };
        let cg = painter.layout_no_wrap(candidate.clone(), font.clone(), PURE_WHITE);
        if !cur.is_empty() && cg.size().x > max_width {
            rows.push((std::mem::take(&mut cur), cur_w));
            let wg = painter.layout_no_wrap(word.to_string(), font.clone(), PURE_WHITE);
            cur = word.to_string();
            cur_w = wg.size().x;
        } else {
            cur = candidate;
            cur_w = cg.size().x;
        }
    }
    if !cur.is_empty() {
        rows.push((cur, cur_w));
    }
    if rows.is_empty() {
        rows.push((trimmed.to_string(), full_g.size().x));
    }
    rows
}

/// Paints an animated multi-color cover-palette border traveling smoothly around a rounded cover art rect.
fn paint_dynamic_cover_border(
    painter: &egui::Painter,
    rect: Rect,
    corner_radius: f32,
    palette: &CoverPalette,
    time_now: f64,
    bass_energy: f32,
    bloom: BloomCtx,
) {
    let r = corner_radius.min(rect.width() * 0.45).min(rect.height() * 0.45).max(2.0);
    let c1 = Color32::from_rgb(
        (palette.primary[0].clamp(0.12, 1.0) * 255.0) as u8,
        (palette.primary[1].clamp(0.12, 1.0) * 255.0) as u8,
        (palette.primary[2].clamp(0.12, 1.0) * 255.0) as u8,
    );
    let c2 = Color32::from_rgb(
        (palette.secondary[0].clamp(0.12, 1.0) * 255.0) as u8,
        (palette.secondary[1].clamp(0.12, 1.0) * 255.0) as u8,
        (palette.secondary[2].clamp(0.12, 1.0) * 255.0) as u8,
    );
    let c3 = palette.accent_color();
    let c4 = Color32::from_rgb(
        (palette.tertiary[0].clamp(0.12, 1.0) * 255.0) as u8,
        (palette.tertiary[1].clamp(0.12, 1.0) * 255.0) as u8,
        (palette.tertiary[2].clamp(0.12, 1.0) * 255.0) as u8,
    );

    if bloom.is_on() {
        let pulse = (time_now as f32 * 1.8).sin() * 0.5 + 0.5;
        let glow_c = lerp_color32(c1, c3, pulse);
        paint_gaussian_bloom(
            painter,
            bloom.tex,
            rect.expand(3.0 + bass_energy * 3.5),
            glow_c,
            bloom.strength * (0.28 + bass_energy * 0.25),
        );
    }

    // Build smooth closed rounded-rectangle perimeter points
    let corners = [
        (Pos2::new(rect.right() - r, rect.top() + r), -std::f32::consts::FRAC_PI_2, 0.0_f32),
        (Pos2::new(rect.right() - r, rect.bottom() - r), 0.0, std::f32::consts::FRAC_PI_2),
        (
            Pos2::new(rect.left() + r, rect.bottom() - r),
            std::f32::consts::FRAC_PI_2,
            std::f32::consts::PI,
        ),
        (
            Pos2::new(rect.left() + r, rect.top() + r),
            std::f32::consts::PI,
            std::f32::consts::PI * 1.5,
        ),
    ];

    let mut perim: Vec<Pos2> = Vec::with_capacity(84);
    for (cc, a0, a1) in corners {
        for s in 0..=6 {
            let t = s as f32 / 6.0;
            let a = a0 + (a1 - a0) * t;
            perim.push(Pos2::new(cc.x + a.cos() * r, cc.y + a.sin() * r));
        }
        // Subdivide straight edge after corner so color wave transitions smoothly along long sides!
    }
    let mut dense: Vec<Pos2> = Vec::with_capacity(112);
    for idx in 0..perim.len() {
        let p0 = perim[idx];
        let p1 = perim[(idx + 1) % perim.len()];
        let dist = p0.distance(p1);
        let segs = ((dist / 10.0).ceil() as usize).clamp(1, 10);
        for k in 0..segs {
            let u = k as f32 / (segs as f32);
            dense.push(Pos2::new(p0.x + (p1.x - p0.x) * u, p0.y + (p1.y - p0.y) * u));
        }
    }

    let n = dense.len();
    if n < 4 {
        return;
    }
    let phase = (time_now as f32) * 0.36 + bass_energy * 0.18;
    let stroke_w = 1.9 + bass_energy * 0.65;
    let stops = [c1, c3, c2, c4];

    for i in 0..n {
        let p0 = dense[i];
        let p1 = dense[(i + 1) % n];
        let u = ((i as f32 / n as f32) + phase).fract();
        let scaled = u * 4.0;
        let idx0 = (scaled.floor() as usize) % 4;
        let idx1 = (idx0 + 1) % 4;
        let frac = scaled.fract();
        let col = lerp_color32(stops[idx0], stops[idx1], frac);
        painter.line_segment([p0, p1], Stroke::new(stroke_w, col));
    }
}

/// Paints a smooth anti-aliased circular radial progress ring for Mini Player volume indicator & HUD.
fn paint_radial_volume_arc(
    painter: &egui::Painter,
    center: Pos2,
    radius: f32,
    fraction: f32,
    stroke_w: f32,
    accent: Color32,
    bloom: BloomCtx,
) {
    painter.circle_stroke(
        center,
        radius,
        Stroke::new(stroke_w, Color32::from_rgba_unmultiplied(255, 255, 255, 34)),
    );
    let frac = fraction.clamp(0.0, 1.0);
    if frac <= 0.004 {
        return;
    }
    if bloom.is_on() {
        let glow_r = Rect::from_center_size(center, Vec2::splat(radius * 2.1));
        paint_gaussian_bloom(
            painter,
            bloom.tex,
            glow_r,
            accent,
            bloom.strength * 0.25 * frac,
        );
    }
    let steps = ((frac * 40.0).ceil() as usize).clamp(4, 42);
    let start_ang = -std::f32::consts::FRAC_PI_2;
    let span = std::f32::consts::TAU * frac;
    let mut pts = Vec::with_capacity(steps + 1);
    for s in 0..=steps {
        let a = start_ang + span * (s as f32 / steps as f32);
        pts.push(Pos2::new(
            center.x + a.cos() * radius,
            center.y + a.sin() * radius,
        ));
    }
    painter.add(egui::Shape::line(pts, Stroke::new(stroke_w, accent)));
}

fn paint_placeholder_cover_meta(
    painter: &egui::Painter,
    rect: Rect,
    title: &str,
    artist: &str,
    genre: &str,
    rounding: u8,
) {
    let pal = procedural_palette_for_meta(title, artist, genre);
    painter.rect_filled(
        rect,
        CornerRadius::same(rounding),
        pal.surface_tint(24, 0.55),
    );
    let side = rect.width().min(rect.height());
    painter.circle_stroke(
        rect.center(),
        side * 0.30,
        Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 45)),
    );
    painter.circle_filled(rect.center(), (side * 0.09).max(1.6), pal.accent_color());
}

fn paint_placeholder_mini_cover(
    painter: &egui::Painter,
    rect: Rect,
    track: &Track,
    rounding: u8,
) {
    paint_placeholder_cover_meta(
        painter,
        rect,
        &track.title,
        &track.artist,
        &track.genre,
        rounding,
    );
}

fn paint_compartment_grip(
    painter: &egui::Painter,
    center: Pos2,
    horizontal: bool,
    active: bool,
    accent: Color32,
) {
    let sz = if horizontal {
        Vec2::new(if active { 26.0 } else { 18.0 }, 2.4)
    } else {
        Vec2::new(2.4, if active { 28.0 } else { 18.0 })
    };
    let col = if active {
        Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 195)
    } else {
        Color32::from_rgba_unmultiplied(255, 255, 255, 24)
    };
    painter.rect_filled(
        Rect::from_center_size(center, sz),
        CornerRadius::same(2),
        col,
    );
}

fn paint_splitter_highlight(
    painter: &egui::Painter,
    rect: Rect,
    horizontal: bool,
    accent: Color32,
) {
    let line_col = Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 110);
    if horizontal {
        painter.line_segment(
            [
                Pos2::new(rect.left() + 12.0, rect.center().y),
                Pos2::new(rect.right() - 12.0, rect.center().y),
            ],
            Stroke::new(1.5_f32, line_col),
        );
    } else {
        painter.line_segment(
            [
                Pos2::new(rect.center().x, rect.top() + 12.0),
                Pos2::new(rect.center().x, rect.bottom() - 12.0),
            ],
            Stroke::new(1.5_f32, line_col),
        );
    }
    paint_compartment_grip(painter, rect.center(), horizontal, true, accent);
}

fn draw_playlist_picker_submenu(
    ui: &mut Ui,
    playlists: &[crate::models::Playlist],
    new_label: &str,
    out_target: &mut Option<Option<String>>,
) {
    for pl in playlists {
        if ui.button(&pl.name).clicked() {
            *out_target = Some(Some(pl.id.clone()));
            ui.close_menu();
            ui.memory_mut(|m| m.close_popup());
        }
    }
    if !playlists.is_empty() {
        ui.separator();
    }
    if ui.button(new_label).clicked() {
        *out_target = Some(None);
        ui.close_menu();
        ui.memory_mut(|m| m.close_popup());
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_stream_save_menu_items(
    ui: &mut Ui,
    tr: &crate::i18n::Tr,
    is_fav: bool,
    playlists: &[crate::models::Playlist],
    vpath: &PathBuf,
    album: &str,
    artist: &str,
    fav_req: &mut Option<PathBuf>,
    save_track_req: &mut Option<(Option<String>, PathBuf)>,
    save_album_req: &mut Option<(Option<String>, String, String)>,
) {
    let fav_lbl = if is_fav {
        tr.ctx_fav_remove
    } else {
        tr.ctx_fav_add
    };
    if ui.button(fav_lbl).clicked() {
        *fav_req = Some(vpath.clone());
        ui.close_menu();
        ui.memory_mut(|m| m.close_popup());
    }
    ui.menu_button(tr.ctx_add_to_playlist, |ui| {
        let mut pick: Option<Option<String>> = None;
        draw_playlist_picker_submenu(ui, playlists, tr.ctx_new_playlist_with_track, &mut pick);
        if let Some(pl_opt) = pick {
            *save_track_req = Some((pl_opt, vpath.clone()));
        }
    });
    if !album.trim().is_empty() {
        ui.menu_button(tr.ctx_save_album_to_playlist, |ui| {
            let mut pick: Option<Option<String>> = None;
            draw_playlist_picker_submenu(
                ui,
                playlists,
                tr.ctx_new_playlist_with_track,
                &mut pick,
            );
            if let Some(pl_opt) = pick {
                *save_album_req = Some((pl_opt, album.to_string(), artist.to_string()));
            }
        });
    }
}

fn paint_inline_tag_rtl(
    painter: &egui::Painter,
    right_center: Pos2,
    text: &str,
    tint: Color32,
    highlighted: bool,
) -> f32 {
    let font = FontId::proportional(10.0);
    let galley = painter.layout_no_wrap(text.to_string(), font.clone(), PEARL_WHITE);
    let dot_extra = if highlighted { 8.0 } else { 0.0 };
    let w = galley.size().x + 14.0 + dot_extra;
    let h = 17.5;
    let rect = Rect::from_min_size(
        Pos2::new(right_center.x - w, right_center.y - h * 0.5),
        Vec2::new(w, h),
    );
    let pill_r = CornerRadius::same(9);

    if highlighted {
        painter.rect_filled(
            rect,
            pill_r,
            Color32::from_rgba_unmultiplied(
                (tint.r() as u16 / 5) as u8,
                (tint.g() as u16 / 5) as u8,
                (tint.b() as u16 / 5) as u8,
                168,
            ),
        );
        let dot_pos = Pos2::new(rect.left() + 7.5, rect.center().y);
        painter.circle_filled(dot_pos, 2.3, tint);
        painter.text(
            Pos2::new(rect.left() + 13.5, rect.center().y),
            Align2::LEFT_CENTER,
            text,
            font,
            Color32::from_rgb(245, 245, 250),
        );
    } else {
        painter.rect_filled(
            rect,
            pill_r,
            Color32::from_rgba_unmultiplied(12, 12, 16, 148),
        );
        painter.text(
            rect.center(),
            Align2::CENTER_CENTER,
            text,
            font,
            Color32::from_rgb(206, 206, 216),
        );
    }
    rect.left() - 5.5
}

fn format_playlist_stats(count: usize, total_secs: f64, lang: Language) -> String {
    let total_min = (total_secs / 60.0).floor() as u64;
    let hrs = total_min / 60;
    let mins = total_min % 60;
    let rem_secs = (total_secs.round() as u64) % 60;

    match lang {
        Language::Ru => {
            let rem100 = count % 100;
            let rem10 = count % 10;
            let noun = if (11..=19).contains(&rem100) {
                "треков"
            } else if rem10 == 1 {
                "трек"
            } else if (2..=4).contains(&rem10) {
                "трека"
            } else {
                "треков"
            };
            let dur_str = if hrs > 0 {
                format!("{hrs} ч. {mins} мин.")
            } else if mins > 0 {
                format!("{mins} мин. {rem_secs} сек.")
            } else {
                format!("{rem_secs} сек.")
            };
            format!("• {count} {noun}, {dur_str}")
        }
        Language::En => {
            let noun = if count == 1 { "track" } else { "tracks" };
            let dur_str = if hrs > 0 {
                format!("{hrs} hr {mins} min")
            } else if mins > 0 {
                format!("{mins} min {rem_secs} sec")
            } else {
                format!("{rem_secs} sec")
            };
            format!("• {count} {noun}, {dur_str}")
        }
    }
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

fn lerp_color32(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    Color32::from_rgb(
        (a.r() as f32 + (b.r() as f32 - a.r() as f32) * t) as u8,
        (a.g() as f32 + (b.g() as f32 - a.g() as f32) * t) as u8,
        (a.b() as f32 + (b.b() as f32 - a.b() as f32) * t) as u8,
    )
}

fn procedural_palette_for_meta(title: &str, artist: &str, genre: &str) -> CoverPalette {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    artist.hash(&mut hasher);
    genre.hash(&mut hasher);
    title.hash(&mut hasher);
    let h = hasher.finish();

    let hue_base = ((h % 360) as f32) / 360.0;
    let c1 = hsv_to_rgb(hue_base, 0.56, 0.72);
    let c2 = hsv_to_rgb((hue_base + 0.14) % 1.0, 0.62, 0.62);
    let c3 = hsv_to_rgb((hue_base + 0.82) % 1.0, 0.48, 0.68);
    let accent = hsv_to_rgb(hue_base, 0.36, 0.96);
    let deep = hsv_to_rgb(hue_base, 0.60, 0.10);

    CoverPalette {
        primary: c1,
        secondary: c2,
        tertiary: c3,
        deep,
        accent_ui: accent,
    }
}

fn procedural_palette_for_track(track: &Track) -> CoverPalette {
    procedural_palette_for_meta(&track.title, &track.artist, &track.genre)
}

fn hsv_to_rgb(h: f32, s: f32, v: f32) -> [f32; 3] {
    let i = (h * 6.0).floor() as i32;
    let f = h * 6.0 - i as f32;
    let p = v * (1.0 - s);
    let q = v * (1.0 - f * s);
    let t = v * (1.0 - (1.0 - f) * s);
    match i.rem_euclid(6) {
        0 => [v, t, p],
        1 => [q, v, p],
        2 => [p, v, t],
        3 => [p, q, v],
        4 => [t, p, v],
        _ => [v, p, q],
    }
}

fn sidebar_tab_meta(id: SidebarTabId, tr: &crate::i18n::Tr) -> (Icon, &'static str) {
    match id {
        SidebarTabId::AllTracks => (Icon::Library, tr.all_tracks),
        SidebarTabId::Favorites => (Icon::HeartOutline, tr.favorites),
        SidebarTabId::Artists => (Icon::Artist, tr.artists),
        SidebarTabId::Genres => (Icon::Genre, tr.genres),
        SidebarTabId::Streaming => (Icon::Streaming, tr.streaming_nav),
        SidebarTabId::YouTubeMusic => (Icon::YouTubeMusic, tr.ytm_nav),
        SidebarTabId::Spotify => (Icon::Spotify, tr.spotify_nav),
        SidebarTabId::YandexMusic => (Icon::YandexMusic, tr.ym_nav),
        SidebarTabId::Tidal => (Icon::Tidal, tr.tidal_nav),
        SidebarTabId::Qobuz => (Icon::Qobuz, tr.qobuz_nav),
        SidebarTabId::Equalizer => (Icon::Equalizer, tr.equalizer),
        SidebarTabId::Stats => (Icon::Stats, tr.stats_nav),
    }
}

fn reveal_in_explorer(path: &PathBuf) {
    #[cfg(target_os = "windows")]
    {
        let _ = Command::new("explorer.exe")
            .arg("/select,")
            .arg(path)
            .spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = Command::new("open").arg("-R").arg(path).spawn();
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let dir = path.parent().unwrap_or(path);
        let _ = Command::new("xdg-open").arg(dir).spawn();
    }
}

fn open_log_location() {
    let log_path = error_log::log_file_path();
    if log_path.exists() {
        reveal_in_explorer(&log_path);
        return;
    }
    let dir = AppConfig::app_data_dir();
    #[cfg(target_os = "windows")]
    {
        let _ = Command::new("explorer.exe").arg(&dir).spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = Command::new("open").arg(&dir).spawn();
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let _ = Command::new("xdg-open").arg(&dir).spawn();
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_stat_rank_row(
    ui: &mut Ui,
    id_salt: impl std::hash::Hash,
    rank: usize,
    width: f32,
    height: f32,
    title: &str,
    subtitle: &str,
    right_label: &str,
    bar_frac: f32,
    card_alpha: u8,
    accent: Color32,
    pri_col: Color32,
    sec_col: Color32,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click());
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
    let p = ui.painter_at(rect);
    let hov = resp.hovered();

    let bg_a = if hov {
        card_alpha.saturating_add(24)
    } else {
        card_alpha
    };
    if bg_a > 0 {
        p.rect_filled(
            rect,
            CornerRadius::same(11),
            Color32::from_rgba_unmultiplied(16, 16, 22, bg_a),
        );
    }

    if bar_frac > 0.005 {
        let fill_w = (rect.width() * bar_frac.clamp(0.0, 1.0)).max(6.0);
        let fill_r = Rect::from_min_size(rect.min, Vec2::new(fill_w, rect.height()));
        p.rect_filled(
            fill_r,
            CornerRadius::same(11),
            Color32::from_rgba_unmultiplied(
                accent.r(),
                accent.g(),
                accent.b(),
                if hov { 38 } else { 24 },
            ),
        );
    }

    p.rect_stroke(
        rect,
        CornerRadius::same(11),
        Stroke::new(
            1.0_f32,
            if hov {
                Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 120)
            } else {
                BORDER_SUBTLE
            },
        ),
        egui::StrokeKind::Inside,
    );

    let rank_col = if rank <= 3 { accent } else { sec_col };
    p.text(
        Pos2::new(rect.left() + 18.0, rect.center().y),
        Align2::CENTER_CENTER,
        format!("#{rank}"),
        FontId::monospace(12.0),
        rank_col,
    );

    let right_g = p.layout_no_wrap(right_label.to_string(), FontId::monospace(11.5), pri_col);
    let right_w = right_g.size().x;
    p.galley(
        Pos2::new(rect.right() - 14.0 - right_w, rect.center().y - right_g.size().y * 0.5),
        right_g,
        pri_col,
    );

    let txt_clip = Rect::from_min_max(
        Pos2::new(rect.left() + 38.0, rect.top() + 3.0),
        Pos2::new((rect.right() - right_w - 24.0).max(rect.left() + 60.0), rect.bottom() - 3.0),
    );
    let tp = p.with_clip_rect(txt_clip);
    tp.text(
        Pos2::new(txt_clip.left(), rect.center().y - 7.5),
        Align2::LEFT_CENTER,
        title,
        FontId::proportional(13.0),
        pri_col,
    );
    tp.text(
        Pos2::new(txt_clip.left(), rect.center().y + 8.5),
        Align2::LEFT_CENTER,
        subtitle,
        FontId::proportional(11.0),
        sec_col,
    );

    let _ = id_salt;
    resp
}

struct ScreenshotRig {
    out_dir: PathBuf,
    scene_idx: usize,
    frames_in_scene: u32,
    waiting_capture: bool,
}

impl VoidHiFiApp {
    fn init_screenshot_showcase(&mut self, ctx: &Context, out_dir: PathBuf) {
        let _ = std::fs::create_dir_all(&out_dir);
        self.scan_rx = None;
        self.scan_status = None;
        self.show_folder_onboarding = false;

        let mut cfg = AppConfig::default();
        cfg.first_launch_completed = true;
        cfg.language = Language::En;
        cfg.font_choice = FontChoice::SoftSans;
        cfg.volume = 0.78;
        cfg.ui_prefs.show_list_covers = true;
        cfg.ui_prefs.show_quality_column = true;
        cfg.ui_prefs.show_badges = true;
        cfg.ui_prefs.show_genre_column = true;
        cfg.ui_prefs.show_album_subtitle = true;

        let demo_specs = [
            ("Pulsar Horizon", "Nebula Drift", vec!["Nebula Drift"], "Eventide Continuum", "Synthwave", 248.0, 96_000, 24, "FLAC", true),
            ("Midnight Resonance", "Nebula Drift, Lyra", vec!["Nebula Drift", "Lyra"], "Eventide Continuum", "Electronic", 214.0, 96_000, 24, "FLAC", true),
            ("Obsidian Glass", "Kiasmos, Olafur", vec!["Kiasmos", "Olafur"], "Blurred", "Minimal", 312.0, 48_000, 24, "FLAC", true),
            ("Subzero Echoes", "Lorn", vec!["Lorn"], "Remnant", "IDM", 196.0, 44_100, 16, "FLAC", false),
            ("Velvet Static", "Deftones", vec!["Deftones"], "White Pony", "Alt Metal", 290.0, 96_000, 24, "FLAC", true),
            ("Solaris Drift", "Boards of Canada", vec!["Boards of Canada"], "Tomorrow's Harvest", "Ambient", 265.0, 96_000, 24, "WAV", false),
            ("Hyperlight", "Jon Hopkins", vec!["Jon Hopkins"], "Singularity", "Electronica", 334.0, 48_000, 24, "FLAC", true),
            ("Nocturne IV", "Nils Frahm", vec!["Nils Frahm"], "All Melody", "Modern Classical", 278.0, 96_000, 24, "FLAC", false),
        ];

        let mut demo_tracks = Vec::new();
        for (idx, (title, artist, artists, album, genre, dur, sr, bits, codec, has_lrc)) in
            demo_specs.into_iter().enumerate()
        {
            let p = PathBuf::from(format!("demo_track_{idx:02}.flac"));
            let track = Track {
                path: p.clone(),
                title: title.to_string(),
                artist: artist.to_string(),
                artists: artists.into_iter().map(|s| s.to_string()).collect(),
                album: album.to_string(),
                genre: genre.to_string(),
                duration_secs: dur,
                sample_rate: Some(sr),
                bit_depth: Some(bits),
                channels: Some(2),
                bitrate_kbps: None,
                codec: codec.to_string(),
                is_lossless: true,
                has_lrc,
            };
            if idx == 0 || idx == 2 || idx == 4 {
                cfg.favorites.insert(p.clone());
            }
            let img = render_showcase_cover(idx, 320);
            if idx == 0 {
                self.artwork_texture =
                    Some(ctx.load_texture("demo_main_art", img.clone(), TextureOptions::LINEAR));
                self.artwork_resolved_for = Some(p.clone());
            }
            let tex = ctx.load_texture(format!("demo_thumb_{idx}"), img, TextureOptions::LINEAR);
            self.tile_thumbs.insert(p, Some(tex));
            demo_tracks.push(track);
        }

        cfg.playlists.push(crate::models::Playlist {
            id: "pl_1".to_string(),
            name: "Reference 96kHz".to_string(),
            description: String::new(),
            tracks: vec![demo_tracks[0].path.clone(), demo_tracks[4].path.clone()],
            custom_cover: None,
        });
        cfg.playlists.push(crate::models::Playlist {
            id: "pl_2".to_string(),
            name: "Late Night Ambient".to_string(),
            description: String::new(),
            tracks: vec![demo_tracks[2].path.clone(), demo_tracks[5].path.clone()],
            custom_cover: None,
        });

        self.current_track = Some(demo_tracks[0].clone());
        self.tracks = demo_tracks;
        self.cached_visible_key = 0;
        self.config = cfg;
        self.cover_lift_spring.pos = 0.0;
        self.cover_lift_spring.target = 0.0;
        self.cover_lift_spring.vel = 0.0;

        let raw_lrc = "[00:34.00]Drifting past the silent monochrome horizon\n\
                       [00:38.50]Every frequency carved in pure lossless glass\n\
                       [00:41.00]<00:41.00>Liquid <00:41.80>light <00:42.40>waves <00:43.20>folding <00:44.10>through <00:44.80>the <00:45.30>void\n\
                       [00:46.50]Sub-bass warmth resonating in dark velvet\n\
                       [00:51.00]Starlight trails dissolve into zero noise";
        self.active_lyrics = LyricsDocument::parse_str(raw_lrc);
        self.audio.telemetry.set_demo_state(42.65, 248.0, true, 0.42);

        self.diffuse.set_target_palette(CoverPalette {
            primary: [0.46, 0.24, 0.86],
            secondary: [0.14, 0.62, 0.88],
            tertiary: [0.86, 0.30, 0.58],
            deep: [0.06, 0.04, 0.13],
            accent_ui: [0.78, 0.72, 0.99],
        });
        self.diffuse.current_palette = self.diffuse.target_palette;

        self.apply_showcase_scene(ctx, 0);
        self.screenshot_rig = Some(ScreenshotRig {
            out_dir,
            scene_idx: 0,
            frames_in_scene: 0,
            waiting_capture: false,
        });
    }

    fn inject_showcase_spectrum(&mut self) {
        for i in 0..crate::audio::spectrum::NUM_BANDS {
            let u = i as f32 / (crate::audio::spectrum::NUM_BANDS as f32);
            let env = (-((u - 0.22) * 3.6).powi(2)).exp() * 0.78
                + (-((u - 0.58) * 5.2).powi(2)).exp() * 0.52
                + (u * 21.0).sin().abs() * 0.18;
            self.spectrum.bands[i] = env.clamp(0.06, 0.94);
            self.spectrum.peaks[i] = (self.spectrum.bands[i] + 0.06).min(1.0);
        }
    }

    fn apply_showcase_scene(&mut self, ctx: &Context, scene: usize) {
        self.inject_showcase_spectrum();
        match scene {
            0 => {
                // Scene 0: Clean Monochrome Library View (Cover thumbnails on left, crisp tags, solid wave)
                self.mini_player_mode = false;
                self.nav_tab = NavTab::AllTracks;
                self.center_mode = CenterMode::Library;
                self.top_pill_spring.pos = 0.0;
                self.top_pill_spring.target = 0.0;
                self.sidebar_pill_spring.pos = 0.0;
                self.sidebar_pill_spring.target = 0.0;
                self.config.ui_prefs.dynamic_cover_theme = false;
                self.config.ui_prefs.enable_bloom = false;
                self.config.ui_prefs.enable_live_visualizer = true;
                self.config.ui_prefs.enable_starfield = false;
                self.cached_visible_key = 0;
            }
            1 => {
                // Scene 1: Diffuse GLSL Fluid Shader + Word-Synced Karaoke .LRC + Soft Gaussian Bloom
                self.mini_player_mode = false;
                self.center_mode = CenterMode::Lyrics;
                self.config.ui_prefs.dynamic_cover_theme = true;
                self.config.ui_prefs.graphics_mode = DiffuseGraphicsMode::Blur;
                self.config.ui_prefs.enable_bloom = true;
                self.config.ui_prefs.bloom_strength = 0.62;
                self.config.ui_prefs.enable_live_visualizer = true;
                self.config.ui_prefs.enable_starfield = true;
                self.config.ui_prefs.starfield_intensity = 0.55;
            }
            2 => {
                // Scene 2: 10-Band Real-Time DSP Equalizer Stage over Diffuse Fluid Glass
                self.mini_player_mode = false;
                self.center_mode = CenterMode::Equalizer;
                self.config.eq_enabled = true;
                self.config.eq_preset = EqPreset::HarmanV;
                if let Some(gains) = EqPreset::HarmanV.gains_db() {
                    self.config.eq_bands_db = gains;
                    for (i, sp) in self.eq_springs.iter_mut().enumerate() {
                        sp.pos = gains[i];
                        sp.target = gains[i];
                    }
                }
            }
            3 => {
                // Scene 3: Split-Screen Artists & Albums Browser + Resizable Panes
                self.mini_player_mode = false;
                self.nav_tab = NavTab::Artists;
                self.selected_artist_filter = Some("nebula drift".to_string());
                self.selected_artist_album = None;
                self.center_mode = CenterMode::Library;
                self.top_pill_spring.pos = 0.0;
                self.top_pill_spring.target = 0.0;
                self.sidebar_pill_spring.pos = 2.0;
                self.sidebar_pill_spring.target = 2.0;
                self.cached_visible_key = 0;
            }
            4 => {
                // Scene 4: Square Pocket MP3 / DAP Mode
                self.mini_player_mode = true;
                self.mini_show_lyrics = false;
                self.config.ui_prefs.bloom_strength = 0.36;
                ctx.send_viewport_cmd(ViewportCommand::InnerSize(Vec2::new(332.0, 412.0)));
            }
            _ => {}
        }
    }

    fn step_screenshot_showcase(&mut self, ctx: &Context) -> bool {
        if self.screenshot_rig.is_none() {
            return false;
        }
        self.inject_showcase_spectrum();
        self.audio.telemetry.set_demo_state(42.65, 248.0, true, 0.42);

        let scene_names = [
            "01_library_minimal.png",
            "02_diffuse_lyrics.png",
            "03_equalizer_dsp.png",
            "04_artists_split.png",
            "05_mini_pocket_dap.png",
        ];

        // Check if a screenshot event arrived this frame
        let mut captured_img: Option<std::sync::Arc<ColorImage>> = None;
        ctx.input(|i| {
            for ev in &i.events {
                if let egui::Event::Screenshot { image, .. } = ev {
                    captured_img = Some(std::sync::Arc::clone(image));
                }
            }
        });

        let mut finish_all = false;
        let mut switch_to: Option<usize> = None;

        if let Some(ref mut rig) = self.screenshot_rig {
            if let Some(img) = captured_img {
                let fname = scene_names[rig.scene_idx];
                let out_path = rig.out_dir.join(fname);
                let w = img.width() as u32;
                let h = img.height() as u32;
                let mut raw = Vec::with_capacity((w * h * 4) as usize);
                for c in &img.pixels {
                    let [r, g, b, a] = c.to_srgba_unmultiplied();
                    // Composite over dark backdrop at rounded corners so GitHub dark/light pages look seamless
                    let af = a as f32 / 255.0;
                    let bg = 9.0_f32;
                    raw.push((r as f32 * af + bg * (1.0 - af)).round() as u8);
                    raw.push((g as f32 * af + bg * (1.0 - af)).round() as u8);
                    raw.push((b as f32 * af + (bg + 2.0) * (1.0 - af)).round() as u8);
                    raw.push(255);
                }
                if let Some(rgba_buf) = image::RgbaImage::from_raw(w, h, raw) {
                    let _ = rgba_buf.save(&out_path);
                }
                rig.waiting_capture = false;
                rig.scene_idx += 1;
                rig.frames_in_scene = 0;
                if rig.scene_idx >= scene_names.len() {
                    finish_all = true;
                } else {
                    switch_to = Some(rig.scene_idx);
                }
            } else {
                rig.frames_in_scene += 1;
                let settle_frames = if rig.scene_idx == 4 { 10 } else { 6 };
                if rig.frames_in_scene >= settle_frames && !rig.waiting_capture {
                    rig.waiting_capture = true;
                    ctx.send_viewport_cmd(ViewportCommand::Screenshot(egui::UserData::default()));
                }
            }
        }

        if let Some(next_idx) = switch_to {
            self.apply_showcase_scene(ctx, next_idx);
        }
        if finish_all {
            ctx.send_viewport_cmd(ViewportCommand::Close);
            return true;
        }
        ctx.request_repaint();
        false
    }
}

fn render_showcase_cover(seed: usize, sz: usize) -> ColorImage {
    let palettes: [([f32; 3], [f32; 3], [f32; 3]); 8] = [
        ([0.52, 0.22, 0.92], [0.12, 0.68, 0.92], [0.92, 0.32, 0.62]),
        ([0.14, 0.72, 0.65], [0.18, 0.28, 0.78], [0.85, 0.88, 0.95]),
        ([0.85, 0.38, 0.22], [0.28, 0.14, 0.44], [0.96, 0.76, 0.38]),
        ([0.22, 0.26, 0.34], [0.68, 0.74, 0.84], [0.10, 0.12, 0.16]),
        ([0.74, 0.16, 0.28], [0.18, 0.16, 0.26], [0.94, 0.56, 0.64]),
        ([0.20, 0.58, 0.42], [0.82, 0.66, 0.28], [0.10, 0.24, 0.28]),
        ([0.28, 0.42, 0.94], [0.68, 0.22, 0.86], [0.90, 0.94, 1.00]),
        ([0.66, 0.52, 0.36], [0.18, 0.18, 0.22], [0.92, 0.86, 0.76]),
    ];
    let (c1, c2, c3) = palettes[seed % palettes.len()];
    let mut pixels = Vec::with_capacity(sz * sz);
    let phase = seed as f32 * 1.7;

    for y in 0..sz {
        let ny = y as f32 / sz as f32;
        for x in 0..sz {
            let nx = x as f32 / sz as f32;
            let dx = nx - 0.5;
            let dy = ny - 0.5;
            let r_dist = (dx * dx + dy * dy).sqrt();
            let swirl = ((nx * 4.5 + phase).sin() + (ny * 4.2 - phase * 0.7).cos()) * 0.25 + 0.5;
            let ring = (1.0 - ((r_dist - 0.26).abs() * 14.0).clamp(0.0, 1.0)) * 0.42;

            let mut r = c1[0] * (1.0 - swirl) + c2[0] * swirl + c3[0] * ring;
            let mut g = c1[1] * (1.0 - swirl) + c2[1] * swirl + c3[1] * ring;
            let mut b = c1[2] * (1.0 - swirl) + c2[2] * swirl + c3[2] * ring;

            let vig = (1.12 - r_dist * 0.95).clamp(0.25, 1.0);
            r = (r * vig).clamp(0.0, 1.0);
            g = (g * vig).clamp(0.0, 1.0);
            b = (b * vig).clamp(0.0, 1.0);

            pixels.push(Color32::from_rgb(
                (r * 255.0) as u8,
                (g * 255.0) as u8,
                (b * 255.0) as u8,
            ));
        }
    }
    ColorImage {
        size: [sz, sz],
        pixels,
    }
}
