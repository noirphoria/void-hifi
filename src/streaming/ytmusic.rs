use crate::models::Track;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

pub const VOID_GOOGLE_CLIENT_ID: &str =
    "877124846562-4fvdpemj1a7pk3s2t7vh4gkin152ibe8.apps.googleusercontent.com";

fn google_client_secret() -> Option<String> {
    option_env!("VOID_GOOGLE_CLIENT_SECRET")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| {
            std::env::var("VOID_GOOGLE_CLIENT_SECRET")
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        })
}

pub fn is_google_oauth_available() -> bool {
    google_client_secret().is_some()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GoogleOAuthSession {
    pub access_token: String,
    #[serde(default)]
    pub refresh_token: Option<String>,
    #[serde(default)]
    pub expires_at_unix: u64,
    #[serde(default)]
    pub account_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum YtMusicAuthMode {
    #[default]
    Guest,
    GoogleOAuth(GoogleOAuthSession),
    Browser(String),
    CookieFile(PathBuf),
}

#[derive(Debug, Clone)]
pub struct YtMusicTrack {
    pub video_id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration_secs: f64,
    pub thumbnail_url: Option<String>,
}

impl YtMusicTrack {
    pub fn virtual_path(&self) -> PathBuf {
        PathBuf::from(format!("ytm://{}", self.video_id))
    }

    pub fn to_track(&self) -> Track {
        let mut t = Track {
            path: self.virtual_path(),
            title: self.title.clone(),
            artist: self.artist.clone(),
            artists: Vec::new(),
            album: self.album.clone(),
            genre: "YouTube Music".to_string(),
            duration_secs: self.duration_secs,
            sample_rate: Some(48000),
            bit_depth: None,
            channels: Some(2),
            bitrate_kbps: Some(160),
            codec: "YT Music".to_string(),
            is_lossless: false,
            has_lrc: false,
            file_size: 0,
            file_mtime_secs: 0,
            search_blob: String::new(),
        };
        t.normalize_artists();
        t
    }
}

pub fn is_ytm_virtual_path(path: &Path) -> Option<&str> {
    path.to_str().and_then(|s| s.strip_prefix("ytm://"))
}

pub fn clean_yt_title_and_artist(raw_title: &str, raw_channel: &str) -> (String, String) {
    let mut artist = raw_channel.trim().to_string();
    if let Some(stripped) = artist.strip_suffix(" - Topic") {
        artist = stripped.trim().to_string();
    }

    let mut title = raw_title.trim().to_string();
    if let Some((left, _)) = title.split_once(" | ") {
        let l = left.trim();
        if !l.is_empty() {
            title = l.to_string();
        }
    }
    for noise in [
        "(Official Audio)",
        "(Official Video)",
        "(Official Music Video)",
        "(Official Lyric Video)",
        "(Official Visualizer)",
        "(Music Video)",
        "[Music Video]",
        "(Lyric Video)",
        "[Lyric Video]",
        "(Visualizer)",
        "(Audio Only)",
        "[Official Audio]",
        "[Official Video]",
        "(Lyrics)",
        "[Lyrics]",
        "(Audio)",
        "(HD)",
        "(4K)",
        "(MV)",
        "[MV]",
        "(Clip)",
        "(Клип)",
        "(Официальный клип)",
        "(Премьера клипа)",
        "(Премьера)",
    ] {
        if let Some(pos) = title.to_lowercase().find(&noise.to_lowercase()) {
            let before = title[..pos].trim().to_string();
            if !before.is_empty() {
                title = before;
            }
        }
    }

    if let Some((left, right)) = title.split_once(" - ") {
        let l = left.trim();
        let r = right.trim();
        if !l.is_empty() && !r.is_empty() {
            return (r.to_string(), l.to_string());
        }
    }

    if artist.is_empty() {
        artist = "YouTube Music".to_string();
    }
    (title, artist)
}

pub fn resolve_cli_binary(bin: &str) -> PathBuf {
    let candidates_names: Vec<String> = if cfg!(target_os = "windows") && !bin.ends_with(".exe") {
        vec![format!("{bin}.exe"), bin.to_string()]
    } else {
        vec![bin.to_string()]
    };

    if let Some(path_env) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_env) {
            for name in &candidates_names {
                let p = dir.join(name);
                if p.is_file() {
                    return p;
                }
            }
        }
    }

    let mut extra_dirs: Vec<PathBuf> = Vec::new();
    extra_dirs.push(crate::config::AppConfig::app_data_dir().join("bin"));

    #[cfg(target_os = "windows")]
    {
        if let Some(local_app) = std::env::var_os("LOCALAPPDATA") {
            extra_dirs.push(PathBuf::from(local_app).join("Microsoft").join("WinGet").join("Links"));
        }
        if let Some(profile) = std::env::var_os("USERPROFILE") {
            extra_dirs.push(PathBuf::from(profile).join("scoop").join("shims"));
        }
    }

    #[cfg(not(target_os = "windows"))]
    {
        extra_dirs.extend([
            PathBuf::from("/opt/homebrew/bin"),
            PathBuf::from("/opt/homebrew/sbin"),
            PathBuf::from("/usr/local/bin"),
            PathBuf::from("/opt/local/bin"),
            PathBuf::from("/usr/bin"),
            PathBuf::from("/snap/bin"),
            PathBuf::from("/run/current-system/sw/bin"),
        ]);
        if let Some(home) = dirs::home_dir() {
            extra_dirs.push(home.join(".local").join("bin"));
            extra_dirs.push(home.join(".cargo").join("bin"));
            #[cfg(target_os = "macos")]
            for py_ver in ["3.14", "3.13", "3.12", "3.11", "3.10", "3.9"] {
                extra_dirs.push(home.join("Library").join("Python").join(py_ver).join("bin"));
            }
        }
    }

    for dir in extra_dirs {
        for name in &candidates_names {
            let p = dir.join(name);
            if p.is_file() {
                return p;
            }
        }
    }

    PathBuf::from(bin)
}

pub fn is_cli_binary_available(bin: &str) -> bool {
    let resolved = resolve_cli_binary(bin);
    if resolved.is_absolute() && resolved.is_file() {
        return true;
    }
    let arg = if bin == "ffmpeg" || bin == "ffprobe" {
        "-version"
    } else {
        "--version"
    };
    let mut cmd = Command::new(&resolved);
    cmd.arg(arg)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    cmd.status().map(|s| s.success()).unwrap_or(false)
}

pub fn check_tools_available() -> (bool, bool) {
    (
        is_cli_binary_available("yt-dlp"),
        is_cli_binary_available("ffmpeg"),
    )
}

pub fn find_zen_profile_dirs() -> Vec<PathBuf> {
    let mut bases = Vec::new();
    if let Some(cfg) = dirs::config_dir() {
        bases.push(cfg.join("zen").join("Profiles"));
    }
    if let Some(home) = dirs::home_dir() {
        bases.push(home.join(".zen"));
    }

    let mut found: Vec<(std::time::SystemTime, PathBuf)> = Vec::new();
    for base in bases {
        let Ok(entries) = std::fs::read_dir(&base) else {
            continue;
        };
        for entry in entries.flatten() {
            let p = entry.path();
            if !p.is_dir() {
                continue;
            }
            let ck = p.join("cookies.sqlite");
            if let Ok(meta) = std::fs::metadata(&ck) {
                let mtime = meta.modified().unwrap_or(std::time::SystemTime::UNIX_EPOCH);
                found.push((mtime, p));
            }
        }
    }
    found.sort_by(|a, b| b.0.cmp(&a.0));
    found.into_iter().map(|(_, p)| p).collect()
}

pub fn auth_display_label(auth: &YtMusicAuthMode) -> String {
    match auth {
        YtMusicAuthMode::Guest => "Guest".to_string(),
        YtMusicAuthMode::GoogleOAuth(sess) => {
            if sess.account_name.trim().is_empty() {
                "Google".to_string()
            } else {
                format!("Google ({})", sess.account_name.trim())
            }
        }
        YtMusicAuthMode::Browser(b) => {
            if b == "zen" || b.starts_with("zen:") {
                "Zen".to_string()
            } else {
                match b.as_str() {
                    "chrome" => "Chrome".to_string(),
                    "edge" => "Edge".to_string(),
                    "firefox" => "Firefox".to_string(),
                    "brave" => "Brave".to_string(),
                    "opera" => "Opera".to_string(),
                    "vivaldi" => "Vivaldi".to_string(),
                    "chromium" => "Chromium".to_string(),
                    "safari" => "Safari".to_string(),
                    other => other.to_string(),
                }
            }
        }
        YtMusicAuthMode::CookieFile(p) => p
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("cookies.txt")
            .to_string(),
    }
}

fn apply_auth_args(cmd: &mut Command, auth: &YtMusicAuthMode) {
    match auth {
        YtMusicAuthMode::Guest | YtMusicAuthMode::GoogleOAuth(_) => {}
        YtMusicAuthMode::Browser(b) => {
            let trimmed = b.trim();
            if trimmed == "zen" {
                if let Some(profile_dir) = find_zen_profile_dirs().into_iter().next() {
                    cmd.args([
                        "--cookies-from-browser",
                        &format!("firefox:{}", profile_dir.display()),
                    ]);
                } else {
                    cmd.args(["--cookies-from-browser", "firefox"]);
                }
            } else if let Some(rest) = trimmed.strip_prefix("zen:") {
                cmd.args(["--cookies-from-browser", &format!("firefox:{rest}")]);
            } else if !trimmed.is_empty() {
                cmd.args(["--cookies-from-browser", trimmed]);
            }
        }
        YtMusicAuthMode::CookieFile(p) => {
            cmd.arg("--cookies").arg(p);
        }
    }
}

fn run_ytdlp_capture(args: &[&str], auth: &YtMusicAuthMode) -> Result<String, String> {
    let mut cmd = Command::new(resolve_cli_binary("yt-dlp"));
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    apply_auth_args(&mut cmd, auth);

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }

    let out = cmd.output().map_err(|e| format!("yt-dlp error: {e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if err.is_empty() {
            "yt-dlp exited with error".to_string()
        } else {
            err.lines().next().unwrap_or(&err).to_string()
        });
    }
    String::from_utf8(out.stdout).map_err(|_| "Invalid UTF-8 from yt-dlp".to_string())
}

