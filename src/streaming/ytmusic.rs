use crate::models::Track;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum YtMusicAuthMode {
    #[default]
    Guest,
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

pub fn check_tools_available() -> (bool, bool) {
    let probe = |bin: &str, arg: &str| -> bool {
        let mut cmd = Command::new(bin);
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
    };
    (probe("yt-dlp", "--version"), probe("ffmpeg", "-version"))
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
        YtMusicAuthMode::Guest => {}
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
    let mut cmd = Command::new("yt-dlp");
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
                        "clientVersion": "1.20241118.01.00",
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
                        "clientVersion": "1.20241118.01.00",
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
        "--data-binary",
        "@-",
        &url,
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
        .map_err(|e| format!("InnerTube curl spawn error: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(&body_bytes);
    }
    let out = child
        .wait_with_output()
        .map_err(|e| format!("InnerTube curl wait error: {e}"))?;
    if !out.status.success() || out.stdout.is_empty() {
        return Err("InnerTube search request failed".to_string());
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

pub fn fetch_liked_music_page(
    auth: &YtMusicAuthMode,
    start: usize,
    count: usize,
) -> Result<Vec<YtMusicTrack>, String> {
    if matches!(auth, YtMusicAuthMode::Guest) {
        return Err("Liked Music requires browser cookies or cookies.txt".to_string());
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

    for browser in [
        "firefox", "chrome", "edge", "brave", "opera", "vivaldi", "chromium",
    ] {
        let auth = YtMusicAuthMode::Browser(browser.to_string());
        if run_ytdlp_capture(&probe_args, &auth).is_ok() {
            return Ok(browser.to_string());
        }
    }
    Err("No active YouTube Music session found in Zen, Firefox, Chrome, Edge, Brave, Opera, or Vivaldi. Sign in on music.youtube.com first, or import cookies.txt.".to_string())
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

fn select_best_audio_url_from_player_json(json_str: &str) -> Result<String, String> {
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

    let mut best: Option<(u64, u8, String)> = None;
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
        let codec_pref = if mime.contains("opus") || mime.contains("webm") {
            2
        } else {
            1
        };
        let better = match &best {
            None => true,
            Some((b_bps, b_pref, _)) => (bitrate, codec_pref) > (*b_bps, *b_pref),
        };
        if better {
            best = Some((bitrate, codec_pref, url.to_string()));
        }
    }

    best.map(|(_, _, u)| u)
        .ok_or_else(|| "No direct audio URL in InnerTube player".to_string())
}

fn resolve_stream_url_innertube_visionos(video_id: &str) -> Result<String, String> {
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
    select_best_audio_url_from_player_json(&text)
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

    // 0. Fast native InnerTube VISIONOS resolver (~160ms vs ~2.2s yt-dlp subprocess)
    if let Ok(url) = resolve_stream_url_innertube_visionos(video_id) {
        put_cached_stream_url(video_id, &url);
        return Ok(url);
    }

    let watch_url = format!("https://music.youtube.com/watch?v={video_id}");
    let base_args = [
        "-f",
        AUDIO_FORMAT_SELECTOR,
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
    let auth_err = if !matches!(auth, YtMusicAuthMode::Guest) {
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
            "bestaudio/best",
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
    if video_id.is_empty()
        || video_id.starts_with("it_")
        || get_cached_stream_url(&video_id).is_some()
    {
        return;
    }
    std::thread::Builder::new()
        .name("void-ytm-prefetch".to_string())
        .spawn(move || {
            let _ = resolve_stream_audio_url(&video_id, &auth);
        })
        .ok();
}

pub fn fetch_remote_cover_rgba(url: &str) -> Option<(usize, usize, Vec<u8>)> {
    fetch_remote_cover_rgba_sized(url, 512)
}

pub fn fetch_remote_cover_rgba_sized(url: &str, max_px: u32) -> Option<(usize, usize, Vec<u8>)> {
    if !url.starts_with("https://") && !url.starts_with("http://") {
        return None;
    }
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
    let img = image::load_from_memory(&out.stdout).ok()?;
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
}
