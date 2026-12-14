use crate::models::Track;
use crate::streaming::ytmusic::YtMusicAuthMode;
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const SPOTIFY_ACCOUNTS_BASE: &str = "https://accounts.spotify.com";
pub const SPOTIFY_API_BASE: &str = "https://api.spotify.com/v1";
pub const SPOTIFY_DASHBOARD_URL: &str = "https://developer.spotify.com/dashboard";
pub const DEFAULT_REDIRECT_URI: &str = "http://127.0.0.1:43821/callback";
pub const SPOTIFY_PAGE_SIZE: usize = 50;

pub const REQUIRED_SCOPES: &[&str] = &[
    "user-read-private",
    "user-read-email",
    "user-library-read",
    "playlist-read-private",
    "playlist-read-collaborative",
    "user-read-playback-state",
    "user-modify-playback-state",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct SpotifyConfig {
    pub client_id: String,
    pub redirect_uri: String,
    pub prefer_connect_playback: bool,
    pub connected_user: Option<String>,
    pub access_token: Option<String>,
    pub refresh_token: Option<String>,
    pub sp_dc: Option<String>,
    pub expires_at_unix: u64,
}

impl Default for SpotifyConfig {
    fn default() -> Self {
        Self {
            client_id: String::new(),
            redirect_uri: DEFAULT_REDIRECT_URI.to_string(),
            prefer_connect_playback: true,
            connected_user: None,
            access_token: None,
            refresh_token: None,
            sp_dc: None,
            expires_at_unix: 0,
        }
    }
}

impl SpotifyConfig {
    pub fn is_configured(&self) -> bool {
        !self.client_id.trim().is_empty()
    }

    pub fn is_connected(&self) -> bool {
        self.access_token
            .as_ref()
            .is_some_and(|t| !t.trim().is_empty())
            || self
                .refresh_token
                .as_ref()
                .is_some_and(|t| !t.trim().is_empty())
            || self.sp_dc.as_ref().is_some_and(|t| !t.trim().is_empty())
    }

    pub fn clear_session(&mut self) {
        self.access_token = None;
        self.refresh_token = None;
        self.sp_dc = None;
        self.expires_at_unix = 0;
        self.connected_user = None;
    }
}

#[derive(Debug, Clone)]
pub struct SpotifyAuthTokens {
    pub access_token: String,
    pub refresh_token: Option<String>,
    pub sp_dc: Option<String>,
    pub expires_at_unix: u64,
    pub display_name: Option<String>,
}

#[derive(Debug, Clone)]
pub struct SpotifyTrack {
    pub id: String,
    #[allow(dead_code)]
    pub uri: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration_secs: f64,
    #[allow(dead_code)]
    pub isrc: Option<String>,
    pub cover_url: Option<String>,
    #[allow(dead_code)]
    pub explicit: bool,
}

impl SpotifyTrack {
    pub fn virtual_path(&self) -> PathBuf {
        PathBuf::from(format!("spotify://{}", self.id))
    }

    pub fn to_track(&self) -> Track {
        let mut t = Track {
            path: self.virtual_path(),
            title: self.title.clone(),
            artist: self.artist.clone(),
            artists: Vec::new(),
            album: self.album.clone(),
            genre: "Spotify".to_string(),
            duration_secs: self.duration_secs,
            sample_rate: Some(44_100),
            bit_depth: None,
            channels: Some(2),
            bitrate_kbps: Some(320),
            codec: "Spotify".to_string(),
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

pub fn is_spotify_virtual_path(path: &Path) -> Option<&str> {
    path.to_str().and_then(|s| s.strip_prefix("spotify://"))
}

#[cfg(test)]
#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct SpotifyPlaylistSummary {
    pub id: String,
    pub name: String,
    pub owner: String,
    pub track_count: usize,
    pub cover_url: Option<String>,
}

#[cfg(test)]
#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct SpotifyDevice {
    pub id: String,
    pub name: String,
    pub device_type: String,
    pub is_active: bool,
    pub volume_percent: Option<u8>,
}

#[derive(Debug, Clone)]
pub struct SpotifyPkceSession {
    pub verifier: String,
    #[allow(dead_code)]
    pub challenge: String,
    pub state: String,
    pub authorize_url: String,
}

pub fn sha256(data: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
        0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
        0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
        0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
        0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
        0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
        0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a,
        0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
    ];

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut msg = data.to_vec();
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());

    for block in msg.chunks_exact(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                block[i * 4],
                block[i * 4 + 1],
                block[i * 4 + 2],
                block[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }

        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }

    let mut out = [0u8; 32];
    for (idx, word) in h.iter().enumerate() {
        out[idx * 4..idx * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

pub fn base64url_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3F) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 0x3F) as usize] as char);
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 0x3F) as usize] as char);
        }
    }
    out
}

pub fn pkce_code_challenge(verifier: &str) -> String {
    base64url_encode(&sha256(verifier.as_bytes()))
}