fn extract_best_thumbnail(obj: &serde_json::Value) -> Option<String> {
    if let Some(arr) = obj.get("thumbnails").and_then(|v| v.as_array()) {
        let best = arr
            .iter()
            .filter_map(|t| {
                let u = t.get("url").and_then(|v| v.as_str())?;
                if !u.starts_with("http") {
                    return None;
                }
                let w = t.get("width").and_then(|v| v.as_u64()).unwrap_or(0);
                let score = if (240..=720).contains(&w) {
                    1000 + w
                } else {
                    w
                };
                Some((score, u.to_string()))
            })
            .max_by_key(|(score, _)| *score)
            .map(|(_, u)| u);
        if best.is_some() {
            return best;
        }
    }
    obj.get("thumbnail")
        .and_then(|v| v.as_str())
        .filter(|u| u.starts_with("http"))
        .map(str::to_string)
}

pub fn parse_ytdlp_flat_json(json_str: &str) -> Result<Vec<YtMusicTrack>, String> {
    let val: serde_json::Value =
        serde_json::from_str(json_str).map_err(|e| format!("JSON parse error: {e}"))?;

    let mut out = Vec::new();
    let parse_entry = |entry: &serde_json::Value| -> Option<YtMusicTrack> {
        let id = entry.get("id").and_then(|v| v.as_str())?.trim().to_string();
        if id.is_empty() {
            return None;
        }
        let raw_title = entry
            .get("title")
            .and_then(|v| v.as_str())
            .unwrap_or("Unknown Title");
        let raw_channel = entry
            .get("artist")
            .or_else(|| entry.get("channel"))
            .or_else(|| entry.get("uploader"))
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let (title, artist) = clean_yt_title_and_artist(raw_title, raw_channel);
        let album = entry
            .get("album")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        let duration_secs = entry
            .get("duration")
            .and_then(|v| v.as_f64())
            .filter(|d| d.is_finite() && *d >= 0.0)
            .unwrap_or(0.0);
        let thumbnail_url = extract_best_thumbnail(entry);
        Some(YtMusicTrack {
            video_id: id,
            title,
            artist,
            album,
            duration_secs,
            thumbnail_url,
        })
    };

    if let Some(entries) = val.get("entries").and_then(|v| v.as_array()) {
        for e in entries {
            if let Some(track) = parse_entry(e) {
                out.push(track);
            }
        }
    } else if let Some(track) = parse_entry(&val) {
        out.push(track);
    }

    Ok(out)
}

pub const YTM_PAGE_SIZE: usize = 50;

fn page_bounds(start: usize, count: usize) -> (usize, usize) {
    let s = start.max(1);
    let c = count.max(1);
    (s, s + c - 1)
}

pub fn extract_ytm_video_id_from_url(input: &str) -> Option<String> {
    let s = input.trim();
    if let Some(rest) = s
        .strip_prefix("https://youtu.be/")
        .or_else(|| s.strip_prefix("http://youtu.be/"))
    {
        let vid = rest.split(['?', '#', '/']).next()?.trim();
        if vid.len() == 11 {
            return Some(vid.to_string());
        }
    }
    if s.contains("youtube.com/") || s.contains("music.youtube.com/") {
        if let Some((_, q)) = s.split_once('?') {
            for pair in q.split('&') {
                if let Some((k, v)) = pair.split_once('=') {
                    if k == "v" {
                        let vid = v.split('#').next().unwrap_or(v).trim();
                        if vid.len() == 11 {
                            return Some(vid.to_string());
                        }
                    }
                }
            }
        }
    }
    None
}

pub fn fetch_ytm_track_by_url_native(url: &str) -> Result<YtMusicTrack, String> {
    let vid = extract_ytm_video_id_from_url(url)
        .ok_or_else(|| "Unsupported YouTube URL".to_string())?;
    let oembed_url = format!(
        "https://www.youtube.com/oembed?url=https://www.youtube.com/watch?v={}&format=json",
        url_encode_form(&vid)
    );
    let (status, body) = curl_http_request("GET", &oembed_url, &[], None)?;
    if !(200..300).contains(&status) {
        return Err(format!("YouTube metadata lookup failed (HTTP {status})"));
    }
    let val: serde_json::Value =
        serde_json::from_str(&body).map_err(|e| format!("YouTube oEmbed JSON error: {e}"))?;
    let raw_title = val
        .get("title")
        .and_then(|v| v.as_str())
        .unwrap_or("YouTube Track");
    let raw_author = val
        .get("author_name")
        .and_then(|v| v.as_str())
        .unwrap_or("YouTube Music");
    let (title, artist) = clean_yt_title_and_artist(raw_title, raw_author);
    let thumb = val
        .get("thumbnail_url")
        .and_then(|v| v.as_str())
        .map(upgrade_ytm_thumb_url)
        .or_else(|| Some(format!("https://i.ytimg.com/vi/{vid}/hqdefault.jpg")));
    Ok(YtMusicTrack {
        video_id: vid,
        title,
        artist,
        album: "YouTube Music".to_string(),
        duration_secs: 0.0,
        thumbnail_url: thumb,
    })
}

pub fn search_ytmusic_page(
    query: &str,
    auth: &YtMusicAuthMode,
    start: usize,
    count: usize,
) -> Result<Vec<YtMusicTrack>, String> {
    let q = query.trim();
    if q.is_empty() {
        return Ok(Vec::new());
    }
    if (q.starts_with("https://") || q.starts_with("http://"))
        && extract_ytm_video_id_from_url(q).is_some()
        && !is_cli_binary_available("yt-dlp")
    {
        return Ok(vec![fetch_ytm_track_by_url_native(q)?]);
    }
    let (s, end) = page_bounds(start, count);
    let target = if q.starts_with("https://") || q.starts_with("http://") {
        q.to_string()
    } else {
        format!("ytsearch{end}:{q}")
    };
    let s_str = s.to_string();
    let end_str = end.to_string();
    let args = [
        "--flat-playlist",
        "--dump-single-json",
        "--no-warnings",
        "--playlist-start",
        s_str.as_str(),
        "--playlist-end",
        end_str.as_str(),
        target.as_str(),
    ];
    let json = match run_ytdlp_capture(&args, auth) {
        Ok(j) => j,
        Err(err) => {
            if !matches!(auth, YtMusicAuthMode::Guest) && !target.contains("list=LM") {
                run_ytdlp_capture(&args, &YtMusicAuthMode::Guest).map_err(|_| err)?
            } else {
                return Err(err);
            }
        }
    };
    parse_ytdlp_flat_json(&json)
}

#[allow(dead_code)]
pub fn search_ytmusic(query: &str, auth: &YtMusicAuthMode) -> Result<Vec<YtMusicTrack>, String> {
    search_ytmusic_page(query, auth, 1, YTM_PAGE_SIZE)
}

#[derive(Debug, Clone)]
pub struct YtmSearchPage {
    pub tracks: Vec<YtMusicTrack>,
    pub continuation: Option<String>,
    pub from_innertube: bool,
}

fn parse_mm_ss_duration(s: &str) -> Option<f64> {
    let trimmed = s.trim();
    if trimmed.is_empty() || !trimmed.chars().all(|c| c.is_ascii_digit() || c == ':') {
        return None;
    }
    let parts: Vec<&str> = trimmed.split(':').collect();
    match parts.as_slice() {
        [m, sec] => {
            let mins: f64 = m.parse().ok()?;
            let secs: f64 = sec.parse().ok()?;
            Some(mins * 60.0 + secs)
        }
        [h, m, sec] => {
            let hrs: f64 = h.parse().ok()?;
            let mins: f64 = m.parse().ok()?;
            let secs: f64 = sec.parse().ok()?;
            Some(hrs * 3600.0 + mins * 60.0 + secs)
        }
        _ => None,
    }
}

fn upgrade_ytm_thumb_url(url: &str) -> String {
    if let Some(pos) = url.rfind("=w") {
        let suffix = &url[pos..];
        if suffix.contains("-h") {
            return format!("{}=w544-h544-l90-rj", &url[..pos]);
        }
    }
    url.to_string()
}

fn extract_runs_text(val: &serde_json::Value) -> String {
    val.get("runs")
        .and_then(|r| r.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|item| item.get("text").and_then(|t| t.as_str()))
                .collect::<String>()
        })
        .unwrap_or_default()
}

fn parse_innertube_song_item(item: &serde_json::Value) -> Option<YtMusicTrack> {
    let renderer = item.get("musicResponsiveListItemRenderer")?;
    let video_id = renderer
        .get("playlistItemData")
        .and_then(|p| p.get("videoId"))
        .and_then(|v| v.as_str())
        .or_else(|| {
            renderer
                .get("overlay")
                .and_then(|o| o.get("musicItemThumbnailOverlayRenderer"))
                .and_then(|o| o.get("content"))
                .and_then(|c| c.get("musicPlayButtonRenderer"))
                .and_then(|b| b.get("playNavigationEndpoint"))
                .and_then(|n| n.get("watchEndpoint"))
                .and_then(|w| w.get("videoId"))
                .and_then(|v| v.as_str())
        })?
        .trim()
        .to_string();
    if video_id.is_empty() {
        return None;
    }

    let cols = renderer.get("flexColumns").and_then(|c| c.as_array())?;
    let raw_title = cols
        .first()
        .and_then(|c| c.get("musicResponsiveListItemFlexColumnRenderer"))
        .and_then(|r| r.get("text"))
        .map(extract_runs_text)
        .unwrap_or_default();
    let title = raw_title.trim().to_string();
    if title.is_empty() {
        return None;
    }

    let meta_joined = cols
        .get(1)
        .and_then(|c| c.get("musicResponsiveListItemFlexColumnRenderer"))
        .and_then(|r| r.get("text"))
        .map(extract_runs_text)
        .unwrap_or_default();

    let mut parts: Vec<String> = meta_joined
        .split(" • ")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();

    if let Some(first) = parts.first() {
        let low = first.to_lowercase();
        if matches!(low.as_str(), "песня" | "song" | "видео" | "video") {
            parts.remove(0);
        }
    }

    let mut duration_secs = 0.0;
    if let Some(last) = parts.last() {
        if let Some(d) = parse_mm_ss_duration(last) {
            duration_secs = d;
            parts.pop();
        }
    }

    let artist = parts
        .first()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "YouTube Music".to_string());

    let album = parts
        .get(1)
        .map(|s| s.trim())
        .filter(|s| {
            let low = s.to_lowercase();
            !s.is_empty()
                && !low.contains("прослушиван")
                && !low.contains("просмотр")
                && !low.contains("plays")
                && !low.contains("views")
        })
        .unwrap_or("")
        .to_string();

    let thumbnail_url = renderer
        .get("thumbnail")
        .and_then(|t| t.get("musicThumbnailRenderer"))
        .and_then(|m| m.get("thumbnail"))
        .and_then(|t| t.get("thumbnails"))
        .and_then(|a| a.as_array())
        .and_then(|arr| arr.last())
        .and_then(|t| t.get("url"))
        .and_then(|u| u.as_str())
        .filter(|u| u.starts_with("http"))
        .map(upgrade_ytm_thumb_url);

    Some(YtMusicTrack {
        video_id,
        title,
        artist,
        album,
        duration_secs,
        thumbnail_url,
    })
}

