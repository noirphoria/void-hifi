use crate::audio::engine::{list_output_devices, AudioEngine, UiSoundKind};
use crate::audio::eq::{EqPreset, EQ_BANDS, EQ_FREQS_HZ, EQ_LABELS};
use crate::audio::spectrum::SpectrumAnalyzer;
use crate::config::{AppConfig, LayoutConfig};
use crate::i18n::{FontChoice, Language};
use crate::lyrics::LyricsDocument;
use crate::models::{
    format_time, CenterMode, LibraryViewMode, NavTab, RepeatMode, SortField, Track,
};
use crate::scanner::{
    inspect_single_file, load_track_artwork_rgba, load_track_artwork_rgba_sized,
    spawn_library_scan, ScanEvent,
};
use crate::taskbar::{take_taskbar_action, TaskbarAction, TaskbarThumbToolbar};
use crate::ui::diffuse::{
    paint_gaussian_bloom, paint_rounded_uv_image, CoverPalette, DefaultFluidPalette,
    DiffuseEngine, DiffuseGraphicsMode, DiffuseUpdateParams,
};
use crate::ui::icons::{paint_icon, Icon};
use crate::ui::visualizer::draw_live_frequency_seek_bar;
use crate::ui::{
    apply_font_choice, configure_soft_monochrome_theme, contrast_fg, draw_motion_blurred_rect,
    draw_motion_blurred_text, emit_slider_tick, emit_ui_sfx, handle_frameless_window_resize,
    negative_ink, rel_luminance, soft_dual_range_row, soft_icon_button_accent, soft_param_row,
    soft_param_row_deferred, soft_pill_button_accent, take_pending_ui_sfx, BloomCtx, Spring1D,
    Starfield3D, BG_SHELL, BORDER_SOFT, BORDER_SUBTLE, PEARL_WHITE, PURE_WHITE, TEXT_DIM,
    TEXT_PRIMARY, TEXT_SECONDARY,
};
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

struct LoadedTrackAssets {
    ticket: u64,
    lyrics: LyricsDocument,
    cover_rgba: Option<(usize, usize, Vec<u8>)>,
    palette: CoverPalette,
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
    thumb_req_tx: mpsc::Sender<(Track, Context)>,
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
    available_output_devices: Vec<String>,
    applied_always_on_top: Option<bool>,

