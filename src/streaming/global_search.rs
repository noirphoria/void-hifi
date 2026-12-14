//! Parallel global multi-source music search, quality ranking, and deduplication engine.
//!
//! Combines instant local library matches with concurrent searches across all configured
//! streaming providers (Qobuz, Tidal, OpenSubsonic, Yandex Music, Spotify, YouTube Music),
//! collapses cross-source duplicates into a single highest-quality result per song, and
//! orders results strictly from highest audio quality down to lowest.

use crate::config::{AppConfig, SubsonicConfig};
use crate::models::Track;
use crate::streaming::providers::{self, QobuzConfig, TidalConfig, YandexMusicConfig};
use crate::streaming::spotify::{self, SpotifyConfig};
use crate::streaming::subsonic;
use crate::streaming::ytmusic::{self, YtMusicAuthMode};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};

const GLOBAL_RESULT_LIMIT: usize = 24;
const PER_SOURCE_FETCH_LIMIT: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GlobalTrackSource {
    Local,
    Qobuz,
    Tidal,
    YandexMusic,
    OpenSubsonic,
    Spotify,
    YouTubeMusic,
}

impl GlobalTrackSource {
    pub fn badge(self) -> &'static str {
        match self {
            GlobalTrackSource::Local => "LOCAL",
            GlobalTrackSource::Qobuz => "QOBUZ",
            GlobalTrackSource::Tidal => "TIDAL",
            GlobalTrackSource::YandexMusic => "YANDEX",
            GlobalTrackSource::OpenSubsonic => "SUBSONIC",
            GlobalTrackSource::Spotify => "SPOTIFY",
            GlobalTrackSource::YouTubeMusic => "YTM",
        }
    }

    #[allow(dead_code)]
    pub fn label(self) -> &'static str {
        match self {
            GlobalTrackSource::Local => "Local Library",
            GlobalTrackSource::Qobuz => "Qobuz",
            GlobalTrackSource::Tidal => "Tidal",
            GlobalTrackSource::YandexMusic => "Yandex Music",
            GlobalTrackSource::OpenSubsonic => "OpenSubsonic",
            GlobalTrackSource::Spotify => "Spotify",
            GlobalTrackSource::YouTubeMusic => "YouTube Music",
        }
    }
}

#[derive(Debug, Clone)]
pub struct GlobalSearchResult {
    pub track: Track,
    pub source: GlobalTrackSource,
    /// Higher means strictly better audio quality.
    pub quality_rank: u16,
    /// Concise human-readable quality badge (e.g. "DSD", "HI-RES 96k/24b", "QOBUZ HI-RES").
    pub quality_badge: String,
    pub thumb_url: Option<String>,
    /// Number of lower-quality duplicates collapsed into this best result.
    pub alt_sources_count: usize,
    /// Query match relevance score used as secondary tie-breaker.
    pub relevance_score: u16,
}

#[derive(Debug, Clone)]
pub struct GlobalSearchConfigSnapshot {
    pub ytmusic_auth: YtMusicAuthMode,
    pub spotify: SpotifyConfig,
    pub yandex_music: YandexMusicConfig,
    pub tidal: TidalConfig,
    pub qobuz: QobuzConfig,
    pub subsonic: SubsonicConfig,
}

impl GlobalSearchConfigSnapshot {
    pub fn from_app_config(cfg: &AppConfig) -> Self {
        Self {
            ytmusic_auth: cfg.ytmusic_auth.clone(),
            spotify: cfg.spotify.clone(),
            yandex_music: cfg.yandex_music.clone(),
            tidal: cfg.tidal.clone(),
            qobuz: cfg.qobuz.clone(),
            subsonic: cfg.subsonic.clone(),
        }
    }
}

impl From<&AppConfig> for GlobalSearchConfigSnapshot {
    fn from(cfg: &AppConfig) -> Self {
        Self::from_app_config(cfg)
    }
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct GlobalSearchUpdate {
    pub ticket: u64,
    pub results: Vec<GlobalSearchResult>,
    /// Remaining remote providers still in flight (0 when all finished).
    pub pending_sources: usize,
    pub queried_sources: Vec<GlobalTrackSource>,
}

// ---------------------------------------------------------------------------
// Strict Quality Ranking
// ---------------------------------------------------------------------------

fn is_dsd_track(track: &Track) -> bool {
    let codec_upper = track.codec.trim().to_ascii_uppercase();
    if matches!(codec_upper.as_str(), "DSD" | "DSF" | "DFF" | "DST")
        || codec_upper.starts_with("DSD")
    {
        return true;
    }
    track
        .path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| {
            ext.eq_ignore_ascii_case("dsf") || ext.eq_ignore_ascii_case("dff")
        })
}

fn is_lossless_track(track: &Track) -> bool {
    if track.is_lossless {
        return true;
    }
    let codec_upper = track.codec.trim().to_ascii_uppercase();
    matches!(
        codec_upper.as_str(),
        "FLAC"
            | "WAV"
            | "WAVE"
            | "ALAC"
            | "AIFF"
            | "AIF"
            | "APE"
            | "WV"
            | "WAVPACK"
            | "PCM"
            | "TAK"
            | "TTA"
            | "MLP"
            | "TRUEHD"
    )
}

fn format_khz(sr: u32) -> u32 {
    (sr as f32 / 1000.0).round() as u32
}

fn clean_codec_label(raw: &str, fallback: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        fallback.to_string()
    } else {
        trimmed.to_ascii_uppercase()
    }
}

