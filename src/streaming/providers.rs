use crate::models::{CenterMode, SidebarTabId, Track};
use crate::streaming::ytmusic::{get_cached_stream_url, put_cached_stream_url, YtMusicAuthMode};
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const PROVIDER_PAGE_SIZE: usize = 50;
pub const YANDEX_OAUTH_URL: &str =
    "https://oauth.yandex.ru/authorize?response_type=token&client_id=23cabbbdc6cd418abb4b39c32c41195d";
pub const TIDAL_DASHBOARD_URL: &str = "https://developer.tidal.com/dashboard";

fn clean_auth_token(raw: &str) -> &str {
    let mut t = raw.trim();
    if let Some((_, after)) = t.split_once("access_token=") {
        t = after.split(['&', '#']).next().unwrap_or(after).trim();
    }
    t.strip_prefix("Bearer ")
        .or_else(|| t.strip_prefix("bearer "))
        .or_else(|| t.strip_prefix("OAuth "))
        .or_else(|| t.strip_prefix("oauth "))
        .unwrap_or(t)
        .trim()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StreamProvider {
    YandexMusic,
    Tidal,
    Qobuz,
}

impl StreamProvider {
    pub const ALL: [StreamProvider; 3] = [
        StreamProvider::YandexMusic,
        StreamProvider::Tidal,
        StreamProvider::Qobuz,
    ];

    pub fn prefix(self) -> &'static str {
        match self {
            StreamProvider::YandexMusic => "ym://",
            StreamProvider::Tidal => "tidal://",
            StreamProvider::Qobuz => "qobuz://",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            StreamProvider::YandexMusic => "Яндекс Музыка",
            StreamProvider::Tidal => "Tidal",
            StreamProvider::Qobuz => "Qobuz",
        }
    }

    pub fn accent_rgb(self) -> (u8, u8, u8) {
        match self {
            StreamProvider::YandexMusic => (255, 204, 0),
            StreamProvider::Tidal => (0, 212, 255),
            StreamProvider::Qobuz => (56, 152, 255),
        }
    }

    pub fn codec_badge(self) -> &'static str {
        match self {
            StreamProvider::YandexMusic => "YANDEX",
            StreamProvider::Tidal => "TIDAL",
            StreamProvider::Qobuz => "QOBUZ",
        }
    }

    pub fn sidebar_tab(self) -> SidebarTabId {
        match self {
            StreamProvider::YandexMusic => SidebarTabId::YandexMusic,
            StreamProvider::Tidal => SidebarTabId::Tidal,
            StreamProvider::Qobuz => SidebarTabId::Qobuz,
        }
    }

    pub fn center_mode(self) -> CenterMode {
        match self {
            StreamProvider::YandexMusic => CenterMode::YandexMusic,
            StreamProvider::Tidal => CenterMode::Tidal,
            StreamProvider::Qobuz => CenterMode::Qobuz,
        }
    }

    pub fn web_track_url(self, id: &str) -> Option<String> {
        if id.starts_with("it_") || id.is_empty() {
            return None;
        }
        Some(match self {
            StreamProvider::YandexMusic => format!("https://music.yandex.ru/track/{id}"),
            StreamProvider::Tidal => format!("https://tidal.com/browse/track/{id}"),
            StreamProvider::Qobuz => format!("https://play.qobuz.com/track/{id}"),
        })
    }
}

#[derive(Debug, Clone)]
pub struct ProviderTrack {
    pub provider: StreamProvider,
    pub id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration_secs: f64,
    pub cover_url: Option<String>,
    pub is_lossless: bool,
    pub sample_rate: Option<u32>,
    pub bit_depth: Option<u8>,
}

impl ProviderTrack {
    pub fn virtual_path(&self) -> PathBuf {
        PathBuf::from(format!("{}{}", self.provider.prefix(), self.id))
    }

    pub fn to_track(&self) -> Track {
        let mut t = Track {
            path: self.virtual_path(),
            title: self.title.clone(),
            artist: self.artist.clone(),
            artists: Vec::new(),
            album: self.album.clone(),
            genre: self.provider.display_name().to_string(),
            duration_secs: self.duration_secs,
            sample_rate: self.sample_rate.or(Some(44_100)),
            bit_depth: self.bit_depth,
            channels: Some(2),
            bitrate_kbps: Some(if self.is_lossless { 1411 } else { 320 }),
            codec: self.provider.codec_badge().to_string(),
            is_lossless: self.is_lossless,
            has_lrc: false,
            file_size: 0,
            file_mtime_secs: 0,
            search_blob: String::new(),
        };
        t.normalize_artists();
        t
    }
}