fn url_decode_query(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(v) = u8::from_str_radix(hex, 16) {
                    out.push(v);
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

/// Normalizes Spotify OAuth Redirect URI: fills default when empty and replaces
/// `http://localhost` with `http://127.0.0.1` (Spotify deprecated `localhost` redirect URIs).
pub fn normalize_redirect_uri(redirect_uri: &str) -> String {
    let trimmed = redirect_uri.trim();
    if trimmed.is_empty() {
        return DEFAULT_REDIRECT_URI.to_string();
    }
    if let Some(rest) = trimmed.strip_prefix("http://localhost:") {
        return format!("http://127.0.0.1:{rest}");
    }
    if let Some(rest) = trimmed.strip_prefix("http://localhost/") {
        return format!("http://127.0.0.1/{rest}");
    }
    if trimmed == "http://localhost" {
        return "http://127.0.0.1".to_string();
    }
    trimmed.to_string()
}

pub fn build_pkce_session(client_id: &str, redirect_uri: &str) -> SpotifyPkceSession {
    use rand::RngCore;
    let mut rng = rand::thread_rng();
    let mut v_bytes = [0u8; 32];
    let mut s_bytes = [0u8; 16];
    rng.fill_bytes(&mut v_bytes);
    rng.fill_bytes(&mut s_bytes);
    let verifier = base64url_encode(&v_bytes);
    let state = base64url_encode(&s_bytes);
    let challenge = pkce_code_challenge(&verifier);
    let scopes = REQUIRED_SCOPES.join(" ");
    let norm_redir = normalize_redirect_uri(redirect_uri);
    let authorize_url = format!(
        "{SPOTIFY_ACCOUNTS_BASE}/authorize?response_type=code&client_id={}&scope={}&redirect_uri={}&state={}&code_challenge_method=S256&code_challenge={}",
        crate::http::url_encode(client_id.trim()),
        crate::http::url_encode(&scopes),
        crate::http::url_encode(&norm_redir),
        crate::http::url_encode(&state),
        crate::http::url_encode(&challenge),
    );
    SpotifyPkceSession {
        verifier,
        challenge,
        state,
        authorize_url,
    }
}

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Cleans pasted `sp_dc` input (raw token, `sp_dc=...`, or full Cookie header line).
pub fn clean_sp_dc_input(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_matches('"').trim_matches('\'');
    if trimmed.is_empty() {
        return None;
    }
    if let Some(idx) = trimmed.find("sp_dc=") {
        let after = &trimmed[idx + 6..];
        let val = after
            .split([';', '\r', '\n', ' ', '\t'])
            .next()
            .unwrap_or("")
            .trim()
            .trim_matches('"');
        if !val.is_empty() {
            return Some(val.to_string());
        }
    }
    if trimmed.contains('\n') || trimmed.contains('\r') || trimmed.contains(' ') {
        return None;
    }
    Some(trimmed.to_string())
}

/// Extracts Spotify `sp_dc` value from Netscape `cookies.txt` content.
pub fn extract_sp_dc_from_cookies_text(content: &str) -> Option<String> {
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let body = trimmed.strip_prefix("#HttpOnly_").unwrap_or(trimmed);
        if body.starts_with('#') {
            continue;
        }
        let cols: Vec<&str> = body.split('\t').collect();
        if cols.len() >= 7 {
            let domain = cols[0].to_ascii_lowercase();
            let name = cols[5].trim();
            let val = cols[6].trim();
            if domain.contains("spotify.com") && name == "sp_dc" && !val.is_empty() {
                return Some(val.to_string());
            }
        }
    }
    None
}

pub fn extract_sp_dc_from_cookies_file(path: &Path) -> Result<String, String> {
    let content = std::fs::read_to_string(path)
        .map_err(|e| format!("Cannot read cookies file: {e}"))?;
    extract_sp_dc_from_cookies_text(&content)
        .ok_or_else(|| "Cookie 'sp_dc' for spotify.com not found in this file".to_string())
}

fn spotify_web_get_with_sp_dc(url: &str, sp_dc: &str) -> Result<String, String> {
    let cookie = format!("sp_dc={}", sp_dc.trim());
    let headers = [
        (
            "User-Agent",
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36",
        ),
        ("App-Platform", "WebPlayer"),
        ("Cookie", cookie.as_str()),
    ];
    let resp = crate::http::get(url, &headers, 12)
        .map_err(|e| format!("Spotify web network error: {e}"))?;
    if !resp.is_success() {
        return Err(format!("Spotify web HTTP {}", resp.status));
    }
    Ok(resp.text())
}

fn parse_session_token_from_web_html(html: &str) -> Option<(String, u64)> {
    let marker = "id=\"session\"";
    let after = html.split(marker).nth(1)?;
    let gt = after.find('>')?;
    let rest = &after[gt + 1..];
    let end = rest.find("</script>")?;
    let val: serde_json::Value = serde_json::from_str(rest[..end].trim()).ok()?;
    if val.get("isAnonymous").and_then(|b| b.as_bool()) == Some(true) {
        return None;
    }
    let tok = val.get("accessToken").and_then(|v| v.as_str())?.trim();
    if tok.is_empty() {
        return None;
    }
    let exp_ms = val
        .get("accessTokenExpirationTimestampMs")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    let exp_unix = if exp_ms > 10_000 {
        (exp_ms / 1000).saturating_sub(30)
    } else {
        now_unix_secs() + 3000
    };
    Some((tok.to_string(), exp_unix))
}

/// Exchanges a Spotify web-player `sp_dc` cookie for a live Bearer access token without
/// needing a Spotify Developer Dashboard app or Client ID.
pub fn exchange_sp_dc_for_token(raw_sp_dc: &str) -> Result<SpotifyAuthTokens, String> {
    let sp_dc = clean_sp_dc_input(raw_sp_dc)
        .ok_or_else(|| "Invalid sp_dc cookie value".to_string())?;

    let mut token_pair: Option<(String, u64)> = None;
    let mut last_err = String::new();

    match spotify_web_get_with_sp_dc(
        "https://open.spotify.com/get_access_token?reason=transport&productType=web_player",
        &sp_dc,
    ) {
        Ok(body) => {
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(&body) {
                let is_anon = val
                    .get("isAnonymous")
                    .and_then(|b| b.as_bool())
                    .unwrap_or(true);
                if !is_anon {
                    if let Some(tok) = val
                        .get("accessToken")
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        let exp_ms = val
                            .get("accessTokenExpirationTimestampMs")
                            .and_then(|v| v.as_u64())
                            .unwrap_or(0);
                        let exp_unix = if exp_ms > 10_000 {
                            (exp_ms / 1000).saturating_sub(30)
                        } else {
                            now_unix_secs() + 3000
                        };
                        token_pair = Some((tok.to_string(), exp_unix));
                    }
                } else {
                    last_err = "Spotify sp_dc cookie is expired or logged out".to_string();
                }
            }
        }
        Err(e) => {
            last_err = e;
        }
    }

    // Fallback: parse `<script id="session">` directly from open.spotify.com HTML
    if token_pair.is_none() {
        if let Ok(html) = spotify_web_get_with_sp_dc("https://open.spotify.com/", &sp_dc) {
            if let Some(pair) = parse_session_token_from_web_html(&html) {
                token_pair = Some(pair);
            }
        }
    }

    let (access_token, expires_at_unix) = token_pair.ok_or_else(|| {
        if last_err.is_empty() {
            "Spotify rejected sp_dc cookie. Sign in on open.spotify.com and copy a fresh sp_dc cookie.".to_string()
        } else {
            last_err
        }
    })?;

    let display_name = spotify_http_get(&format!("{SPOTIFY_API_BASE}/me"), Some(&access_token))
        .ok()
        .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok())
        .and_then(|me| {
            me.get("display_name")
                .or_else(|| me.get("id"))
                .and_then(|v| v.as_str())
                .map(str::to_string)
        });

    Ok(SpotifyAuthTokens {
        access_token,
        refresh_token: None,
        sp_dc: Some(sp_dc),
        expires_at_unix,
        display_name,
    })
}