/// Computes a strict audio quality rank (higher = better) and concise UI badge.
///
/// Tier order (highest to lowest):
/// 1. Local DSD (960)
/// 2. Local Hi-Res Lossless (900..=940)
/// 3. Local CD Lossless (820..=860)
/// 4. Qobuz Hi-Res (780) / Qobuz Lossless (740)
/// 5. Tidal Hi-Res (710) / Tidal Lossless (680)
/// 6. OpenSubsonic Lossless (660..=670)
/// 7. Yandex Music Lossless (630)
/// 8. Local High Lossy >= 256 kbps (540..=545)
/// 9. Streaming High Lossy (470..=510)
/// 10. YouTube Music (420)
/// 11. Lower bitrate lossy / fallback (250..=380)
pub fn compute_quality_rank_and_badge(
    track: &Track,
    source: GlobalTrackSource,
) -> (u16, String) {
    match source {
        GlobalTrackSource::Local => {
            if is_dsd_track(track) {
                return (960, "DSD".to_string());
            }
            if is_lossless_track(track) {
                let sr = track.sample_rate.unwrap_or(0);
                let bd = track.bit_depth.unwrap_or(0);
                if sr >= 88_200 || bd >= 24 {
                    let rank = if sr >= 192_000 && bd >= 24 {
                        940
                    } else if sr >= 176_400 {
                        935
                    } else if sr >= 96_000 && bd >= 24 {
                        925
                    } else if sr >= 88_200 {
                        915
                    } else if bd >= 24 && sr >= 48_000 {
                        910
                    } else {
                        900
                    };
                    let badge = match (track.sample_rate, track.bit_depth) {
                        (Some(s), Some(b)) => format!("HI-RES {}k/{b}b", format_khz(s)),
                        (Some(s), None) => format!("HI-RES {}k", format_khz(s)),
                        (None, Some(b)) => format!("HI-RES {b}b"),
                        (None, None) => "HI-RES".to_string(),
                    };
                    return (rank, badge);
                }

                let rank = if sr >= 48_000 {
                    855
                } else if sr >= 44_100 {
                    840
                } else {
                    830
                };
                let codec = clean_codec_label(&track.codec, "FLAC");
                let badge = match (track.sample_rate, track.bit_depth) {
                    (Some(s), Some(b)) => format!("{codec} {}k/{b}b", format_khz(s)),
                    (Some(s), None) => format!("{codec} {}k", format_khz(s)),
                    (None, Some(b)) => format!("{codec} {b}b"),
                    (None, None) => codec,
                };
                return (rank, badge);
            }

            let br = track.bitrate_kbps.unwrap_or(0);
            if br >= 320 {
                (545, format!("{br}k"))
            } else if br >= 256 {
                (540, format!("{br}k"))
            } else if br >= 192 {
                (375, format!("{br}k"))
            } else if br >= 128 {
                (340, format!("{br}k"))
            } else if br > 0 {
                (280, format!("{br}k"))
            } else {
                let codec = clean_codec_label(&track.codec, "");
                if codec.is_empty() {
                    (260, "STREAM".to_string())
                } else {
                    (350, codec)
                }
            }
        }
        GlobalTrackSource::Qobuz => {
            if track.is_lossless {
                let sr = track.sample_rate.unwrap_or(0);
                let bd = track.bit_depth.unwrap_or(0);
                if sr >= 88_200 || bd >= 24 {
                    (780, "QOBUZ HI-RES".to_string())
                } else {
                    (740, "QOBUZ LOSSLESS".to_string())
                }
            } else {
                (510, "QOBUZ 320k".to_string())
            }
        }
        GlobalTrackSource::Tidal => {
            if track.is_lossless {
                let sr = track.sample_rate.unwrap_or(0);
                let bd = track.bit_depth.unwrap_or(0);
                if sr >= 88_200 || bd >= 24 {
                    (710, "TIDAL HI-RES".to_string())
                } else {
                    (680, "TIDAL LOSSLESS".to_string())
                }
            } else {
                (500, "TIDAL 320k".to_string())
            }
        }
        GlobalTrackSource::OpenSubsonic => {
            if is_dsd_track(track) {
                (670, "SUBSONIC DSD".to_string())
            } else if is_lossless_track(track) {
                let codec = clean_codec_label(&track.codec, "FLAC");
                (660, format!("SUBSONIC {codec}"))
            } else {
                let br = track.bitrate_kbps.unwrap_or(0);
                if br >= 256 {
                    (490, format!("{br}k"))
                } else if br >= 128 {
                    (350, format!("{br}k"))
                } else if br > 0 {
                    (290, format!("{br}k"))
                } else {
                    (310, "STREAM".to_string())
                }
            }
        }
        GlobalTrackSource::YandexMusic => {
            if track.is_lossless {
                (630, "YANDEX LOSSLESS".to_string())
            } else {
                (485, "320k".to_string())
            }
        }
        GlobalTrackSource::Spotify => {
            // Spotify desktop streams are Widevine DRM-locked, so rank strictly below
            // directly playable sources (Local / Qobuz / Tidal / Subsonic / Yandex / YTM)
            // so playable tracks always win deduplication!
            let is_guest = track
                .path
                .to_str()
                .is_some_and(|s| s.starts_with("spotify://guest_"));
            let rank = if is_guest { 210 } else { 220 };
            (rank, "SPOTIFY".to_string())
        }
        GlobalTrackSource::YouTubeMusic => {
            let codec_upper = track.codec.trim().to_ascii_uppercase();
            let badge = if codec_upper == "M4A" || codec_upper == "AAC" {
                "M4A".to_string()
            } else {
                "STREAM".to_string()
            };
            (420, badge)
        }
    }
}

// ---------------------------------------------------------------------------
// Canonical Normalization & Deduplication
// ---------------------------------------------------------------------------