pub fn parse_provider_virtual_path(path: &Path) -> Option<(StreamProvider, &str)> {
    let s = path.to_str()?;
    for p in StreamProvider::ALL {
        if let Some(rest) = s.strip_prefix(p.prefix()) {
            return Some((p, rest));
        }
    }
    None
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct YandexMusicConfig {
    pub oauth_token: String,
    pub uid: Option<u64>,
    pub connected_user: Option<String>,
    pub prefer_lossless: bool,
}

impl Default for YandexMusicConfig {
    fn default() -> Self {
        Self {
            oauth_token: String::new(),
            uid: None,
            connected_user: None,
            prefer_lossless: true,
        }
    }
}

impl YandexMusicConfig {
    pub fn is_connected(&self) -> bool {
        !self.oauth_token.trim().is_empty() && self.uid.is_some()
    }

    pub fn clear_session(&mut self) {
        self.oauth_token.clear();
        self.uid = None;
        self.connected_user = None;
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct TidalConfig {
    pub client_id: String,
    pub client_secret: String,
    pub access_token: String,
    pub refresh_token: Option<String>,
    pub user_id: Option<u64>,
    pub country_code: String,
    pub connected_user: Option<String>,
    pub quality: String,
}

impl Default for TidalConfig {
    fn default() -> Self {
        Self {
            client_id: String::new(),
            client_secret: String::new(),
            access_token: String::new(),
            refresh_token: None,
            user_id: None,
            country_code: "US".to_string(),
            connected_user: None,
            quality: "LOSSLESS".to_string(),
        }
    }
}

impl TidalConfig {
    pub fn is_connected(&self) -> bool {
        !self.access_token.trim().is_empty() && self.user_id.is_some()
    }

    pub fn clear_session(&mut self) {
        self.access_token.clear();
        self.refresh_token = None;
        self.user_id = None;
        self.connected_user = None;
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct QobuzConfig {
    pub app_id: String,
    pub app_secret: String,
    pub user_auth_token: String,
    pub connected_user: Option<String>,
    pub format_id: u32,
}

impl Default for QobuzConfig {
    fn default() -> Self {
        Self {
            app_id: String::new(),
            app_secret: String::new(),
            user_auth_token: String::new(),
            connected_user: None,
            format_id: 27, // 27 = Hi-Res 24-bit/192kHz, 7 = 24-bit/96kHz, 6 = 16-bit/44.1kHz FLAC
        }
    }
}

impl QobuzConfig {
    pub fn is_connected(&self) -> bool {
        !self.app_id.trim().is_empty() && !self.user_auth_token.trim().is_empty()
    }

    pub fn clear_session(&mut self) {
        self.user_auth_token.clear();
        self.connected_user = None;
    }
}

/// Pure-Rust RFC 1321 MD5 digest in lowercase hex (used by Yandex Music & Qobuz API signing).
pub fn md5_hex(data: &[u8]) -> String {
    const S: [u32; 64] = [
        7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22,
        5, 9, 14, 20, 5, 9, 14, 20, 5, 9, 14, 20, 5, 9, 14, 20,
        4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23,
        6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
    ];
    const K: [u32; 64] = [
        0xd76aa478, 0xe8c7b756, 0x242070db, 0xc1bdceee, 0xf57c0faf, 0x4787c62a, 0xa8304613, 0xfd469501,
        0x698098d8, 0x8b44f7af, 0xffff5bb1, 0x895cd7be, 0x6b901122, 0xfd987193, 0xa679438e, 0x49b40821,
        0xf61e2562, 0xc040b340, 0x265e5a51, 0xe9b6c7aa, 0xd62f105d, 0x02441453, 0xd8a1e681, 0xe7d3fbc8,
        0x21e1cde6, 0xc33707d6, 0xf4d50d87, 0x455a14ed, 0xa9e3e905, 0xfcefa3f8, 0x676f02d9, 0x8d2a4c8a,
        0xfffa3942, 0x8771f681, 0x6d9d6122, 0xfde5380c, 0xa4beea44, 0x4bdecfa9, 0xf6bb4b60, 0xbebfbc70,
        0x289b7ec6, 0xeaa127fa, 0xd4ef3085, 0x04881d05, 0xd9d4d039, 0xe6db99e5, 0x1fa27cf8, 0xc4ac5665,
        0xf4292244, 0x432aff97, 0xab9423a7, 0xfc93a039, 0x655b59c3, 0x8f0ccc92, 0xffeff47d, 0x85845dd1,
        0x6fa87e4f, 0xfe2ce6e0, 0xa3014314, 0x4e0811a1, 0xf7537e82, 0xbd3af235, 0x2ad7d2bb, 0xeb86d391,
    ];

    let mut a0: u32 = 0x67452301;
    let mut b0: u32 = 0xefcdab89;
    let mut c0: u32 = 0x98badcfe;
    let mut d0: u32 = 0x10325476;

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut msg = data.to_vec();
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_le_bytes());

    for chunk in msg.chunks_exact(64) {
        let mut m = [0u32; 16];
        for i in 0..16 {
            m[i] = u32::from_le_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        let (mut a, mut b, mut c, mut d) = (a0, b0, c0, d0);
        for i in 0..64 {
            let (f, g) = if i < 16 {
                ((b & c) | ((!b) & d), i)
            } else if i < 32 {
                ((d & b) | ((!d) & c), (5 * i + 1) % 16)
            } else if i < 48 {
                (b ^ c ^ d, (3 * i + 5) % 16)
            } else {
                (c ^ (b | (!d)), (7 * i) % 16)
            };
            let temp = d;
            d = c;
            c = b;
            let sum = a.wrapping_add(f).wrapping_add(K[i]).wrapping_add(m[g]);
            b = b.wrapping_add(sum.rotate_left(S[i]));
            a = temp;
        }
        a0 = a0.wrapping_add(a);
        b0 = b0.wrapping_add(b);
        c0 = c0.wrapping_add(c);
        d0 = d0.wrapping_add(d);
    }

    let mut digest = [0u8; 16];
    digest[0..4].copy_from_slice(&a0.to_le_bytes());
    digest[4..8].copy_from_slice(&b0.to_le_bytes());
    digest[8..12].copy_from_slice(&c0.to_le_bytes());
    digest[12..16].copy_from_slice(&d0.to_le_bytes());
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn base64_decode(input: &str) -> Result<Vec<u8>, String> {
    fn val(b: u8) -> Option<u8> {
        match b {
            b'A'..=b'Z' => Some(b - b'A'),
            b'a'..=b'z' => Some(b - b'a' + 26),
            b'0'..=b'9' => Some(b - b'0' + 52),
            b'+' | b'-' => Some(62),
            b'/' | b'_' => Some(63),
            _ => None,
        }
    }
    let bytes: Vec<u8> = input.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    let mut out = Vec::with_capacity(bytes.len() * 3 / 4);
    let mut buf: u32 = 0;
    let mut bits: u8 = 0;
    for b in bytes {
        if b == b'=' {
            break;
        }
        let v = val(b).ok_or_else(|| "Invalid base64 character".to_string())?;
        buf = (buf << 6) | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xFF) as u8);
        }
    }
    Ok(out)
}

fn curl_bin() -> &'static str {
    if cfg!(target_os = "windows") {
        "curl.exe"
    } else {
        "curl"
    }
}

fn url_encode_q(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            b' ' => out.push_str("%20"),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn http_request_json(
    method: &str,
    url: &str,
    headers: &[(&str, &str)],
    body: Option<&str>,
) -> Result<serde_json::Value, String> {
    let mut cmd = Command::new(curl_bin());
    cmd.args(["-sS", "-L", "--max-time", "10", "-X", method, "-w", "\n__PRV_CODE:%{http_code}"])
        .arg("-H")
        .arg("User-Agent: Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36")
        .arg("-H")
        .arg("Accept: application/json");
    if !headers.is_empty() || body.is_some() {
        cmd.arg("-K").arg("-");
    }
    cmd.arg(url)
        .stdin(if !headers.is_empty() || body.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }

    let mut child = cmd.spawn().map_err(|e| format!("HTTP curl error: {e}"))?;
    if !headers.is_empty() || body.is_some() {
        if let Some(mut stdin) = child.stdin.take() {
            for (k, v) in headers {
                let esc = v.replace('\\', "\\\\").replace('"', "\\\"");
                let _ = writeln!(stdin, "header = \"{k}: {esc}\"");
            }
            if let Some(b) = body {
                let esc = b.replace('\\', "\\\\").replace('"', "\\\"");
                let _ = writeln!(stdin, "data = \"{esc}\"");
            }
        }
    }
    let out = child
        .wait_with_output()
        .map_err(|e| format!("HTTP wait error: {e}"))?;
    let full = String::from_utf8(out.stdout).map_err(|_| "HTTP UTF-8 error".to_string())?;
    let (resp_body, code_str) = full.rsplit_once("\n__PRV_CODE:").ok_or_else(|| {
        let err_txt = String::from_utf8_lossy(&out.stderr).trim().to_string();
        if err_txt.is_empty() {
            "HTTP response truncated".to_string()
        } else {
            format!("Network error: {err_txt}")
        }
    })?;
    let status: u16 = code_str.trim().parse().unwrap_or(0);
    if !(200..300).contains(&status) {
        let msg = serde_json::from_str::<serde_json::Value>(resp_body)
            .ok()
            .and_then(|v| {
                let err_str = v
                    .get("error")
                    .and_then(|e| e.get("message").or(Some(e)))
                    .or_else(|| v.get("message"))
                    .or_else(|| v.get("userMessage"))
                    .and_then(|m| m.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                let desc = v
                    .get("error_description")
                    .and_then(|d| d.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                match (err_str, desc) {
                    (Some(e), Some(d)) if e != d => Some(format!("{e}: {d}")),
                    (_, Some(d)) => Some(d.to_string()),
                    (Some(e), None) => Some(e.to_string()),
                    (None, None) => None,
                }
            })
            .unwrap_or_else(|| format!("HTTP {status}"));
        return Err(msg);
    }
    serde_json::from_str(resp_body).map_err(|e| format!("JSON parse error: {e}"))
}

pub fn parse_itunes_album_lookup_json(
    val: &serde_json::Value,
    source_prefix: &str,
    source_label: &str,
) -> Vec<(Track, Option<String>)> {
    let Some(results) = val.get("results").and_then(|r| r.as_array()) else {
        return Vec::new();
    };
    let mut entries: Vec<(u64, u64, Track, Option<String>)> = Vec::new();
    for item in results {
        let is_track = item
            .get("wrapperType")
            .and_then(|v| v.as_str())
            .map(|w| w == "track")
            .unwrap_or(false)
            || item.get("trackId").is_some();
        if !is_track {
            continue;
        }
        let Some(track_id) = item.get("trackId").and_then(|v| v.as_u64()) else {
            continue;
        };
        let Some(title) = item
            .get("trackName")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let artist = item
            .get("artistName")
            .and_then(|v| v.as_str())
            .unwrap_or("Unknown Artist")
            .trim()
            .to_string();
        let album = item
            .get("collectionName")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        let duration_secs = item
            .get("trackTimeMillis")
            .and_then(|v| v.as_f64())
            .map(|ms| ms / 1000.0)
            .unwrap_or(0.0);
        let cover_url = item
            .get("artworkUrl100")
            .and_then(|v| v.as_str())
            .map(|u| u.replace("100x100bb", "600x600bb"));
        let disc = item.get("discNumber").and_then(|v| v.as_u64()).unwrap_or(1);
        let num = item.get("trackNumber").and_then(|v| v.as_u64()).unwrap_or(0);
        let is_lossless = matches!(source_prefix, "tidal://" | "qobuz://");

        let mut track = Track {
            path: PathBuf::from(format!("{source_prefix}it_{track_id}")),
            title: title.to_string(),
            artist,
            artists: Vec::new(),
            album,
            genre: source_label.to_string(),
            duration_secs,
            sample_rate: Some(44_100),
            bit_depth: if is_lossless { Some(16) } else { None },
            channels: Some(2),
            bitrate_kbps: if is_lossless { None } else { Some(256) },
            codec: source_label.to_string(),
            is_lossless,
            has_lrc: false,
            file_size: 0,
            file_mtime_secs: 0,
            search_blob: String::new(),
        };
        track.normalize_artists();
        entries.push((disc, num, track, cover_url));
    }

    entries.sort_by_key(|(disc, num, _, _)| (*disc, *num));
    entries
        .into_iter()
        .map(|(_, _, track, cover_url)| (track, cover_url))
        .collect()
}

pub fn fetch_album_tracks_via_catalog(
    source_prefix: &str,
    source_label: &str,
    album_name: &str,
    artist_name: &str,
) -> Result<Vec<(Track, Option<String>)>, String> {
    let alb = album_name.trim();
    if alb.is_empty() {
        return Err("Album name is empty".to_string());
    }
    let term = if artist_name.trim().is_empty() {
        alb.to_string()
    } else {
        format!("{} {}", artist_name.trim(), alb)
    };
    let search_url = format!(
        "https://itunes.apple.com/search?term={}&media=music&entity=album&limit=8",
        url_encode_q(&term),
    );
    let search_val = http_request_json("GET", &search_url, &[], None)?;
    let albums = search_val
        .get("results")
        .and_then(|r| r.as_array())
        .ok_or_else(|| "Album lookup returned no results".to_string())?;

    let alb_lower = alb.to_lowercase();
    let art_lower = artist_name.trim().to_lowercase();
    let best_id = albums
        .iter()
        .filter_map(|item| {
            let cid = item.get("collectionId").and_then(|v| v.as_u64())?;
            let cname = item
                .get("collectionName")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_lowercase();
            let aname = item
                .get("artistName")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_lowercase();
            let mut score = 0_i32;
            if cname == alb_lower {
                score += 100;
            } else if cname.contains(&alb_lower) || alb_lower.contains(&cname) {
                score += 50;
            }
            if !art_lower.is_empty() && (aname.contains(&art_lower) || art_lower.contains(&aname)) {
                score += 40;
            }
            Some((score, cid))
        })
        .max_by_key(|(score, _)| *score)
        .map(|(_, cid)| cid)
        .ok_or_else(|| format!("Album \"{alb}\" not found"))?;

    let lookup_url = format!(
        "https://itunes.apple.com/lookup?id={best_id}&entity=song&limit=100"
    );
    let lookup_val = http_request_json("GET", &lookup_url, &[], None)?;
    let tracks = parse_itunes_album_lookup_json(&lookup_val, source_prefix, source_label);
    if tracks.is_empty() {
        return Err(format!("No tracks found in album \"{alb}\""));
    }
    Ok(tracks)
}

// ---------------------------------------------------------------------------
// 1. Яндекс Музыка
// ---------------------------------------------------------------------------

pub fn parse_yandex_track_obj(obj: &serde_json::Value) -> Option<ProviderTrack> {
    let id = obj
        .get("id")
        .and_then(|v| {
            v.as_str()
                .map(str::to_string)
                .or_else(|| v.as_u64().map(|n| n.to_string()))
        })?
        .trim()
        .to_string();
    if id.is_empty() {
        return None;
    }
    let title = obj.get("title").and_then(|v| v.as_str())?.trim().to_string();
    let artist = obj
        .get("artists")
        .and_then(|a| a.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|x| x.get("name").and_then(|n| n.as_str()))
                .collect::<Vec<_>>()
                .join(", ")
        })
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Яндекс Музыка".to_string());
    let album = obj
        .get("albums")
        .and_then(|a| a.as_array())
        .and_then(|a| a.first())
        .and_then(|x| x.get("title"))
        .and_then(|t| t.as_str())
        .unwrap_or("")
        .to_string();
    let duration_secs = obj
        .get("durationMs")
        .and_then(|d| d.as_f64())
        .map(|ms| ms / 1000.0)
        .unwrap_or(0.0);
    let cover_url = obj
        .get("coverUri")
        .or_else(|| obj.get("ogImage"))
        .and_then(|u| u.as_str())
        .map(|u| {
            let clean = u.replace("%%", "400x400");
            if clean.starts_with("http") {
                clean
            } else {
                format!("https://{clean}")
            }
        });
    Some(ProviderTrack {
        provider: StreamProvider::YandexMusic,
        id,
        title,
        artist,
        album,
        duration_secs,
        cover_url,
        is_lossless: false,
        sample_rate: Some(44_100),
        bit_depth: None,
    })
}

pub fn connect_yandex_music(oauth_token: &str) -> Result<(u64, String), String> {
    let tok = clean_auth_token(oauth_token);
    if tok.is_empty() {
        return Err("OAuth token is required".to_string());
    }
    let auth_hdr = format!("OAuth {tok}");
    let val = http_request_json(
        "GET",
        "https://api.music.yandex.net/account/status",
        &[
            ("Authorization", &auth_hdr),
            ("X-Yandex-Music-Client", "YandexMusicAndroid/24023621"),
        ],
        None,
    )?;
    let acc = val
        .get("result")
        .and_then(|r| r.get("account"))
        .ok_or_else(|| "Yandex account field missing".to_string())?;
    let uid = acc
        .get("uid")
        .and_then(|u| u.as_u64())
        .ok_or_else(|| "Yandex UID missing".to_string())?;
    let name = acc
        .get("displayName")
        .or_else(|| acc.get("fullName"))
        .or_else(|| acc.get("login"))
        .and_then(|v| v.as_str())
        .unwrap_or("Яндекс")
        .to_string();
    Ok((uid, name))
}

pub fn fetch_yandex_liked_page(
    cfg: &YandexMusicConfig,
    offset: usize,
    limit: usize,
) -> Result<(Vec<ProviderTrack>, bool), String> {
    let uid = cfg.uid.ok_or_else(|| "Yandex Music not connected".to_string())?;
    let auth_hdr = format!("OAuth {}", clean_auth_token(&cfg.oauth_token));
    let likes_url = format!("https://api.music.yandex.net/users/{uid}/likes/tracks");
    let val = http_request_json(
        "GET",
        &likes_url,
        &[
            ("Authorization", &auth_hdr),
            ("X-Yandex-Music-Client", "YandexMusicAndroid/24023621"),
        ],
        None,
    )?;
    let all_ids: Vec<String> = val
        .get("result")
        .and_then(|r| r.get("library"))
        .and_then(|l| l.get("tracks"))
        .and_then(|t| t.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|item| {
                    item.get("id").and_then(|v| {
                        v.as_str()
                            .map(str::to_string)
                            .or_else(|| v.as_u64().map(|n| n.to_string()))
                    })
                })
                .collect()
        })
        .unwrap_or_default();

    if offset >= all_ids.len() {
        return Ok((Vec::new(), false));
    }
    let end = (offset + limit.clamp(1, 50)).min(all_ids.len());
    let slice = &all_ids[offset..end];
    let body = format!("track-ids={}", slice.join(","));
    let tracks_val = http_request_json(
        "POST",
        "https://api.music.yandex.net/tracks",
        &[
            ("Authorization", &auth_hdr),
            ("X-Yandex-Music-Client", "YandexMusicAndroid/24023621"),
            ("Content-Type", "application/x-www-form-urlencoded"),
        ],
        Some(&body),
    )?;
    let tracks = tracks_val
        .get("result")
        .and_then(|r| r.as_array())
        .map(|arr| arr.iter().filter_map(parse_yandex_track_obj).collect())
        .unwrap_or_default();
    Ok((tracks, end < all_ids.len()))
}

pub fn search_yandex_page(
    cfg: &YandexMusicConfig,
    query: &str,
    offset: usize,
    limit: usize,
) -> Result<(Vec<ProviderTrack>, bool), String> {
    let q = query.trim();
    if q.is_empty() {
        return Ok((Vec::new(), false));
    }
    let page = offset / limit.max(1);
    let url = format!(
        "https://api.music.yandex.net/search?type=track&text={}&page={page}&pageSize={}",
        url_encode_q(q),
        limit.clamp(1, 50),
    );
    let tok = clean_auth_token(&cfg.oauth_token);
    let auth_hdr = format!("OAuth {tok}");
    let headers: Vec<(&str, &str)> = if !tok.is_empty() {
        vec![
            ("Authorization", &auth_hdr),
            ("X-Yandex-Music-Client", "YandexMusicAndroid/24023621"),
        ]
    } else {
        vec![("X-Yandex-Music-Client", "YandexMusicAndroid/24023621")]
    };
    let val = http_request_json("GET", &url, &headers, None).map_err(|e| {
        if !cfg.is_connected() {
            format!("Yandex Music requires sign-in (OAuth token) to search: {e}")
        } else {
            format!("Yandex Music search failed: {e}")
        }
    })?;
    let tracks_obj = val.get("result").and_then(|r| r.get("tracks"));
    let total = tracks_obj
        .and_then(|t| t.get("total"))
        .and_then(|v| v.as_u64())
        .unwrap_or(0) as usize;
    let tracks: Vec<ProviderTrack> = tracks_obj
        .and_then(|t| t.get("results"))
        .and_then(|r| r.as_array())
        .map(|arr| arr.iter().filter_map(parse_yandex_track_obj).collect())
        .unwrap_or_default();
    let has_more = offset + tracks.len() < total && !tracks.is_empty();
    Ok((tracks, has_more))
}

pub fn sign_yandex_download_url(host: &str, path: &str, ts: &str, s: &str) -> String {
    let clean_path = path.strip_prefix('/').unwrap_or(path);
    let sign_input = format!("XGRlBW9FXlekgbPrRHuSiA{clean_path}{s}");
    let sign = md5_hex(sign_input.as_bytes());
    format!("https://{host}/get-mp3/{sign}/{ts}/{clean_path}")
}

pub fn resolve_yandex_audio_url(
    cfg: &YandexMusicConfig,
    track_id: &str,
    _title: &str,
    _artist: &str,
    _ytm_auth: &YtMusicAuthMode,
) -> Result<String, String> {
    let cache_key = format!("ym:{track_id}");
    if let Some(cached) = get_cached_stream_url(&cache_key) {
        return Ok(cached);
    }

    if !cfg.is_connected() || track_id.starts_with("it_") {
        return Err(
            "Yandex Music playback requires signing in with your OAuth token.".to_string(),
        );
    }

    let auth_hdr = format!("OAuth {}", clean_auth_token(&cfg.oauth_token));
    let info_url = format!("https://api.music.yandex.net/tracks/{track_id}/download-info");
    let info_val = http_request_json(
        "GET",
        &info_url,
        &[
            ("Authorization", &auth_hdr),
            ("X-Yandex-Music-Client", "YandexMusicAndroid/24023621"),
        ],
        None,
    )?;
    let arr = info_val
        .get("result")
        .and_then(|r| r.as_array())
        .ok_or_else(|| {
            "Yandex Music did not return download info (check OAuth token or subscription)."
                .to_string()
        })?;
    let best = arr
        .iter()
        .max_by_key(|d| {
            let codec = d.get("codec").and_then(|c| c.as_str()).unwrap_or("");
            let br = d
                .get("bitrateInKbps")
                .and_then(|b| b.as_u64())
                .unwrap_or(0);
            let codec_score = if cfg.prefer_lossless && codec == "flac" {
                10_000
            } else if codec == "mp3" {
                500
            } else {
                100
            };
            codec_score + br
        })
        .ok_or_else(|| "No audio formats returned by Yandex Music.".to_string())?;
    let dl_url = best
        .get("downloadInfoUrl")
        .and_then(|u| u.as_str())
        .ok_or_else(|| "Yandex Music downloadInfoUrl missing.".to_string())?;
    let json_dl = format!("{dl_url}&format=json");
    let dval = http_request_json("GET", &json_dl, &[], None)?;
    if let (Some(host), Some(path), Some(ts), Some(s)) = (
        dval.get("host").and_then(|v| v.as_str()),
        dval.get("path").and_then(|v| v.as_str()),
        dval.get("ts").and_then(|v| v.as_str()),
        dval.get("s").and_then(|v| v.as_str()),
    ) {
        let direct = sign_yandex_download_url(host, path, ts, s);
        put_cached_stream_url(&cache_key, &direct);
        return Ok(direct);
    }

    Err(
        "Yandex Music did not return a playable stream (active Yandex Plus subscription / valid OAuth token required)."
            .to_string(),
    )
}

// ---------------------------------------------------------------------------
// 2. Tidal
// ---------------------------------------------------------------------------

pub fn parse_tidal_track_obj(obj: &serde_json::Value) -> Option<ProviderTrack> {
    let id = obj
        .get("id")
        .and_then(|v| {
            v.as_u64()
                .map(|n| n.to_string())
                .or_else(|| v.as_str().map(str::to_string))
        })?
        .trim()
        .to_string();
    let title = obj.get("title").and_then(|v| v.as_str())?.trim().to_string();
    let artist = obj
        .get("artists")
        .and_then(|a| a.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|x| x.get("name").and_then(|n| n.as_str()))
                .collect::<Vec<_>>()
                .join(", ")
        })
        .or_else(|| {
            obj.get("artist")
                .and_then(|a| a.get("name"))
                .and_then(|n| n.as_str())
                .map(str::to_string)
        })
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Tidal".to_string());
    let album = obj
        .get("album")
        .and_then(|a| a.get("title"))
        .and_then(|n| n.as_str())
        .unwrap_or("")
        .to_string();
    let duration_secs = obj.get("duration").and_then(|d| d.as_f64()).unwrap_or(0.0);
    let cover_url = obj
        .get("album")
        .and_then(|a| a.get("cover"))
        .and_then(|c| c.as_str())
        .map(|uuid| {
            format!(
                "https://resources.tidal.com/images/{}/640x640.jpg",
                uuid.replace('-', "/")
            )
        });
    let quality = obj
        .get("audioQuality")
        .and_then(|q| q.as_str())
        .unwrap_or("LOSSLESS");
    let is_hires = quality == "HI_RES" || quality == "HI_RES_LOSSLESS";
    Some(ProviderTrack {
        provider: StreamProvider::Tidal,
        id,
        title,
        artist,
        album,
        duration_secs,
        cover_url,
        is_lossless: true,
        sample_rate: Some(if is_hires { 96_000 } else { 44_100 }),
        bit_depth: Some(if is_hires { 24 } else { 16 }),
    })
}