pub fn parse_innertube_songs_json(json_str: &str) -> Result<YtmSearchPage, String> {
    let val: serde_json::Value =
        serde_json::from_str(json_str).map_err(|e| format!("InnerTube JSON error: {e}"))?;

    if let Some(cont_shelf) = val
        .get("continuationContents")
        .and_then(|c| c.get("musicShelfContinuation"))
    {
        let tracks = cont_shelf
            .get("contents")
            .and_then(|c| c.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(parse_innertube_song_item)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let continuation = cont_shelf
            .get("continuations")
            .and_then(|c| c.as_array())
            .and_then(|a| a.first())
            .and_then(|f| f.get("nextContinuationData"))
            .and_then(|d| d.get("continuation"))
            .and_then(|s| s.as_str())
            .map(str::to_string);
        return Ok(YtmSearchPage {
            tracks,
            continuation,
            from_innertube: true,
        });
    }

    let tabs = val
        .get("contents")
        .and_then(|c| c.get("tabbedSearchResultsRenderer"))
        .and_then(|r| r.get("tabs"))
        .and_then(|t| t.as_array())
        .ok_or_else(|| "InnerTube search tabs missing".to_string())?;

    let mut tracks = Vec::new();
    let mut continuation = None;

    for tab in tabs {
        let Some(contents) = tab
            .get("tabRenderer")
            .and_then(|r| r.get("content"))
            .and_then(|c| c.get("sectionListRenderer"))
            .and_then(|s| s.get("contents"))
            .and_then(|a| a.as_array())
        else {
            continue;
        };
        for sec in contents {
            let Some(shelf) = sec.get("musicShelfRenderer") else {
                continue;
            };
            if let Some(arr) = shelf.get("contents").and_then(|c| c.as_array()) {
                for item in arr {
                    if let Some(tr) = parse_innertube_song_item(item) {
                        tracks.push(tr);
                    }
                }
            }
            if continuation.is_none() {
                continuation = shelf
                    .get("continuations")
                    .and_then(|c| c.as_array())
                    .and_then(|a| a.first())
                    .and_then(|f| f.get("nextContinuationData"))
                    .and_then(|d| d.get("continuation"))
                    .and_then(|s| s.as_str())
                    .map(str::to_string);
            }
        }
    }

    Ok(YtmSearchPage {
        tracks,
        continuation,
        from_innertube: true,
    })
}

fn innertube_songs_request(query: &str, continuation: Option<&str>) -> Result<YtmSearchPage, String> {
    use std::io::Write;
    let (url, payload) = if let Some(ctok) = continuation {
        let encoded = ctok
            .replace('%', "%25")
            .replace('&', "%26")
            .replace('=', "%3D")
            .replace('+', "%2B");
        (
            format!(
                "https://music.youtube.com/youtubei/v1/search?ctoken={encoded}&continuation={encoded}&type=next&prettyPrint=false"
            ),
            serde_json::json!({
                "context": {
                    "client": {
                        "clientName": "WEB_REMIX",
                        "clientVersion": "1.20250501.01.00",
                        "hl": "ru",
                        "gl": "US"
                    }
                }
            }),
        )
    } else {
        (
            "https://music.youtube.com/youtubei/v1/search?prettyPrint=false".to_string(),
            serde_json::json!({
                "context": {
                    "client": {
                        "clientName": "WEB_REMIX",
                        "clientVersion": "1.20250501.01.00",
                        "hl": "ru",
                        "gl": "US"
                    }
                },
                "query": query,
                "params": "EgWKAQIIAWoKEAkQBRAKEAMQBA%3D%3D"
            }),
        )
    };

    let body_bytes =
        serde_json::to_vec(&payload).map_err(|e| format!("InnerTube payload error: {e}"))?;
    let curl_bin = if cfg!(target_os = "windows") {
        "curl.exe"
    } else {
        "curl"
    };
    let mut cmd = Command::new(curl_bin);
    cmd.args([
        "-sS",
        "--max-time",
        "10",
        "-X",
        "POST",
        "-H",
        "Content-Type: application/json",
        "-H",
        "User-Agent: Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36",
        "-H",
        "Origin: https://music.youtube.com",
        "-H",
        "Referer: https://music.youtube.com/",
        "-H",
        "X-YouTube-Client-Name: 67",
        "-H",
        "X-YouTube-Client-Version: 1.20250501.01.00",
        "--data-binary",
        "@-",
        &url,
    ])
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("InnerTube curl spawn error: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(&body_bytes);
    }
    let out = child
        .wait_with_output()
        .map_err(|e| format!("InnerTube curl wait error: {e}"))?;
    if !out.status.success() || out.stdout.is_empty() {
        let err_txt = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if err_txt.is_empty() {
            "InnerTube search request failed".to_string()
        } else {
            format!("YouTube Music network error: {err_txt}")
        });
    }
    let text = String::from_utf8(out.stdout).map_err(|_| "Invalid UTF-8 from InnerTube".to_string())?;
    parse_innertube_songs_json(&text)
}

pub fn search_ytmusic_songs_batch(
    query: &str,
    continuation: Option<&str>,
    target_count: usize,
    auth: &YtMusicAuthMode,
    fallback_start: usize,
) -> Result<YtmSearchPage, String> {
    let q = query.trim();
    if q.is_empty() {
        return Ok(YtmSearchPage {
            tracks: Vec::new(),
            continuation: None,
            from_innertube: true,
        });
    }

    let mut collected = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut cur_cont = continuation.map(str::to_string);
    let mut first_err: Option<String> = None;

    for step in 0..3 {
        if step > 0 && cur_cont.is_none() {
            break;
        }
        match innertube_songs_request(q, cur_cont.as_deref()) {
            Ok(page) => {
                for t in page.tracks {
                    if seen.insert(t.video_id.clone()) {
                        collected.push(t);
                    }
                }
                cur_cont = page.continuation;
                if collected.len() >= target_count.max(20) || cur_cont.is_none() {
                    break;
                }
            }
            Err(e) => {
                first_err = Some(e);
                break;
            }
        }
    }

    if !collected.is_empty() {
        return Ok(YtmSearchPage {
            tracks: collected,
            continuation: cur_cont,
            from_innertube: true,
        });
    }

    if continuation.is_none() {
        if let Ok(tracks) = search_ytmusic_page(q, auth, fallback_start, target_count.max(20)) {
            return Ok(YtmSearchPage {
                tracks,
                continuation: None,
                from_innertube: false,
            });
        }
    }

    Err(first_err.unwrap_or_else(|| "No songs found on YouTube Music".to_string()))
}

pub fn sha1_hex(data: &[u8]) -> String {
    let mut h: [u32; 5] = [0x67452301, 0xEFCDAB89, 0x98BADCFE, 0x10325476, 0xC3D2E1F0];
    let mut msg = data.to_vec();
    let bit_len = (data.len() as u64).wrapping_mul(8);
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in msg.chunks_exact(64) {
        let mut w = [0u32; 80];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let (mut a, mut b, mut c, mut d, mut e) = (h[0], h[1], h[2], h[3], h[4]);
        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A827999u32),
                20..=39 => (b ^ c ^ d, 0x6ED9EBA1u32),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1BBCDCu32),
                _ => (b ^ c ^ d, 0xCA62C1D6u32),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
    }
    format!(
        "{:08x}{:08x}{:08x}{:08x}{:08x}",
        h[0], h[1], h[2], h[3], h[4]
    )
}

pub fn parse_netscape_cookies_text(content: &str) -> Result<(String, String), String> {
    let mut pairs: Vec<(String, String)> = Vec::new();
    let mut sapisid: Option<String> = None;
    let mut p3apisid: Option<String> = None;
    let mut p1apisid: Option<String> = None;

    for raw_line in content.lines() {
        let mut line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(stripped) = line.strip_prefix("#HttpOnly_") {
            line = stripped.trim();
        } else if line.starts_with('#') {
            continue;
        }
        let cols: Vec<&str> = line.split('\t').collect();
        if cols.len() < 7 {
            continue;
        }
        let domain = cols[0].trim().trim_start_matches('.').to_ascii_lowercase();
        if domain != "youtube.com"
            && !domain.ends_with(".youtube.com")
            && domain != "google.com"
            && !domain.ends_with(".google.com")
        {
            continue;
        }
        let name = cols[5].trim();
        let val = cols[6].trim();
        if name.is_empty() {
            continue;
        }
        match name {
            "SAPISID" => sapisid = Some(val.to_string()),
            "__Secure-3PAPISID" => p3apisid = Some(val.to_string()),
            "__Secure-1PAPISID" => p1apisid = Some(val.to_string()),
            _ => {}
        }
        if let Some(existing) = pairs.iter_mut().find(|(k, _)| k == name) {
            existing.1 = val.to_string();
        } else {
            pairs.push((name.to_string(), val.to_string()));
        }
    }

    let key = sapisid
        .or(p3apisid)
        .or(p1apisid)
        .ok_or_else(|| "SAPISID cookie missing in cookies.txt".to_string())?;
    if pairs.is_empty() {
        return Err("No YouTube cookies found in cookies.txt".to_string());
    }
    let cookie_header = pairs
        .into_iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("; ");
    Ok((key, cookie_header))
}