fn collapse_alnum(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut prev_space = true;
    for ch in input.chars() {
        if matches!(ch, '\'' | '\u{2019}' | '\u{2018}') {
            continue;
        }
        if ch.is_alphanumeric() {
            out.push(ch);
            prev_space = false;
        } else if !prev_space {
            out.push(' ');
            prev_space = true;
        }
    }
    if out.ends_with(' ') {
        out.pop();
    }
    out
}

fn normalize_search_text(input: &str) -> String {
    let lower = input.to_lowercase().replace('ё', "е");
    collapse_alnum(&lower)
}

fn is_noise_tag(raw_lower: &str) -> bool {
    let trimmed = raw_lower.trim();
    if trimmed.is_empty() {
        return true;
    }

    if trimmed.starts_with("feat.")
        || trimmed.starts_with("feat ")
        || trimmed.starts_with("ft.")
        || trimmed.starts_with("ft ")
        || trimmed.starts_with("featuring ")
        || trimmed.starts_with("prod.")
        || trimmed.starts_with("prod ")
    {
        return true;
    }

    for kw in [
        "official",
        "lyric",
        "music video",
        "audio only",
        "visualizer",
        "remaster",
        "официальн",
        "премьера",
        "клип",
        "текст песни",
        "видео",
    ] {
        if trimmed.contains(kw) {
            return true;
        }
    }

    let collapsed = collapse_alnum(trimmed);
    matches!(
        collapsed.as_str(),
        "" | "audio"
            | "video"
            | "hd"
            | "4k"
            | "8k"
            | "hq"
            | "uhd"
            | "mv"
            | "m v"
            | "clip"
            | "explicit"
            | "clean"
            | "explicit version"
            | "clean version"
            | "single"
            | "single version"
            | "album version"
            | "original"
            | "original mix"
            | "radio edit"
            | "master"
            | "hi res"
            | "hires"
            | "lossless"
            | "flac"
            | "аудио"
    )
}

/// Strips parenthesized `(...)` and bracketed `[...]` metadata noise while preserving
/// meaningful qualifiers like `(Acoustic)`, `(Live)`, `(Remix)`, or `(Part 2)`.
fn strip_bracketed_noise(lower: &str) -> String {
    let mut out = String::with_capacity(lower.len());
    let mut chars = lower.char_indices();

    while let Some((idx, ch)) = chars.next() {
        if ch == '(' || ch == '[' {
            let close_ch = if ch == '(' { ')' } else { ']' };
            let open_end = idx + ch.len_utf8();
            let mut depth = 1usize;
            let mut close_pos = None;

            for (j, c2) in chars.by_ref() {
                if c2 == ch {
                    depth += 1;
                } else if c2 == close_ch {
                    depth -= 1;
                    if depth == 0 {
                        close_pos = Some(j);
                        break;
                    }
                }
            }

            if let Some(end_idx) = close_pos {
                let inner = &lower[open_end..end_idx];
                if is_noise_tag(inner) {
                    out.push(' ');
                } else {
                    out.push(' ');
                    out.push_str(inner);
                    out.push(' ');
                }
            } else {
                // Unclosed bracket: keep remainder conservatively unless it's clearly noise.
                let rest = &lower[open_end..];
                if !is_noise_tag(rest) {
                    out.push(' ');
                    out.push_str(rest);
                }
            }
        } else {
            out.push(ch);
        }
    }

    out
}

fn normalize_artist_component(artist: &str) -> String {
    let mut s = artist
        .to_lowercase()
        .replace('ё', "е")
        .replace(['\u{2013}', '\u{2014}'], "-");

    // Preserve AC/DC before splitting on " / " or punctuation.
    if s.contains("ac/dc") {
        s = s.replace("ac/dc", "acdc");
    }

    // Strip YouTube auto-generated "- Topic" suffix.
    loop {
        let trimmed = s.trim();
        let next = trimmed
            .strip_suffix("- topic")
            .or_else(|| trimmed.strip_suffix("-topic"))
            .map(str::trim);
        if let Some(stripped) = next {
            if !stripped.is_empty() {
                s = stripped.to_string();
                continue;
            }
        }
        break;
    }

    // Extract primary artist when secondary/featured artists are listed.
    let mut cut = s.len();
    for sep in [
        ",",
        ";",
        " feat.",
        " feat ",
        " ft.",
        " ft ",
        " featuring ",
        " prod.",
        " prod ",
        " / ",
        " x ",
        " \u{00d7} ",
    ] {
        if let Some(pos) = s.find(sep) {
            if pos > 0 && pos < cut {
                cut = pos;
            }
        }
    }
    let primary = collapse_alnum(&s[..cut]);
    if primary.is_empty() {
        collapse_alnum(&artist.to_lowercase().replace('ё', "е"))
    } else {
        primary
    }
}

fn normalize_title_component(title: &str) -> String {
    let base = title
        .to_lowercase()
        .replace('ё', "е")
        .replace(['\u{2013}', '\u{2014}'], "-");

    let mut s = base.as_str().trim().to_string();

    // Strip pipe-delimited trailing tags (e.g. "Song | Official Video").
    if let Some((left, _)) = s.split_once(" | ") {
        if !left.trim().is_empty() {
            s = left.trim().to_string();
        }
    }

    s = strip_bracketed_noise(&s);

    // Strip trailing unparenthesized featuring credits ("Song feat. Guest").
    for marker in [" feat. ", " feat ", " ft. ", " ft ", " featuring "] {
        if let Some(pos) = s.find(marker) {
            if pos > 0 {
                s.truncate(pos);
            }
        }
    }

    // Strip trailing dash-delimited noise ("Song - 2011 Remaster", "Song - Official Audio").
    loop {
        let trimmed = s.trim();
        if let Some((left, right)) = trimmed.rsplit_once(" - ") {
            if !left.trim().is_empty() && is_noise_tag(right) {
                s = left.trim().to_string();
                continue;
            }
        }
        break;
    }

    let cleaned = collapse_alnum(&s);
    if cleaned.is_empty() {
        collapse_alnum(&base)
    } else {
        cleaned
    }
}