pub fn connect_tidal_token(access_token: &str) -> Result<(u64, String, String), String> {
    let tok = clean_auth_token(access_token);
    if tok.is_empty() {
        return Err("Tidal access token is required".to_string());
    }
    let auth_hdr = format!("Bearer {tok}");
    let val = http_request_json(
        "GET",
        "https://api.tidal.com/v1/sessions",
        &[("Authorization", &auth_hdr)],
        None,
    )?;
    let user_id = val
        .get("userId")
        .and_then(|u| u.as_u64())
        .ok_or_else(|| "Tidal userId missing".to_string())?;
    let cc = val
        .get("countryCode")
        .and_then(|c| c.as_str())
        .unwrap_or("US")
        .to_string();
    let name = val
        .get("username")
        .and_then(|u| u.as_str())
        .unwrap_or("Tidal")
        .to_string();
    Ok((user_id, cc, name))
}

pub fn run_tidal_device_oauth(
    client_id: &str,
    client_secret: &str,
) -> Result<(String, Option<String>, u64, String, String), String> {
    let cid = client_id.trim();
    let csec = client_secret.trim();
    if cid.is_empty() {
        return Err("Tidal Client ID is required".to_string());
    }
    let dev_body = format!("client_id={}&scope=r_usr+w_usr", url_encode_q(cid));
    let dev = http_request_json(
        "POST",
        "https://auth.tidal.com/v1/oauth2/device_authorization",
        &[("Content-Type", "application/x-www-form-urlencoded")],
        Some(&dev_body),
    )?;
    let device_code = dev
        .get("deviceCode")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "Tidal deviceCode missing".to_string())?
        .to_string();
    let verify_url = dev
        .get("verificationUriComplete")
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .or_else(|| {
            let base = dev.get("verificationUri").and_then(|v| v.as_str())?;
            if let Some(uc) = dev.get("userCode").and_then(|v| v.as_str()) {
                Some(format!("{base}?user_code={}", url_encode_q(uc)))
            } else {
                Some(base.to_string())
            }
        })
        .ok_or_else(|| "Tidal verificationUri missing".to_string())?;
    let full_url = if verify_url.starts_with("http") {
        verify_url
    } else {
        format!("https://{verify_url}")
    };
    crate::updater::open_external_url(&full_url);

    let interval = dev.get("interval").and_then(|v| v.as_u64()).unwrap_or(3).max(2);
    let deadline = Instant::now() + Duration::from_secs(120);
    while Instant::now() < deadline {
        std::thread::sleep(Duration::from_secs(interval));
        let mut tok_body = format!(
            "client_id={}&device_code={}&grant_type=urn:ietf:params:oauth:grant-type:device_code&scope=r_usr+w_usr",
            url_encode_q(cid),
            url_encode_q(&device_code),
        );
        if !csec.is_empty() {
            tok_body.push_str(&format!("&client_secret={}", url_encode_q(csec)));
        }
        match http_request_json(
            "POST",
            "https://auth.tidal.com/v1/oauth2/token",
            &[("Content-Type", "application/x-www-form-urlencoded")],
            Some(&tok_body),
        ) {
            Ok(tok_val) => {
                if let Some(access) = tok_val.get("access_token").and_then(|v| v.as_str()) {
                    let refresh = tok_val
                        .get("refresh_token")
                        .and_then(|v| v.as_str())
                        .map(str::to_string);
                    let (uid, cc, name) = connect_tidal_token(access)?;
                    return Ok((access.to_string(), refresh, uid, cc, name));
                }
            }
            Err(err) => {
                let lower = err.to_lowercase();
                if lower.contains("authorization_pending") || lower.contains("slow_down") {
                    continue;
                }
                return Err(format!("Tidal OAuth error: {err}"));
            }
        }
    }
    Err("Tidal device authorization timed out".to_string())
}