fn collect_innertube_music_items_recursive(val: &serde_json::Value, out: &mut Vec<YtMusicTrack>) {
    match val {
        serde_json::Value::Object(map) => {
            if map.contains_key("musicResponsiveListItemRenderer") {
                if let Some(tr) = parse_innertube_song_item(val) {
                    if !out.iter().any(|x| x.video_id == tr.video_id) {
                        out.push(tr);
                    }
                }
            } else {
                for v in map.values() {
                    collect_innertube_music_items_recursive(v, out);
                }
            }
        }
        serde_json::Value::Array(arr) => {
            for v in arr {
                collect_innertube_music_items_recursive(v, out);
            }
        }
        _ => {}
    }
}

fn fetch_liked_music_innertube_with_cookies(
    cookie_path: &Path,
    start: usize,
    count: usize,
) -> Result<Vec<YtMusicTrack>, String> {
    use std::io::Write;
    let content = std::fs::read_to_string(cookie_path)
        .map_err(|e| format!("Failed to read cookies.txt: {e}"))?;
    let (sapisid, cookie_hdr) = parse_netscape_cookies_text(&content)?;

    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let origin = "https://music.youtube.com";
    let digest = sha1_hex(format!("{ts} {sapisid} {origin}").as_bytes());
    let auth_hdr = format!("SAPISIDHASH {ts}_{digest}");

    let curl_bin = if cfg!(target_os = "windows") {
        "curl.exe"
    } else {
        "curl"
    };

    for browse_id in ["FEmusic_liked_videos", "VLLM"] {
        let payload = serde_json::json!({
            "browseId": browse_id,
            "context": {
                "client": {
                    "clientName": "WEB_REMIX",
                    "clientVersion": "1.20241118.01.00",
                    "hl": "en",
                    "gl": "US"
                }
            }
        });
        let body_bytes = serde_json::to_vec(&payload)
            .map_err(|e| format!("InnerTube browse payload error: {e}"))?;

        let mut cmd = Command::new(curl_bin);
        cmd.args([
            "-sS",
            "--max-time",
            "12",
            "-X",
            "POST",
            "-H",
            "Content-Type: application/json",
            "-H",
            "Origin: https://music.youtube.com",
            "-H",
            "Referer: https://music.youtube.com/",
            "-H",
            "X-Origin: https://music.youtube.com",
            "-H",
            "X-YouTube-Client-Name: 67",
            "-H",
            "X-YouTube-Client-Version: 1.20241118.01.00",
            "-H",
            &format!("Authorization: {auth_hdr}"),
            "-H",
            &format!("Cookie: {cookie_hdr}"),
            "--data-binary",
            "@-",
            "https://music.youtube.com/youtubei/v1/browse?prettyPrint=false",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000);
        }

        let Ok(mut child) = cmd.spawn() else {
            continue;
        };
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(&body_bytes);
        }
        let Ok(out) = child.wait_with_output() else {
            continue;
        };
        if !out.status.success() || out.stdout.is_empty() {
            continue;
        }
        let Ok(val) = serde_json::from_slice::<serde_json::Value>(&out.stdout) else {
            continue;
        };
        let mut tracks = Vec::new();
        collect_innertube_music_items_recursive(&val, &mut tracks);
        if !tracks.is_empty() {
            let offset = start.saturating_sub(1);
            return Ok(tracks.into_iter().skip(offset).take(count).collect());
        }
    }

    Err("No liked tracks returned for cookies.txt session".to_string())
}

fn url_encode_form(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            _ => {
                out.push('%');
                out.push_str(&format!("{b:02X}"));
            }
        }
    }
    out
}

fn url_decode_form(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(val) = u8::from_str_radix(hex, 16) {
                    out.push(val);
                    i += 3;
                    continue;
                }
            }
        } else if bytes[i] == b'+' {
            out.push(b' ');
            i += 1;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn now_unix_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn curl_http_request(
    method: &str,
    url: &str,
    headers: &[(&str, &str)],
    body: Option<&[u8]>,
) -> Result<(u16, String), String> {
    use std::io::Write;
    let curl_bin = if cfg!(target_os = "windows") {
        "curl.exe"
    } else {
        "curl"
    };
    let mut cmd = Command::new(curl_bin);
    cmd.args(["-sS", "--max-time", "15", "-X", method]);
    for (k, v) in headers {
        cmd.arg("-H").arg(format!("{k}: {v}"));
    }
    if body.is_some() {
        cmd.args(["--data-binary", "@-"]);
    }
    cmd.args(["-w", "\n__VOID_HTTP_STATUS:%{http_code}", url])
        .stdin(if body.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("HTTP curl spawn error: {e}"))?;
    if let Some(b) = body {
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(b);
        }
    }
    let out = child
        .wait_with_output()
        .map_err(|e| format!("HTTP curl wait error: {e}"))?;
    let full = String::from_utf8_lossy(&out.stdout);
    let Some((resp_body, code_str)) = full.rsplit_once("\n__VOID_HTTP_STATUS:") else {
        return Err("HTTP request failed".to_string());
    };
    let status: u16 = code_str.trim().parse().unwrap_or(0);
    Ok((status, resp_body.to_string()))
}

fn fetch_google_account_label(access_token: &str) -> String {
    let auth_hdr = format!("Bearer {access_token}");
    let Ok((status, body)) = curl_http_request(
        "GET",
        "https://www.googleapis.com/oauth2/v2/userinfo",
        &[("Authorization", auth_hdr.as_str())],
        None,
    ) else {
        return "Google".to_string();
    };
    if !(200..300).contains(&status) {
        return "Google".to_string();
    }
    serde_json::from_str::<serde_json::Value>(&body)
        .ok()
        .and_then(|v| {
            v.get("email")
                .and_then(|s| s.as_str())
                .or_else(|| v.get("name").and_then(|s| s.as_str()))
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        })
        .unwrap_or_else(|| "Google".to_string())
}

pub fn run_google_oauth_flow() -> Result<GoogleOAuthSession, String> {
    use rand::RngCore;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    let secret = google_client_secret().ok_or_else(|| {
        "Google Sign-In is only enabled in official release builds (VOID_GOOGLE_CLIENT_SECRET is not bundled in this local build). Use cookies.txt or Guest Mode.".to_string()
    })?;

    let mut rand_bytes = [0u8; 48];
    rand::thread_rng().fill_bytes(&mut rand_bytes);
    let verifier = crate::streaming::spotify::base64url_encode(&rand_bytes[..32]);
    let state = crate::streaming::spotify::base64url_encode(&rand_bytes[32..]);
    let challenge =
        crate::streaming::spotify::base64url_encode(&crate::streaming::spotify::sha256(verifier.as_bytes()));

    let listener = TcpListener::bind("127.0.0.1:0")
        .map_err(|e| format!("Failed to start Google OAuth callback listener: {e}"))?;
    let port = listener
        .local_addr()
        .map_err(|e| format!("Listener port error: {e}"))?
        .port();
    listener
        .set_nonblocking(true)
        .map_err(|e| format!("Listener nonblocking error: {e}"))?;

    let redirect_uri = format!("http://127.0.0.1:{port}/callback");
    let scope = "https://www.googleapis.com/auth/youtube.readonly https://www.googleapis.com/auth/userinfo.email";
    let auth_url = format!(
        "https://accounts.google.com/o/oauth2/v2/auth?client_id={}&redirect_uri={}&response_type=code&scope={}&access_type=offline&prompt=consent&code_challenge={}&code_challenge_method=S256&state={}",
        url_encode_form(VOID_GOOGLE_CLIENT_ID),
        url_encode_form(&redirect_uri),
        url_encode_form(scope),
        url_encode_form(&challenge),
        url_encode_form(&state),
    );
    crate::updater::open_external_url(&auth_url);

    let deadline = Instant::now() + Duration::from_secs(180);
    let mut auth_code: Option<String> = None;

    while Instant::now() < deadline {
        match listener.accept() {
            Ok((mut stream, _)) => {
                let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let first_line = req.lines().next().unwrap_or("");
                let target = first_line.split_whitespace().nth(1).unwrap_or("/");
                if target.starts_with("/favicon.ico") {
                    let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                    continue;
                }
                let query = target.split_once('?').map(|(_, q)| q).unwrap_or("");
                let mut code_param: Option<String> = None;
                let mut state_param: Option<String> = None;
                let mut err_param: Option<String> = None;
                for kv in query.split('&') {
                    if let Some((k, v)) = kv.split_once('=') {
                        match k {
                            "code" => code_param = Some(url_decode_form(v)),
                            "state" => state_param = Some(url_decode_form(v)),
                            "error" => err_param = Some(url_decode_form(v)),
                            _ => {}
                        }
                    }
                }
                let html = if err_param.is_some() || code_param.is_none() {
                    "<html><body style='background:#0b0b0f;color:#eee;font-family:sans-serif;text-align:center;padding:48px'><h2>Google Sign-In Cancelled</h2><p>You can close this tab and return to VOID.</p></body></html>"
                } else {
                    "<html><body style='background:#0b0b0f;color:#eee;font-family:sans-serif;text-align:center;padding:48px'><h2>Connected to VOID</h2><p>Google account linked! You can close this tab now.</p></body></html>"
                };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    html.len(),
                    html
                );
                let _ = stream.write_all(resp.as_bytes());
                let _ = stream.flush();

                if let Some(err) = err_param {
                    return Err(format!("Google OAuth cancelled: {err}"));
                }
                if let Some(c) = code_param {
                    if state_param.as_deref() != Some(state.as_str()) {
                        return Err("Google OAuth state mismatch".to_string());
                    }
                    auth_code = Some(c);
                    break;
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(80));
            }
            Err(e) => {
                return Err(format!("OAuth listener error: {e}"));
            }
        }
    }

    let code = auth_code.ok_or_else(|| "Google sign-in timed out".to_string())?;

    let form = format!(
        "client_id={}&client_secret={}&code={}&code_verifier={}&grant_type=authorization_code&redirect_uri={}",
        url_encode_form(VOID_GOOGLE_CLIENT_ID),
        url_encode_form(&secret),
        url_encode_form(&code),
        url_encode_form(&verifier),
        url_encode_form(&redirect_uri),
    );

    let (status, body) = curl_http_request(
        "POST",
        "https://oauth2.googleapis.com/token",
        &[("Content-Type", "application/x-www-form-urlencoded")],
        Some(form.as_bytes()),
    )?;
    let val: serde_json::Value = serde_json::from_str(&body)
        .map_err(|e| format!("Google token JSON error: {e}"))?;
    if !(200..300).contains(&status) {
        let msg = val
            .get("error_description")
            .or_else(|| val.get("error"))
            .and_then(|v| v.as_str())
            .unwrap_or("Google token exchange failed");
        return Err(msg.to_string());
    }

    let access_token = val
        .get("access_token")
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .ok_or_else(|| "Google access_token missing".to_string())?;
    let refresh_token = val
        .get("refresh_token")
        .and_then(|v| v.as_str())
        .map(str::to_string);
    let expires_in = val
        .get("expires_in")
        .and_then(|v| v.as_u64())
        .unwrap_or(3600);
    let account_name = fetch_google_account_label(&access_token);

    Ok(GoogleOAuthSession {
        access_token,
        refresh_token,
        expires_at_unix: now_unix_secs() + expires_in,
        account_name,
    })
}

