use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LibraryViewMode {
    List,
    Tiles,
    Compact,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Track {
    pub path: PathBuf,
    pub title: String,
    pub artist: String,
    #[serde(default)]
    pub artists: Vec<String>,
    pub album: String,
    pub genre: String,
    pub duration_secs: f64,
    pub sample_rate: Option<u32>,
    pub bit_depth: Option<u8>,
    pub channels: Option<u8>,
    pub bitrate_kbps: Option<u32>,
    pub codec: String,
    pub is_lossless: bool,
    pub has_lrc: bool,
    #[serde(default)]
    pub file_size: u64,
    #[serde(default)]
    pub file_mtime_secs: u64,
    #[serde(skip)]
    pub search_blob: String,
}

impl Track {
    pub fn build_search_blob(&self) -> String {
        format!(
            "{}\0{}\0{}\0{}",
            self.title.to_lowercase(),
            self.artist.to_lowercase(),
            self.album.to_lowercase(),
            self.genre.to_lowercase()
        )
    }

    pub fn ensure_search_blob(&mut self) {
        if self.search_blob.is_empty() {
            self.search_blob = self.build_search_blob();
        }
    }

    pub fn matches_search(&self, lower_q: &str) -> bool {
        if lower_q.is_empty() {
            return true;
        }
        if !self.search_blob.is_empty() {
            self.search_blob.contains(lower_q)
        } else {
            self.title.to_lowercase().contains(lower_q)
                || self.artist.to_lowercase().contains(lower_q)
                || self.album.to_lowercase().contains(lower_q)
                || self.genre.to_lowercase().contains(lower_q)
        }
    }
    pub fn quality_badge(&self) -> String {
        match (self.sample_rate, self.bit_depth) {
            (Some(sr), Some(bd)) => {
                format!("{} {:.0}k/{}b", self.codec, sr as f32 / 1000.0, bd)
            }
            (Some(sr), None) => format!("{} {:.0}k", self.codec, sr as f32 / 1000.0),
            _ => self.codec.clone(),
        }
    }

    pub fn is_hires(&self) -> bool {
        self.is_lossless
            && (self.sample_rate.unwrap_or(0) > 48_000 || self.bit_depth.unwrap_or(0) > 16)
    }

    /// Normalizes `artists` list and formats `artist` display string with `, ` instead of `;`.
    pub fn normalize_artists(&mut self) {
        let mut raw_sources = Vec::new();
        if !self.artists.is_empty() {
            raw_sources.extend(self.artists.iter().cloned());
        }
        if !self.artist.trim().is_empty() {
            raw_sources.push(self.artist.clone());
        }
        let (parsed, display) = parse_and_format_artists(&raw_sources, &self.title);
        self.artists = parsed;
        self.artist = display;
        self.search_blob = self.build_search_blob();
    }

    pub fn matches_artist_key(&self, lower_key: &str) -> bool {
        if self.artists.is_empty() {
            self.artist.trim().to_lowercase() == lower_key
        } else {
            self.artists
                .iter()
                .any(|a| a.trim().to_lowercase() == lower_key)
        }
    }
}

/// Splits multi-artist / feat strings (`;`, `,`, `feat.`, `ft.`, `/`, etc.) into clean individual
/// artist names and formats the display string separated by `, ` (never `;`).
pub fn parse_and_format_artists(raw_inputs: &[String], title_hint: &str) -> (Vec<String>, String) {
    let mut out: Vec<String> = Vec::new();

    let mut push_unique = |candidate: &str| {
        let cleaned = candidate
            .trim()
            .trim_matches(|c: char| matches!(c, '(' | ')' | '[' | ']' | '"' | '\u{feff}'))
            .trim();
        if cleaned.is_empty() {
            return;
        }
        let lower = cleaned.to_lowercase();
        if matches!(
            lower.as_str(),
            "feat" | "feat." | "ft" | "ft." | "prod" | "prod."
        ) {
            return;
        }
        if !out
            .iter()
            .any(|existing: &String| existing.to_lowercase() == lower)
        {
            out.push(cleaned.to_string());
        }
    };

    for raw in raw_inputs {
        for part in split_artist_tokens(raw) {
            push_unique(&part);
        }
    }

    if let Some(feat_str) = extract_feat_segment_from_title(title_hint) {
        for part in split_artist_tokens(&feat_str) {
            push_unique(&part);
        }
    }

    if out.is_empty() {
        out.push("Неизвестный артист".to_string());
    }
    let display = out.join(", ");
    (out, display)
}

fn split_artist_tokens(raw: &str) -> Vec<String> {
    let mut working = raw.replace('\0', ";");
    let acdc_placeholder = "\u{E000}ACDC\u{E000}";
    if working.to_ascii_lowercase().contains("ac/dc") {
        working = replace_case_insensitive(&working, "ac/dc", acdc_placeholder);
    }

    for kw in [
        " featuring ",
        " feat. ",
        " feat ",
        " (feat. ",
        " (feat ",
        " [feat. ",
        " [feat ",
        " ft. ",
        " ft ",
        " (ft. ",
        " (ft ",
        " [ft. ",
        " [ft ",
        " prod. by ",
        " prod by ",
        " / ",
        " \\ ",
        " × ",
    ] {
        working = replace_case_insensitive(&working, kw, ";");
    }

    working
        .split([';', ','])
        .map(|s| {
            s.replace(acdc_placeholder, "AC/DC")
                .trim()
                .trim_matches(|c: char| matches!(c, '(' | ')' | '[' | ']'))
                .trim()
                .to_string()
        })
        .filter(|s| !s.is_empty())
        .collect()
}

fn find_ascii_case_insensitive(haystack: &str, needle_ascii_lower: &str) -> Option<usize> {
    let hb = haystack.as_bytes();
    let nb = needle_ascii_lower.as_bytes();
    if nb.is_empty() || nb.len() > hb.len() {
        return None;
    }
    for i in 0..=(hb.len() - nb.len()) {
        if haystack.is_char_boundary(i)
            && haystack.is_char_boundary(i + nb.len())
            && hb[i..i + nb.len()].eq_ignore_ascii_case(nb)
        {
            return Some(i);
        }
    }
    None
}

fn extract_feat_segment_from_title(title: &str) -> Option<String> {
    for marker in [
        "(feat.", "(feat ", "[feat.", "[feat ", "(ft.", "(ft ", "[ft.", "[ft ", " feat. ", " ft. ",
    ] {
        if let Some(byte_pos) = find_ascii_case_insensitive(title, marker) {
            let after = &title[byte_pos + marker.len()..];
            let end_idx = after.find([')', ']']).unwrap_or(after.len());
            let inner = after[..end_idx].trim();
            if !inner.is_empty() {
                return Some(inner.to_string());
            }
        }
    }
    None
}

fn replace_case_insensitive(haystack: &str, needle_lower: &str, replacement: &str) -> String {
    let mut result = String::with_capacity(haystack.len());
    let mut rest = haystack;
    while !rest.is_empty() {
        let rest_lower = rest.to_lowercase();
        if let Some(idx) = rest_lower.find(needle_lower) {
            if rest.is_char_boundary(idx) && rest.is_char_boundary(idx + needle_lower.len()) {
                result.push_str(&rest[..idx]);
                result.push_str(replacement);
                rest = &rest[idx + needle_lower.len()..];
                continue;
            }
        }
        result.push_str(rest);
        break;
    }
    result
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Playlist {
    pub id: String,
    pub name: String,
    pub tracks: Vec<PathBuf>,
    #[serde(default)]
    pub custom_cover: Option<PathBuf>,
    #[serde(default)]
    pub description: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RepeatMode {
    Off,
    All,
    One,
}

impl RepeatMode {
    pub fn cycle(self) -> Self {
        match self {
            RepeatMode::Off => RepeatMode::All,
            RepeatMode::All => RepeatMode::One,
            RepeatMode::One => RepeatMode::Off,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SortField {
    Title,
    Artist,
    Genre,
    Album,
    Duration,
    Quality,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SmartPlaylistKind {
    RecentlyPlayed,
    TopPlayed,
    LosslessHiRes,
}

impl SmartPlaylistKind {
    pub const ALL: [SmartPlaylistKind; 3] = [
        SmartPlaylistKind::RecentlyPlayed,
        SmartPlaylistKind::TopPlayed,
        SmartPlaylistKind::LosslessHiRes,
    ];
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SmartPlaylistEntry {
    pub kind: SmartPlaylistKind,
    pub visible: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum NavTab {
    AllTracks,
    Albums,
    Favorites,
    Artists,
    Genres,
    Smart(SmartPlaylistKind),
    Playlist(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SidebarTabId {
    AllTracks,
    Search,
    Albums,
    Favorites,
    Artists,
    Genres,
    Streaming,
    YouTubeMusic,
    Spotify,
    YandexMusic,
    Tidal,
    Qobuz,
    Equalizer,
    Stats,
}

impl SidebarTabId {
    pub const ALL: [SidebarTabId; 14] = [
        SidebarTabId::AllTracks,
        SidebarTabId::Search,
        SidebarTabId::Albums,
        SidebarTabId::Favorites,
        SidebarTabId::Artists,
        SidebarTabId::Genres,
        SidebarTabId::Streaming,
        SidebarTabId::YouTubeMusic,
        SidebarTabId::Spotify,
        SidebarTabId::YandexMusic,
        SidebarTabId::Tidal,
        SidebarTabId::Qobuz,
        SidebarTabId::Equalizer,
        SidebarTabId::Stats,
    ];

    pub fn default_visible(self) -> bool {
        !matches!(
            self,
            SidebarTabId::YouTubeMusic
                | SidebarTabId::Spotify
                | SidebarTabId::YandexMusic
                | SidebarTabId::Tidal
                | SidebarTabId::Qobuz
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SidebarTabEntry {
    pub id: SidebarTabId,
    pub visible: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CenterMode {
    Library,
    Settings,
    Lyrics,
    Karaoke,
    NowPlaying,
    Equalizer,
    Stats,
    Streaming,
    YouTubeMusic,
    Spotify,
    YandexMusic,
    Tidal,
    Qobuz,
    Search,
}

impl CenterMode {
    /// Slide-order index. The top capsule shows `[ Library | Settings ]` (`0, 1`).
    pub fn index(self) -> usize {
        match self {
            CenterMode::Library => 0,
            CenterMode::Settings => 1,
            CenterMode::Lyrics => 2,
            CenterMode::Karaoke => 3,
            CenterMode::NowPlaying => 4,
            CenterMode::Equalizer => 5,
            CenterMode::Stats => 6,
            CenterMode::Streaming => 7,
            CenterMode::YouTubeMusic => 8,
            CenterMode::Spotify => 9,
            CenterMode::YandexMusic => 10,
            CenterMode::Tidal => 11,
            CenterMode::Qobuz => 12,
            CenterMode::Search => 13,
        }
    }

    pub fn is_top_tab(self) -> bool {
        self.index() < 2
    }
}

pub fn format_time(secs: f64) -> String {
    if !secs.is_finite() || secs < 0.0 {
        return "00:00".to_string();
    }
    let total = secs.floor() as u64;
    let hours = total / 3600;
    let mins = (total % 3600) / 60;
    let s = total % 60;
    if hours > 0 {
        format!("{hours}:{mins:02}:{s:02}")
    } else {
        format!("{mins:02}:{s:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_semicolon_and_feat_artists_into_comma_display_and_shared_folders() {
        let (list, disp) = parse_and_format_artists(
            &["тёмный принц; ashleyrossmith".to_string()],
            "Ночь (feat. мэдкид)",
        );
        assert_eq!(disp, "тёмный принц, ashleyrossmith, мэдкид");
        assert_eq!(list, vec!["тёмный принц", "ashleyrossmith", "мэдкид"]);
    }
}