pub fn fetch_tidal_liked_page(
    cfg: &TidalConfig,
    offset: usize,
    limit: usize,
) -> Result<(Vec<ProviderTrack>, bool), String> {
    let uid = cfg.user_id.ok_or_else(|| "Tidal not connected".to_string())?;
    let lim = limit.clamp(1, 50);
    let auth_hdr = format!("Bearer {}", cfg.access_token.trim());
    let url = format!(
        "https://api.tidal.com/v1/users/{uid}/favorites/tracks?limit={lim}&offset={offset}&countryCode={}",
        url_encode_q(&cfg.country_code),
    );
    let val = http_request_json("GET", &url, &[("Authorization", &auth_hdr)], None)?;
    let total = val
        .get("totalNumberOfItems")
        .and_then(|v| v.as_u64())
        .unwrap_or(0) as usize;
    let items = val
        .get("items")
        .and_then(|i| i.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|entry| parse_tidal_track_obj(entry.get("item").unwrap_or(entry)))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let has_more = offset + items.len() < total && !items.is_empty();
    Ok((items, has_more))
}

pub fn search_tidal_page(
    cfg: &TidalConfig,
    query: &str,
    offset: usize,
    limit: usize,
) -> Result<(Vec<ProviderTrack>, bool), String> {
    let q = query.trim();
    if q.is_empty() {
        return Ok((Vec::new(), false));
    }
    if !cfg.is_connected() {
        return Err(
            "Tidal search is unavailable without signing in (Bearer Token / OAuth required)."
                .to_string(),
        );
    }
    let lim = limit.clamp(1, 50);
    let auth_hdr = format!("Bearer {}", clean_auth_token(&cfg.access_token));
    let url = format!(
        "https://api.tidal.com/v1/search/tracks?query={}&limit={lim}&offset={offset}&countryCode={}",
        url_encode_q(q),
        url_encode_q(&cfg.country_code),
    );
    let val = http_request_json("GET", &url, &[("Authorization", &auth_hdr)], None)
        .map_err(|e| format!("Tidal search failed: {e}"))?;
    let total = val
        .get("totalNumberOfItems")
        .and_then(|v| v.as_u64())
        .unwrap_or(0) as usize;
    let items: Vec<ProviderTrack> = val
        .get("items")
        .and_then(|i| i.as_array())
        .map(|arr| arr.iter().filter_map(parse_tidal_track_obj).collect())
        .unwrap_or_default();
    let has_more = offset + items.len() < total && !items.is_empty();
    Ok((items, has_more))
}