pub fn refresh_google_oauth_token(sess: &GoogleOAuthSession) -> Result<GoogleOAuthSession, String> {
    let rt = sess
        .refresh_token
        .as_deref()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "Google refresh_token missing".to_string())?;

    let mut form = format!(
        "client_id={}&refresh_token={}&grant_type=refresh_token",
        url_encode_form(VOID_GOOGLE_CLIENT_ID),
        url_encode_form(rt),
    );
    if let Some(secret) = google_client_secret() {
        form.push_str("&client_secret=");
        form.push_str(&url_encode_form(&secret));
    }

    let (status, body) = curl_http_request(
        "POST",
        "https://oauth2.googleapis.com/token",
        &[("Content-Type", "application/x-www-form-urlencoded")],
        Some(form.as_bytes()),
    )?;
    let val: serde_json::Value = serde_json::from_str(&body)
        .map_err(|e| format!("Google refresh JSON error: {e}"))?;
    if !(200..300).contains(&status) {
        let msg = val
            .get("error_description")
            .or_else(|| val.get("error"))
            .and_then(|v| v.as_str())
            .unwrap_or("Google session expired — sign in again");
        return Err(msg.to_string());
    }

    let access_token = val
        .get("access_token")
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .ok_or_else(|| "Refreshed access_token missing".to_string())?;
    let expires_in = val
        .get("expires_in")
        .and_then(|v| v.as_u64())
        .unwrap_or(3600);

    Ok(GoogleOAuthSession {
        access_token,
        refresh_token: sess.refresh_token.clone(),
        expires_at_unix: now_unix_secs() + expires_in,
        account_name: sess.account_name.clone(),
    })
}

pub fn parse_iso8601_duration(raw: &str) -> f64 {
    let s = raw.trim();
    let Some(rest) = s.strip_prefix("PT").or_else(|| s.strip_prefix("P")) else {
        return 0.0;
    };
    let mut total = 0.0_f64;
    let mut num = String::new();
    for ch in rest.chars() {
        if ch.is_ascii_digit() {
            num.push(ch);
        } else if !num.is_empty() {
            let val: f64 = num.parse().unwrap_or(0.0);
            num.clear();
            match ch {
                'H' | 'h' => total += val * 3600.0,
                'M' | 'm' => total += val * 60.0,
                'S' | 's' => total += val,
                _ => {}
            }
        }
    }
    total
}

pub fn parse_youtube_liked_videos_json(val: &serde_json::Value) -> (Vec<YtMusicTrack>, Option<String>) {
    let next_page = val
        .get("nextPageToken")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let Some(items) = val.get("items").and_then(|v| v.as_array()) else {
        return (Vec::new(), next_page);
    };
    let mut tracks = Vec::with_capacity(items.len());
    for item in items {
        let Some(video_id) = item
            .get("id")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let snippet = item.get("snippet");
        let raw_title = snippet
            .and_then(|s| s.get("title"))
            .and_then(|v| v.as_str())
            .unwrap_or("Unknown Title");
        let raw_channel = snippet
            .and_then(|s| s.get("channelTitle"))
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let (title, artist) = clean_yt_title_and_artist(raw_title, raw_channel);
        let duration_secs = item
            .get("contentDetails")
            .and_then(|c| c.get("duration"))
            .and_then(|d| d.as_str())
            .map(parse_iso8601_duration)
            .unwrap_or(0.0);

        let thumbs = snippet.and_then(|s| s.get("thumbnails"));
        let thumbnail_url = thumbs
            .and_then(|t| {
                t.get("high")
                    .or_else(|| t.get("medium"))
                    .or_else(|| t.get("standard"))
                    .or_else(|| t.get("default"))
            })
            .and_then(|t| t.get("url"))
            .and_then(|u| u.as_str())
            .map(upgrade_ytm_thumb_url);

        tracks.push(YtMusicTrack {
            video_id: video_id.to_string(),
            title,
            artist,
            album: String::new(),
            duration_secs,
            thumbnail_url,
        });
    }
    (tracks, next_page)
}

pub fn fetch_liked_music_google_oauth(
    sess: &GoogleOAuthSession,
    page_token: Option<&str>,
    count: usize,
) -> Result<(Vec<YtMusicTrack>, Option<String>, Option<GoogleOAuthSession>), String> {
    let mut active = sess.clone();
    let mut refreshed: Option<GoogleOAuthSession> = None;
    if now_unix_secs() + 120 >= active.expires_at_unix {
        let next_sess = refresh_google_oauth_token(&active)?;
        active = next_sess.clone();
        refreshed = Some(next_sess);
    }

    let max_res = count.clamp(1, 50);
    let mut url = format!(
        "https://www.googleapis.com/youtube/v3/videos?part=snippet,contentDetails&myRating=like&maxResults={max_res}"
    );
    if let Some(pt) = page_token.map(str::trim).filter(|s| !s.is_empty()) {
        url.push_str("&pageToken=");
        url.push_str(&url_encode_form(pt));
    }

    let auth_hdr = format!("Bearer {}", active.access_token);
    let (mut status, mut body) = curl_http_request(
        "GET",
        &url,
        &[("Authorization", auth_hdr.as_str())],
        None,
    )?;
    if status == 401 {
        let next_sess = refresh_google_oauth_token(&active)?;
        active = next_sess.clone();
        refreshed = Some(next_sess);
        let retry_hdr = format!("Bearer {}", active.access_token);
        let retry = curl_http_request(
            "GET",
            &url,
            &[("Authorization", retry_hdr.as_str())],
            None,
        )?;
        status = retry.0;
        body = retry.1;
    }

    let val: serde_json::Value = serde_json::from_str(&body)
        .map_err(|e| format!("YouTube API JSON error: {e}"))?;
    if !(200..300).contains(&status) {
        let msg = val
            .get("error")
            .and_then(|e| e.get("message"))
            .and_then(|m| m.as_str())
            .unwrap_or("YouTube Data API request failed");
        return Err(msg.to_string());
    }

    let (tracks, next_page) = parse_youtube_liked_videos_json(&val);
    Ok((tracks, next_page, refreshed))
}

pub fn fetch_liked_music_page(
    auth: &YtMusicAuthMode,
    start: usize,
    count: usize,
) -> Result<Vec<YtMusicTrack>, String> {
    if matches!(auth, YtMusicAuthMode::Guest) {
        return Err("Liked Music requires Google Sign-In, browser cookies, or cookies.txt".to_string());
    }
    if let YtMusicAuthMode::GoogleOAuth(sess) = auth {
        let (tracks, _, _) = fetch_liked_music_google_oauth(sess, None, count)?;
        return Ok(tracks);
    }
    if let YtMusicAuthMode::CookieFile(p) = auth {
        if let Ok(tracks) = fetch_liked_music_innertube_with_cookies(p, start, count) {
            return Ok(tracks);
        }
    }
    if matches!(auth, YtMusicAuthMode::Browser(_)) && !is_cli_binary_available("yt-dlp") {
        let hint = if cfg!(target_os = "macos") {
            "brew install yt-dlp"
        } else if cfg!(target_os = "windows") {
            "winget install yt-dlp.yt-dlp"
        } else {
            "pipx install yt-dlp"
        };
        return Err(format!(
            "Browser cookie sync requires yt-dlp ({hint}), or import cookies.txt directly."
        ));
    }
    let (s, end) = page_bounds(start, count);
    let s_str = s.to_string();
    let end_str = end.to_string();
    let json = run_ytdlp_capture(
        &[
            "--flat-playlist",
            "--dump-single-json",
            "--no-warnings",
            "--playlist-start",
            s_str.as_str(),
            "--playlist-end",
            end_str.as_str(),
            "https://music.youtube.com/playlist?list=LM",
        ],
        auth,
    )?;
    parse_ytdlp_flat_json(&json)
}

#[allow(dead_code)]
pub fn fetch_liked_music(auth: &YtMusicAuthMode) -> Result<Vec<YtMusicTrack>, String> {
    fetch_liked_music_page(auth, 1, YTM_PAGE_SIZE)
}