/// Guest catalog search when user has not connected a Spotify account yet:
/// queries open iTunes metadata so the Spotify tab still lets guests search tracks/artists.
pub fn search_spotify_guest_catalog(query: &str, limit: usize) -> Result<Vec<SpotifyTrack>, String> {
    let lim = limit.clamp(1, 50);
    let url = format!(
        "https://itunes.apple.com/search?term={}&media=music&entity=song&limit={lim}",
        crate::http::url_encode(query.trim()),
    );
    let body = spotify_http_get(&url, None)?;
    let val: serde_json::Value =
        serde_json::from_str(&body).map_err(|e| format!("Catalog JSON error: {e}"))?;
    let Some(items) = val.get("results").and_then(|r| r.as_array()) else {
        return Ok(Vec::new());
    };
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let Some(track_id) = item.get("trackId").and_then(|v| v.as_u64()) else {
            continue;
        };
        let title = item
            .get("trackName")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        if title.is_empty() {
            continue;
        }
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
        let explicit = item
            .get("trackExplicitness")
            .and_then(|v| v.as_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("explicit"));
        let id = format!("guest_{track_id}");
        out.push(SpotifyTrack {
            uri: format!("spotify:track:{id}"),
            id,
            title,
            artist,
            album,
            duration_secs,
            isrc: None,
            cover_url,
            explicit,
        });
    }
    Ok(out)
}

fn spotify_http_get(url: &str, bearer_token: Option<&str>) -> Result<String, String> {
    let auth_hdr = bearer_token.map(|tok| {
        let clean = tok
            .trim()
            .strip_prefix("Bearer ")
            .or_else(|| tok.trim().strip_prefix("bearer "))
            .unwrap_or(tok.trim());
        format!("Bearer {clean}")
    });
    let mut headers: Vec<(&str, &str)> = vec![
        (
            "User-Agent",
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36",
        ),
        ("Accept", "application/json"),
    ];
    if let Some(ref auth) = auth_hdr {
        headers.push(("Authorization", auth.as_str()));
    }
    let resp = crate::http::get(url, &headers, 10)
        .map_err(|e| format!("Spotify network error: {e}"))?;
    let body = resp.text();
    if !resp.is_success() {
        let api_msg = serde_json::from_str::<serde_json::Value>(&body)
            .ok()
            .and_then(|v| {
                v.get("error")
                    .and_then(|e| e.get("message").or(Some(e)))
                    .and_then(|m| m.as_str())
                    .map(str::to_string)
            })
            .unwrap_or_else(|| format!("Spotify HTTP {}", resp.status));
        return Err(api_msg);
    }
    Ok(body)
}

fn spotify_token_post(form_body: &str) -> Result<serde_json::Value, String> {
    let url = format!("{SPOTIFY_ACCOUNTS_BASE}/api/token");
    let headers = [("Content-Type", "application/x-www-form-urlencoded")];
    let resp = crate::http::post_bytes(&url, &headers, form_body.as_bytes(), 10)
        .map_err(|e| format!("Spotify token network error: {e}"))?;
    let text = resp.text();
    if text.trim().is_empty() {
        return Err(format!(
            "Spotify token endpoint returned empty response (HTTP {})",
            resp.status
        ));
    }
    let val: serde_json::Value =
        serde_json::from_str(&text).map_err(|e| format!("Spotify token JSON error: {e}"))?;
    if let Some(err) = val.get("error").and_then(|v| v.as_str()) {
        let desc = val
            .get("error_description")
            .and_then(|v| v.as_str())
            .unwrap_or(err);
        return Err(desc.to_string());
    }
    Ok(val)
}