pub fn decode_tidal_bts_manifest_url(manifest_b64: &str) -> Result<String, String> {
    let decoded = base64_decode(manifest_b64)?;
    let val: serde_json::Value =
        serde_json::from_slice(&decoded).map_err(|e| format!("Tidal manifest JSON error: {e}"))?;
    val.get("urls")
        .and_then(|u| u.as_array())
        .and_then(|a| a.first())
        .and_then(|s| s.as_str())
        .filter(|u| u.starts_with("http"))
        .map(str::to_string)
        .ok_or_else(|| "Tidal manifest urls missing".to_string())
}

pub fn resolve_tidal_audio_url(
    cfg: &TidalConfig,
    track_id: &str,
    _title: &str,
    _artist: &str,
    _ytm_auth: &YtMusicAuthMode,
) -> Result<String, String> {
    let cache_key = format!("tidal:{track_id}");
    if let Some(cached) = get_cached_stream_url(&cache_key) {
        return Ok(cached);
    }

    if !cfg.is_connected() || track_id.starts_with("it_") {
        return Err("Tidal playback requires signing in (Bearer Token / OAuth).".to_string());
    }

    let auth_hdr = format!("Bearer {}", clean_auth_token(&cfg.access_token));
    let quality = if cfg.quality.trim().is_empty() {
        "LOSSLESS"
    } else {
        cfg.quality.trim()
    };
    let url = format!(
        "https://api.tidal.com/v1/tracks/{track_id}/playbackinfopostpaywall?audioquality={quality}&playbackmode=STREAM&assetpresentation=FULL"
    );
    let val = http_request_json("GET", &url, &[("Authorization", &auth_hdr)], None)?;
    let manifest = val
        .get("manifest")
        .and_then(|m| m.as_str())
        .ok_or_else(|| "Tidal manifest missing in response.".to_string())?;
    let direct = decode_tidal_bts_manifest_url(manifest).map_err(|_| {
        "Tidal stream manifest could not be decoded (active subscription or non-DRM BTS stream required)."
            .to_string()
    })?;
    put_cached_stream_url(&cache_key, &direct);
    Ok(direct)
}

