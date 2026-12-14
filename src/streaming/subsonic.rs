//! OpenSubsonic / Navidrome / Jellyfin-Subsonic streaming client.
//!
//! Uses salted MD5 token authentication (`u`, `t=md5(password+salt)`, `s=salt`,
//! `v=1.16.1`, `c=VOID-HiFi`, `f=json`) over `crate::http`.

use crate::config::SubsonicConfig;
use crate::models::Track;
use rand::Rng;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

const SUBSONIC_API_VERSION: &str = "1.16.1";
const SUBSONIC_CLIENT_NAME: &str = "VOID-HiFi";
const SUBSONIC_TIMEOUT_SECS: u64 = 12;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubsonicTrack {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration_secs: u64,
    pub bit_rate: Option<u32>,
    pub suffix: String,
    pub cover_art_id: Option<String>,
    pub size_bytes: u64,
    pub track_num: Option<u32>,
    pub year: Option<u32>,
    pub genre: String,
}

impl SubsonicTrack {
    pub fn is_lossless(&self) -> bool {
        matches!(
            self.suffix.trim().to_ascii_lowercase().as_str(),
            "flac" | "alac" | "wav" | "wave" | "aiff" | "aif" | "ape" | "wv" | "dsf" | "dff" | "pcm"
        )
    }

    pub fn to_void_track(&self) -> Track {
        let codec = if self.suffix.trim().is_empty() {
            "Subsonic".to_string()
        } else {
            self.suffix.trim().to_ascii_uppercase()
        };
        let mut t = Track {
            path: PathBuf::from(format!("subsonic://{}", self.id)),
            title: self.title.clone(),
            artist: self.artist.clone(),
            artists: Vec::new(),
            album: self.album.clone(),
            genre: self.genre.clone(),
            duration_secs: self.duration_secs as f64,
            sample_rate: None,
            bit_depth: None,
            channels: Some(2),
            bitrate_kbps: self.bit_rate,
            codec,
            is_lossless: self.is_lossless(),
            has_lrc: false,
            file_size: self.size_bytes,
            file_mtime_secs: 0,
            search_blob: String::new(),
        };
        t.normalize_artists();
        t
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SubsonicServerStatus {
    pub connected: bool,
    pub server_type: String,
    pub server_version: String,
    pub api_version: String,
    pub is_open_subsonic: bool,
    pub message: String,
}

pub fn normalize_server_url(raw: &str) -> String {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return String::new();
    }
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        trimmed.to_string()
    } else if trimmed.starts_with("localhost")
        || trimmed.starts_with("127.")
        || trimmed.starts_with("192.168.")
        || trimmed.starts_with("10.")
        || trimmed.starts_with("[::1]")
    {
        format!("http://{trimmed}")
    } else {
        format!("https://{trimmed}")
    }
}