pub fn auto_detect_ytmusic_browser() -> Result<String, String> {
    if !is_cli_binary_available("yt-dlp") {
        let hint = if cfg!(target_os = "macos") {
            "brew install yt-dlp"
        } else if cfg!(target_os = "windows") {
            "winget install yt-dlp.yt-dlp"
        } else {
            "pipx install yt-dlp"
        };
        return Err(format!(
            "Browser auto-connect needs yt-dlp ({hint}), or use the cookies.txt button directly (no extra tools needed)."
        ));
    }

    let probe_args = [
        "--flat-playlist",
        "--dump-single-json",
        "--no-warnings",
        "--playlist-end",
        "1",
        "https://music.youtube.com/playlist?list=LM",
    ];

    for zen_dir in find_zen_profile_dirs() {
        let key = format!("zen:{}", zen_dir.display());
        let auth = YtMusicAuthMode::Browser(key.clone());
        if run_ytdlp_capture(&probe_args, &auth).is_ok() {
            return Ok(key);
        }
    }

    // On macOS, probing Chromium/Safari via yt-dlp triggers Keychain/TCC prompts or hangs;
    // only auto-probe Firefox on macOS and let users choose Safari/Chrome manually or cookies.txt.
    let browsers: &[&str] = if cfg!(target_os = "macos") {
        &["firefox"]
    } else {
        &["firefox", "chrome", "edge", "brave", "opera", "vivaldi", "chromium"]
    };

    for browser in browsers {
        let auth = YtMusicAuthMode::Browser((*browser).to_string());
        if run_ytdlp_capture(&probe_args, &auth).is_ok() {
            return Ok((*browser).to_string());
        }
    }
    if cfg!(target_os = "macos") {
        Err("No Zen/Firefox YouTube Music session detected. Select Safari/Chrome in Manual or import cookies.txt (recommended on macOS).".to_string())
    } else {
        Err("No active YouTube Music session found in Zen, Firefox, Chrome, Edge, Brave, Opera, or Vivaldi. Sign in on music.youtube.com first, or import cookies.txt.".to_string())
    }
}

const AUDIO_FORMAT_SELECTOR: &str = "bestaudio[protocol^=https]/bestaudio/best";
const VISITOR_DATA_TTL: Duration = Duration::from_secs(30 * 60);
const STREAM_URL_CACHE_TTL: Duration = Duration::from_secs(90 * 60);

fn visitor_data_cache() -> &'static Mutex<Option<(Instant, String)>> {
    static CACHE: OnceLock<Mutex<Option<(Instant, String)>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(None))
}

fn stream_url_cache() -> &'static Mutex<HashMap<String, (Instant, String)>> {
    static CACHE: OnceLock<Mutex<HashMap<String, (Instant, String)>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(crate) fn get_cached_stream_url(key: &str) -> Option<String> {
    let guard = stream_url_cache().lock().ok()?;
    let (ts, url) = guard.get(key)?;
    if ts.elapsed() < STREAM_URL_CACHE_TTL {
        Some(url.clone())
    } else {
        None
    }
}

pub(crate) fn put_cached_stream_url(key: &str, url: &str) {
    if let Ok(mut guard) = stream_url_cache().lock() {
        if guard.len() > 256 {
            guard.retain(|_, (ts, _)| ts.elapsed() < STREAM_URL_CACHE_TTL);
        }
        guard.insert(key.to_string(), (Instant::now(), url.to_string()));
    }
}

fn fetch_youtube_visitor_data() -> Result<String, String> {
    if let Ok(guard) = visitor_data_cache().lock() {
        if let Some((ts, ref vd)) = *guard {
            if ts.elapsed() < VISITOR_DATA_TTL && !vd.is_empty() {
                return Ok(vd.clone());
            }
        }
    }

    let curl_bin = if cfg!(target_os = "windows") {
        "curl.exe"
    } else {
        "curl"
    };
    let mut cmd = Command::new(curl_bin);
    cmd.args([
        "-sS",
        "--max-time",
        "5",
        "-H",
        "User-Agent: Mozilla/5.0",
        "https://www.youtube.com/sw.js_data",
    ])
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::null());
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }

    let out = cmd
        .output()
        .map_err(|e| format!("visitorData curl error: {e}"))?;
    if !out.status.success() || out.stdout.is_empty() {
        return Err("visitorData request failed".to_string());
    }
    let raw = String::from_utf8(out.stdout).map_err(|_| "visitorData UTF-8 error".to_string())?;
    let trimmed = raw.trim_start_matches(")]}'").trim();
    let val: serde_json::Value =
        serde_json::from_str(trimmed).map_err(|e| format!("visitorData JSON error: {e}"))?;
    let vd = val
        .get(0)
        .and_then(|v| v.get(2))
        .and_then(|v| v.get(0))
        .and_then(|v| v.get(0))
        .and_then(|v| v.get(13))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "visitorData field missing".to_string())?
        .to_string();

    if let Ok(mut guard) = visitor_data_cache().lock() {
        *guard = Some((Instant::now(), vd.clone()));
    }
    Ok(vd)
}

pub fn select_best_audio_url_from_player_json_with_mode(
    json_str: &str,
    prefer_symphonia_native: bool,
) -> Result<String, String> {
    let val: serde_json::Value =
        serde_json::from_str(json_str).map_err(|e| format!("InnerTube player JSON error: {e}"))?;
    let status = val
        .get("playabilityStatus")
        .and_then(|p| p.get("status"))
        .and_then(|s| s.as_str())
        .unwrap_or("");
    if !status.is_empty() && status != "OK" {
        return Err(format!("InnerTube status: {status}"));
    }

    let formats = val
        .get("streamingData")
        .and_then(|s| s.get("adaptiveFormats"))
        .and_then(|f| f.as_array())
        .ok_or_else(|| "InnerTube adaptiveFormats missing".to_string())?;

    let mut best: Option<(u64, u64, String)> = None;
    for f in formats {
        let mime = f
            .get("mimeType")
            .and_then(|m| m.as_str())
            .unwrap_or("");
        if !mime.starts_with("audio/") {
            continue;
        }
        let Some(url) = f
            .get("url")
            .and_then(|u| u.as_str())
            .map(str::trim)
            .filter(|u| u.starts_with("https://") || u.starts_with("http://"))
        else {
            continue;
        };
        let bitrate = f.get("bitrate").and_then(|b| b.as_u64()).unwrap_or(0);
        let mime_l = mime.to_ascii_lowercase();
        let (primary, secondary) = if prefer_symphonia_native {
            let codec_pref = if mime_l.contains("audio/mp4")
                || mime_l.contains("mp4a")
                || mime_l.contains("aac")
                || mime_l.contains("mpeg")
                || mime_l.contains("mp3")
                || mime_l.contains("flac")
            {
                3
            } else if mime_l.contains("vorbis") {
                2
            } else if mime_l.contains("opus") || mime_l.contains("webm") {
                0
            } else {
                1
            };
            (codec_pref, bitrate)
        } else {
            let opus_pref = if mime_l.contains("opus") || mime_l.contains("webm") {
                2
            } else {
                1
            };
            (bitrate, opus_pref)
        };
        let better = match &best {
            None => true,
            Some((b_pri, b_sec, _)) => (primary, secondary) > (*b_pri, *b_sec),
        };
        if better {
            best = Some((primary, secondary, url.to_string()));
        }
    }

    best.map(|(_, _, u)| u)
        .ok_or_else(|| "No direct audio URL in InnerTube player".to_string())
}

#[allow(dead_code)]
fn select_best_audio_url_from_player_json(json_str: &str) -> Result<String, String> {
    select_best_audio_url_from_player_json_with_mode(json_str, false)
}

fn resolve_stream_url_innertube_visionos(
    video_id: &str,
    prefer_symphonia_native: bool,
) -> Result<String, String> {
    use std::io::Write;
    let vd = fetch_youtube_visitor_data()?;
    let ua = "Mozilla/5.0 (Macintosh; Intel Mac OS X 15_7_3) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Safari/605.1.15";
    let payload = serde_json::json!({
        "videoId": video_id,
        "context": {
            "client": {
                "clientName": "VISIONOS",
                "clientVersion": "1.02",
                "deviceMake": "Apple",
                "deviceModel": "RealityDevice17,1",
                "hl": "en",
                "osName": "visionOS",
                "osVersion": "26.5.23O471",
                "visitorData": vd,
                "userAgent": ua
            }
        },
        "contentCheckOk": true,
        "racyCheckOk": true
    });
    let body_bytes =
        serde_json::to_vec(&payload).map_err(|e| format!("Player payload error: {e}"))?;

    let curl_bin = if cfg!(target_os = "windows") {
        "curl.exe"
    } else {
        "curl"
    };
    let mut cmd = Command::new(curl_bin);
    cmd.args([
        "-sS",
        "--max-time",
        "6",
        "-X",
        "POST",
        "-H",
        "Content-Type: application/json",
        "-H",
        &format!("User-Agent: {ua}"),
        "-H",
        "X-YouTube-Client-Name: 101",
        "-H",
        "X-YouTube-Client-Version: 1.02",
        "-H",
        &format!("X-Goog-Visitor-Id: {vd}"),
        "--data-binary",
        "@-",
        "https://www.youtube.com/youtubei/v1/player?prettyPrint=false",
    ])
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::null());
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("InnerTube player curl spawn error: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(&body_bytes);
    }
    let out = child
        .wait_with_output()
        .map_err(|e| format!("InnerTube player curl wait error: {e}"))?;
    if !out.status.success() || out.stdout.is_empty() {
        return Err("InnerTube player request failed".to_string());
    }
    let text = String::from_utf8(out.stdout)
        .map_err(|_| "InnerTube player UTF-8 error".to_string())?;
    select_best_audio_url_from_player_json_with_mode(&text, prefer_symphonia_native)
}