// ---------------------------------------------------------------------------
// 3. Qobuz
// ---------------------------------------------------------------------------

pub fn parse_qobuz_track_obj(obj: &serde_json::Value) -> Option<ProviderTrack> {
    let id = obj
        .get("id")
        .and_then(|v| {
            v.as_u64()
                .map(|n| n.to_string())
                .or_else(|| v.as_str().map(str::to_string))
        })?
        .trim()
        .to_string();
    let title = obj.get("title").and_then(|v| v.as_str())?.trim().to_string();
    let artist = obj
        .get("performer")
        .and_then(|p| p.get("name"))
        .or_else(|| obj.get("composer").and_then(|c| c.get("name")))
        .and_then(|n| n.as_str())
        .unwrap_or("Qobuz")
        .to_string();
    let album = obj
        .get("album")
        .and_then(|a| a.get("title"))
        .and_then(|t| t.as_str())
        .unwrap_or("")
        .to_string();
    let duration_secs = obj.get("duration").and_then(|d| d.as_f64()).unwrap_or(0.0);
    let cover_url = obj
        .get("album")
        .and_then(|a| a.get("image"))
        .and_then(|i| i.get("large").or_else(|| i.get("small")))
        .and_then(|u| u.as_str())
        .map(str::to_string);
    let max_sr = obj
        .get("maximum_sampling_rate")
        .and_then(|v| v.as_f64())
        .map(|khz| (khz * 1000.0).round() as u32);
    let max_bd = obj
        .get("maximum_bit_depth")
        .and_then(|v| v.as_u64())
        .map(|b| b as u8);
    Some(ProviderTrack {
        provider: StreamProvider::Qobuz,
        id,
        title,
        artist,
        album,
        duration_secs,
        cover_url,
        is_lossless: true,
        sample_rate: max_sr.or(Some(44_100)),
        bit_depth: max_bd.or(Some(16)),
    })
}