fn extract_bind_addr_from_redirect(redirect_uri: &str) -> String {
    let trimmed = redirect_uri.trim();
    let without_scheme = trimmed
        .strip_prefix("http://")
        .or_else(|| trimmed.strip_prefix("https://"))
        .unwrap_or("127.0.0.1:43821/callback");
    let host_port = without_scheme.split('/').next().unwrap_or("127.0.0.1:43821");
    if host_port.contains(':') {
        host_port.to_string()
    } else {
        format!("{host_port}:80")
    }
}

pub fn run_pkce_oauth_login(client_id: &str, redirect_uri: &str) -> Result<SpotifyAuthTokens, String> {
    let cid = client_id.trim();
    if cid.is_empty() {
        return Err("Spotify Client ID is required".to_string());
    }
    let norm_redir = normalize_redirect_uri(redirect_uri);
    let redir = norm_redir.as_str();
    let bind_addr = extract_bind_addr_from_redirect(redir);
    let listener = TcpListener::bind(&bind_addr)
        .map_err(|e| format!("Cannot bind OAuth callback {bind_addr}: {e}"))?;
    listener
        .set_nonblocking(true)
        .map_err(|e| format!("OAuth socket error: {e}"))?;

    let session = build_pkce_session(cid, redir);
    crate::updater::open_external_url(&session.authorize_url);

    let deadline = Instant::now() + Duration::from_secs(120);
    let mut code_opt: Option<String> = None;
    let mut state_opt: Option<String> = None;
    let mut err_opt: Option<String> = None;

    while Instant::now() < deadline {
        match listener.accept() {
            Ok((mut stream, _)) => {
                let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                if let Some(first_line) = req.lines().next() {
                    if let Some(path_part) = first_line.split_whitespace().nth(1) {
                        if path_part.starts_with("/favicon.ico") {
                            let _ = stream.write_all(
                                b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                            );
                            let _ = stream.flush();
                            continue;
                        }
                        if let Some((_, query)) = path_part.split_once('?') {
                            for pair in query.split('&') {
                                if let Some((k, v)) = pair.split_once('=') {
                                    match k {
                                        "code" => code_opt = Some(url_decode_query(v)),
                                        "state" => state_opt = Some(url_decode_query(v)),
                                        "error" => err_opt = Some(url_decode_query(v)),
                                        _ => {}
                                    }
                                }
                            }
                        }
                    }
                }
                if code_opt.is_none() && err_opt.is_none() {
                    let _ = stream.write_all(
                        b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    );
                    let _ = stream.flush();
                    continue;
                }
                let html = if err_opt.is_some() {
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nConnection: close\r\n\r\n<html><body style='background:#0b0b0f;color:#f2f2f7;font-family:sans-serif;text-align:center;padding-top:18vh'><h2>VOID Hi-Fi</h2><p>Spotify authorization cancelled or failed. You can close this tab.</p></body></html>"
                } else {
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nConnection: close\r\n\r\n<html><body style='background:#0b0b0f;color:#1ed760;font-family:sans-serif;text-align:center;padding-top:18vh'><h2>VOID Hi-Fi ✓</h2><p style='color:#e5e5ea'>Spotify connected! Return to VOID player.</p></body></html>"
                };
                let _ = stream.write_all(html.as_bytes());
                let _ = stream.flush();
                break;
            }
            Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(80));
            }
            Err(e) => return Err(format!("OAuth accept error: {e}")),
        }
    }

    if let Some(err) = err_opt {
        return Err(format!("Spotify OAuth error: {err}"));
    }
    let code = code_opt.ok_or_else(|| "Spotify authorization timed out".to_string())?;
    if state_opt.as_deref() != Some(session.state.as_str()) {
        return Err("Spotify OAuth state mismatch".to_string());
    }

    let form = format!(
        "grant_type=authorization_code&code={}&redirect_uri={}&client_id={}&code_verifier={}",
        crate::http::url_encode(&code),
        crate::http::url_encode(redir),
        crate::http::url_encode(cid),
        crate::http::url_encode(&session.verifier),
    );
    let val = spotify_token_post(&form)?;
    let access_token = val
        .get("access_token")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "Missing access_token from Spotify".to_string())?
        .to_string();
    let refresh_token = val
        .get("refresh_token")
        .and_then(|v| v.as_str())
        .map(str::to_string);
    let expires_in = val
        .get("expires_in")
        .and_then(|v| v.as_u64())
        .unwrap_or(3600);
    let expires_at_unix = now_unix_secs() + expires_in.saturating_sub(30);

    let display_name = spotify_http_get(&format!("{SPOTIFY_API_BASE}/me"), Some(&access_token))
        .ok()
        .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok())
        .and_then(|me| {
            me.get("display_name")
                .or_else(|| me.get("id"))
                .and_then(|v| v.as_str())
                .map(str::to_string)
        });

    Ok(SpotifyAuthTokens {
        access_token,
        refresh_token,
        sp_dc: None,
        expires_at_unix,
        display_name,
    })
}