pub fn generate_salt() -> String {
    let mut rng = rand::thread_rng();
    let mut bytes = [0u8; 6];
    rng.fill(&mut bytes);
    let mut out = String::with_capacity(12);
    for b in bytes {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

pub fn build_auth_query_with_salt(cfg: &SubsonicConfig, salt: &str) -> String {
    let mut token_input = String::with_capacity(cfg.password.len() + salt.len());
    token_input.push_str(&cfg.password);
    token_input.push_str(salt);
    let token = crate::http::md5_hex(token_input.as_bytes());
    format!(
        "u={}&t={}&s={}&v={}&c={}&f=json",
        crate::http::url_encode(cfg.username.trim()),
        token,
        crate::http::url_encode(salt),
        SUBSONIC_API_VERSION,
        SUBSONIC_CLIENT_NAME
    )
}

pub fn build_auth_query(cfg: &SubsonicConfig) -> String {
    let salt = generate_salt();
    build_auth_query_with_salt(cfg, &salt)
}

pub fn stream_url_with_salt(cfg: &SubsonicConfig, song_id: &str, salt: &str) -> String {
    let base = normalize_server_url(&cfg.server_url);
    if base.is_empty() || song_id.trim().is_empty() {
        return String::new();
    }
    format!(
        "{base}/rest/stream.view?id={}&{}",
        crate::http::url_encode(song_id.trim()),
        build_auth_query_with_salt(cfg, salt)
    )
}

#[allow(dead_code)]
pub fn stream_url(cfg: &SubsonicConfig, song_id: &str) -> String {
    let salt = generate_salt();
    stream_url_with_salt(cfg, song_id, &salt)
}

pub fn cover_art_url_with_salt(
    cfg: &SubsonicConfig,
    cover_id: &str,
    size: u32,
    salt: &str,
) -> String {
    let base = normalize_server_url(&cfg.server_url);
    if base.is_empty() || cover_id.trim().is_empty() {
        return String::new();
    }
    if size > 0 {
        format!(
            "{base}/rest/getCoverArt.view?id={}&size={size}&{}",
            crate::http::url_encode(cover_id.trim()),
            build_auth_query_with_salt(cfg, salt)
        )
    } else {
        format!(
            "{base}/rest/getCoverArt.view?id={}&{}",
            crate::http::url_encode(cover_id.trim()),
            build_auth_query_with_salt(cfg, salt)
        )
    }
}

#[allow(dead_code)]
pub fn cover_art_url(cfg: &SubsonicConfig, cover_id: &str, size: u32) -> String {
    let salt = generate_salt();
    cover_art_url_with_salt(cfg, cover_id, size, &salt)
}

pub fn parse_subsonic_response(body: &str) -> Result<serde_json::Value, String> {
    let root: serde_json::Value =
        serde_json::from_str(body).map_err(|e| format!("Invalid Subsonic JSON: {e}"))?;
    let inner = root
        .get("subsonic-response")
        .ok_or_else(|| "Missing subsonic-response envelope".to_string())?;
    let status = inner.get("status").and_then(|v| v.as_str()).unwrap_or("");
    if status != "ok" {
        let code = inner
            .get("error")
            .and_then(|e| e.get("code"))
            .and_then(|c| c.as_i64())
            .unwrap_or(0);
        let msg = inner
            .get("error")
            .and_then(|e| e.get("message"))
            .and_then(|m| m.as_str())
            .unwrap_or("Unknown Subsonic server error");
        return Err(format!("Subsonic error {code}: {msg}"));
    }
    Ok(inner.clone())
}

pub fn parse_ping_status(body: &str) -> Result<SubsonicServerStatus, String> {
    let resp = parse_subsonic_response(body)?;
    let server_type = resp
        .get("type")
        .and_then(|v| v.as_str())
        .unwrap_or("Subsonic")
        .trim()
        .to_string();
    let server_version = resp
        .get("serverVersion")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let api_version = resp
        .get("version")
        .and_then(|v| v.as_str())
        .unwrap_or(SUBSONIC_API_VERSION)
        .trim()
        .to_string();
    let is_open_subsonic = resp
        .get("openSubsonic")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);

    let message = if !server_version.is_empty() {
        format!("{server_type} {server_version} (API {api_version})")
    } else {
        format!("{server_type} (API {api_version})")
    };

    Ok(SubsonicServerStatus {
        connected: true,
        server_type,
        server_version,
        api_version,
        is_open_subsonic,
        message,
    })
}

pub fn parse_song_list(songs: &[serde_json::Value]) -> Vec<SubsonicTrack> {
    let mut out = Vec::with_capacity(songs.len());
    for item in songs {
        let Some(id) = item
            .get("id")
            .and_then(|v| v.as_str().map(str::to_string).or_else(|| v.as_i64().map(|n| n.to_string())))
            .filter(|s| !s.trim().is_empty())
        else {
            continue;
        };
        let title = item
            .get("title")
            .and_then(|v| v.as_str())
            .unwrap_or("Unknown Title")
            .trim()
            .to_string();
        let artist = item
            .get("artist")
            .and_then(|v| v.as_str())
            .unwrap_or("Unknown Artist")
            .trim()
            .to_string();
        let album = item
            .get("album")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        let duration_secs = item
            .get("duration")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        let bit_rate = item
            .get("bitRate")
            .and_then(|v| v.as_u64())
            .and_then(|v| if v > 0 { u32::try_from(v).ok() } else { None });
        let suffix = item
            .get("suffix")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        let cover_art_id = item
            .get("coverArt")
            .and_then(|v| v.as_str().map(str::to_string).or_else(|| v.as_i64().map(|n| n.to_string())))
            .filter(|s| !s.trim().is_empty());
        let size_bytes = item.get("size").and_then(|v| v.as_u64()).unwrap_or(0);
        let track_num = item
            .get("track")
            .and_then(|v| v.as_u64())
            .and_then(|v| if v > 0 { u32::try_from(v).ok() } else { None });
        let year = item
            .get("year")
            .and_then(|v| v.as_u64())
            .and_then(|v| if v > 0 { u32::try_from(v).ok() } else { None });
        let genre = item
            .get("genre")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();

        out.push(SubsonicTrack {
            id,
            title,
            artist,
            album,
            duration_secs,
            bit_rate,
            suffix,
            cover_art_id,
            size_bytes,
            track_num,
            year,
            genre,
        });
    }
    out
}

fn ensure_configured(cfg: &SubsonicConfig) -> Result<String, String> {
    if !cfg.is_configured() {
        return Err("Subsonic server URL, username, and password are required".to_string());
    }
    let base = normalize_server_url(&cfg.server_url);
    if base.is_empty() {
        return Err("Subsonic server URL is empty".to_string());
    }
    Ok(base)
}

fn get_subsonic_endpoint(cfg: &SubsonicConfig, endpoint: &str, extra_query: &str) -> Result<String, String> {
    let base = ensure_configured(cfg)?;
    let auth = build_auth_query(cfg);
    let url = if extra_query.is_empty() {
        format!("{base}/rest/{endpoint}?{auth}")
    } else {
        format!("{base}/rest/{endpoint}?{extra_query}&{auth}")
    };
    let resp = crate::http::get(&url, &[("Accept", "application/json")], SUBSONIC_TIMEOUT_SECS)?;
    if !resp.is_success() {
        return Err(format!("Subsonic HTTP {}", resp.status));
    }
    Ok(resp.text())
}

pub fn ping_status(cfg: &SubsonicConfig) -> Result<SubsonicServerStatus, String> {
    let body = get_subsonic_endpoint(cfg, "ping.view", "")?;
    parse_ping_status(&body)
}

pub fn ping(cfg: &SubsonicConfig) -> Result<String, String> {
    ping_status(cfg).map(|st| st.message)
}

#[allow(dead_code)]
pub fn search(
    cfg: &SubsonicConfig,
    query: &str,
    limit: usize,
) -> Result<Vec<SubsonicTrack>, String> {
    let song_count = limit.clamp(1, 500);
    let extra = format!(
        "query={}&songCount={song_count}&artistCount=0&albumCount=0",
        crate::http::url_encode(query.trim())
    );
    let body = get_subsonic_endpoint(cfg, "search3.view", &extra)?;
    let resp = parse_subsonic_response(&body)?;
    let songs = resp
        .get("searchResult3")
        .and_then(|r| r.get("song"))
        .and_then(|s| s.as_array())
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    Ok(parse_song_list(songs))
}

#[allow(dead_code)]
pub fn get_random_songs(cfg: &SubsonicConfig, count: usize) -> Result<Vec<SubsonicTrack>, String> {
    let size = count.clamp(1, 500);
    let extra = format!("size={size}");
    let body = get_subsonic_endpoint(cfg, "getRandomSongs.view", &extra)?;
    let resp = parse_subsonic_response(&body)?;
    let songs = resp
        .get("randomSongs")
        .and_then(|r| r.get("song"))
        .and_then(|s| s.as_array())
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    Ok(parse_song_list(songs))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_cfg() -> SubsonicConfig {
        SubsonicConfig {
            enabled: true,
            server_url: "https://music.example.com/navidrome/".to_string(),
            username: "john doe".to_string(),
            password: "secret".to_string(),
            server_name: "Home".to_string(),
        }
    }

    #[test]
    fn auth_query_uses_salted_md5_token_and_expected_params() {
        let cfg = sample_cfg();
        let salt = "c19b2d";
        let q = build_auth_query_with_salt(&cfg, salt);
        let expected_token = crate::http::md5_hex(b"secretc19b2d");
        assert_eq!(
            q,
            format!("u=john%20doe&t={expected_token}&s=c19b2d&v=1.16.1&c=VOID-HiFi&f=json")
        );
    }

    #[test]
    fn stream_and_cover_art_urls_format_cleanly() {
        let cfg = sample_cfg();
        let salt = "abcdef123456";
        let s_url = stream_url_with_salt(&cfg, "song/42", salt);
        assert!(s_url.starts_with(
            "https://music.example.com/navidrome/rest/stream.view?id=song%2F42&u=john%20doe&"
        ));
        assert!(s_url.ends_with("&v=1.16.1&c=VOID-HiFi&f=json"));

        let c_url = cover_art_url_with_salt(&cfg, "al-99", 512, salt);
        assert!(c_url.starts_with(
            "https://music.example.com/navidrome/rest/getCoverArt.view?id=al-99&size=512&u=john%20doe&"
        ));

        let c_url_no_size = cover_art_url_with_salt(&cfg, "al-99", 0, salt);
        assert!(!c_url_no_size.contains("size="));
    }

    #[test]
    fn parses_opensubsonic_ping_search_and_errors() {
        let ping_json = r#"{
            "subsonic-response": {
                "status": "ok",
                "version": "1.16.1",
                "type": "navidrome",
                "serverVersion": "0.53.3",
                "openSubsonic": true
            }
        }"#;
        let st = parse_ping_status(ping_json).expect("valid ping");
        assert!(st.connected);
        assert!(st.is_open_subsonic);
        assert_eq!(st.server_type, "navidrome");
        assert_eq!(st.message, "navidrome 0.53.3 (API 1.16.1)");

        let search_json = r#"{
            "subsonic-response": {
                "status": "ok",
                "version": "1.16.1",
                "searchResult3": {
                    "song": [
                        {
                            "id": "tr-101",
                            "title": "Nude",
                            "artist": "Radiohead",
                            "album": "In Rainbows",
                            "duration": 255,
                            "bitRate": 942,
                            "suffix": "flac",
                            "coverArt": "mf-101",
                            "size": 28451234,
                            "track": 3,
                            "year": 2007,
                            "genre": "Alternative Rock"
                        }
                    ]
                }
            }
        }"#;
        let resp = parse_subsonic_response(search_json).expect("valid search3");
        let list = parse_song_list(resp["searchResult3"]["song"].as_array().unwrap());
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].id, "tr-101");
        assert_eq!(list[0].bit_rate, Some(942));
        assert_eq!(list[0].cover_art_id.as_deref(), Some("mf-101"));
        assert!(list[0].is_lossless());

        let void_track = list[0].to_void_track();
        assert_eq!(void_track.path, PathBuf::from("subsonic://tr-101"));
        assert!(void_track.is_lossless);
        assert_eq!(void_track.codec, "FLAC");

        let err_json = r#"{
            "subsonic-response": {
                "status": "failed",
                "version": "1.16.1",
                "error": { "code": 40, "message": "Wrong username or password" }
            }
        }"#;
        let err = parse_subsonic_response(err_json).expect_err("should fail");
        assert!(err.contains("40"));
        assert!(err.contains("Wrong username or password"));
    }
}