pub fn login_qobuz_credentials(
    app_id: &str,
    email: &str,
    password: &str,
) -> Result<(String, String), String> {
    let aid = app_id.trim();
    if aid.is_empty() || email.trim().is_empty() || password.is_empty() {
        return Err("Qobuz App ID, email, and password are required".to_string());
    }
    let pw_md5 = md5_hex(password.as_bytes());
    let url = format!(
        "https://www.qobuz.com/api.json/0.2/user/login?email={}&password={pw_md5}&app_id={}",
        url_encode_q(email.trim()),
        url_encode_q(aid),
    );
    let val = http_request_json("GET", &url, &[("X-App-Id", aid)], None)?;
    let tok = val
        .get("user_auth_token")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "Qobuz user_auth_token missing".to_string())?
        .to_string();
    let name = val
        .get("user")
        .and_then(|u| u.get("display_name").or_else(|| u.get("login")))
        .and_then(|v| v.as_str())
        .unwrap_or("Qobuz")
        .to_string();
    Ok((tok, name))
}

pub fn verify_qobuz_token(app_id: &str, user_auth_token: &str) -> Result<String, String> {
    let aid = app_id.trim();
    let tok = user_auth_token.trim();
    if aid.is_empty() || tok.is_empty() {
        return Err("Qobuz App ID and User Auth Token are required".to_string());
    }
    let _ = http_request_json(
        "GET",
        "https://www.qobuz.com/api.json/0.2/favorite/getUserFavorites?type=tracks&limit=1",
        &[("X-App-Id", aid), ("X-User-Auth-Token", tok)],
        None,
    )?;
    Ok("Qobuz".to_string())
}

pub fn fetch_qobuz_liked_page(
    cfg: &QobuzConfig,
    offset: usize,
    limit: usize,
) -> Result<(Vec<ProviderTrack>, bool), String> {
    if !cfg.is_connected() {
        return Err("Qobuz not connected".to_string());
    }
    let lim = limit.clamp(1, 50);
    let url = format!(
        "https://www.qobuz.com/api.json/0.2/favorite/getUserFavorites?type=tracks&limit={lim}&offset={offset}"
    );
    let val = http_request_json(
        "GET",
        &url,
        &[
            ("X-App-Id", cfg.app_id.trim()),
            ("X-User-Auth-Token", cfg.user_auth_token.trim()),
        ],
        None,
    )?;
    let tracks_obj = val.get("tracks");
    let total = tracks_obj
        .and_then(|t| t.get("total"))
        .and_then(|v| v.as_u64())
        .unwrap_or(0) as usize;
    let items: Vec<ProviderTrack> = tracks_obj
        .and_then(|t| t.get("items"))
        .and_then(|i| i.as_array())
        .map(|arr| arr.iter().filter_map(parse_qobuz_track_obj).collect())
        .unwrap_or_default();
    let has_more = offset + items.len() < total && !items.is_empty();
    Ok((items, has_more))
}

pub fn search_qobuz_page(
    cfg: &QobuzConfig,
    query: &str,
    offset: usize,
    limit: usize,
) -> Result<(Vec<ProviderTrack>, bool), String> {
    let q = query.trim();
    if q.is_empty() {
        return Ok((Vec::new(), false));
    }
    if !cfg.is_connected() {
        return Err(
            "Qobuz search is unavailable without signing in (App ID + Qobuz account required)."
                .to_string(),
        );
    }
    let lim = limit.clamp(1, 50);
    let url = format!(
        "https://www.qobuz.com/api.json/0.2/track/search?query={}&limit={lim}&offset={offset}",
        url_encode_q(q),
    );
    let val = http_request_json(
        "GET",
        &url,
        &[
            ("X-App-Id", cfg.app_id.trim()),
            ("X-User-Auth-Token", cfg.user_auth_token.trim()),
        ],
        None,
    )
    .map_err(|e| format!("Qobuz search failed: {e}"))?;
    let tracks_obj = val.get("tracks");
    let total = tracks_obj
        .and_then(|t| t.get("total"))
        .and_then(|v| v.as_u64())
        .unwrap_or(0) as usize;
    let items: Vec<ProviderTrack> = tracks_obj
        .and_then(|t| t.get("items"))
        .and_then(|i| i.as_array())
        .map(|arr| arr.iter().filter_map(parse_qobuz_track_obj).collect())
        .unwrap_or_default();
    let has_more = offset + items.len() < total && !items.is_empty();
    Ok((items, has_more))
}

pub fn sign_qobuz_get_file_url(
    track_id: &str,
    format_id: u32,
    request_ts: u64,
    app_secret: &str,
) -> String {
    let raw = format!(
        "trackgetFileUrlformat_id{format_id}intentstreamtrack_id{track_id}{request_ts}{app_secret}"
    );
    md5_hex(raw.as_bytes())
}

pub fn resolve_qobuz_audio_url(
    cfg: &QobuzConfig,
    track_id: &str,
    _title: &str,
    _artist: &str,
    _ytm_auth: &YtMusicAuthMode,
) -> Result<String, String> {
    let cache_key = format!("qobuz:{track_id}");
    if let Some(cached) = get_cached_stream_url(&cache_key) {
        return Ok(cached);
    }

    if !cfg.is_connected() || track_id.starts_with("it_") {
        return Err("Qobuz playback requires signing in (App ID + User Auth Token).".to_string());
    }
    if cfg.app_secret.trim().is_empty() {
        return Err("Qobuz playback requires an App Secret to sign stream requests.".to_string());
    }

    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let sig = sign_qobuz_get_file_url(track_id, cfg.format_id, ts, cfg.app_secret.trim());
    let url = format!(
        "https://www.qobuz.com/api.json/0.2/track/getFileUrl?track_id={track_id}&format_id={}&intent=stream&request_ts={ts}&request_sig={sig}",
        cfg.format_id
    );
    let val = http_request_json(
        "GET",
        &url,
        &[
            ("X-App-Id", cfg.app_id.trim()),
            ("X-User-Auth-Token", cfg.user_auth_token.trim()),
        ],
        None,
    )?;
    if let Some(direct) = val
        .get("url")
        .and_then(|u| u.as_str())
        .filter(|u| u.starts_with("http"))
    {
        put_cached_stream_url(&cache_key, direct);
        return Ok(direct.to_string());
    }

    Err("Qobuz did not return a playable stream URL (check App Secret / subscription).".to_string())
}

