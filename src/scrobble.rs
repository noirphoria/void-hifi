//! Background non-blocking music scrobbler supporting ListenBrainz and Last.fm.
//!
//! Uses `crate::http` (`post_json`, `post_form`, `md5_hex`) on a single dedicated
//! worker thread with an in-memory offline retry queue (up to 200 scrobbles).

use crate::config::ScrobbleConfig;
use std::collections::VecDeque;
use std::sync::{mpsc, Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

const LISTENBRAINZ_SUBMIT_URL: &str = "https://api.listenbrainz.org/1/submit-listens";
const LASTFM_API_URL: &str = "https://ws.audioscrobbler.com/2.0/";
const MAX_RETRY_QUEUE: usize = 200;
const HTTP_TIMEOUT_SECS: u64 = 10;

#[derive(Debug, Clone, PartialEq)]
pub struct ScrobbleTrack {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration_secs: f64,
}

/// Standard Last.fm / ListenBrainz scrobble threshold:
/// track must be at least 30 seconds long, and played for at least
/// half its duration or 4 minutes (240 seconds), whichever comes first.
pub fn should_scrobble(played_secs: f64, duration_secs: f64) -> bool {
    if !played_secs.is_finite() || !duration_secs.is_finite() {
        return false;
    }
    if duration_secs < 30.0 || played_secs < 0.0 {
        return false;
    }
    let threshold = (duration_secs * 0.5).min(240.0);
    played_secs >= threshold
}

/// Computes the Last.fm API v2.0 `api_sig` MD5 signature.
///
/// Sorts all parameters (excluding `format` and `callback`) alphabetically by key,
/// concatenates `key + value` verbatim (unencoded), appends `api_secret`,
/// and returns the lowercase hex MD5 digest.
pub fn sign_lastfm_params(params: &[(&str, &str)], api_secret: &str) -> String {
    let mut sorted: Vec<(&str, &str)> = params
        .iter()
        .copied()
        .filter(|(k, _)| *k != "format" && *k != "callback")
        .collect();
    sorted.sort_by(|a, b| a.0.cmp(b.0));

    let mut sig_input = String::new();
    for (k, v) in sorted {
        sig_input.push_str(k);
        sig_input.push_str(v);
    }
    sig_input.push_str(api_secret);
    crate::http::md5_hex(sig_input.as_bytes())
}

fn build_listenbrainz_metadata(track: &ScrobbleTrack) -> serde_json::Value {
    let mut additional_info = serde_json::json!({
        "media_player": "VOID Hi-Fi",
    });
    if track.duration_secs.is_finite() && track.duration_secs > 0.0 {
        additional_info["duration_ms"] =
            serde_json::json!((track.duration_secs * 1000.0).round() as u64);
    }

    let mut meta = serde_json::json!({
        "artist_name": track.artist.trim(),
        "track_name": track.title.trim(),
        "additional_info": additional_info,
    });
    let album = track.album.trim();
    if !album.is_empty() {
        meta["release_name"] = serde_json::json!(album);
    }
    meta
}

pub fn build_listenbrainz_now_playing_json(track: &ScrobbleTrack) -> String {
    serde_json::json!({
        "listen_type": "playing_now",
        "payload": [
            {
                "track_metadata": build_listenbrainz_metadata(track),
            }
        ],
    })
    .to_string()
}

pub fn build_listenbrainz_scrobble_json(track: &ScrobbleTrack, listened_at: u64) -> String {
    serde_json::json!({
        "listen_type": "single",
        "payload": [
            {
                "listened_at": listened_at,
                "track_metadata": build_listenbrainz_metadata(track),
            }
        ],
    })
    .to_string()
}

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[derive(Debug, Clone)]
struct PendingScrobble {
    track: ScrobbleTrack,
    listened_at: u64,
    need_lastfm: bool,
    need_listenbrainz: bool,
}

fn enqueue_pending(queue: &mut VecDeque<PendingScrobble>, item: PendingScrobble) {
    while queue.len() >= MAX_RETRY_QUEUE {
        queue.pop_front();
    }
    queue.push_back(item);
}

#[derive(Debug, Clone, Default)]
struct ScrobblerStatusState {
    lastfm_ready: bool,
    listenbrainz_ready: bool,
    submitted_count: u64,
    pending_count: usize,
    last_error: Option<String>,
}

enum ScrobbleCommand {
    Reconfigure(ScrobbleConfig),
    NowPlaying(ScrobbleTrack),
    SubmitScrobble {
        track: ScrobbleTrack,
        listened_at: u64,
    },
    Shutdown,
}

pub struct Scrobbler {
    tx: mpsc::Sender<ScrobbleCommand>,
    state: Arc<Mutex<ScrobblerStatusState>>,
}

impl Scrobbler {
    pub fn new(config: ScrobbleConfig) -> Self {
        let initial = ScrobblerStatusState {
            lastfm_ready: config.lastfm_ready(),
            listenbrainz_ready: config.listenbrainz_ready(),
            submitted_count: 0,
            pending_count: 0,
            last_error: None,
        };
        let state = Arc::new(Mutex::new(initial));
        let worker_state = Arc::clone(&state);
        let (tx, rx) = mpsc::channel::<ScrobbleCommand>();

        let _ = std::thread::Builder::new()
            .name("void-scrobbler".to_string())
            .spawn(move || run_scrobbler_worker(rx, worker_state, config));

        Self { tx, state }
    }

    pub fn reconfigure(&self, config: ScrobbleConfig) {
        if let Ok(mut g) = self.state.lock() {
            g.lastfm_ready = config.lastfm_ready();
            g.listenbrainz_ready = config.listenbrainz_ready();
        }
        let _ = self.tx.send(ScrobbleCommand::Reconfigure(config));
    }

    pub fn notify_now_playing(&self, track: ScrobbleTrack) {
        if track.title.trim().is_empty() || track.artist.trim().is_empty() {
            return;
        }
        let _ = self.tx.send(ScrobbleCommand::NowPlaying(track));
    }

    pub fn submit_scrobble(&self, track: ScrobbleTrack, listened_at_unix: u64) {
        if track.title.trim().is_empty() || track.artist.trim().is_empty() {
            return;
        }
        let ts = if listened_at_unix == 0 {
            now_unix_secs()
        } else {
            listened_at_unix
        };
        let _ = self.tx.send(ScrobbleCommand::SubmitScrobble {
            track,
            listened_at: ts,
        });
    }

    pub fn pending_count(&self) -> usize {
        self.state.lock().map(|g| g.pending_count).unwrap_or(0)
    }

    pub fn status_summary(&self) -> String {
        let Ok(g) = self.state.lock() else {
            return "Unavailable".to_string();
        };
        let mut services = Vec::new();
        if g.lastfm_ready {
            services.push("Last.fm");
        }
        if g.listenbrainz_ready {
            services.push("ListenBrainz");
        }
        if services.is_empty() {
            return "Disabled".to_string();
        }

        let mut parts = vec![services.join(" + ")];
        if g.submitted_count > 0 {
            parts.push(format!("{} scrobbled", g.submitted_count));
        }
        if g.pending_count > 0 {
            parts.push(format!("{} queued", g.pending_count));
        }
        if let Some(ref err) = g.last_error {
            parts.push(format!("last error: {err}"));
        }
        parts.join(" • ")
    }
}

impl Drop for Scrobbler {
    fn drop(&mut self) {
        let _ = self.tx.send(ScrobbleCommand::Shutdown);
    }
}

fn send_listenbrainz(token: &str, json_body: &str) -> Result<(), String> {
    let auth = format!("Token {}", token.trim());
    let resp = crate::http::post_json(
        LISTENBRAINZ_SUBMIT_URL,
        &[("Authorization", auth.as_str())],
        json_body,
        HTTP_TIMEOUT_SECS,
    )?;
    if resp.is_success() {
        Ok(())
    } else {
        Err(format!("ListenBrainz HTTP {}", resp.status))
    }
}

fn send_lastfm_signed(
    cfg: &ScrobbleConfig,
    base_params: &[(&str, &str)],
) -> Result<(), String> {
    let api_key = cfg.lastfm_api_key.trim();
    let api_secret = cfg.lastfm_api_secret.trim();
    let sk = cfg.lastfm_session_key.trim();

    let mut sign_params: Vec<(&str, &str)> = Vec::with_capacity(base_params.len() + 2);
    sign_params.extend_from_slice(base_params);
    sign_params.push(("api_key", api_key));
    sign_params.push(("sk", sk));

    let sig = sign_lastfm_params(&sign_params, api_secret);
    let mut form_fields: Vec<(&str, &str)> = Vec::with_capacity(sign_params.len() + 2);
    form_fields.extend_from_slice(&sign_params);
    form_fields.push(("api_sig", sig.as_str()));
    form_fields.push(("format", "json"));

    let resp = crate::http::post_form(LASTFM_API_URL, &[], &form_fields, HTTP_TIMEOUT_SECS)?;
    if !resp.is_success() {
        return Err(format!("Last.fm HTTP {}", resp.status));
    }
    if let Ok(val) = serde_json::from_slice::<serde_json::Value>(&resp.body) {
        if let Some(code) = val.get("error").and_then(|v| v.as_i64()) {
            let msg = val
                .get("message")
                .and_then(|v| v.as_str())
                .unwrap_or("API error");
            return Err(format!("Last.fm error {code}: {msg}"));
        }
    }
    Ok(())
}

fn send_lastfm_now_playing(cfg: &ScrobbleConfig, track: &ScrobbleTrack) -> Result<(), String> {
    let artist = track.artist.trim();
    let title = track.title.trim();
    let album = track.album.trim();
    let dur_str = if track.duration_secs.is_finite() && track.duration_secs > 0.0 {
        Some((track.duration_secs.round() as u64).to_string())
    } else {
        None
    };

    let mut params: Vec<(&str, &str)> = vec![
        ("method", "track.updateNowPlaying"),
        ("artist", artist),
        ("track", title),
    ];
    if !album.is_empty() {
        params.push(("album", album));
    }
    if let Some(ref d) = dur_str {
        params.push(("duration", d.as_str()));
    }
    send_lastfm_signed(cfg, &params)
}

fn send_lastfm_scrobble(
    cfg: &ScrobbleConfig,
    track: &ScrobbleTrack,
    listened_at: u64,
) -> Result<(), String> {
    let artist = track.artist.trim();
    let title = track.title.trim();
    let album = track.album.trim();
    let ts_str = listened_at.to_string();
    let dur_str = if track.duration_secs.is_finite() && track.duration_secs > 0.0 {
        Some((track.duration_secs.round() as u64).to_string())
    } else {
        None
    };

    let mut params: Vec<(&str, &str)> = vec![
        ("method", "track.scrobble"),
        ("artist", artist),
        ("track", title),
        ("timestamp", ts_str.as_str()),
    ];
    if !album.is_empty() {
        params.push(("album", album));
    }
    if let Some(ref d) = dur_str {
        params.push(("duration", d.as_str()));
    }
    send_lastfm_signed(cfg, &params)
}

fn run_scrobbler_worker(
    rx: mpsc::Receiver<ScrobbleCommand>,
    state: Arc<Mutex<ScrobblerStatusState>>,
    mut config: ScrobbleConfig,
) {
    let mut retry_queue: VecDeque<PendingScrobble> = VecDeque::new();

    while let Ok(cmd) = rx.recv() {
        match cmd {
            ScrobbleCommand::Shutdown => break,
            ScrobbleCommand::Reconfigure(new_cfg) => {
                config = new_cfg;
                if let Ok(mut g) = state.lock() {
                    g.lastfm_ready = config.lastfm_ready();
                    g.listenbrainz_ready = config.listenbrainz_ready();
                    if !config.any_active() {
                        g.last_error = None;
                    }
                }
            }
            ScrobbleCommand::NowPlaying(track) => {
                let mut last_err: Option<String> = None;
                if config.listenbrainz_ready() {
                    let body = build_listenbrainz_now_playing_json(&track);
                    if let Err(e) = send_listenbrainz(&config.listenbrainz_token, &body) {
                        last_err = Some(e);
                    }
                }
                if config.lastfm_ready() {
                    if let Err(e) = send_lastfm_now_playing(&config, &track) {
                        last_err = Some(e);
                    }
                }
                if let Ok(mut g) = state.lock() {
                    g.last_error = last_err;
                }
            }
            ScrobbleCommand::SubmitScrobble { track, listened_at } => {
                let mut lfm_ok_this_round = config.lastfm_ready();
                let mut lb_ok_this_round = config.listenbrainz_ready();
                let mut last_err: Option<String> = None;
                let mut newly_submitted: u64 = 0;

                // 1. Retry any previously queued offline scrobbles first.
                let pending_count = retry_queue.len();
                for _ in 0..pending_count {
                    let Some(mut item) = retry_queue.pop_front() else {
                        break;
                    };
                    if item.need_listenbrainz && lb_ok_this_round {
                        let body =
                            build_listenbrainz_scrobble_json(&item.track, item.listened_at);
                        match send_listenbrainz(&config.listenbrainz_token, &body) {
                            Ok(()) => item.need_listenbrainz = false,
                            Err(e) => {
                                lb_ok_this_round = false;
                                last_err = Some(e);
                            }
                        }
                    } else if !config.listenbrainz_ready() {
                        item.need_listenbrainz = false;
                    }

                    if item.need_lastfm && lfm_ok_this_round {
                        match send_lastfm_scrobble(&config, &item.track, item.listened_at) {
                            Ok(()) => item.need_lastfm = false,
                            Err(e) => {
                                lfm_ok_this_round = false;
                                last_err = Some(e);
                            }
                        }
                    } else if !config.lastfm_ready() {
                        item.need_lastfm = false;
                    }

                    if item.need_lastfm || item.need_listenbrainz {
                        enqueue_pending(&mut retry_queue, item);
                    } else {
                        newly_submitted += 1;
                    }
                }

                // 2. Submit the new scrobble.
                let mut need_lb = config.listenbrainz_ready();
                let mut need_lfm = config.lastfm_ready();
                if need_lb || need_lfm {
                    if need_lb && lb_ok_this_round {
                        let body = build_listenbrainz_scrobble_json(&track, listened_at);
                        match send_listenbrainz(&config.listenbrainz_token, &body) {
                            Ok(()) => need_lb = false,
                            Err(e) => {
                                last_err = Some(e);
                            }
                        }
                    }
                    if need_lfm && lfm_ok_this_round {
                        match send_lastfm_scrobble(&config, &track, listened_at) {
                            Ok(()) => need_lfm = false,
                            Err(e) => {
                                last_err = Some(e);
                            }
                        }
                    }

                    if need_lb || need_lfm {
                        enqueue_pending(
                            &mut retry_queue,
                            PendingScrobble {
                                track,
                                listened_at,
                                need_lastfm: need_lfm,
                                need_listenbrainz: need_lb,
                            },
                        );
                    } else {
                        newly_submitted += 1;
                    }
                }

                if let Ok(mut g) = state.lock() {
                    g.submitted_count += newly_submitted;
                    g.pending_count = retry_queue.len();
                    g.last_error = last_err;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn should_scrobble_enforces_duration_and_play_thresholds() {
        // Tracks shorter than 30s are never scrobbled.
        assert!(!should_scrobble(29.0, 29.0));
        assert!(!should_scrobble(100.0, 29.9));

        // 30s track requires at least 15s played.
        assert!(!should_scrobble(14.9, 30.0));
        assert!(should_scrobble(15.0, 30.0));

        // 3-minute (180s) track requires 90s played.
        assert!(!should_scrobble(89.9, 180.0));
        assert!(should_scrobble(90.0, 180.0));

        // Long 10-minute (600s) track caps threshold at 240s (4 minutes).
        assert!(!should_scrobble(239.9, 600.0));
        assert!(should_scrobble(240.0, 600.0));

        // Non-finite or negative values rejected.
        assert!(!should_scrobble(f64::NAN, 200.0));
        assert!(!should_scrobble(100.0, f64::INFINITY));
        assert!(!should_scrobble(-5.0, 200.0));
    }

    #[test]
    fn lastfm_api_sig_sorts_params_skips_format_and_hashes_with_secret() {
        let params = [
            ("track", "Paranoid Android"),
            ("method", "track.scrobble"),
            ("format", "json"),
            ("callback", "ignored"),
            ("artist", "Radiohead"),
            ("api_key", "testkey"),
            ("sk", "sess123"),
            ("timestamp", "1700000000"),
        ];
        let sig = sign_lastfm_params(&params, "mysecret");
        let expected_raw = "api_keytestkeyartistRadioheadmethodtrack.scrobblesksess123timestamp1700000000trackParanoid Androidmysecret";
        assert_eq!(sig, crate::http::md5_hex(expected_raw.as_bytes()));
        assert_eq!(sig.len(), 32);
    }

    #[test]
    fn listenbrainz_payloads_match_submit_listens_schema() {
        let track = ScrobbleTrack {
            title: "Weird Fishes/Arpeggi".to_string(),
            artist: "Radiohead".to_string(),
            album: "In Rainbows".to_string(),
            duration_secs: 318.2,
        };

        let np_json = build_listenbrainz_now_playing_json(&track);
        let np: serde_json::Value = serde_json::from_str(&np_json).expect("valid now_playing json");
        assert_eq!(np["listen_type"], "playing_now");
        assert_eq!(np["payload"][0]["track_metadata"]["artist_name"], "Radiohead");
        assert_eq!(
            np["payload"][0]["track_metadata"]["track_name"],
            "Weird Fishes/Arpeggi"
        );
        assert_eq!(
            np["payload"][0]["track_metadata"]["release_name"],
            "In Rainbows"
        );
        assert_eq!(
            np["payload"][0]["track_metadata"]["additional_info"]["duration_ms"],
            318200
        );
        assert!(np["payload"][0].get("listened_at").is_none());

        let sc_json = build_listenbrainz_scrobble_json(&track, 1_700_000_123);
        let sc: serde_json::Value = serde_json::from_str(&sc_json).expect("valid scrobble json");
        assert_eq!(sc["listen_type"], "single");
        assert_eq!(sc["payload"][0]["listened_at"], 1_700_000_123);

        // Empty album should be omitted from track_metadata.
        let no_album = ScrobbleTrack {
            album: "   ".to_string(),
            ..track
        };
        let na: serde_json::Value =
            serde_json::from_str(&build_listenbrainz_now_playing_json(&no_album)).unwrap();
        assert!(na["payload"][0]["track_metadata"].get("release_name").is_none());
    }

    #[test]
    fn offline_retry_queue_caps_at_max_limit() {
        let mut queue = VecDeque::new();
        for i in 0..(MAX_RETRY_QUEUE + 15) {
            enqueue_pending(
                &mut queue,
                PendingScrobble {
                    track: ScrobbleTrack {
                        title: format!("Track {i}"),
                        artist: "Artist".to_string(),
                        album: String::new(),
                        duration_secs: 180.0,
                    },
                    listened_at: i as u64,
                    need_lastfm: true,
                    need_listenbrainz: false,
                },
            );
        }
        assert_eq!(queue.len(), MAX_RETRY_QUEUE);
        assert_eq!(queue.front().unwrap().listened_at, 15);
        assert_eq!(queue.back().unwrap().listened_at, (MAX_RETRY_QUEUE + 14) as u64);
    }
}