pub fn refresh_access_token(
    client_id: &str,
    refresh_token: &str,
) -> Result<SpotifyAuthTokens, String> {
    let cid = client_id.trim();
    let rt = refresh_token.trim();
    if cid.is_empty() || rt.is_empty() {
        return Err("Spotify Client ID and refresh_token required".to_string());
    }
    let form = format!(
        "grant_type=refresh_token&refresh_token={}&client_id={}",
        crate::http::url_encode(rt),
        crate::http::url_encode(cid),
    );
    let val = spotify_token_post(&form)?;
    let access_token = val
        .get("access_token")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "Missing refreshed access_token".to_string())?
        .to_string();
    let new_rt = val
        .get("refresh_token")
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .or_else(|| Some(rt.to_string()));
    let expires_in = val
        .get("expires_in")
        .and_then(|v| v.as_u64())
        .unwrap_or(3600);
    Ok(SpotifyAuthTokens {
        access_token,
        refresh_token: new_rt,
        sp_dc: None,
        expires_at_unix: now_unix_secs() + expires_in.saturating_sub(30),
        display_name: None,
    })
}

pub fn ensure_valid_token(cfg: &SpotifyConfig) -> Result<(String, Option<SpotifyAuthTokens>), String> {
    let now = now_unix_secs();
    if let Some(ref tok) = cfg.access_token {
        if !tok.trim().is_empty() && (cfg.expires_at_unix == 0 || now < cfg.expires_at_unix) {
            return Ok((tok.clone(), None));
        }
    }
    let mut sp_dc_err: Option<String> = None;
    if let Some(ref sp_dc) = cfg.sp_dc {
        if !sp_dc.trim().is_empty() {
            match exchange_sp_dc_for_token(sp_dc) {
                Ok(refreshed) => {
                    let tok = refreshed.access_token.clone();
                    return Ok((tok, Some(refreshed)));
                }
                Err(e) => {
                    sp_dc_err = Some(e);
                }
            }
        }
    }
    if let Some(ref rt) = cfg.refresh_token {
        if !rt.trim().is_empty() && cfg.is_configured() {
            let refreshed = refresh_access_token(&cfg.client_id, rt)?;
            let tok = refreshed.access_token.clone();
            return Ok((tok, Some(refreshed)));
        }
    }
    if let Some(err) = sp_dc_err {
        return Err(err);
    }
    Err("Spotify session expired or not connected".to_string())
}

pub fn fetch_spotify_liked_page(
    access_token: &str,
    offset: usize,
    limit: usize,
) -> Result<(Vec<SpotifyTrack>, bool), String> {
    let lim = limit.clamp(1, 50);
    let url = format!("{SPOTIFY_API_BASE}/me/tracks?limit={lim}&offset={offset}");
    let body = spotify_http_get(&url, Some(access_token))?;
    parse_spotify_saved_tracks_json(&body)
}

pub fn search_spotify_api_page(
    access_token: &str,
    query: &str,
    offset: usize,
    limit: usize,
) -> Result<(Vec<SpotifyTrack>, bool), String> {
    let lim = limit.clamp(1, 50);
    let url = format!(
        "{SPOTIFY_API_BASE}/search?q={}&type=track&limit={lim}&offset={offset}",
        crate::http::url_encode(query.trim()),
    );
    let body = spotify_http_get(&url, Some(access_token))?;
    let val: serde_json::Value =
        serde_json::from_str(&body).map_err(|e| format!("Spotify search JSON error: {e}"))?;
    let has_next = val
        .get("tracks")
        .and_then(|t| t.get("next"))
        .map(|n| !n.is_null())
        .unwrap_or(false);
    let tracks = parse_spotify_search_tracks_json(&body)?;
    Ok((tracks, has_next))
}

pub fn fetch_spotify_playlist_api_page(
    access_token: &str,
    playlist_id: &str,
    offset: usize,
    limit: usize,
) -> Result<(Vec<SpotifyTrack>, bool), String> {
    let lim = limit.clamp(1, 50);
    let url = format!(
        "{SPOTIFY_API_BASE}/playlists/{}/tracks?limit={lim}&offset={offset}",
        crate::http::url_encode(playlist_id),
    );
    let body = spotify_http_get(&url, Some(access_token))?;
    parse_spotify_saved_tracks_json(&body)
}

/// Parses `https://open.spotify.com/(intl-xx/)?(track|album|playlist|artist)/<id>` or `spotify:(...):<id>`.
pub fn parse_spotify_url_or_uri(input: &str) -> Option<(String, String)> {
    let s = input.trim();
    if let Some(rest) = s.strip_prefix("spotify:") {
        let mut parts = rest.split(':');
        let kind = parts.next()?.trim().to_ascii_lowercase();
        let id = parts.next()?.trim().to_string();
        if matches!(kind.as_str(), "track" | "album" | "playlist" | "artist") && !id.is_empty() {
            return Some((kind, id));
        }
        return None;
    }
    let after_host = s
        .strip_prefix("https://open.spotify.com/")
        .or_else(|| s.strip_prefix("http://open.spotify.com/"))?;
    let clean = after_host.split(['?', '#']).next().unwrap_or(after_host);
    let mut segs: Vec<&str> = clean.split('/').filter(|p| !p.is_empty()).collect();
    if segs.first().is_some_and(|p| p.starts_with("intl-")) {
        segs.remove(0);
    }
    if segs.len() >= 2 {
        let kind = segs[0].to_ascii_lowercase();
        let id = segs[1].trim().to_string();
        if matches!(kind.as_str(), "track" | "album" | "playlist" | "artist") && !id.is_empty() {
            return Some((kind, id));
        }
    }
    None
}