// ---------------------------------------------------------------------------
// Unified Stream Resolver & Prefetch
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
pub fn resolve_provider_audio_url(
    provider: StreamProvider,
    track_id: &str,
    title: &str,
    artist: &str,
    ym_cfg: &YandexMusicConfig,
    tidal_cfg: &TidalConfig,
    qobuz_cfg: &QobuzConfig,
    ytm_auth: &YtMusicAuthMode,
) -> Result<String, String> {
    match provider {
        StreamProvider::YandexMusic => {
            resolve_yandex_audio_url(ym_cfg, track_id, title, artist, ytm_auth)
        }
        StreamProvider::Tidal => {
            resolve_tidal_audio_url(tidal_cfg, track_id, title, artist, ytm_auth)
        }
        StreamProvider::Qobuz => {
            resolve_qobuz_audio_url(qobuz_cfg, track_id, title, artist, ytm_auth)
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn prefetch_provider_audio_url(
    provider: StreamProvider,
    track_id: String,
    title: String,
    artist: String,
    ym_cfg: YandexMusicConfig,
    tidal_cfg: TidalConfig,
    qobuz_cfg: QobuzConfig,
    ytm_auth: YtMusicAuthMode,
) {
    let key = match provider {
        StreamProvider::YandexMusic => format!("ym:{track_id}"),
        StreamProvider::Tidal => format!("tidal:{track_id}"),
        StreamProvider::Qobuz => format!("qobuz:{track_id}"),
    };
    if track_id.is_empty() {
        return;
    }
    if let Some(url) = get_cached_stream_url(&key) {
        crate::audio::engine::prefetch_http_stream_to_cache(url);
        return;
    }
    std::thread::Builder::new()
        .name("void-provider-prefetch".to_string())
        .spawn(move || {
            if let Ok(url) = resolve_provider_audio_url(
                provider,
                &track_id,
                &title,
                &artist,
                &ym_cfg,
                &tidal_cfg,
                &qobuz_cfg,
                &ytm_auth,
            ) {
                crate::audio::engine::prefetch_http_stream_to_cache(url);
            }
        })
        .ok();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_rfc1321_md5_and_yandex_qobuz_signatures() {
        assert_eq!(md5_hex(b""), "d41d8cd98f00b204e9800998ecf8427e");
        assert_eq!(md5_hex(b"abc"), "900150983cd24fb0d6963f7d28e17f72");
        let ym_url = sign_yandex_download_url("s123.storage.yandex.net", "/get-mp3/abc", "12345", "sec");
        assert!(ym_url.starts_with("https://s123.storage.yandex.net/get-mp3/"));
        let q_sig = sign_qobuz_get_file_url("999", 27, 1700000000, "secret");
        assert_eq!(q_sig.len(), 32);
    }

    #[test]
    fn parses_yandex_tidal_qobuz_track_payloads_and_virtual_paths() {
        let ym_json = serde_json::json!({
            "id": 123456,
            "title": "Группа крови",
            "durationMs": 284000,
            "coverUri": "avatars.yandex.net/get-music-content/1/2/%%",
            "artists": [{ "name": "Кино" }],
            "albums": [{ "title": "Группа крови" }]
        });
        let ym = parse_yandex_track_obj(&ym_json).expect("ym track");
        assert_eq!(ym.virtual_path(), PathBuf::from("ym://123456"));
        assert_eq!(
            parse_provider_virtual_path(&ym.virtual_path()),
            Some((StreamProvider::YandexMusic, "123456"))
        );

        let tidal_json = serde_json::json!({
            "id": 83208012,
            "title": "Спокойная ночь",
            "duration": 383,
            "audioQuality": "HI_RES_LOSSLESS",
            "artists": [{ "name": "Kino" }],
            "album": { "title": "Последний герой", "cover": "aa-bb-cc" }
        });
        let td = parse_tidal_track_obj(&tidal_json).expect("tidal track");
        assert_eq!(td.sample_rate, Some(96_000));
        assert_eq!(td.bit_depth, Some(24));
        assert_eq!(
            parse_provider_virtual_path(&td.virtual_path()),
            Some((StreamProvider::Tidal, "83208012"))
        );

        let qobuz_json = serde_json::json!({
            "id": 554433,
            "title": "Midnight City",
            "duration": 243,
            "maximum_sampling_rate": 96.0,
            "maximum_bit_depth": 24,
            "performer": { "name": "M83" },
            "album": { "title": "Hurry Up, We're Dreaming", "image": { "large": "https://static.qobuz.com/img.jpg" } }
        });
        let qb = parse_qobuz_track_obj(&qobuz_json).expect("qobuz track");
        assert_eq!(qb.sample_rate, Some(96_000));
        assert_eq!(
            parse_provider_virtual_path(&qb.virtual_path()),
            Some((StreamProvider::Qobuz, "554433"))
        );
    }

    #[test]
    fn decodes_tidal_bts_manifest_url() {
        // {"urls":["https://sp-pr-cf.audio.tidal.com/track.flac"]}
        let b64 = "eyJ1cmxzIjpbImh0dHBzOi8vc3AtcHItY2YuYXVkaW8udGlkYWwuY29tL3RyYWNrLmZsYWMiXX0=";
        let url = decode_tidal_bts_manifest_url(b64).expect("valid manifest");
        assert_eq!(url, "https://sp-pr-cf.audio.tidal.com/track.flac");
    }

    #[test]
    fn parses_itunes_album_lookup_in_disc_track_order() {
        let payload = serde_json::json!({
            "results": [
                { "wrapperType": "collection", "collectionId": 999, "collectionName": "Random Access Memories" },
                { "wrapperType": "track", "trackId": 103, "trackName": "Touch", "artistName": "Daft Punk", "collectionName": "Random Access Memories", "discNumber": 2, "trackNumber": 1, "trackTimeMillis": 498000, "artworkUrl100": "https://img/100x100bb.jpg" },
                { "wrapperType": "track", "trackId": 102, "trackName": "The Game of Love", "artistName": "Daft Punk", "collectionName": "Random Access Memories", "discNumber": 1, "trackNumber": 2, "trackTimeMillis": 322000 },
                { "wrapperType": "track", "trackId": 101, "trackName": "Give Life Back to Music", "artistName": "Daft Punk", "collectionName": "Random Access Memories", "discNumber": 1, "trackNumber": 1, "trackTimeMillis": 275000 }
            ]
        });
        let items = parse_itunes_album_lookup_json(&payload, "tidal://", "Tidal");
        assert_eq!(items.len(), 3);
        assert_eq!(items[0].0.title, "Give Life Back to Music");
        assert_eq!(items[0].0.path, PathBuf::from("tidal://it_101"));
        assert!(items[0].0.is_lossless);
        assert_eq!(items[1].0.title, "The Game of Love");
        assert_eq!(items[2].0.title, "Touch");
        assert_eq!(items[2].1.as_deref(), Some("https://img/600x600bb.jpg"));
    }

    #[test]
    fn strips_auth_prefixes_and_rejects_unauthenticated_provider_search() {
        assert_eq!(clean_auth_token("  Bearer abc123  "), "abc123");
        assert_eq!(clean_auth_token("OAuth y0_tok"), "y0_tok");
        assert_eq!(
            clean_auth_token("https://music.yandex.ru/#access_token=y0_AgAAA123&token_type=bearer&expires_in=31536000"),
            "y0_AgAAA123"
        );
        assert!(search_tidal_page(&TidalConfig::default(), "daft punk", 0, 10).is_err());
        assert!(search_qobuz_page(&QobuzConfig::default(), "daft punk", 0, 10).is_err());
    }
}