fn resolve_stream_url_innertube_ios(
    video_id: &str,
    prefer_symphonia_native: bool,
) -> Result<String, String> {
    use std::io::Write;
    let vd = fetch_youtube_visitor_data().unwrap_or_default();
    let ua = "com.google.ios.youtube/19.29.1 (iPhone16,2; U; CPU iOS 17_5_1 like Mac OS X;)";
    let payload = serde_json::json!({
        "videoId": video_id,
        "context": {
            "client": {
                "clientName": "IOS",
                "clientVersion": "19.29.1",
                "deviceMake": "Apple",
                "deviceModel": "iPhone16,2",
                "hl": "en",
                "osName": "iPhone",
                "osVersion": "17.5.1.21F90",
                "visitorData": vd,
                "userAgent": ua
            }
        },
        "contentCheckOk": true,
        "racyCheckOk": true
    });
    let body_bytes =
        serde_json::to_vec(&payload).map_err(|e| format!("iOS player payload error: {e}"))?;

    let curl_bin = if cfg!(target_os = "windows") {
        "curl.exe"
    } else {
        "curl"
    };
    let mut cmd = Command::new(curl_bin);
    cmd.args([
        "-sS",
        "--max-time",
        "6",
        "-X",
        "POST",
        "-H",
        "Content-Type: application/json",
        "-H",
        &format!("User-Agent: {ua}"),
        "-H",
        "X-YouTube-Client-Name: 5",
        "-H",
        "X-YouTube-Client-Version: 19.29.1",
        "--data-binary",
        "@-",
        "https://www.youtube.com/youtubei/v1/player?prettyPrint=false",
    ]);
    if !vd.is_empty() {
        cmd.arg("-H").arg(format!("X-Goog-Visitor-Id: {vd}"));
    }
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("InnerTube iOS curl spawn error: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(&body_bytes);
    }
    let out = child
        .wait_with_output()
        .map_err(|e| format!("InnerTube iOS curl wait error: {e}"))?;
    if !out.status.success() || out.stdout.is_empty() {
        return Err("InnerTube iOS player request failed".to_string());
    }
    let text = String::from_utf8(out.stdout)
        .map_err(|_| "InnerTube iOS UTF-8 error".to_string())?;
    select_best_audio_url_from_player_json_with_mode(&text, prefer_symphonia_native)
}

fn extract_first_http_url(out: &str) -> Option<String> {
    out.lines()
        .map(str::trim)
        .find(|l| l.starts_with("https://") || l.starts_with("http://"))
        .map(str::to_string)
}

pub fn resolve_stream_audio_url(video_id: &str, auth: &YtMusicAuthMode) -> Result<String, String> {
    if let Some(cached) = get_cached_stream_url(video_id) {
        return Ok(cached);
    }

    let prefer_native = !is_cli_binary_available("ffmpeg");

    // 0a. Fast native InnerTube VISIONOS resolver (~160ms vs ~2.2s yt-dlp subprocess)
    let mut visionos_fallback: Option<String> = None;
    if let Ok(url) = resolve_stream_url_innertube_visionos(video_id, prefer_native) {
        let is_webm_opus = url.contains("mime=audio%2Fwebm") || url.contains("mime=audio/webm");
        if !prefer_native || !is_webm_opus {
            put_cached_stream_url(video_id, &url);
            return Ok(url);
        }
        visionos_fallback = Some(url);
    }

    // 0b. Fast native InnerTube iOS resolver (consistently provides Symphonia-native M4A/AAC streams)
    if let Ok(url) = resolve_stream_url_innertube_ios(video_id, prefer_native) {
        put_cached_stream_url(video_id, &url);
        return Ok(url);
    }
    if let Some(url) = visionos_fallback {
        put_cached_stream_url(video_id, &url);
        return Ok(url);
    }

    let watch_url = format!("https://music.youtube.com/watch?v={video_id}");
    let selector = if prefer_native {
        "bestaudio[ext=m4a]/bestaudio[acodec^=mp4a]/bestaudio[protocol^=https]/bestaudio/best"
    } else {
        AUDIO_FORMAT_SELECTOR
    };
    let base_args = [
        "-f",
        selector,
        "--no-playlist",
        "--get-url",
        "--no-warnings",
        watch_url.as_str(),
    ];

    // 1. Cookie-less first: avoids YouTube SABR / PO-Token restrictions on authenticated web clients
    // and resolves direct HTTPS audio streams in ~2s.
    let guest_res = run_ytdlp_capture(&base_args, &YtMusicAuthMode::Guest);
    if let Ok(ref out) = guest_res {
        if let Some(url) = extract_first_http_url(out) {
            put_cached_stream_url(video_id, &url);
            return Ok(url);
        }
    }

    // 2. Authenticated fallback for age-restricted, private, or account-gated tracks.
    let auth_err = if matches!(auth, YtMusicAuthMode::Browser(_) | YtMusicAuthMode::CookieFile(_)) {
        match run_ytdlp_capture(&base_args, auth) {
            Ok(out) => {
                if let Some(url) = extract_first_http_url(&out) {
                    put_cached_stream_url(video_id, &url);
                    return Ok(url);
                }
                None
            }
            Err(e) => Some(e),
        }
    } else {
        None
    };

    // 3. Multi-client fallback without cookies if the default client returned no playable URL.
    if let Ok(out) = run_ytdlp_capture(
        &[
            "--extractor-args",
            "youtube:player_client=android,ios,web",
            "-f",
            if prefer_native {
                "bestaudio[ext=m4a]/bestaudio/best"
            } else {
                "bestaudio/best"
            },
            "--no-playlist",
            "--get-url",
            "--no-warnings",
            watch_url.as_str(),
        ],
        &YtMusicAuthMode::Guest,
    ) {
        if let Some(url) = extract_first_http_url(&out) {
            put_cached_stream_url(video_id, &url);
            return Ok(url);
        }
    }

    if let Some(err) = auth_err {
        return Err(err);
    }
    match guest_res {
        Ok(_) => Err("No playable audio URL returned".to_string()),
        Err(err) => Err(err),
    }
}

pub fn resolve_ytm_or_search_audio_url(
    video_id: &str,
    title: &str,
    artist: &str,
    auth: &YtMusicAuthMode,
) -> Result<String, String> {
    if !video_id.starts_with("it_") {
        return resolve_stream_audio_url(video_id, auth);
    }
    if let Some(cached) = get_cached_stream_url(video_id) {
        return Ok(cached);
    }
    let query = format!("{} - {}", artist.trim(), title.trim());
    let tracks = search_ytmusic(&query, auth)?;
    let first = tracks
        .first()
        .ok_or_else(|| format!("No playable YouTube Music match for {query}"))?;
    let url = resolve_stream_audio_url(&first.video_id, auth)?;
    put_cached_stream_url(video_id, &url);
    Ok(url)
}

pub fn prefetch_stream_audio_url(video_id: String, auth: YtMusicAuthMode) {
    if video_id.is_empty() || video_id.starts_with("it_") {
        return;
    }
    if let Some(url) = get_cached_stream_url(&video_id) {
        crate::audio::engine::prefetch_http_stream_to_cache(url);
        return;
    }
    std::thread::Builder::new()
        .name("void-ytm-prefetch".to_string())
        .spawn(move || {
            if let Ok(url) = resolve_stream_audio_url(&video_id, &auth) {
                crate::audio::engine::prefetch_http_stream_to_cache(url);
            }
        })
        .ok();
}

fn cover_cache_dir() -> PathBuf {
    let dir = crate::config::AppConfig::app_data_dir().join("cover_cache");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

fn cover_cache_file(url: &str) -> PathBuf {
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in url.as_bytes() {
        hash ^= *b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    cover_cache_dir().join(format!("{hash:016x}.img"))
}

fn prune_cover_cache_if_needed(dir: &Path) {
    const MAX_FILES: usize = 300;
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = entries
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            let meta = e.metadata().ok()?;
            if !meta.is_file() {
                return None;
            }
            let modified = meta
                .modified()
                .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
            Some((modified, e.path()))
        })
        .collect();
    if files.len() <= MAX_FILES {
        return;
    }
    files.sort_by_key(|(t, _)| *t);
    let remove_count = files.len().saturating_sub(MAX_FILES);
    for (_, path) in files.into_iter().take(remove_count) {
        let _ = std::fs::remove_file(path);
    }
}

pub fn fetch_remote_cover_rgba(url: &str) -> Option<(usize, usize, Vec<u8>)> {
    fetch_remote_cover_rgba_sized(url, 512)
}