/// Produces a canonical deduplication key for `(artist, title)` across all sources.
///
/// Strips YouTube/streaming metadata noise (`(Official Audio)`, `(Official Video)`,
/// `[HD]`, `[4K]`, `(Lyrics)`, `(Explicit)`, `(Remastered ...)`, `- Topic`, `feat.`/`ft.`),
/// normalizes Unicode case and Cyrillic `ё`/`е`, and collapses punctuation/whitespace.
pub fn normalize_track_key(artist: &str, title: &str) -> String {
    let a = normalize_artist_component(artist);
    let t = normalize_title_component(title);
    if a.is_empty() && t.is_empty() {
        String::new()
    } else {
        format!("{a}::{t}")
    }
}

/// Computes a query match relevance score in `0..=u16::MAX`.
pub fn compute_relevance_score(track: &Track, query: &str) -> u16 {
    let q_norm = normalize_search_text(query);
    if q_norm.is_empty() {
        return 0;
    }

    let title_norm = normalize_title_component(&track.title);
    let raw_title_norm = normalize_search_text(&track.title);
    let artist_norm = normalize_search_text(&track.artist);
    let album_norm = normalize_search_text(&track.album);

    let mut score: u32 = 0;

    if title_norm == q_norm || raw_title_norm == q_norm {
        score += 1000;
    } else if !artist_norm.is_empty()
        && (format!("{artist_norm} {title_norm}") == q_norm
            || format!("{title_norm} {artist_norm}") == q_norm)
    {
        score += 950;
    } else if title_norm.starts_with(&q_norm) || raw_title_norm.starts_with(&q_norm) {
        score += 600;
    } else if title_norm.contains(&q_norm) || raw_title_norm.contains(&q_norm) {
        score += 350;
    }

    if artist_norm == q_norm {
        score += 550;
    } else if artist_norm.starts_with(&q_norm) {
        score += 400;
    } else if artist_norm.contains(&q_norm) {
        score += 250;
    }

    if !album_norm.is_empty() && album_norm.contains(&q_norm) {
        score += 120;
    }

    let tokens: Vec<&str> = q_norm.split_whitespace().collect();
    if !tokens.is_empty() {
        let mut matched_tokens = 0usize;
        for tok in &tokens {
            let mut matched = false;
            if title_norm.split_whitespace().any(|w| w == *tok) {
                score += 110;
                matched = true;
            } else if title_norm.contains(tok) || raw_title_norm.contains(tok) {
                score += 75;
                matched = true;
            }
            if artist_norm.split_whitespace().any(|w| w == *tok) {
                score += 85;
                matched = true;
            } else if artist_norm.contains(tok) {
                score += 55;
                matched = true;
            }
            if !matched && album_norm.contains(tok) {
                score += 30;
                matched = true;
            }
            if matched {
                matched_tokens += 1;
            }
        }
        if matched_tokens == tokens.len() {
            score += 200;
        }
    }

    score.min(u16::MAX as u32) as u16
}

fn is_better_candidate(candidate: &GlobalSearchResult, current: &GlobalSearchResult) -> bool {
    if candidate.quality_rank != current.quality_rank {
        return candidate.quality_rank > current.quality_rank;
    }
    let cand_local = candidate.source == GlobalTrackSource::Local;
    let curr_local = current.source == GlobalTrackSource::Local;
    if cand_local != curr_local {
        return cand_local;
    }
    if candidate.relevance_score != current.relevance_score {
        return candidate.relevance_score > current.relevance_score;
    }
    let cand_thumb = candidate.thumb_url.is_some();
    let curr_thumb = current.thumb_url.is_some();
    if cand_thumb != curr_thumb {
        return cand_thumb;
    }
    candidate.track.duration_secs > 0.0 && current.track.duration_secs <= 0.0
}

/// Deduplicates cross-source track candidates into one best-quality result per song
/// and sorts strictly by `quality_rank` DESC, then `relevance_score` DESC.
pub fn deduplicate_and_rank(
    candidates: Vec<GlobalSearchResult>,
    limit: usize,
) -> Vec<GlobalSearchResult> {
    if candidates.is_empty() || limit == 0 {
        return Vec::new();
    }

    let mut by_key: HashMap<String, GlobalSearchResult> =
        HashMap::with_capacity(candidates.len());

    for cand in candidates {
        let mut key = normalize_track_key(&cand.track.artist, &cand.track.title);
        if key.is_empty() {
            key = format!("path::{}", cand.track.path.to_string_lossy());
        }

        match by_key.get_mut(&key) {
            None => {
                by_key.insert(key, cand);
            }
            Some(existing) => {
                if is_better_candidate(&cand, existing) {
                    let prev_alts = existing.alt_sources_count;
                    let prev_rel = existing.relevance_score;
                    let prev_thumb = existing.thumb_url.take();
                    let mut winner = cand;
                    winner.alt_sources_count = winner
                        .alt_sources_count
                        .saturating_add(1)
                        .saturating_add(prev_alts);
                    winner.relevance_score = winner.relevance_score.max(prev_rel);
                    if winner.source != GlobalTrackSource::Local && winner.thumb_url.is_none() {
                        winner.thumb_url = prev_thumb;
                    }
                    *existing = winner;
                } else {
                    existing.alt_sources_count = existing
                        .alt_sources_count
                        .saturating_add(1)
                        .saturating_add(cand.alt_sources_count);
                    existing.relevance_score = existing.relevance_score.max(cand.relevance_score);
                    if existing.source != GlobalTrackSource::Local && existing.thumb_url.is_none() {
                        existing.thumb_url = cand.thumb_url;
                    }
                }
            }
        }
    }

    let mut results: Vec<GlobalSearchResult> = by_key.into_values().collect();
    results.sort_by(|a, b| {
        b.quality_rank
            .cmp(&a.quality_rank)
            .then_with(|| b.relevance_score.cmp(&a.relevance_score))
            .then_with(|| {
                (b.source == GlobalTrackSource::Local).cmp(&(a.source == GlobalTrackSource::Local))
            })
            .then_with(|| {
                a.track
                    .title
                    .to_lowercase()
                    .cmp(&b.track.title.to_lowercase())
            })
            .then_with(|| {
                a.track
                    .artist
                    .to_lowercase()
                    .cmp(&b.track.artist.to_lowercase())
            })
    });
    results.truncate(limit);
    results
}