    // Zero-freeze async track asset loader + library view cache + Windows taskbar & media keys
    track_assets_tx: mpsc::Sender<LoadedTrackAssets>,
    track_assets_rx: mpsc::Receiver<LoadedTrackAssets>,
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
            app.init_screenshot_showcase(&cc.egui_ctx, out_dir);
        }
        app
    }

    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let config = AppConfig::load();
        configure_soft_monochrome_theme(&cc.egui_ctx, config.font_choice);

        let audio = AudioEngine::new(
            config.volume,
            config.muted,
            config.eq_enabled,
            config.eq_preamp_db,
            config.eq_bands_db,
            config.ui_prefs.enable_ui_sounds,
            config.ui_prefs.ui_sound_volume,
            config.output_device_name.clone(),
        );
        let spectrum = SpectrumAnalyzer::new(std::sync::Arc::clone(&audio.spectrum_tap));
        let starfield = Starfield3D::new();
        let diffuse = DiffuseEngine::new();

        let show_folder_onboarding =
            !config.first_launch_completed || config.music_folders.is_empty();
        let cached_tracks = config.cached_tracks.clone();
        let initial_vm_idx = match config.view_mode {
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

        // Single background worker thread for non-blocking List & Tile cover thumbnails
        let (thumb_req_tx, thumb_req_rx) = mpsc::channel::<(Track, Context)>();
        let (thumb_res_tx, thumb_res_rx) = mpsc::channel::<DecodedThumb>();
        std::thread::Builder::new()
            .name("void-thumb-worker".to_string())
            .spawn(move || {
                while let Ok((track, ctx)) = thumb_req_rx.recv() {
                    let rgba = load_track_artwork_rgba_sized(&track, 160);
                    let _ = thumb_res_tx.send(DecodedThumb {
                        path: track.path,
                        rgba,
                    });
                    ctx.request_repaint();
                }
            })
            .ok();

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
            available_output_devices: list_output_devices(),
            applied_always_on_top: None,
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
        }

        app
    }

    fn request_track_thumb(&mut self, track: &Track, ctx: &Context) {
        if self.tile_thumbs.contains_key(&track.path)
            || self.pending_thumbs.contains(&track.path)
            || self.pending_thumbs.len() >= 32
        {
            return;
        }
        self.pending_thumbs.insert(track.path.clone());
        let _ = self.thumb_req_tx.send((track.clone(), ctx.clone()));
    }

    fn current_accent(&self) -> Color32 {
        if self.config.ui_prefs.dynamic_cover_theme {
            self.diffuse.current_palette.accent_color()
        } else {
            PEARL_WHITE
        }
    }

    fn current_bloom(&self) -> BloomCtx {
        if self.config.ui_prefs.enable_bloom {
            BloomCtx {
                tex: self.diffuse.bloom_tex_id(),
                strength: self.config.ui_prefs.bloom_strength.clamp(0.0, 1.3),
            }
        } else {
            BloomCtx::off()
        }
    }

    fn current_blur_amt(&self) -> f32 {
        if self.config.ui_prefs.enable_motion_blur {
            self.config.ui_prefs.motion_blur_amount.clamp(0.0, 1.4)
        } else {
            0.0
        }
    }

    /// Computes effective background luminance behind stage/deck text and flips to negative dark ink
    /// whenever a bright cover palette + transparent panels would otherwise wash out ordinary text!
    fn stage_ink_colors(&self) -> (Color32, Color32, Color32) {
        let use_bg = (self.config.ui_prefs.dynamic_cover_theme && self.current_track.is_some())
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

    fn switch_center_mode(&mut self, next: CenterMode) {
        if self.center_mode != next {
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
            .add_filter("Lyrics (.lrc, .txt)", &["lrc", "txt"]);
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
                self.lyrics_line_centers.clear();
                self.lyrics_scroll_y = 0.0;
                self.lyrics_manual_cooldown = 0.0;
                self.switch_center_mode(CenterMode::Lyrics);
            }
        }
    }

    fn compute_filtered_sorted_tracks(&self) -> Vec<Track> {
        let q = self.search_query.trim().to_lowercase();

        let mut list: Vec<Track> = match &self.nav_tab {
            NavTab::AllTracks => self.tracks.clone(),
            NavTab::Favorites => self
                .tracks
                .iter()
                .filter(|t| self.config.favorites.contains(&t.path))
                .cloned()
                .collect(),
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
                        .filter_map(|p| self.tracks.iter().find(|t| &t.path == p).cloned())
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

        list
    }

    /// Zero-allocation steady-state accessor for filtered & sorted tracks.
    fn get_visible_tracks_rc(&mut self) -> std::rc::Rc<Vec<Track>> {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.tracks.len().hash(&mut h);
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
                if let Some(pl) = self.config.playlists.iter().find(|p| &p.id == id) {
                    pl.tracks.len().hash(&mut h);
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

    fn start_playing_path(&mut self, path: &PathBuf, ctx_opt: Option<&Context>, skip_dir: f32) {
        let Some(track) = self.tracks.iter().find(|t| &t.path == path).cloned() else {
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

        self.audio.play(track.path.clone(), false);

        // Reset lyrics & artwork state immediately WITHOUT blocking UI on disk/JPEG/FLAC decode!
        self.active_lyrics = LyricsDocument::default();
        self.lyrics_line_centers.clear();
        self.lyrics_scroll_y = 0.0;
        self.lyrics_scroll_vel = 0.0;
        self.lyrics_manual_cooldown = 0.0;
        self.artwork_resolved_for = Some(track.path.clone());
        self.artwork_texture = None;

        // Spawn non-blocking background loader for cover art RGBA + palette + .LRC / FLAC lyrics!
        self.track_load_ticket = self.track_load_ticket.wrapping_add(1);
        let ticket = self.track_load_ticket;
        let tx = self.track_assets_tx.clone();
        let custom_lrc = self
            .config
            .custom_lrc_overrides
            .get(&track.path)
            .cloned();
        let track_for_worker = track.clone();
        let ctx_wake = ctx_opt.cloned();

        std::thread::Builder::new()
            .name("void-track-assets".to_string())
            .spawn(move || {
                let lyrics = LyricsDocument::load_for_track(
                    &track_for_worker.path,
                    custom_lrc.as_deref(),
                );
                let cover_rgba = load_track_artwork_rgba(&track_for_worker);
                let palette = match &cover_rgba {
                    Some((w, h, rgba)) => CoverPalette::from_rgba(*w, *h, rgba),
                    None => procedural_palette_for_track(&track_for_worker),
                };
                let _ = tx.send(LoadedTrackAssets {
                    ticket,
                    lyrics,
                    cover_rgba,
                    palette,
                });
                if let Some(c) = ctx_wake {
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

        if self.shuffled_order.len() != self.playback_queue.len() {
            self.rebuild_shuffle_order(Some(&cur_path));
        }

        let cur_queue_idx = self
            .playback_queue
            .iter()
            .position(|p| p == &cur_path)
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

    fn handle_keyboard_shortcuts(&mut self, ctx: &Context, is_fullscreen: bool) {
        if ctx.wants_keyboard_input() {
            return;
        }
        ctx.input(|i| {
            if i.key_pressed(Key::Space) && self.current_track.is_some() {
                self.audio.toggle_pause();
            }
            if i.key_pressed(Key::F11) {
                if self.mini_player_mode {
                    self.mini_player_mode = false;
                }
                ctx.send_viewport_cmd(ViewportCommand::Fullscreen(!is_fullscreen));
            }
            if i.key_pressed(Key::Escape) && is_fullscreen {
                ctx.send_viewport_cmd(ViewportCommand::Fullscreen(false));
            }
            if i.key_pressed(Key::ArrowRight) {
                let target = (self.audio.telemetry.position_secs() + 5.0)
                    .min(self.effective_duration().max(5.0));
                self.seek_audio(target);
            }
            if i.key_pressed(Key::ArrowLeft) {
                let target = (self.audio.telemetry.position_secs() - 5.0).max(0.0);
                self.seek_audio(target);
            }
            if i.key_pressed(Key::ArrowUp) {
                self.config.volume = (self.config.volume + 0.05).clamp(0.0, 1.0);
                self.audio.set_volume(self.config.volume);
                self.config.save();
            }
            if i.key_pressed(Key::ArrowDown) {
                self.config.volume = (self.config.volume - 0.05).clamp(0.0, 1.0);
                self.audio.set_volume(self.config.volume);
                self.config.save();
            }
            if i.key_pressed(Key::M) {
                self.config.muted = !self.config.muted;
                self.audio.set_muted(self.config.muted);
                self.config.save();
            }
            if i.key_pressed(Key::Tab) && !self.mini_player_mode {
                self.toggle_sidebar();
            }
        });
    }

    fn drain_async_track_and_scan_channels(&mut self, ctx: &Context) -> bool {
        let mut updated = false;

        while let Ok(assets) = self.track_assets_rx.try_recv() {
            if assets.ticket != self.track_load_ticket {
                continue;
            }
            self.active_lyrics = assets.lyrics;
            self.lyrics_line_centers.clear();
            self.lyrics_scroll_y = 0.0;
            self.diffuse.set_target_palette(assets.palette);

            if let Some((w, h, rgba)) = assets.cover_rgba {
                let img = ColorImage::from_rgba_unmultiplied([w, h], &rgba);
                self.artwork_texture =
                    Some(ctx.load_texture("track_artwork", img, TextureOptions::LINEAR));
            } else {
                self.artwork_texture = None;
            }

            if self.config.ui_prefs.auto_switch_to_lyrics
                && !self.active_lyrics.is_empty()
                && self.active_lyrics.is_synced
                && self.center_mode != CenterMode::Settings
                && self.center_mode != CenterMode::Equalizer
            {
                self.switch_center_mode(CenterMode::Lyrics);
            }
            updated = true;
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
        }

        if self.audio.telemetry.take_finished() {
            self.step_track(true, true, ctx);
            updated = true;
        }

        updated
    }

    fn handle_taskbar_buttons(&mut self, ctx: &Context) {
        while let Some(act) = take_taskbar_action() {
            match act {
                TaskbarAction::ToggleFavorite => {
                    if let Some(path) = self.current_track.as_ref().map(|t| t.path.clone()) {
                        self.config.toggle_favorite(&path);
                        self.cached_visible_key = 0;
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

        if !self.skip_spring.is_moving() {
            self.outgoing_ghost = None;
        }
        if self.lyrics_manual_cooldown > 0.0 {
            self.lyrics_manual_cooldown = (self.lyrics_manual_cooldown - dt).max(0.0);
        }

        let is_sound_live = self.audio.telemetry.is_playing() && !self.config.muted;
        let out_sr = self.audio.telemetry.output_sample_rate();
        self.spectrum.update(out_sr, is_sound_live);

        let custom_bg = if self.config.ui_prefs.enable_custom_bg {
            self.config.ui_prefs.custom_background_path.clone()
        } else {
            None
        };
        self.diffuse
            .sync_custom_background(ctx, custom_bg.as_deref());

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
            performance_mode: p.performance_mode,
            is_playing: self.audio.telemetry.is_playing(),
            has_track: self.current_track.is_some(),
        };
        animating |= self.diffuse.update(ctx, dt, bass_e, rms_e, &params);

        animating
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
        }
    }

    fn update(&mut self, ctx: &Context, frame: &mut eframe::Frame) {
        if self.step_screenshot_showcase(ctx) {
            return;
        }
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

        let mut needs_fast_repaint = self.poll_background_events(ctx, dt);
        if self.screenshot_rig.is_some() {
            self.inject_showcase_spectrum();
        }
        self.handle_keyboard_shortcuts(ctx, is_fullscreen);

        handle_frameless_window_resize(ctx, screen_rect, is_expanded_win);

        let outer_pad = if is_expanded_win { 0.0 } else { 4.0 };
        let shell_rect = screen_rect.shrink(outer_pad);
        let shell_rounding = if is_expanded_win { 0 } else { 22 };
        let accent = self.current_accent();

        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ctx, |ui| {
                let root_painter = ui.painter();
                root_painter.rect_filled(shell_rect, CornerRadius::same(shell_rounding), BG_SHELL);

                let use_diffuse =
                    self.config.ui_prefs.dynamic_cover_theme && self.current_track.is_some();
                let use_custom = self.config.ui_prefs.enable_custom_bg
                    && self.config.ui_prefs.custom_background_path.is_some();
                self.diffuse.paint_background(
                    root_painter,
                    shell_rect,
                    shell_rounding as f32,
                    use_diffuse,
                    use_custom,
                    self.config.ui_prefs.custom_bg_dim,
                );

                if self.config.ui_prefs.enable_starfield {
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

                // RESIZABLE & MOVABLE COMPARTMENTS!
                self.config.layout.sanitize();
                let max_top_h = (shell_rect.height() * 0.20).clamp(38.0, 76.0);
                let top_h = self.config.layout.top_bar_height.clamp(38.0, max_top_h);
                let max_deck_h = (shell_rect.height() - top_h - 170.0).clamp(74.0, 168.0);
                let deck_h = self.config.layout.bottom_deck_height.clamp(74.0, max_deck_h);
                let deck_on_top = self.config.layout.deck_on_top;
                let sidebar_on_right = self.config.layout.sidebar_on_right;

                let top_rect = Rect::from_min_max(
                    shell_rect.min,
                    Pos2::new(shell_rect.right(), shell_rect.top() + top_h),
                );
                let (deck_rect, mid_rect) = if deck_on_top {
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

                // 1. Top Bar
                let mut top_ui = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(top_rect.shrink2(Vec2::new(h_pad, 4.0)))
                        .layout(Layout::left_to_right(Align::Center)),
                );
                self.draw_integrated_top_bar(
                    &mut top_ui,
                    ctx,
                    is_maximized,
                    is_fullscreen,
                    compact,
                );

                // 2. Sidebar (movable Left <-> Right, resizable width)
                let drawer_t = self.sidebar_spring.pos.clamp(0.0, 1.0);
                let max_sb_w = (mid_rect.width() - 260.0).clamp(148.0, 420.0);
                let drawer_full_w = self.config.layout.sidebar_width.clamp(148.0, max_sb_w);
                let drawer_space = drawer_full_w * drawer_t;
                let blur_amt = self.current_blur_amt();
                let panel_alpha =
                    (self.config.ui_prefs.panel_opacity.clamp(0.35, 1.0) * 242.0) as u8;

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

                    draw_motion_blurred_rect(
                        &drawer_painter,
                        drawer_card_rect,
                        15,
                        tinted_drawer,
                        Stroke::new(1.0_f32, BORDER_SUBTLE),
                        vel,
                        blur_amt,
                    );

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
                    CenterMode::Lyrics => {
                        needs_fast_repaint |=
                            self.draw_centered_lyrics_stage(&mut stage_ui, dt, compact);
                    }
                    CenterMode::NowPlaying => {
                        self.draw_now_playing_stage(&mut stage_ui, view_vx, compact);
                    }
                    CenterMode::Settings => self.draw_settings_stage(&mut stage_ui, ctx),
                    CenterMode::Equalizer => self.draw_equalizer_stage(&mut stage_ui, compact),
                }

                // 4. Player Deck (movable Bottom <-> Top, resizable height)
                let deck_card =
                    deck_rect.shrink2(Vec2::new(if compact { 6.0 } else { 10.0 }, 3.5));
                let ds = if use_diffuse {
                    self.diffuse.current_palette.surface_tint(12, 0.16)
                } else {
                    Color32::from_rgb(12, 12, 15)
                };
                let tinted_deck =
                    Color32::from_rgba_unmultiplied(ds.r(), ds.g(), ds.b(), panel_alpha);
                ui.painter()
                    .rect_filled(deck_card, CornerRadius::same(15), tinted_deck);
                ui.painter().rect_stroke(
                    deck_card,
                    CornerRadius::same(15),
                    Stroke::new(1.0_f32, BORDER_SUBTLE),
                    egui::StrokeKind::Inside,
                );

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
                    ui.painter(),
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

                let content_need_h = if compact { 66.0 } else { 78.0 };
                let inner_deck =
                    deck_card.shrink2(Vec2::new(h_pad, if compact { 3.0 } else { 5.0 }));
                let extra_v = ((inner_deck.height() - content_need_h) * 0.5).max(0.0);
                let centered_deck = Rect::from_min_max(
                    Pos2::new(inner_deck.left(), inner_deck.top() + extra_v),
                    Pos2::new(inner_deck.right(), inner_deck.bottom() - extra_v * 0.5),
                );

                let mut deck_ui = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(centered_deck)
                        .layout(Layout::top_down(Align::Min)),
                );
                deck_ui.set_clip_rect(deck_card.shrink(2.0));
                self.draw_bottom_deck(&mut deck_ui, ctx, now, compact);

                // 5. Interactive Compartment Resize Splitters (drag any border to grow/shrink!)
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
            });

        if self.show_folder_onboarding && !self.mini_player_mode {
            self.draw_onboarding_modal(ctx);
        }

        if let Some(sfx_kind) = take_pending_ui_sfx(ctx) {
            self.audio.ui_sfx.trigger(sfx_kind);
        }

        if needs_fast_repaint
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
            let max_d = (shell_rect.height() - top_rect.height() - 170.0).clamp(74.0, 168.0);
            self.config.layout.bottom_deck_height =
                (self.config.layout.bottom_deck_height + delta).clamp(74.0, max_d);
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
                self.config.layout = LayoutConfig::default();
                changed = true;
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
        let mut mp3_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(inner)
                .layout(Layout::top_down(Align::Center)),
        );
        mp3_ui.set_clip_rect(shell_rect.shrink(3.0));

        // 1. Minimalist Draggable Top Strip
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
                    self.config.toggle_favorite(&track.path);
                    self.cached_visible_key = 0;
                }
            } else {
                ui.add_space(25.0);
            }

            let drag_w = (ui.available_width() - 88.0).max(16.0);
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

        // 2. Rounded MP3 Player Screen
        let screen_side = (mp3_ui.available_height() - 124.0)
            .min(mp3_ui.available_width() - 14.0)
            .clamp(108.0, 210.0);
        let skip_x = self.skip_spring.pos * 0.45;
        let skip_vel = Vec2::new(self.skip_spring.vel * 0.45, 0.0);
        let bounce = if self.config.ui_prefs.audio_reactive_bg {
            (self.spectrum.bass_energy() * 3.5).min(4.0)
        } else {
            0.0
        };

        let (art_base, art_resp) =
            mp3_ui.allocate_exact_size(Vec2::splat(screen_side), Sense::click());
        let art_resp = art_resp.on_hover_cursor(CursorIcon::PointingHand);
        if art_resp.clicked() {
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
            paint_rounded_uv_image(
                &p,
                tex.id(),
                disp_rect.shrink(4.0),
                15.0,
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                PURE_WHITE,
            );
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

        // 4. Compact Live Frequency Wave Seek Bar
        let live_pos = self.audio.telemetry.position_secs();
        let dur = self.effective_duration();
        let seek_out = draw_live_frequency_seek_bar(
            &mut mp3_ui,
            &self.spectrum,
            live_pos,
            dur,
            self.current_track.is_some(),
            self.config.ui_prefs.enable_live_visualizer,
            self.config.ui_prefs.visualizer_height,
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

        // 5. Pocket DAP 5-Icon Transport Row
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
            self.sidebar_open,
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
        left_ui.painter().rect_filled(
            cap_rect,
            CornerRadius::same(13),
            Color32::from_rgba_unmultiplied(20, 20, 24, 210),
        );
        left_ui.painter().rect_stroke(
            cap_rect,
            CornerRadius::same(13),
            Stroke::new(1.0_f32, BORDER_SUBTLE),
            egui::StrokeKind::Inside,
        );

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
                    ctx.send_viewport_cmd(ViewportCommand::Fullscreen(false));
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
                ctx.send_viewport_cmd(ViewportCommand::Fullscreen(!is_fullscreen));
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
                    // Search toggle button FIRST in right-to-left so its position & ID are rock-solid!
                    let search_active = self.search_expanded || !self.search_query.is_empty();
                    if soft_icon_button_accent(
                        &mut right_ui,
                        "toggle_search_btn",
                        Icon::Search,
                        win_btn_sz,
                        13.5,
                        search_active,
                        false,
                        accent,
                        bloom,
                    )
                    .clicked()
                    {
                        self.search_expanded = !self.search_expanded;
                        if self.search_expanded {
                            self.focus_search_next_frame = true;
                        } else {
                            self.search_query.clear();
                        }
                    }

                    if search_active && right_ui.available_width() > 64.0 {
                        let max_input_w =
                            (right_ui.available_width() - 34.0).clamp(56.0, if compact { 128.0 } else { 175.0 });
                        // Explicit fixed egui::Id so typing 1st character NEVER shifts ID or drops focus!
                        let te_resp = right_ui.add(
                            egui::TextEdit::singleline(&mut self.search_query)
                                .id(egui::Id::new("void_top_search_input"))
                                .hint_text(tr.search_hint)
                                .desired_width(max_input_w),
                        );
                        if self.focus_search_next_frame {
                            te_resp.request_focus();
                            self.focus_search_next_frame = false;
                        }
                        if te_resp.has_focus() && right_ui.input(|i| i.key_pressed(Key::Escape)) {
                            self.search_query.clear();
                            self.search_expanded = false;
                            te_resp.surrender_focus();
                        }

                        // Clear button rendered AFTER TextEdit so it never perturbs TextEdit's layout/ID!
                        if !self.search_query.is_empty()
                            && right_ui.available_width() >= 24.0
                            && soft_icon_button_accent(
                                &mut right_ui,
                                "clear_search_query_btn",
                                Icon::Close,
                                22.0,
                                10.0,
                                false,
                                false,
                                accent,
                                BloomCtx::off(),
                            )
                            .clicked()
                        {
                            self.search_query.clear();
                            self.focus_search_next_frame = true;
                        }
                    }
                }
                CenterMode::Lyrics => {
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
                    ctx.send_viewport_cmd(ViewportCommand::Fullscreen(false));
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

        let nav_entries = [
            (NavTab::AllTracks, Icon::Library, tr.all_tracks),
            (NavTab::Favorites, Icon::HeartOutline, tr.favorites),
            (NavTab::Artists, Icon::Artist, tr.artists),
            (NavTab::Genres, Icon::Genre, tr.genres),
        ];

        let active_nav_idx: Option<usize> = nav_entries
            .iter()
            .position(|(tab, _, _)| &self.nav_tab == tab);
        if let Some(idx) = active_nav_idx {
            self.sidebar_pill_spring.target = idx as f32;
        }

        let row_h = if compact { 31.0_f32 } else { 35.0_f32 };
        let row_gap = 2.5_f32;
        let block_h = (row_h + row_gap) * (nav_entries.len() as f32);
        let (nav_block_rect, _) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), block_h), Sense::hover());

        if active_nav_idx.is_some() && self.center_mode == CenterMode::Library {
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

        let sel_fg = contrast_fg(accent);
        for (i, (tab, icon, label)) in nav_entries.into_iter().enumerate() {
            let y = nav_block_rect.top() + (i as f32) * (row_h + row_gap);
            let r = Rect::from_min_size(
                Pos2::new(nav_block_rect.left(), y),
                Vec2::new(nav_block_rect.width(), row_h),
            );
            let resp = ui
                .interact(r, ui.id().with(("sb_nav_row", i)), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand);

            let is_sel = active_nav_idx == Some(i) && self.center_mode == CenterMode::Library;
            if !is_sel && resp.hovered() {
                ui.painter().rect_filled(
                    r,
                    CornerRadius::same(10),
                    Color32::from_rgba_unmultiplied(255, 255, 255, 14),
                );
            }

            let fg = if is_sel {
                sel_fg
            } else if resp.hovered() {
                PEARL_WHITE
            } else {
                TEXT_SECONDARY
            };

            let ic = if tab == NavTab::Favorites && is_sel {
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
            let txt_clip = Rect::from_min_max(
                Pos2::new(r.left() + 29.0, r.top()),
                Pos2::new(r.right() - 6.0, r.bottom()),
            );
            ui.painter().with_clip_rect(txt_clip).text(
                Pos2::new(r.left() + 29.0, r.center().y),
                Align2::LEFT_CENTER,
                label,
                FontId::proportional(if compact { 12.0 } else { 13.0 }),
                fg,
            );

            if resp.clicked() {
                if tab == NavTab::Artists {
                    self.selected_artist_album = None;
                }
                self.nav_tab = tab;
                self.switch_center_mode(CenterMode::Library);
                emit_ui_sfx(ui.ctx(), UiSoundKind::TabSwitch);
            }
        }

        // Equalizer entry
        ui.add_space(3.0);
        {
            let (r, _) =
                ui.allocate_exact_size(Vec2::new(ui.available_width(), row_h), Sense::hover());
            let resp = ui
                .interact(r, ui.id().with("sb_eq_row"), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand);
            let sel = self.center_mode == CenterMode::Equalizer;
            let sel_t = ui.ctx().animate_bool_with_time_and_easing(
                ui.make_persistent_id("sb_eq_sel"),
                sel,
                0.22,
                egui::emath::easing::cubic_out,
            );
            let hov_t = ui.ctx().animate_bool_with_time_and_easing(
                ui.make_persistent_id("sb_eq_hov"),
                resp.hovered(),
                0.16,
                egui::emath::easing::cubic_out,
            );
            if sel_t > 0.01 {
                let pr = r.shrink((1.0 - sel_t) * 8.0);
                if bloom.is_on() {
                    paint_gaussian_bloom(
                        ui.painter(),
                        bloom.tex,
                        pr,
                        accent,
                        bloom.strength * 0.35 * sel_t,
                    );
                }
                ui.painter().rect_filled(
                    pr,
                    CornerRadius::same(10),
                    Color32::from_rgba_unmultiplied(
                        accent.r(),
                        accent.g(),
                        accent.b(),
                        (sel_t * 255.0) as u8,
                    ),
                );
            } else if hov_t > 0.01 {
                ui.painter().rect_filled(
                    r,
                    CornerRadius::same(10),
                    Color32::from_rgba_unmultiplied(255, 255, 255, (hov_t * 14.0) as u8),
                );
            }
            let base = lerp_color32(TEXT_SECONDARY, PEARL_WHITE, hov_t);
            let fg = lerp_color32(base, sel_fg, sel_t);
            paint_icon(
                ui.painter(),
                Pos2::new(r.left() + 14.0, r.center().y),
                if compact { 13.5 } else { 15.0 },
                Icon::Equalizer,
                fg,
            );
            let eq_clip = Rect::from_min_max(
                Pos2::new(r.left() + 29.0, r.top()),
                Pos2::new(r.right() - 18.0, r.bottom()),
            );
            ui.painter().with_clip_rect(eq_clip).text(
                Pos2::new(r.left() + 29.0, r.center().y),
                Align2::LEFT_CENTER,
                tr.equalizer,
                FontId::proportional(if compact { 12.0 } else { 13.0 }),
                fg,
            );
            if self.config.eq_enabled {
                ui.painter().circle_filled(
                    Pos2::new(r.right() - 10.0, r.center().y),
                    2.6,
                    lerp_color32(accent, sel_fg, sel_t),
                );
            }
            if resp.clicked() {
                self.switch_center_mode(CenterMode::Equalizer);
                emit_ui_sfx(ui.ctx(), UiSoundKind::TabSwitch);
            }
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
                if soft_icon_button_accent(
                    ui,
                    "sb_add_pl",
                    Icon::Plus,
                    24.0,
                    11.5,
                    self.creating_playlist,
                    false,
                    accent,
                    bloom,
                )
                .clicked()
                {
                    self.creating_playlist = !self.creating_playlist;
                }
            });
        });

        if self.creating_playlist {
            ui.add_space(3.0);
            ui.horizontal(|ui| {
                let edit_w = (ui.available_width() - 40.0).max(48.0);
                let edit = egui::TextEdit::singleline(&mut self.new_playlist_name)
                    .id(egui::Id::new("void_new_playlist_input"))
                    .hint_text(tr.new_playlist_hint)
                    .desired_width(edit_w);
                let resp = ui.add(edit);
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

        ui.add_space(3.0);
        let spacing_x = ui.spacing().item_spacing.x;
        let ic_box = ((ui.available_width() - spacing_x * 3.0) / 4.0)
            .clamp(24.0, if compact { 31.0 } else { 35.0 });
        let avail_pl_h = (ui.available_height() - (ic_box + 8.0)).max(24.0);

        let mut playlist_to_delete: Option<String> = None;
        ScrollArea::vertical()
            .id_salt("soft_playlists_scroll")
            .max_height(avail_pl_h)
            .show(ui, |ui| {
                if self.config.playlists.is_empty() {
                    ui.label(RichText::new(tr.no_playlists).size(11.0).color(TEXT_DIM));
                }
                let playlists_snapshot = self.config.playlists.clone();
                let item_w = (ui.available_width() - 28.0).max(60.0);
                for pl in playlists_snapshot {
                    let target_tab = NavTab::Playlist(pl.id.clone());
                    let selected =
                        self.nav_tab == target_tab && self.center_mode == CenterMode::Library;
                    ui.horizontal(|ui| {
                        if soft_pill_button_accent(
                            ui,
                            ("sb_pl_item", &pl.id),
                            &pl.name,
                            Vec2::new(item_w, 27.0),
                            selected,
                            selected,
                            accent,
                            bloom,
                        )
                        .clicked()
                        {
                            self.nav_tab = target_tab;
                            self.switch_center_mode(CenterMode::Library);
                        }
                        if soft_icon_button_accent(
                            ui,
                            ("sb_pl_del", &pl.id),
                            Icon::Close,
                            22.0,
                            10.0,
                            false,
                            false,
                            accent,
                            BloomCtx::off(),
                        )
                        .clicked()
                        {
                            playlist_to_delete = Some(pl.id.clone());
                        }
                    });
                }
            });

        if let Some(del_id) = playlist_to_delete {
            if self.nav_tab == NavTab::Playlist(del_id.clone()) {
                self.nav_tab = NavTab::AllTracks;
            }
            self.config.delete_playlist(&del_id);
        }

        // Bottom 4 library buttons dynamically scaled so they NEVER spill outside narrow sidebars!
        ui.with_layout(Layout::bottom_up(Align::Center), |ui| {
            ui.horizontal(|ui| {
                let row_total = ic_box * 4.0 + ui.spacing().item_spacing.x * 3.0;
                let pad = ((ui.available_width() - row_total) * 0.5).max(0.0);
                ui.add_space(pad);
                let ic_sz = (ic_box * 0.45).clamp(11.5, 15.0);

                if soft_icon_button_accent(
                    ui,
                    "sb_folder_main",
                    Icon::Folder,
                    ic_box,
                    ic_sz,
                    false,
                    false,
                    accent,
                    BloomCtx::off(),
                )
                .on_hover_text(tr.change_folder_tip)
                .clicked()
                {
                    self.pick_primary_music_folder(true);
                }
                if soft_icon_button_accent(
                    ui,
                    "sb_folder_add",
                    Icon::FolderPlus,
                    ic_box,
                    ic_sz,
                    false,
                    false,
                    accent,
                    BloomCtx::off(),
                )
                .on_hover_text(tr.add_folder_tip)
                .clicked()
                {
                    self.pick_primary_music_folder(false);
                }
                if soft_icon_button_accent(
                    ui,
                    "sb_open_audio",
                    Icon::FileAudio,
                    ic_box,
                    ic_sz,
                    false,
                    false,
                    accent,
                    BloomCtx::off(),
                )
                .on_hover_text(tr.open_file_tip)
                .clicked()
                {
                    self.pick_single_media_file();
                }
                if soft_icon_button_accent(
                    ui,
                    "sb_rescan",
                    Icon::Refresh,
                    ic_box,
                    ic_sz,
                    false,
                    false,
                    accent,
                    BloomCtx::off(),
                )
                .on_hover_text(tr.rescan_tip)
                .clicked()
                {
                    self.start_rescan();
                }
            });
        });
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

        // Paint Right View Switcher
        {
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

        // Paint Left Sort Tabs strictly inside `tabs_zone` so they NEVER collide with View Switcher!
        let tabs_zone = Rect::from_min_max(
            hdr_rect.min,
            Pos2::new((vm_rect.left() - 10.0).max(hdr_rect.left()), hdr_rect.bottom()),
        );
        if prefs.show_sort_bar && tabs_zone.width() > 90.0 {
            let mut tabs_ui = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(tabs_zone)
                    .layout(Layout::left_to_right(Align::Center)),
            );
            tabs_ui.set_clip_rect(tabs_zone);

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
                        12.2
                    });
                    let gap = if tight { 3.5_f32 } else { 5.0_f32 };
                    let pad_w = if tight {
                        13.0
                    } else if compact {
                        17.0
                    } else {
                        21.0
                    };

                    let mut labels: Vec<String> = Vec::with_capacity(sort_fields.len());
                    let mut widths: Vec<f32> = Vec::with_capacity(sort_fields.len());
                    for &(f, name) in &sort_fields {
                        let lbl = if self.config.sort_field == f {
                            let arr = if self.config.sort_ascending {
                                " ↑"
                            } else {
                                " ↓"
                            };
                            format!("{name}{arr}")
                        } else {
                            name.to_string()
                        };
                        let g = ui
                            .painter()
                            .layout_no_wrap(lbl.clone(), font.clone(), PEARL_WHITE);
                        widths.push((g.size().x + pad_w).max(44.0));
                        labels.push(lbl);
                    }

                    let total_tabs_w: f32 =
                        widths.iter().sum::<f32>() + gap * ((widths.len() - 1) as f32);
                    let (strip_rect, _) =
                        ui.allocate_exact_size(Vec2::new(total_tabs_w, tab_h), Sense::hover());

                    let mut cur_x = 0.0_f32;
                    let mut active_local_x = 0.0_f32;
                    let mut active_w = widths[0];
                    let mut tab_rects = Vec::with_capacity(sort_fields.len());

                    for (i, &(f, _)) in sort_fields.iter().enumerate() {
                        let w = widths[i];
                        let r = Rect::from_min_size(
                            Pos2::new(strip_rect.left() + cur_x, strip_rect.top()),
                            Vec2::new(w, tab_h),
                        );
                        tab_rects.push((r, f));
                        if self.config.sort_field == f {
                            active_local_x = cur_x;
                            active_w = w;
                        }
                        cur_x += w + gap;
                    }

                    if !self.sort_pill_primed {
                        self.sort_pill_x_spring.pos = active_local_x;
                        self.sort_pill_w_spring.pos = active_w;
                        self.sort_pill_primed = true;
                    }
                    self.sort_pill_x_spring.target = active_local_x;
                    self.sort_pill_w_spring.target = active_w;

                    for (i, &(r, f)) in tab_rects.iter().enumerate() {
                        let resp = ui
                            .interact(r, ui.id().with(("anim_sort_tab", i)), Sense::click())
                            .on_hover_cursor(CursorIcon::PointingHand);
                        let hover_t = ui.ctx().animate_bool_with_time_and_easing(
                            ui.make_persistent_id(("sort_tab_h", i)),
                            resp.hovered(),
                            0.16,
                            egui::emath::easing::cubic_out,
                        );
                        if self.config.sort_field != f {
                            ui.painter().rect_filled(
                                r,
                                CornerRadius::same(13),
                                Color32::from_rgba_unmultiplied(
                                    24,
                                    24,
                                    29,
                                    (160.0 + hover_t * 55.0) as u8,
                                ),
                            );
                            ui.painter().rect_stroke(
                                r,
                                CornerRadius::same(13),
                                Stroke::new(
                                    1.0_f32,
                                    Color32::from_rgba_unmultiplied(
                                        255,
                                        255,
                                        255,
                                        (20.0 + hover_t * 36.0) as u8,
                                    ),
                                ),
                                egui::StrokeKind::Inside,
                            );
                        }
                        if resp.clicked() {
                            if self.config.sort_field == f {
                                self.config.sort_ascending = !self.config.sort_ascending;
                            } else {
                                self.config.sort_field = f;
                                self.config.sort_ascending = true;
                            }
                            self.config.save();
                        }
                    }

                    let glide_rect = Rect::from_min_size(
                        Pos2::new(
                            strip_rect.left() + self.sort_pill_x_spring.pos,
                            strip_rect.top(),
                        ),
                        Vec2::new(self.sort_pill_w_spring.pos.max(36.0), tab_h),
                    );
                    if bloom.is_on() {
                        paint_gaussian_bloom(
                            ui.painter(),
                            bloom.tex,
                            glide_rect,
                            accent,
                            bloom.strength * 0.42,
                        );
                    }
                    draw_motion_blurred_rect(
                        ui.painter(),
                        glide_rect,
                        13,
                        accent,
                        Stroke::NONE,
                        Vec2::new(self.sort_pill_x_spring.vel, 0.0),
                        blur_amt,
                    );

                    let on_fg = contrast_fg(accent);
                    for (i, &(r, _)) in tab_rects.iter().enumerate() {
                        let overlap_w = r.intersect(glide_rect).width().max(0.0);
                        let cov = (overlap_w / r.width().max(1.0)).clamp(0.0, 1.0);
                        let col = lerp_color32(TEXT_SECONDARY, on_fg, cov);
                        ui.painter().text(
                            r.center(),
                            Align2::CENTER_CENTER,
                            &labels[i],
                            font.clone(),
                            col,
                        );
                    }
                });
        }

        ui.add_space(4.0);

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
            ScrollArea::horizontal()
                .id_salt("soft_gen_chips")
                .show(ui, |ui| {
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
                        {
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
                            {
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

        // LEFT PANE: Artists
        ui.painter().rect_filled(
            left_rect,
            CornerRadius::same(14),
            Color32::from_rgba_unmultiplied(14, 14, 18, 205),
        );
        ui.painter().rect_stroke(
            left_rect,
            CornerRadius::same(14),
            Stroke::new(1.0_f32, BORDER_SUBTLE),
            egui::StrokeKind::Inside,
        );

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

                    if resp.clicked() {
                        self.selected_artist_filter = Some(key.clone());
                        emit_ui_sfx(ui.ctx(), UiSoundKind::TabSwitch);
                    }
                }
            });

        // RIGHT PANE: Albums of Selected Artist
        ui.painter().rect_filled(
            right_rect,
            CornerRadius::same(14),
            Color32::from_rgba_unmultiplied(14, 14, 18, 205),
        );
        ui.painter().rect_stroke(
            right_rect,
            CornerRadius::same(14),
            Stroke::new(1.0_f32, BORDER_SUBTLE),
            egui::StrokeKind::Inside,
        );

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

                            if aresp.clicked() {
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
                            Sense::click(),
                        )
                        .on_hover_cursor(CursorIcon::PointingHand);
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

                            let (card_rect, card_resp) =
                                ui.allocate_exact_size(Vec2::new(tile_w, tile_h), Sense::click());
                            let card_resp = card_resp.on_hover_cursor(CursorIcon::PointingHand);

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
        ui.separator();
        if ui.button(tr.ctx_attach_lrc).clicked() {
            *attach_lrc_req = Some(track.path.clone());
            ui.close_menu();
        }
        if ui.button(tr.ctx_show_in_folder).clicked() {
            reveal_in_explorer(&track.path);
            ui.close_menu();
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn apply_deferred_track_actions(
        &mut self,
        ctx: &Context,
        visible_tracks: &[Track],
        play_request: Option<PathBuf>,
        fav_toggle_request: Option<PathBuf>,
        add_to_playlist_req: Option<(String, PathBuf)>,
        create_playlist_with_track: Option<PathBuf>,
        remove_from_playlist_req: Option<(String, PathBuf)>,
        attach_lrc_req: Option<PathBuf>,
    ) {
        if let Some(fav_path) = fav_toggle_request {
            self.config.toggle_favorite(&fav_path);
            self.cached_visible_key = 0;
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

    /// Pure borderless floating `.LRC` lyrics (ZERO boxes, borders, or outlines around lines!).
    fn draw_centered_lyrics_stage(&mut self, ui: &mut Ui, dt: f32, compact: bool) -> bool {
        let tr = self.config.language.tr();
        let blur_amt = self.current_blur_amt();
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
            ui.vertical_centered(|ui| {
                ui.add_space(ui.available_height() * 0.34);
                ui.label(RichText::new(&track.title).size(18.5).color(accent));
                ui.add_space(6.0);
                ui.label(
                    RichText::new(tr.no_lyrics_found)
                        .size(13.0)
                        .color(TEXT_SECONDARY),
                );
                ui.add_space(14.0);
                if soft_pill_button_accent(
                    ui,
                    "center_attach_lrc_btn",
                    tr.attach_lrc,
                    Vec2::new(165.0, 34.0),
                    true,
                    true,
                    accent,
                    bloom,
                )
                .clicked()
                {
                    self.attach_custom_lrc_for_track(track.path.clone());
                }
            });
            return false;
        }

        let pos_secs = self.audio.telemetry.position_secs();
        let adj_time = self.active_lyrics.adjusted_time(pos_secs);
        let active_idx = self.active_lyrics.active_index_at(pos_secs);
        let focus_idx = self.active_lyrics.center_focus_index(pos_secs);
        let is_synced = self.active_lyrics.is_synced;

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
            let target_y = (self.lyrics_line_centers[focus_idx] - viewport_h * 0.5).max(0.0);
            let diff = target_y - self.lyrics_scroll_y;
            if diff.abs() > 0.4 {
                let step_factor = 1.0 - (-8.5 * dt.clamp(0.001, 0.04)).exp();
                let delta = diff * step_factor;
                self.lyrics_scroll_vel = delta / dt.max(0.004);
                self.lyrics_scroll_y += delta;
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
            .auto_shrink([false, false]);

        if self.lyrics_manual_cooldown <= 0.0 && is_synced {
            scroll_area = scroll_area.vertical_scroll_offset(self.lyrics_scroll_y);
        }

        let scroll_out = scroll_area.show(ui, |ui| {
            let content_top = ui.cursor().top();
            ui.add_space(viewport_h * 0.44);

            let max_col_w = ui.available_width().min(720.0);
            let side_pad = ((ui.available_width() - max_col_w) * 0.5).max(0.0);
            let scroll_blur_vel = Vec2::new(0.0, -self.lyrics_scroll_vel * 0.30);

            for (i, line) in self.active_lyrics.lines.iter().enumerate() {
                let is_active = active_idx == Some(i);
                let dist = active_idx
                    .map(|a| (i as isize - a as isize).unsigned_abs())
                    .unwrap_or(i.min(3));

                let base_sz = if !is_synced {
                    if compact { 15.5 } else { 17.5 }
                } else if is_active {
                    if compact { 21.0 } else { 25.0 }
                } else if dist == 1 {
                    if compact { 16.0 } else { 18.5 }
                } else if compact {
                    14.5
                } else {
                    16.5
                };
                let font_id = FontId::proportional(base_sz * font_mul);

                let galley = ui.painter().layout(
                    line.text.clone(),
                    font_id.clone(),
                    PURE_WHITE,
                    (max_col_w - 28.0).max(60.0),
                );
                let text_w = galley.size().x;
                let text_h = galley.size().y;
                let row_h = (text_h + if compact { 14.0 } else { 20.0 }).max(34.0);

                ui.horizontal(|ui| {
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
                        0.16,
                        egui::emath::easing::cubic_out,
                    );

                    let text_col = if !is_synced {
                        Color32::from_gray((180.0 + hover_t * 36.0) as u8)
                    } else if is_active {
                        PURE_WHITE
                    } else {
                        let base_g = match dist {
                            1 => 122.0,
                            2 => 92.0,
                            _ => 70.0,
                        };
                        let lum = (base_g + (176.0 - base_g) * hover_t).round() as u8;
                        Color32::from_gray(lum)
                    };

                    let painter = ui.painter();
                    let use_words = is_active && is_synced && !line.word_spans.is_empty();

                    let mut drew_words = false;
                    if use_words {
                        let galleys: Vec<_> = line
                            .word_spans
                            .iter()
                            .map(|s| {
                                painter.layout_no_wrap(s.text.clone(), font_id.clone(), PURE_WHITE)
                            })
                            .collect();
                        let total_w: f32 = galleys.iter().map(|g| g.size().x).sum();
                        if total_w <= max_col_w - 20.0 {
                            drew_words = true;
                            let mut x = row_rect.center().x - total_w * 0.5;
                            for (span, g) in line.word_spans.iter().zip(galleys.into_iter()) {
                                let w = g.size().x;
                                let h = g.size().y;
                                let word_rect = Rect::from_min_size(
                                    Pos2::new(x, row_rect.center().y - h * 0.5),
                                    Vec2::new(w, h),
                                );
                                let dur = (span.end_secs - span.start_secs).max(0.04);
                                let prog =
                                    ((adj_time - span.start_secs) / dur).clamp(0.0, 1.0) as f32;
                                let singing =
                                    adj_time >= span.start_secs && adj_time < span.end_secs;
                                let col = if singing {
                                    PURE_WHITE
                                } else if adj_time >= span.end_secs {
                                    Color32::from_gray(196)
                                } else {
                                    Color32::from_gray(112)
                                };
                                if singing && bloom.is_on() && !span.text.trim().is_empty() {
                                    let glow = (prog * 4.0).min(1.0);
                                    paint_gaussian_bloom(
                                        painter,
                                        bloom.tex,
                                        word_rect.shrink2(Vec2::new(w * 0.08, h * 0.1)),
                                        accent,
                                        bloom.strength * 0.55 * glow,
                                    );
                                }
                                painter.galley(word_rect.min, g, col);
                                x += w;
                            }
                        }
                    }

                    if !drew_words {
                        if is_active && is_synced && bloom.is_on() {
                            let soft_light_area = Rect::from_center_size(
                                row_rect.center(),
                                Vec2::new(text_w.max(60.0), text_h),
                            );
                            paint_gaussian_bloom(
                                painter,
                                bloom.tex,
                                soft_light_area,
                                accent,
                                bloom.strength * 0.36,
                            );
                        }

                        draw_motion_blurred_text(
                            painter,
                            row_rect.center(),
                            Align2::CENTER_CENTER,
                            &line.text,
                            font_id,
                            text_col,
                            scroll_blur_vel,
                            blur_amt,
                        );
                    }

                    if is_synced && resp.clicked() {
                        clicked_seek_ts =
                            Some((line.time_secs + self.active_lyrics.user_offset_secs).max(0.0));
                    }
                });

                ui.add_space(2.0);
            }

            ui.add_space(viewport_h * 0.45);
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

        animating_scroll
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

            draw_motion_blurred_rect(
                painter,
                art_rect,
                20,
                Color32::from_rgba_unmultiplied(20, 20, 24, 215),
                Stroke::new(1.0_f32, BORDER_SUBTLE),
                motion_vel,
                blur_amt,
            );

            if let Some(ref tex) = self.artwork_texture {
                paint_rounded_uv_image(
                    painter,
                    tex.id(),
                    art_rect.shrink(6.0),
                    15.0,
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
                                    self.config.eq_preset = EqPreset::Flat;
                                    self.config.eq_bands_db = [0.0; EQ_BANDS];
                                    self.config.eq_preamp_db = 0.0;
                                    eq_changed = true;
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
                        painter.rect_filled(
                            card_rect,
                            CornerRadius::same(16),
                            Color32::from_rgba_unmultiplied(14, 14, 18, 215),
                        );
                        painter.rect_stroke(
                            card_rect,
                            CornerRadius::same(16),
                            Stroke::new(1.0_f32, BORDER_SUBTLE),
                            egui::StrokeKind::Inside,
                        );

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
                            self.config.layout = LayoutConfig::default();
                            changed = true;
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
                        ui.add_space(4.0);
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
                                self.config.ui_prefs.ui_sound_volume,
                            );
                            changed = true;
                        }

                        ui.add_space(16.0);

                        // 2. Track List Elements (including Cover Art on the Left in List View!)
                        ui.label(RichText::new(tr.sec_columns).size(11.5).color(TEXT_DIM));
                        ui.add_space(6.0);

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
                                if soft_pill_button_accent(
                                    ui,
                                    ("def_pal_pill", pi),
                                    lbl,
                                    Vec2::new(112.0, 26.0),
                                    sel,
                                    sel,
                                    accent,
                                    bloom,
                                )
                                .clicked()
                                {
                                    self.config.ui_prefs.default_palette = pal;
                                    if self.current_track.is_none() {
                                        self.diffuse.reset_to_default(pal);
                                    }
                                    changed = true;
                                }
                            }
                        });

                        changed |= soft_param_row(
                            ui,
                            "prm_perf_mode",
                            tr.opt_performance,
                            &mut self.config.ui_prefs.performance_mode,
                            None,
                            accent,
                            bloom,
                        );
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
                        changed |= soft_param_row(
                            ui,
                            "prm_lrc",
                            tr.opt_auto_lyrics,
                            &mut self.config.ui_prefs.auto_switch_to_lyrics,
                            Some((&mut self.config.ui_prefs.lyrics_font_scale, 0.75, 1.40)),
                            accent,
                            bloom,
                        );

                        let mut panel_op_on = self.config.ui_prefs.panel_opacity > 0.40;
                        if soft_param_row(
                            ui,
                            "prm_pop",
                            tr.opt_panel_opacity,
                            &mut panel_op_on,
                            Some((&mut self.config.ui_prefs.panel_opacity, 0.40, 1.0)),
                            accent,
                            bloom,
                        ) {
                            if !panel_op_on {
                                self.config.ui_prefs.panel_opacity = 0.40;
                            } else if self.config.ui_prefs.panel_opacity <= 0.42 {
                                self.config.ui_prefs.panel_opacity = 0.88;
                            }
                            changed = true;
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

    fn draw_bottom_deck(&mut self, ui: &mut Ui, ctx: &Context, now: f64, compact: bool) {
        let tr = self.config.language.tr();
        let blur_amt = self.current_blur_amt();
        let bloom = self.current_bloom();
        let accent = self.current_accent();

        let has_art = self.current_track.is_some();
        let art_s = if compact { 30.0_f32 } else { 36.0_f32 };
        let lift_t = if has_art {
            self.cover_lift_spring.pos.clamp(0.0, 1.0)
        } else {
            0.0
        };

        // Row 1: Seek Bar
        let mut top_left_art_anchor = Pos2::ZERO;
        let live_pos = self.audio.telemetry.position_secs();
        let dur = self.effective_duration();

        let seek_out = ui
            .horizontal(|ui| {
                top_left_art_anchor = Pos2::new(ui.cursor().left(), ui.cursor().top());
                if lift_t > 0.005 {
                    ui.add_space((art_s + 10.0) * lift_t);
                }
                draw_live_frequency_seek_bar(
                    ui,
                    &self.spectrum,
                    live_pos,
                    dur,
                    self.current_track.is_some(),
                    self.config.ui_prefs.enable_live_visualizer,
                    self.config.ui_prefs.visualizer_height,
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

        // Row 2: Explicit 3-Zone Non-Overlapping Layout (replaces rigid `ui.columns(3)`!)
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
                if lift_t < 0.995 {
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
                        self.config.toggle_favorite(&track.path);
                        self.cached_visible_key = 0;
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

            let max_vol_w = if compact { 78.0 } else { 98.0 };
            let vol_w = (right_rect.width() - btn_box * 2.0 - sp * 2.0 - 8.0)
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
        }

        // Draggable + Clickable Rounded Cover Art (only when left_rect has space!)
        if self.current_track.is_some() && (left_rect.width() >= art_s || lift_t > 0.5) {
            let seek_bar_h = if compact { 24.0 } else { 30.0 };
            let lifted_pos = Pos2::new(
                top_left_art_anchor.x,
                top_left_art_anchor.y + (seek_bar_h - art_s) * 0.5,
            );
            let docked_pos = bot_left_art_anchor;
            let anim_pos = Pos2::new(
                docked_pos.x + (lifted_pos.x - docked_pos.x) * lift_t,
                docked_pos.y
                    + (lifted_pos.y - docked_pos.y) * lift_t
                    + self.cover_drag_dy.clamp(-24.0, 24.0) * 0.35,
            );
            let art_rect = Rect::from_min_size(anim_pos, Vec2::splat(art_s));

            let art_resp = ui
                .interact(
                    art_rect,
                    ui.id().with("deck_draggable_art"),
                    Sense::click_and_drag(),
                )
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text(tr.tip_cover_drag);

            if art_resp.dragged() {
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
                CornerRadius::same(9),
                Color32::from_rgba_unmultiplied(22, 22, 28, 230),
            );
            if let Some(ref tex) = self.artwork_texture {
                paint_rounded_uv_image(
                    ui.painter(),
                    tex.id(),
                    draw_r,
                    9.0,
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
            ui.painter().rect_stroke(
                draw_r,
                CornerRadius::same(9),
                Stroke::new(
                    1.0_f32,
                    Color32::from_rgba_unmultiplied(255, 255, 255, (28.0 + hov_t * 50.0) as u8),
                ),
                egui::StrokeKind::Inside,
            );
        }
    }
}

fn paint_placeholder_mini_cover(
    painter: &egui::Painter,
    rect: Rect,
    track: &Track,
    rounding: u8,
) {
    let pal = procedural_palette_for_track(track);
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

fn procedural_palette_for_track(track: &Track) -> CoverPalette {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    track.artist.hash(&mut hasher);
    track.genre.hash(&mut hasher);
    track.title.hash(&mut hasher);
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

fn reveal_in_explorer(path: &PathBuf) {
    #[cfg(target_os = "windows")]
    {
        let _ = Command::new("explorer.exe")
            .arg("/select,")
            .arg(path)
            .spawn();
    }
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
            tracks: vec![demo_tracks[0].path.clone(), demo_tracks[4].path.clone()],
        });
        cfg.playlists.push(crate::models::Playlist {
            id: "pl_2".to_string(),
            name: "Late Night Ambient".to_string(),
            tracks: vec![demo_tracks[2].path.clone(), demo_tracks[5].path.clone()],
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