pub fn parse_spotify_embed_html(html: &str) -> Result<Vec<SpotifyTrack>, String> {
    let after_marker = html
        .split("id=\"__NEXT_DATA__\"")
        .nth(1)
        .ok_or_else(|| "Spotify embed data missing".to_string())?;
    let gt = after_marker
        .find('>')
        .ok_or_else(|| "Spotify embed script malformed".to_string())?;
    let after_gt = &after_marker[gt + 1..];
    let end = after_gt
        .find("</script>")
        .ok_or_else(|| "Spotify embed script unclosed".to_string())?;
    let json_str = &after_gt[..end];

    let val: serde_json::Value =
        serde_json::from_str(json_str).map_err(|e| format!("Spotify embed JSON error: {e}"))?;
    let entity = val
        .get("props")
        .and_then(|p| p.get("pageProps"))
        .and_then(|p| p.get("state"))
        .and_then(|s| s.get("data"))
        .and_then(|d| d.get("entity"))
        .ok_or_else(|| "Spotify embed entity missing".to_string())?;

    let cover_url = entity
        .get("coverArt")
        .and_then(|c| c.get("sources"))
        .and_then(|s| s.as_array())
        .and_then(|a| a.first())
        .and_then(|x| x.get("url"))
        .and_then(|u| u.as_str())
        .map(str::to_string);
    let ent_name = entity
        .get("name")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();

    if let Some(list) = entity.get("trackList").and_then(|t| t.as_array()) {
        let mut out = Vec::with_capacity(list.len());
        for item in list {
            let uri = item
                .get("uri")
                .and_then(|u| u.as_str())
                .unwrap_or("")
                .to_string();
            let id = uri
                .strip_prefix("spotify:track:")
                .or_else(|| item.get("uid").and_then(|u| u.as_str()))
                .unwrap_or("")
                .trim()
                .to_string();
            let title = item
                .get("title")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            if id.is_empty() || title.is_empty() {
                continue;
            }
            let artist = item
                .get("subtitle")
                .and_then(|v| v.as_str())
                .unwrap_or("Spotify")
                .trim()
                .to_string();
            let duration_secs = item
                .get("duration")
                .and_then(|d| d.as_f64())
                .map(|ms| ms / 1000.0)
                .unwrap_or(0.0);
            let explicit = item
                .get("isExplicit")
                .and_then(|b| b.as_bool())
                .unwrap_or(false);
            out.push(SpotifyTrack {
                id,
                uri,
                title,
                artist,
                album: ent_name.clone(),
                duration_secs,
                isrc: None,
                cover_url: cover_url.clone(),
                explicit,
            });
        }
        return Ok(out);
    }

    // Single-track embed entity
    let uri = entity
        .get("uri")
        .and_then(|u| u.as_str())
        .unwrap_or("")
        .to_string();
    let id = uri
        .strip_prefix("spotify:track:")
        .or_else(|| entity.get("id").and_then(|v| v.as_str()))
        .unwrap_or("")
        .trim()
        .to_string();
    let title = entity
        .get("name")
        .or_else(|| entity.get("title"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if id.is_empty() || title.is_empty() {
        return Ok(Vec::new());
    }
    let artist = entity
        .get("artists")
        .and_then(|a| a.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|x| x.get("name").and_then(|n| n.as_str()))
                .collect::<Vec<_>>()
                .join(", ")
        })
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Spotify".to_string());
    let duration_secs = entity
        .get("duration")
        .and_then(|d| d.as_f64())
        .map(|ms| ms / 1000.0)
        .unwrap_or(0.0);

    Ok(vec![SpotifyTrack {
        id,
        uri,
        title,
        artist,
        album: String::new(),
        duration_secs,
        isrc: None,
        cover_url,
        explicit: false,
    }])
}

pub fn fetch_spotify_embed_tracks(kind: &str, id: &str) -> Result<Vec<SpotifyTrack>, String> {
    let url = format!("https://open.spotify.com/embed/{kind}/{id}");
    let html = spotify_http_get(&url, None)?;
    parse_spotify_embed_html(&html)
}

pub fn resolve_spotify_audio_url(
    _track_id: &str,
    _title: &str,
    _artist: &str,
    _ytm_auth: &YtMusicAuthMode,
) -> Result<String, String> {
    Err(
        "Direct playback from Spotify servers is unavailable (Spotify audio streams are DRM-protected). Use YouTube Music, Yandex Music, Tidal, or Qobuz for direct streaming."
            .to_string(),
    )
}

pub fn prefetch_spotify_audio_url(
    _track_id: String,
    _title: String,
    _artist: String,
    _ytm_auth: YtMusicAuthMode,
) {
}

fn parse_spotify_track_obj(obj: &serde_json::Value) -> Option<SpotifyTrack> {
    let id = obj.get("id").and_then(|v| v.as_str())?.trim().to_string();
    if id.is_empty() {
        return None;
    }
    let uri = obj
        .get("uri")
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .unwrap_or_else(|| format!("spotify:track:{id}"));
    let title = obj.get("name").and_then(|v| v.as_str())?.trim().to_string();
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
        .unwrap_or_else(|| "Spotify".to_string());
    let album = obj
        .get("album")
        .and_then(|a| a.get("name"))
        .and_then(|n| n.as_str())
        .unwrap_or("")
        .to_string();
    let duration_secs = obj
        .get("duration_ms")
        .and_then(|d| d.as_f64())
        .map(|ms| ms / 1000.0)
        .unwrap_or(0.0);
    let isrc = obj
        .get("external_ids")
        .and_then(|e| e.get("isrc"))
        .and_then(|i| i.as_str())
        .map(str::to_string);
    let cover_url = obj
        .get("album")
        .and_then(|a| a.get("images"))
        .and_then(|i| i.as_array())
        .and_then(|arr| arr.first())
        .and_then(|img| img.get("url"))
        .and_then(|u| u.as_str())
        .map(str::to_string);
    let explicit = obj
        .get("explicit")
        .and_then(|b| b.as_bool())
        .unwrap_or(false);

    Some(SpotifyTrack {
        id,
        uri,
        title,
        artist,
        album,
        duration_secs,
        isrc,
        cover_url,
        explicit,
    })
}