// ---------------------------------------------------------------------------
// Instant Synchronous Local Search
// ---------------------------------------------------------------------------

fn track_matches_local_query(track: &Track, tokens: &[&str], q_norm: &str, raw_lower: &str) -> bool {
    if !track.search_blob.is_empty() {
        if tokens.iter().all(|tok| track.search_blob.contains(tok)) {
            return true;
        }
        // Fallback when query contains punctuation/diacritics or Cyrillic 'е'/'ё' variants.
        let needs_norm = q_norm.contains('е')
            || raw_lower != q_norm
            || track.search_blob.contains('ё');
        if !needs_norm {
            return false;
        }
        let blob_norm = normalize_search_text(&track.search_blob);
        return tokens.iter().all(|tok| blob_norm.contains(tok));
    }

    let combined = format!(
        "{} {} {} {}",
        track.title, track.artist, track.album, track.genre
    );
    let norm = normalize_search_text(&combined);
    tokens.iter().all(|tok| norm.contains(tok))
}

/// Synchronously searches local library tracks in sub-millisecond time for instant dropdown UI.
pub fn search_local_tracks(
    tracks: &[Track],
    query: &str,
    limit: usize,
) -> Vec<GlobalSearchResult> {
    let q_norm = normalize_search_text(query);
    if q_norm.is_empty() || limit == 0 {
        return Vec::new();
    }

    let raw_lower = query.trim().to_lowercase();
    let tokens: Vec<&str> = q_norm.split_whitespace().collect();
    if tokens.is_empty() {
        return Vec::new();
    }

    let mut matches = Vec::new();
    for track in tracks {
        if !track_matches_local_query(track, &tokens, &q_norm, &raw_lower) {
            continue;
        }
        let (quality_rank, quality_badge) =
            compute_quality_rank_and_badge(track, GlobalTrackSource::Local);
        let relevance_score = compute_relevance_score(track, query);
        matches.push(GlobalSearchResult {
            track: track.clone(),
            source: GlobalTrackSource::Local,
            quality_rank,
            quality_badge,
            thumb_url: None,
            alt_sources_count: 0,
            relevance_score,
        });
    }

    deduplicate_and_rank(matches, limit)
}

// ---------------------------------------------------------------------------
// Parallel Multi-Source Streaming Search
// ---------------------------------------------------------------------------