pub fn fetch_remote_cover_rgba_sized(url: &str, max_px: u32) -> Option<(usize, usize, Vec<u8>)> {
    if !url.starts_with("https://") && !url.starts_with("http://") {
        return None;
    }
    let cache_path = cover_cache_file(url);
    let bytes = if let Ok(cached) = std::fs::read(&cache_path) {
        if !cached.is_empty() {
            cached
        } else {
            Vec::new()
        }
    } else {
        Vec::new()
    };

    let raw_bytes = if !bytes.is_empty() {
        bytes
    } else {
        let curl_bin = if cfg!(target_os = "windows") {
            "curl.exe"
        } else {
            "curl"
        };
        let mut cmd = Command::new(curl_bin);
        cmd.args(["-sS", "-L", "--max-time", "6", url])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000);
        }
        let out = cmd.output().ok()?;
        if !out.status.success() || out.stdout.is_empty() {
            return None;
        }
        let _ = std::fs::write(&cache_path, &out.stdout);
        prune_cover_cache_if_needed(&cover_cache_dir());
        out.stdout
    };

    let img = image::load_from_memory(&raw_bytes).ok()?;
    let (w, h) = (img.width(), img.height());
    let square = if w != h {
        let side = w.min(h);
        let x = (w - side) / 2;
        let y = (h - side) / 2;
        img.crop_imm(x, y, side, side)
    } else {
        img
    };
    let max_px = max_px.max(32);
    let resized = if square.width() > max_px || square.height() > max_px {
        square.thumbnail(max_px, max_px)
    } else {
        square
    };
    let rgba = resized.to_rgba8();
    Some((rgba.width() as usize, rgba.height() as usize, rgba.into_raw()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleans_youtube_titles_and_topic_channels() {
        let (t, a) = clean_yt_title_and_artist(
            "Daft Punk - Get Lucky (Official Audio)",
            "Daft Punk - Topic",
        );
        assert_eq!(t, "Get Lucky");
        assert_eq!(a, "Daft Punk");

        let (t2, a2) = clean_yt_title_and_artist("Midnight City [Official Video]", "M83 - Topic");
        assert_eq!(t2, "Midnight City");
        assert_eq!(a2, "M83");
    }

    #[test]
    fn parses_ytdlp_search_entries_json() {
        let json = r#"{
            "entries": [
                {
                    "id": "5NV6Rdv1a3I",
                    "title": "Daft Punk - Get Lucky (Official Audio)",
                    "channel": "Daft Punk",
                    "duration": 249,
                    "thumbnails": [
                        { "url": "https://i.ytimg.com/vi/5NV6Rdv1a3I/hq720.jpg", "width": 720, "height": 404 }
                    ]
                }
            ]
        }"#;
        let parsed = parse_ytdlp_flat_json(json).expect("valid json");
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].video_id, "5NV6Rdv1a3I");
        assert_eq!(parsed[0].title, "Get Lucky");
        assert_eq!(parsed[0].artist, "Daft Punk");
        assert_eq!(parsed[0].duration_secs, 249.0);
        assert_eq!(
            parsed[0].thumbnail_url.as_deref(),
            Some("https://i.ytimg.com/vi/5NV6Rdv1a3I/hq720.jpg")
        );
    }

    #[test]
    fn detects_ytm_virtual_paths() {
        let p = PathBuf::from("ytm://5NV6Rdv1a3I");
        assert_eq!(is_ytm_virtual_path(&p), Some("5NV6Rdv1a3I"));
        assert_eq!(is_ytm_virtual_path(Path::new("C:\\music\\a.flac")), None);
    }

    #[test]
    fn formats_zen_and_browser_display_labels() {
        assert_eq!(
            auth_display_label(&YtMusicAuthMode::Browser("zen".to_string())),
            "Zen"
        );
        assert_eq!(
            auth_display_label(&YtMusicAuthMode::Browser(
                r"zen:C:\Users\test\AppData\Roaming\zen\Profiles\abc.Default".to_string()
            )),
            "Zen"
        );
        assert_eq!(
            auth_display_label(&YtMusicAuthMode::Browser("vivaldi".to_string())),
            "Vivaldi"
        );
    }

    #[test]
    fn extracts_first_http_url_from_ytdlp_output() {
        assert_eq!(
            extract_first_http_url("https://rr1.googlevideo.com/videoplayback?id=1\n"),
            Some("https://rr1.googlevideo.com/videoplayback?id=1".to_string())
        );
        assert_eq!(
            extract_first_http_url("\nWARNING: note\n  http://example.com/audio.m4a  \n"),
            Some("http://example.com/audio.m4a".to_string())
        );
        assert_eq!(extract_first_http_url("\n  \nno url here\n"), None);
    }

    #[test]
    fn computes_1_based_pagination_bounds() {
        assert_eq!(page_bounds(1, 50), (1, 50));
        assert_eq!(page_bounds(51, 50), (51, 100));
        assert_eq!(page_bounds(0, 0), (1, 1));
    }

    #[test]
    fn parses_mm_ss_and_upgrades_ytm_thumbnails() {
        assert_eq!(parse_mm_ss_duration("6:23"), Some(383.0));
        assert_eq!(parse_mm_ss_duration("1:02:03"), Some(3723.0));
        assert_eq!(parse_mm_ss_duration("not_time"), None);
        assert_eq!(
            upgrade_ytm_thumb_url("https://lh3.googleusercontent.com/abc=w120-h120-l90-rj"),
            "https://lh3.googleusercontent.com/abc=w544-h544-l90-rj"
        );
    }

    #[test]
    fn parses_innertube_songs_shelf_and_continuation() {
        let json = r#"{
            "contents": {
                "tabbedSearchResultsRenderer": {
                    "tabs": [{
                        "tabRenderer": {
                            "content": {
                                "sectionListRenderer": {
                                    "contents": [{
                                        "musicShelfRenderer": {
                                            "contents": [{
                                                "musicResponsiveListItemRenderer": {
                                                    "playlistItemData": { "videoId": "DiDUIfMk7go" },
                                                    "flexColumns": [
                                                        { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Спокойная ночь" }] } } },
                                                        { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [
                                                            { "text": "Кино" },
                                                            { "text": " • " },
                                                            { "text": "Последний герой" },
                                                            { "text": " • " },
                                                            { "text": "6:23" }
                                                        ] } } }
                                                    ],
                                                    "thumbnail": {
                                                        "musicThumbnailRenderer": {
                                                            "thumbnail": {
                                                                "thumbnails": [{ "url": "https://yt3.googleusercontent.com/xyz=w120-h120-l90-rj" }]
                                                            }
                                                        }
                                                    }
                                                }
                                            }],
                                            "continuations": [{
                                                "nextContinuationData": { "continuation": "CONT_TOKEN_123" }
                                            }]
                                        }
                                    }]
                                }
                            }
                        }
                    }]
                }
            }
        }"#;
        let page = parse_innertube_songs_json(json).expect("valid innertube songs json");
        assert_eq!(page.tracks.len(), 1);
        assert_eq!(page.tracks[0].video_id, "DiDUIfMk7go");
        assert_eq!(page.tracks[0].title, "Спокойная ночь");
        assert_eq!(page.tracks[0].artist, "Кино");
        assert_eq!(page.tracks[0].album, "Последний герой");
        assert_eq!(page.tracks[0].duration_secs, 383.0);
        assert_eq!(
            page.tracks[0].thumbnail_url.as_deref(),
            Some("https://yt3.googleusercontent.com/xyz=w544-h544-l90-rj")
        );
        assert_eq!(page.continuation.as_deref(), Some("CONT_TOKEN_123"));
    }

    #[test]
    fn selects_best_audio_format_from_innertube_player_json() {
        let json = r#"{
            "playabilityStatus": { "status": "OK" },
            "streamingData": {
                "adaptiveFormats": [
                    { "itag": 137, "mimeType": "video/mp4", "bitrate": 4000000, "url": "https://rr1/video" },
                    { "itag": 140, "mimeType": "audio/mp4; codecs=\"mp4a.40.2\"", "bitrate": 129000, "url": "https://rr1/m4a" },
                    { "itag": 251, "mimeType": "audio/webm; codecs=\"opus\"", "bitrate": 145000, "url": "https://rr1/opus" }
                ]
            }
        }"#;
        let url = select_best_audio_url_from_player_json(json).expect("valid audio format");
        assert_eq!(url, "https://rr1/opus");
    }

    #[test]
    fn prefers_m4a_over_opus_when_symphonia_native_mode_enabled() {
        let json = r#"{
            "playabilityStatus": { "status": "OK" },
            "streamingData": {
                "adaptiveFormats": [
                    { "itag": 140, "mimeType": "audio/mp4; codecs=\"mp4a.40.2\"", "bitrate": 129000, "url": "https://rr1/m4a" },
                    { "itag": 251, "mimeType": "audio/webm; codecs=\"opus\"", "bitrate": 165000, "url": "https://rr1/opus" }
                ]
            }
        }"#;
        let url = select_best_audio_url_from_player_json_with_mode(json, true)
            .expect("native m4a preferred");
        assert_eq!(url, "https://rr1/m4a");
    }

    #[test]
    fn computes_rfc3174_sha1_hex() {
        assert_eq!(sha1_hex(b""), "da39a3ee5e6b4b0d3255bfef95601890afd80709");
        assert_eq!(
            sha1_hex(b"abc"),
            "a9993e364706816aba3e25717850c26c9cd0d89d"
        );
    }

    #[test]
    fn parses_netscape_cookies_with_httponly_and_sapisid() {
        let txt = "\
# Netscape HTTP Cookie File
#HttpOnly_.youtube.com\tTRUE\t/\tTRUE\t1900000000\tHSID\tabc123
.youtube.com\tTRUE\t/\tTRUE\t1900000000\tSAPISID\tsecret_sapisid_val
.example.com\tTRUE\t/\tFALSE\t1900000000\tOTHER\tignored
";
        let (sapisid, header) = parse_netscape_cookies_text(txt).expect("valid cookies");
        assert_eq!(sapisid, "secret_sapisid_val");
        assert!(header.contains("HSID=abc123"));
        assert!(header.contains("SAPISID=secret_sapisid_val"));
        assert!(!header.contains("OTHER="));
    }

    #[test]
    fn parses_iso8601_duration_and_youtube_liked_videos_json() {
        assert_eq!(parse_iso8601_duration("PT4M12S"), 252.0);
        assert_eq!(parse_iso8601_duration("PT1H2M3S"), 3723.0);
        let payload = serde_json::json!({
            "nextPageToken": "NEXT_PAGE_1",
            "items": [{
                "id": "dQw4w9WgXcQ",
                "snippet": {
                    "title": "Кино - Группа крови (Official Audio)",
                    "channelTitle": "Kino - Topic",
                    "thumbnails": {
                        "high": { "url": "https://i.ytimg.com/vi/dQw4w9WgXcQ/hqdefault.jpg" }
                    }
                },
                "contentDetails": {
                    "duration": "PT4M44S"
                }
            }]
        });
        let (tracks, next) = parse_youtube_liked_videos_json(&payload);
        assert_eq!(next.as_deref(), Some("NEXT_PAGE_1"));
        assert_eq!(tracks.len(), 1);
        assert_eq!(tracks[0].video_id, "dQw4w9WgXcQ");
        assert_eq!(tracks[0].title, "Группа крови");
        assert_eq!(tracks[0].artist, "Кино");
        assert_eq!(tracks[0].duration_secs, 284.0);
    }

    #[test]
    fn extracts_ytm_video_ids_from_urls() {
        assert_eq!(
            extract_ytm_video_id_from_url("https://music.youtube.com/watch?v=dQw4w9WgXcQ&si=abc").as_deref(),
            Some("dQw4w9WgXcQ")
        );
        assert_eq!(
            extract_ytm_video_id_from_url("https://youtu.be/dQw4w9WgXcQ?t=10").as_deref(),
            Some("dQw4w9WgXcQ")
        );
        assert!(extract_ytm_video_id_from_url("daft punk").is_none());
    }
}