pub fn parse_spotify_search_tracks_json(json: &str) -> Result<Vec<SpotifyTrack>, String> {
    let val: serde_json::Value =
        serde_json::from_str(json).map_err(|e| format!("Spotify search JSON error: {e}"))?;
    let items = val
        .get("tracks")
        .and_then(|t| t.get("items"))
        .and_then(|i| i.as_array())
        .ok_or_else(|| "Spotify tracks.items missing".to_string())?;
    Ok(items.iter().filter_map(parse_spotify_track_obj).collect())
}

pub fn parse_spotify_saved_tracks_json(json: &str) -> Result<(Vec<SpotifyTrack>, bool), String> {
    let val: serde_json::Value =
        serde_json::from_str(json).map_err(|e| format!("Spotify saved tracks JSON error: {e}"))?;
    let items = val
        .get("items")
        .and_then(|i| i.as_array())
        .ok_or_else(|| "Spotify saved items missing".to_string())?;
    let tracks = items
        .iter()
        .filter_map(|entry| entry.get("track").and_then(parse_spotify_track_obj))
        .collect();
    let has_next = val.get("next").map(|v| !v.is_null()).unwrap_or(false);
    Ok((tracks, has_next))
}

#[cfg(test)]
pub fn parse_spotify_playlists_json(json: &str) -> Result<Vec<SpotifyPlaylistSummary>, String> {
    let val: serde_json::Value =
        serde_json::from_str(json).map_err(|e| format!("Spotify playlists JSON error: {e}"))?;
    let items = val
        .get("items")
        .and_then(|i| i.as_array())
        .ok_or_else(|| "Spotify playlists items missing".to_string())?;
    let mut out = Vec::new();
    for item in items {
        let Some(id) = item.get("id").and_then(|v| v.as_str()) else {
            continue;
        };
        let name = item
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or("Playlist")
            .to_string();
        let owner = item
            .get("owner")
            .and_then(|o| o.get("display_name"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let track_count = item
            .get("tracks")
            .and_then(|t| t.get("total"))
            .and_then(|v| v.as_u64())
            .unwrap_or(0) as usize;
        let cover_url = item
            .get("images")
            .and_then(|i| i.as_array())
            .and_then(|arr| arr.first())
            .and_then(|img| img.get("url"))
            .and_then(|u| u.as_str())
            .map(str::to_string);
        out.push(SpotifyPlaylistSummary {
            id: id.to_string(),
            name,
            owner,
            track_count,
            cover_url,
        });
    }
    Ok(out)
}

#[cfg(test)]
pub fn parse_spotify_devices_json(json: &str) -> Result<Vec<SpotifyDevice>, String> {
    let val: serde_json::Value =
        serde_json::from_str(json).map_err(|e| format!("Spotify devices JSON error: {e}"))?;
    let arr = val
        .get("devices")
        .and_then(|d| d.as_array())
        .ok_or_else(|| "Spotify devices missing".to_string())?;
    let mut out = Vec::new();
    for d in arr {
        let Some(id) = d.get("id").and_then(|v| v.as_str()) else {
            continue;
        };
        let name = d
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or("Spotify Device")
            .to_string();
        let device_type = d
            .get("type")
            .and_then(|v| v.as_str())
            .unwrap_or("Computer")
            .to_string();
        let is_active = d.get("is_active").and_then(|v| v.as_bool()).unwrap_or(false);
        let volume_percent = d
            .get("volume_percent")
            .and_then(|v| v.as_u64())
            .map(|v| v.min(100) as u8);
        out.push(SpotifyDevice {
            id: id.to_string(),
            name,
            device_type,
            is_active,
            volume_percent,
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_rfc7636_pkce_s256_challenge_and_authorize_url() {
        let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        assert_eq!(
            pkce_code_challenge(verifier),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );

        let session = build_pkce_session("abc_client_123", DEFAULT_REDIRECT_URI);
        assert!(session.authorize_url.contains("client_id=abc_client_123"));
        assert!(session.authorize_url.contains("code_challenge_method=S256"));
        assert!(!session.verifier.is_empty());
        assert!(!session.state.is_empty());
    }

    #[test]
    fn parses_spotify_search_saved_playlists_and_devices_json() {
        let search_json = r#"{
            "tracks": {
                "items": [{
                    "id": "0u6SJZRhC1KSguPxLACkt9",
                    "uri": "spotify:track:0u6SJZRhC1KSguPxLACkt9",
                    "name": "Спокойная ночь",
                    "duration_ms": 382803,
                    "explicit": false,
                    "artists": [{ "name": "Kino" }],
                    "album": {
                        "name": "Последний герой",
                        "images": [{ "url": "https://i.scdn.co/image/abc" }]
                    },
                    "external_ids": { "isrc": "RUB421401403" }
                }]
            }
        }"#;
        let tracks = parse_spotify_search_tracks_json(search_json).expect("search json");
        assert_eq!(tracks.len(), 1);
        assert_eq!(tracks[0].title, "Спокойная ночь");
        assert_eq!(tracks[0].artist, "Kino");
        assert_eq!(tracks[0].isrc.as_deref(), Some("RUB421401403"));
        assert!((tracks[0].duration_secs - 382.803).abs() < 1e-3);

        let saved_json = format!(
            r#"{{ "items": [{{ "track": {} }}], "next": "https://api.spotify.com/v1/me/tracks?offset=50" }}"#,
            serde_json::to_string(
                &serde_json::from_str::<serde_json::Value>(search_json).unwrap()["tracks"]["items"]
                    [0]
            )
            .unwrap()
        );
        let (saved, has_next) = parse_spotify_saved_tracks_json(&saved_json).expect("saved json");
        assert_eq!(saved.len(), 1);
        assert!(has_next);

        let playlists_json = r#"{
            "items": [{
                "id": "pl_123",
                "name": "Late Night Void",
                "owner": { "display_name": "noir" },
                "tracks": { "total": 42 },
                "images": [{ "url": "https://i.scdn.co/image/pl" }]
            }]
        }"#;
        let pls = parse_spotify_playlists_json(playlists_json).expect("playlists json");
        assert_eq!(pls.len(), 1);
        assert_eq!(pls[0].track_count, 42);

        let devices_json = r#"{
            "devices": [{
                "id": "dev_1",
                "name": "VOID Desktop",
                "type": "Computer",
                "is_active": true,
                "volume_percent": 80
            }]
        }"#;
        let devs = parse_spotify_devices_json(devices_json).expect("devices json");
        assert_eq!(devs.len(), 1);
        assert!(devs[0].is_active);
        assert_eq!(devs[0].volume_percent, Some(80));
    }

    #[test]
    fn handles_spotify_virtual_paths_and_track_conversion() {
        let tr = SpotifyTrack {
            id: "0u6SJZRhC1KSguPxLACkt9".to_string(),
            uri: "spotify:track:0u6SJZRhC1KSguPxLACkt9".to_string(),
            title: "Спокойная ночь".to_string(),
            artist: "Kino".to_string(),
            album: "Последний герой".to_string(),
            duration_secs: 382.8,
            isrc: Some("RUB421401403".to_string()),
            cover_url: None,
            explicit: false,
        };
        let vp = tr.virtual_path();
        assert_eq!(is_spotify_virtual_path(&vp), Some("0u6SJZRhC1KSguPxLACkt9"));
        let model_track = tr.to_track();
        assert_eq!(model_track.codec, "Spotify");
        assert_eq!(model_track.genre, "Spotify");
    }

    #[test]
    fn parses_spotify_urls_and_embed_html() {
        assert_eq!(
            parse_spotify_url_or_uri("https://open.spotify.com/playlist/37i9dQZF1DXcBWIGoYBM5M?si=123"),
            Some(("playlist".to_string(), "37i9dQZF1DXcBWIGoYBM5M".to_string()))
        );
        assert_eq!(
            parse_spotify_url_or_uri("https://open.spotify.com/intl-ru/track/0u6SJZRhC1KSguPxLACkt9"),
            Some(("track".to_string(), "0u6SJZRhC1KSguPxLACkt9".to_string()))
        );
        assert_eq!(
            parse_spotify_url_or_uri("spotify:album:4aawyAB9vmqN3uQ7FjRGTy"),
            Some(("album".to_string(), "4aawyAB9vmqN3uQ7FjRGTy".to_string()))
        );

        let html = r#"<html><script id="__NEXT_DATA__" type="application/json">{
            "props":{"pageProps":{"state":{"data":{"entity":{
                "name":"Today's Top Hits",
                "coverArt":{"sources":[{"url":"https://i.scdn.co/image/cov"}]},
                "trackList":[{
                    "uri":"spotify:track:1o9mAOmNm3wT2NdyGV1Ard",
                    "title":"Babydoll",
                    "subtitle":"Jamie Miller",
                    "duration":178822,
                    "isExplicit":false
                }]
            }}}}}
        }</script></html>"#;
        let tracks = parse_spotify_embed_html(html).expect("valid embed");
        assert_eq!(tracks.len(), 1);
        assert_eq!(tracks[0].id, "1o9mAOmNm3wT2NdyGV1Ard");
        assert_eq!(tracks[0].title, "Babydoll");
        assert_eq!(tracks[0].artist, "Jamie Miller");
        assert_eq!(tracks[0].cover_url.as_deref(), Some("https://i.scdn.co/image/cov"));
    }

    #[test]
    fn normalizes_localhost_redirect_and_parses_sp_dc_cookie() {
        assert!(!REQUIRED_SCOPES.contains(&"streaming"));
        assert_eq!(
            normalize_redirect_uri("http://localhost:43821/callback"),
            "http://127.0.0.1:43821/callback"
        );
        assert_eq!(normalize_redirect_uri(""), DEFAULT_REDIRECT_URI);

        assert_eq!(
            clean_sp_dc_input("Cookie: foo=1; sp_dc=AQB_token_123; sp_key=xyz"),
            Some("AQB_token_123".to_string())
        );
        assert_eq!(
            clean_sp_dc_input("AQB_raw_token"),
            Some("AQB_raw_token".to_string())
        );

        let cookies = "# Netscape HTTP Cookie File\n#HttpOnly_.spotify.com\tTRUE\t/\tTRUE\t1999999999\tsp_dc\tAQD_cookie_val_77\n";
        assert_eq!(
            extract_sp_dc_from_cookies_text(cookies),
            Some("AQD_cookie_val_77".to_string())
        );
    }
}