fn query_single_source(
    source: GlobalTrackSource,
    query: &str,
    cfg: &GlobalSearchConfigSnapshot,
    limit: usize,
) -> Vec<GlobalSearchResult> {
    let mut out = Vec::new();

    match source {
        GlobalTrackSource::Local => {}
        GlobalTrackSource::Qobuz => {
            if let Ok((items, _)) = providers::search_qobuz_page(&cfg.qobuz, query, 0, limit) {
                for pt in items {
                    let thumb_url = pt.cover_url.clone();
                    let mut track = pt.to_track();
                    if cfg.qobuz.format_id <= 5 {
                        track.is_lossless = false;
                        track.bit_depth = None;
                        track.bitrate_kbps = Some(320);
                    } else if cfg.qobuz.format_id == 6 {
                        track.is_lossless = true;
                        track.sample_rate = Some(44_100);
                        track.bit_depth = Some(16);
                    }
                    let (quality_rank, quality_badge) =
                        compute_quality_rank_and_badge(&track, GlobalTrackSource::Qobuz);
                    let relevance_score = compute_relevance_score(&track, query).max(10);
                    out.push(GlobalSearchResult {
                        track,
                        source: GlobalTrackSource::Qobuz,
                        quality_rank,
                        quality_badge,
                        thumb_url,
                        alt_sources_count: 0,
                        relevance_score,
                    });
                }
            }
        }
        GlobalTrackSource::Tidal => {
            if let Ok((items, _)) = providers::search_tidal_page(&cfg.tidal, query, 0, limit) {
                let q_upper = cfg.tidal.quality.trim().to_ascii_uppercase();
                for pt in items {
                    let thumb_url = pt.cover_url.clone();
                    let mut track = pt.to_track();
                    if q_upper == "HIGH" || q_upper == "LOW" {
                        track.is_lossless = false;
                        track.bit_depth = None;
                        track.bitrate_kbps = Some(if q_upper == "LOW" { 96 } else { 320 });
                    } else if q_upper == "LOSSLESS" {
                        track.is_lossless = true;
                        track.sample_rate = Some(44_100);
                        track.bit_depth = Some(16);
                    }
                    let (quality_rank, quality_badge) =
                        compute_quality_rank_and_badge(&track, GlobalTrackSource::Tidal);
                    let relevance_score = compute_relevance_score(&track, query).max(10);
                    out.push(GlobalSearchResult {
                        track,
                        source: GlobalTrackSource::Tidal,
                        quality_rank,
                        quality_badge,
                        thumb_url,
                        alt_sources_count: 0,
                        relevance_score,
                    });
                }
            }
        }
        GlobalTrackSource::OpenSubsonic => {
            if let Ok(items) = subsonic::search(&cfg.subsonic, query, limit) {
                for st in items {
                    let thumb_url = st
                        .cover_art_id
                        .as_deref()
                        .map(|cid| subsonic::cover_art_url(&cfg.subsonic, cid, 256))
                        .filter(|u| !u.is_empty());
                    let track = st.to_void_track();
                    let (quality_rank, quality_badge) =
                        compute_quality_rank_and_badge(&track, GlobalTrackSource::OpenSubsonic);
                    let relevance_score = compute_relevance_score(&track, query).max(10);
                    out.push(GlobalSearchResult {
                        track,
                        source: GlobalTrackSource::OpenSubsonic,
                        quality_rank,
                        quality_badge,
                        thumb_url,
                        alt_sources_count: 0,
                        relevance_score,
                    });
                }
            }
        }
        GlobalTrackSource::YandexMusic => {
            if let Ok((items, _)) =
                providers::search_yandex_page(&cfg.yandex_music, query, 0, limit)
            {
                for pt in items {
                    let thumb_url = pt.cover_url.clone();
                    let mut track = pt.to_track();
                    if cfg.yandex_music.prefer_lossless {
                        track.is_lossless = true;
                        track.bit_depth = Some(16);
                        track.bitrate_kbps = Some(1411);
                    }
                    let (quality_rank, quality_badge) =
                        compute_quality_rank_and_badge(&track, GlobalTrackSource::YandexMusic);
                    let relevance_score = compute_relevance_score(&track, query).max(10);
                    out.push(GlobalSearchResult {
                        track,
                        source: GlobalTrackSource::YandexMusic,
                        quality_rank,
                        quality_badge,
                        thumb_url,
                        alt_sources_count: 0,
                        relevance_score,
                    });
                }
            }
        }
        GlobalTrackSource::Spotify => {
            if let Ok((token, _)) = spotify::ensure_valid_token(&cfg.spotify) {
                if let Ok((items, _)) = spotify::search_spotify_api_page(&token, query, 0, limit) {
                    for sp in items {
                        let thumb_url = sp.cover_url.clone();
                        let track = sp.to_track();
                        let (quality_rank, quality_badge) =
                            compute_quality_rank_and_badge(&track, GlobalTrackSource::Spotify);
                        let relevance_score = compute_relevance_score(&track, query).max(10);
                        out.push(GlobalSearchResult {
                            track,
                            source: GlobalTrackSource::Spotify,
                            quality_rank,
                            quality_badge,
                            thumb_url,
                            alt_sources_count: 0,
                            relevance_score,
                        });
                    }
                }
            }
        }
        GlobalTrackSource::YouTubeMusic => {
            if let Ok(page) =
                ytmusic::search_ytmusic_songs_batch(query, None, limit, &cfg.ytmusic_auth, 1)
            {
                for yt in page.tracks.into_iter().take(limit) {
                    let thumb_url = yt.thumbnail_url.clone();
                    let track = yt.to_track();
                    let (quality_rank, quality_badge) =
                        compute_quality_rank_and_badge(&track, GlobalTrackSource::YouTubeMusic);
                    let relevance_score = compute_relevance_score(&track, query).max(10);
                    out.push(GlobalSearchResult {
                        track,
                        source: GlobalTrackSource::YouTubeMusic,
                        quality_rank,
                        quality_badge,
                        thumb_url,
                        alt_sources_count: 0,
                        relevance_score,
                    });
                }
            }
        }
    }

    out
}

struct SharedSearchState {
    raw_results: Vec<GlobalSearchResult>,
    pending_sources: usize,
}

/// Spawns parallel worker threads across all configured streaming sources and YouTube Music.
///
/// Each provider merges its results incrementally with `local_results`, deduplicates and
/// ranks them by strict descending quality, and delivers a `GlobalSearchUpdate` over `tx`
/// followed by `on_update()` to wake the UI immediately. Stale tickets are dropped promptly.
#[allow(clippy::too_many_arguments)]
pub fn spawn_global_search(
    ticket: u64,
    query: String,
    local_results: Vec<GlobalSearchResult>,
    cfg: GlobalSearchConfigSnapshot,
    cancel_ticket: Arc<AtomicU64>,
    tx: mpsc::Sender<GlobalSearchUpdate>,
    on_update: Arc<dyn Fn() + Send + Sync>,
) {
    let trimmed = query.trim().to_string();
    if trimmed.is_empty() {
        let _ = tx.send(GlobalSearchUpdate {
            ticket,
            results: Vec::new(),
            pending_sources: 0,
            queried_sources: Vec::new(),
        });
        on_update();
        return;
    }

    if cancel_ticket.load(Ordering::Relaxed) != ticket {
        return;
    }

    let mut remote_sources = Vec::with_capacity(6);
    if cfg.qobuz.is_connected() {
        remote_sources.push(GlobalTrackSource::Qobuz);
    }
    if cfg.tidal.is_connected() {
        remote_sources.push(GlobalTrackSource::Tidal);
    }
    if cfg.subsonic.enabled && cfg.subsonic.is_configured() {
        remote_sources.push(GlobalTrackSource::OpenSubsonic);
    }
    if cfg.yandex_music.is_connected() {
        remote_sources.push(GlobalTrackSource::YandexMusic);
    }
    if cfg.spotify.is_connected() {
        remote_sources.push(GlobalTrackSource::Spotify);
    }
    remote_sources.push(GlobalTrackSource::YouTubeMusic);

    let mut queried_sources = Vec::with_capacity(1 + remote_sources.len());
    queried_sources.push(GlobalTrackSource::Local);
    queried_sources.extend(remote_sources.iter().copied());

    let shared = Arc::new(Mutex::new(SharedSearchState {
        raw_results: local_results,
        pending_sources: remote_sources.len(),
    }));
    let cfg = Arc::new(cfg);
    let query_arc = Arc::new(trimmed);
    let queried_arc = Arc::new(queried_sources);

    for source in remote_sources {
        let shared_cl = Arc::clone(&shared);
        let cfg_cl = Arc::clone(&cfg);
        let query_cl = Arc::clone(&query_arc);
        let queried_cl = Arc::clone(&queried_arc);
        let cancel_cl = Arc::clone(&cancel_ticket);
        let tx_cl = tx.clone();
        let wake_cl = Arc::clone(&on_update);

        let thread_name = format!("void-gsearch-{}", source.badge().to_ascii_lowercase());
        let spawn_res = std::thread::Builder::new()
            .name(thread_name)
            .spawn(move || {
                if cancel_cl.load(Ordering::Relaxed) != ticket {
                    return;
                }

                let fetched =
                    query_single_source(source, &query_cl, &cfg_cl, PER_SOURCE_FETCH_LIMIT);

                if cancel_cl.load(Ordering::Relaxed) != ticket {
                    return;
                }

                let sent = if let Ok(mut guard) = shared_cl.lock() {
                    if cancel_cl.load(Ordering::Relaxed) != ticket {
                        false
                    } else {
                        guard.raw_results.extend(fetched);
                        guard.pending_sources = guard.pending_sources.saturating_sub(1);
                        let ranked =
                            deduplicate_and_rank(guard.raw_results.clone(), GLOBAL_RESULT_LIMIT);
                        let _ = tx_cl.send(GlobalSearchUpdate {
                            ticket,
                            results: ranked,
                            pending_sources: guard.pending_sources,
                            queried_sources: (*queried_cl).clone(),
                        });
                        true
                    }
                } else {
                    false
                };

                if sent {
                    wake_cl();
                }
            });

        if spawn_res.is_err() {
            let sent = if let Ok(mut guard) = shared.lock() {
                guard.pending_sources = guard.pending_sources.saturating_sub(1);
                if cancel_ticket.load(Ordering::Relaxed) == ticket {
                    let ranked =
                        deduplicate_and_rank(guard.raw_results.clone(), GLOBAL_RESULT_LIMIT);
                    let _ = tx.send(GlobalSearchUpdate {
                        ticket,
                        results: ranked,
                        pending_sources: guard.pending_sources,
                        queried_sources: (*queried_arc).clone(),
                    });
                    true
                } else {
                    false
                }
            } else {
                false
            };
            if sent {
                on_update();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn make_track(
        path: &str,
        title: &str,
        artist: &str,
        codec: &str,
        is_lossless: bool,
        sample_rate: Option<u32>,
        bit_depth: Option<u8>,
        bitrate_kbps: Option<u32>,
    ) -> Track {
        let mut t = Track {
            path: PathBuf::from(path),
            title: title.to_string(),
            artist: artist.to_string(),
            artists: Vec::new(),
            album: String::new(),
            genre: String::new(),
            duration_secs: 240.0,
            sample_rate,
            bit_depth,
            channels: Some(2),
            bitrate_kbps,
            codec: codec.to_string(),
            is_lossless,
            has_lrc: false,
            file_size: 0,
            file_mtime_secs: 0,
            search_blob: String::new(),
        };
        t.ensure_search_blob();
        t
    }

    fn make_result(track: Track, source: GlobalTrackSource, query: &str) -> GlobalSearchResult {
        let (quality_rank, quality_badge) = compute_quality_rank_and_badge(&track, source);
        let relevance_score = compute_relevance_score(&track, query);
        GlobalSearchResult {
            track,
            source,
            quality_rank,
            quality_badge,
            thumb_url: None,
            alt_sources_count: 0,
            relevance_score,
        }
    }

    #[test]
    fn normalize_track_key_strips_noise_topic_remastered_and_punctuation() {
        let k_clean = normalize_track_key("M83", "Midnight City");
        assert_eq!(k_clean, "m83::midnight city");

        assert_eq!(
            normalize_track_key("M83 - Topic", "Midnight City (Official Audio)"),
            k_clean
        );
        assert_eq!(
            normalize_track_key("M83", "Midnight City (Official Music Video) [4K] [HD]"),
            k_clean
        );
        assert_eq!(
            normalize_track_key("M83", "Midnight City [2021 Remastered] (Explicit)"),
            k_clean
        );
        assert_eq!(
            normalize_track_key("M83", "Midnight City - 2011 Remaster"),
            k_clean
        );
        assert_eq!(
            normalize_track_key("m83", "MIDNIGHT CITY (Lyric Video)"),
            k_clean
        );

        // Collab / feat normalization across providers
        let k_daft = normalize_track_key("Daft Punk, Pharrell Williams", "Get Lucky (Explicit)");
        assert_eq!(
            normalize_track_key("Daft Punk", "Get Lucky (feat. Pharrell Williams) (Lyrics)"),
            k_daft
        );

        // Cyrillic case and ё/е normalization
        let k_ru = normalize_track_key("Кино - Topic", "Звёздное лето (Official Audio)");
        assert_eq!(
            normalize_track_key("кино", "Звездное Лето [Remastered]"),
            k_ru
        );

        // Distinct versions like Acoustic / Remix are preserved
        assert_ne!(
            normalize_track_key("Radiohead", "Nude"),
            normalize_track_key("Radiohead", "Nude (Acoustic)")
        );
    }

    #[test]
    fn deduplicate_and_rank_collapses_cross_source_duplicates_into_best_quality() {
        let q = "Midnight City";
        let local_flac = make_result(
            make_track(
                "/music/M83 - Midnight City.flac",
                "Midnight City",
                "M83",
                "FLAC",
                true,
                Some(44_100),
                Some(16),
                Some(1024),
            ),
            GlobalTrackSource::Local,
            q,
        );
        let qobuz_hires = make_result(
            make_track(
                "qobuz://554433",
                "Midnight City [Remastered]",
                "M83",
                "QOBUZ",
                true,
                Some(96_000),
                Some(24),
                Some(1411),
            ),
            GlobalTrackSource::Qobuz,
            q,
        );
        let tidal_lossless = make_result(
            make_track(
                "tidal://888111",
                "Midnight City (Explicit)",
                "M83",
                "TIDAL",
                true,
                Some(44_100),
                Some(16),
                Some(1411),
            ),
            GlobalTrackSource::Tidal,
            q,
        );
        let spotify = make_result(
            make_track(
                "spotify://1eyzqe2QqGZUmfcPZtrIyt",
                "Midnight City",
                "M83",
                "Spotify",
                false,
                Some(44_100),
                None,
                Some(320),
            ),
            GlobalTrackSource::Spotify,
            q,
        );
        let ytm = make_result(
            make_track(
                "ytm://dX3k_QDnzHE",
                "Midnight City (Official Video) [HD]",
                "M83 - Topic",
                "YT Music",
                false,
                Some(48_000),
                None,
                Some(160),
            ),
            GlobalTrackSource::YouTubeMusic,
            q,
        );

        let ranked = deduplicate_and_rank(
            vec![ytm, spotify, tidal_lossless, qobuz_hires, local_flac],
            24,
        );
        assert_eq!(ranked.len(), 1);
        assert_eq!(ranked[0].source, GlobalTrackSource::Local);
        assert_eq!(ranked[0].alt_sources_count, 4);
        assert!(ranked[0].quality_badge.contains("FLAC"));
    }

    #[test]
    fn strict_descending_quality_ordering_across_all_tiers() {
        let q = "Track";
        let candidates = vec![
            make_result(
                make_track("ytm://vid1", "Track YTM", "Art1", "YT Music", false, Some(48_000), None, Some(160)),
                GlobalTrackSource::YouTubeMusic,
                q,
            ),
            make_result(
                make_track("spotify://sp1", "Track Spotify", "Art2", "Spotify", false, Some(44_100), None, Some(320)),
                GlobalTrackSource::Spotify,
                q,
            ),
            make_result(
                make_track("ym://100", "Track Yandex", "Art3", "YANDEX", true, Some(44_100), Some(16), Some(1411)),
                GlobalTrackSource::YandexMusic,
                q,
            ),
            make_result(
                make_track("subsonic://s1", "Track Subsonic", "Art4", "FLAC", true, Some(44_100), Some(16), Some(950)),
                GlobalTrackSource::OpenSubsonic,
                q,
            ),
            make_result(
                make_track("tidal://t1", "Track Tidal", "Art5", "TIDAL", true, Some(96_000), Some(24), Some(1411)),
                GlobalTrackSource::Tidal,
                q,
            ),
            make_result(
                make_track("qobuz://q1", "Track Qobuz", "Art6", "QOBUZ", true, Some(96_000), Some(24), Some(1411)),
                GlobalTrackSource::Qobuz,
                q,
            ),
            make_result(
                make_track("/m/cd.flac", "Track Local CD", "Art7", "FLAC", true, Some(44_100), Some(16), Some(1000)),
                GlobalTrackSource::Local,
                q,
            ),
            make_result(
                make_track("/m/hires.flac", "Track Local HiRes", "Art8", "FLAC", true, Some(96_000), Some(24), Some(3200)),
                GlobalTrackSource::Local,
                q,
            ),
            make_result(
                make_track("/m/master.dsf", "Track Local DSD", "Art9", "DSD", true, Some(2_822_400), Some(1), None),
                GlobalTrackSource::Local,
                q,
            ),
            make_result(
                make_track("/m/low.mp3", "Track Low MP3", "Art10", "MP3", false, Some(44_100), None, Some(128)),
                GlobalTrackSource::Local,
                q,
            ),
        ];

        let ranked = deduplicate_and_rank(candidates, 24);
        let titles: Vec<&str> = ranked.iter().map(|r| r.track.title.as_str()).collect();
        assert_eq!(
            titles,
            vec![
                "Track Local DSD",
                "Track Local HiRes",
                "Track Local CD",
                "Track Qobuz",
                "Track Tidal",
                "Track Subsonic",
                "Track Yandex",
                "Track YTM",
                "Track Low MP3",
                "Track Spotify",
            ]
        );

        for pair in ranked.windows(2) {
            assert!(
                pair[0].quality_rank > pair[1].quality_rank,
                "expected {} ({}) > {} ({})",
                pair[0].track.title,
                pair[0].quality_rank,
                pair[1].track.title,
                pair[1].quality_rank
            );
        }
    }

    #[test]
    fn search_local_tracks_matches_multi_token_and_deduplicates() {
        let tracks = vec![
            make_track(
                "/m/nude.mp3",
                "Nude",
                "Radiohead",
                "MP3",
                false,
                Some(44_100),
                None,
                Some(320),
            ),
            make_track(
                "/m/nude.flac",
                "Nude",
                "Radiohead",
                "FLAC",
                true,
                Some(96_000),
                Some(24),
                Some(2800),
            ),
            make_track(
                "/m/other.flac",
                "Paranoid Android",
                "Radiohead",
                "FLAC",
                true,
                Some(44_100),
                Some(16),
                Some(900),
            ),
        ];

        let res = search_local_tracks(&tracks, "radiohead nude", 10);
        assert_eq!(res.len(), 1);
        assert_eq!(res[0].track.codec, "FLAC");
        assert_eq!(res[0].quality_badge, "HI-RES 96k/24b");
        assert_eq!(res[0].alt_sources_count, 1);
    }
}
