use std::collections::HashMap;
use std::io::{Read, Write};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const VOID_DISCORD_APP_ID: &str = "1577338462917623969";
pub const VOID_REPO_URL: &str = "https://github.com/noirphoria/void-hifi";

const OP_HANDSHAKE: u32 = 0;
const OP_FRAME: u32 = 1;
const OP_PING: u32 = 3;
const OP_PONG: u32 = 4;

#[allow(dead_code)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiscordRpcStatus {
    Disabled,
    NeedsClientId,
    Disconnected,
    Connected,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DiscordTrackPresence {
    pub track_key: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub source_badge: String,
    pub cover_url: Option<String>,
    pub track_web_url: Option<String>,
    pub position_secs: f64,
    pub duration_secs: f64,
    pub is_playing: bool,
}

enum RpcCommand {
    Reconfigure { enabled: bool, client_id: String },
    UpdatePresence(Option<DiscordTrackPresence>),
    Shutdown,
}

pub struct DiscordRpcClient {
    tx: mpsc::Sender<RpcCommand>,
    #[allow(dead_code)]
    status: Arc<Mutex<DiscordRpcStatus>>,
}

impl DiscordRpcClient {
    pub fn new(enabled: bool, client_id: String) -> Self {
        let init_status = initial_status(enabled, &client_id);
        let status = Arc::new(Mutex::new(init_status));
        let status_bg = Arc::clone(&status);
        let (tx, rx) = mpsc::channel::<RpcCommand>();

        std::thread::Builder::new()
            .name("void-discord-rpc".to_string())
            .spawn(move || {
                run_discord_rpc_worker(rx, status_bg, enabled, client_id);
            })
            .ok();

        Self { tx, status }
    }

    #[allow(dead_code)]
    pub fn reconfigure(&self, enabled: bool, client_id: String) {
        let _ = self.tx.send(RpcCommand::Reconfigure { enabled, client_id });
    }

    pub fn update_presence(&self, presence: Option<DiscordTrackPresence>) {
        let _ = self.tx.send(RpcCommand::UpdatePresence(presence));
    }

    #[allow(dead_code)]
    pub fn status(&self) -> DiscordRpcStatus {
        self.status
            .lock()
            .map(|g| g.clone())
            .unwrap_or(DiscordRpcStatus::Disconnected)
    }
}

impl Drop for DiscordRpcClient {
    fn drop(&mut self) {
        let _ = self.tx.send(RpcCommand::Shutdown);
    }
}

fn initial_status(enabled: bool, client_id: &str) -> DiscordRpcStatus {
    if !enabled {
        DiscordRpcStatus::Disabled
    } else if client_id.trim().is_empty() {
        DiscordRpcStatus::NeedsClientId
    } else {
        DiscordRpcStatus::Disconnected
    }
}

pub fn encode_ipc_frame(opcode: u32, payload: &str) -> Vec<u8> {
    let bytes = payload.as_bytes();
    let len = bytes.len() as u32;
    let mut out = Vec::with_capacity(8 + bytes.len());
    out.extend_from_slice(&opcode.to_le_bytes());
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(bytes);
    out
}

pub fn decode_ipc_header(hdr: [u8; 8]) -> (u32, u32) {
    let op = u32::from_le_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]);
    let len = u32::from_le_bytes([hdr[4], hdr[5], hdr[6], hdr[7]]);
    (op, len)
}

fn clamp_discord_field(s: &str, max_chars: usize) -> String {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return "VOID Hi-Fi".to_string();
    }
    let count = trimmed.chars().count();
    if count == 1 {
        return format!("{trimmed} ");
    }
    if count <= max_chars {
        trimmed.to_string()
    } else {
        let mut out: String = trimmed.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

pub fn build_set_activity_json(
    presence: Option<&DiscordTrackPresence>,
    pid: u32,
    nonce: u64,
    now_unix: u64,
    resolved_cover_url: Option<&str>,
) -> String {
    let activity = match presence {
        None => serde_json::Value::Null,
        Some(p) => {
            let details = clamp_discord_field(&p.title, 128);
            let badge = p.source_badge.trim();
            let raw_state = if p.is_playing {
                if badge.is_empty() {
                    p.artist.clone()
                } else {
                    format!("{} • {}", p.artist, badge)
                }
            } else if badge.is_empty() {
                format!("⏸ {}", p.artist)
            } else {
                format!("⏸ {} • {}", p.artist, badge)
            };
            let state = clamp_discord_field(&raw_state, 128);

            let large_image = resolved_cover_url
                .or(p.cover_url.as_deref())
                .filter(|u| u.starts_with("https://") || u.starts_with("http://"))
                .unwrap_or("void_logo");
            let large_text = if p.album.trim().is_empty() {
                "VOID Hi-Fi".to_string()
            } else {
                clamp_discord_field(&p.album, 128)
            };

            let mut buttons = Vec::new();
            if let Some(ref web) = p.track_web_url {
                if web.starts_with("https://") || web.starts_with("http://") {
                    buttons.push(serde_json::json!({
                        "label": "Listen",
                        "url": web,
                    }));
                }
            }
            buttons.push(serde_json::json!({
                "label": "VOID Hi-Fi",
                "url": VOID_REPO_URL,
            }));

            let mut assets = serde_json::json!({
                "large_image": large_image,
                "large_text": large_text,
            });
            if large_image != "void_logo" {
                assets["small_image"] = serde_json::json!("void_logo");
                assets["small_text"] = serde_json::json!("VOID Hi-Fi");
            }

            let mut obj = serde_json::json!({
                "type": 2,
                "details": details,
                "state": state,
                "assets": assets,
                "buttons": buttons,
            });

            if p.is_playing && p.duration_secs > 1.0 {
                let pos = p.position_secs.clamp(0.0, p.duration_secs).round() as u64;
                let rem = (p.duration_secs - p.position_secs).max(0.0).round() as u64;
                let start = now_unix.saturating_sub(pos);
                let end = now_unix.saturating_add(rem);
                obj["timestamps"] = serde_json::json!({
                    "start": start,
                    "end": end,
                });
            }

            obj
        }
    };

    serde_json::json!({
        "cmd": "SET_ACTIVITY",
        "args": {
            "pid": pid,
            "activity": activity,
        },
        "nonce": format!("void-{nonce}"),
    })
    .to_string()
}

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn fetch_itunes_cover_url_cached(
    cache: &mut HashMap<String, Option<String>>,
    artist: &str,
    title: &str,
) -> Option<String> {
    let key = format!("{}|{}", artist.trim().to_lowercase(), title.trim().to_lowercase());
    if let Some(cached) = cache.get(&key) {
        return cached.clone();
    }
    if cache.len() > 256 {
        cache.clear();
    }
    let query = format!("{} {}", artist.trim(), title.trim()).trim().to_string();
    if query.is_empty() {
        cache.insert(key, None);
        return None;
    }

    let url = format!(
        "https://itunes.apple.com/search?term={}&media=music&entity=song&limit=1",
        crate::http::url_encode(&query),
    );
    let res = crate::http::get(&url, &[], 3)
        .ok()
        .filter(|r| r.is_success())
        .and_then(|r| serde_json::from_slice::<serde_json::Value>(&r.body).ok())
        .and_then(|v| {
            v.get("results")?
                .as_array()?
                .first()?
                .get("artworkUrl100")?
                .as_str()
                .map(|u| u.replace("100x100bb", "512x512bb"))
        });

    cache.insert(key, res.clone());
    res
}

trait IpcTransport: Read + Write + Send {}
impl<T: Read + Write + Send> IpcTransport for T {}

#[cfg(target_os = "windows")]
fn connect_discord_ipc() -> Option<Box<dyn IpcTransport>> {
    for idx in 0..10 {
        let pipe_path = format!(r"\\.\pipe\discord-ipc-{idx}");
        if let Ok(file) = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&pipe_path)
        {
            return Some(Box::new(file));
        }
    }
    None
}

#[cfg(any(unix, test))]
fn unix_ipc_candidate_paths(
    xdg_runtime_dir: Option<&str>,
    tmpdir: Option<&str>,
) -> Vec<String> {
    let mut dirs = Vec::new();
    if let Some(d) = xdg_runtime_dir {
        let base = d.trim().trim_end_matches('/');
        if !base.is_empty() {
            dirs.push(base.to_string());
            // Linux Flatpak and Snap Discord IPC socket directories
            dirs.push(format!("{base}/app/com.discordapp.Discord"));
            dirs.push(format!("{base}/snap.discord"));
        }
    }
    if let Some(d) = tmpdir {
        let base = d.trim().trim_end_matches('/');
        if !base.is_empty() && !dirs.iter().any(|existing| existing == base) {
            dirs.push(base.to_string());
        }
    }
    if !dirs.iter().any(|existing| existing == "/tmp") {
        dirs.push("/tmp".to_string());
    }

    let mut paths = Vec::with_capacity(dirs.len() * 10);
    for dir in dirs {
        for idx in 0..10 {
            paths.push(format!("{dir}/discord-ipc-{idx}"));
        }
    }
    paths
}

#[cfg(unix)]
fn connect_discord_ipc() -> Option<Box<dyn IpcTransport>> {
    use std::os::unix::net::UnixStream;
    let xdg = std::env::var("XDG_RUNTIME_DIR").ok();
    let tmp = std::env::var("TMPDIR").ok();
    for path in unix_ipc_candidate_paths(xdg.as_deref(), tmp.as_deref()) {
        if let Ok(stream) = UnixStream::connect(&path) {
            let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
            return Some(Box::new(stream));
        }
    }
    None
}

#[cfg(not(any(target_os = "windows", unix)))]
fn connect_discord_ipc() -> Option<Box<dyn IpcTransport>> {
    None
}

fn send_ipc_frame(conn: &mut dyn IpcTransport, opcode: u32, payload: &str) -> Result<(), ()> {
    let frame = encode_ipc_frame(opcode, payload);
    conn.write_all(&frame).map_err(|_| ())?;
    conn.flush().map_err(|_| ())
}

fn read_ipc_frame(conn: &mut dyn IpcTransport) -> Result<(u32, String), ()> {
    let mut hdr = [0u8; 8];
    conn.read_exact(&mut hdr).map_err(|_| ())?;
    let (op, len) = decode_ipc_header(hdr);
    if len > 1_048_576 {
        return Err(());
    }
    let mut buf = vec![0u8; len as usize];
    if len > 0 {
        conn.read_exact(&mut buf).map_err(|_| ())?;
    }
    let text = String::from_utf8(buf).unwrap_or_default();
    Ok((op, text))
}

fn set_status(status: &Arc<Mutex<DiscordRpcStatus>>, val: DiscordRpcStatus) {
    if let Ok(mut g) = status.lock() {
        *g = val;
    }
}

fn presence_needs_send(
    prev: &Option<DiscordTrackPresence>,
    next: &Option<DiscordTrackPresence>,
) -> bool {
    match (prev, next) {
        (None, None) => false,
        (Some(a), Some(b)) => {
            a.track_key != b.track_key
                || a.is_playing != b.is_playing
                || a.source_badge != b.source_badge
                || a.cover_url != b.cover_url
                || (a.position_secs - b.position_secs).abs() > 2.5
        }
        _ => true,
    }
}

fn run_discord_rpc_worker(
    rx: mpsc::Receiver<RpcCommand>,
    status: Arc<Mutex<DiscordRpcStatus>>,
    mut enabled: bool,
    mut client_id: String,
) {
    let mut conn: Option<Box<dyn IpcTransport>> = None;
    let mut latest_presence: Option<DiscordTrackPresence> = None;
    let mut last_sent_presence: Option<DiscordTrackPresence> = None;
    let mut last_connect_attempt = Instant::now() - Duration::from_secs(30);
    let mut cover_cache: HashMap<String, Option<String>> = HashMap::new();
    let mut nonce: u64 = 1;
    let pid = std::process::id();

    loop {
        match rx.recv_timeout(Duration::from_millis(650)) {
            Ok(RpcCommand::Shutdown) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                if let Some(mut c) = conn.take() {
                    let clr = build_set_activity_json(None, pid, nonce, now_unix_secs(), None);
                    let _ = send_ipc_frame(&mut *c, OP_FRAME, &clr);
                }
                break;
            }
            Ok(RpcCommand::Reconfigure {
                enabled: new_en,
                client_id: new_id,
            }) => {
                let id_changed = new_id.trim() != client_id.trim();
                enabled = new_en;
                client_id = new_id;
                if !enabled || client_id.trim().is_empty() || id_changed {
                    if let Some(mut c) = conn.take() {
                        nonce += 1;
                        let clr = build_set_activity_json(None, pid, nonce, now_unix_secs(), None);
                        let _ = send_ipc_frame(&mut *c, OP_FRAME, &clr);
                    }
                    last_sent_presence = None;
                    set_status(&status, initial_status(enabled, &client_id));
                    last_connect_attempt = Instant::now() - Duration::from_secs(30);
                }
            }
            Ok(RpcCommand::UpdatePresence(p)) => {
                latest_presence = p;
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }

        while let Ok(cmd) = rx.try_recv() {
            match cmd {
                RpcCommand::Shutdown => {
                    if let Some(mut c) = conn.take() {
                        let clr = build_set_activity_json(None, pid, nonce, now_unix_secs(), None);
                        let _ = send_ipc_frame(&mut *c, OP_FRAME, &clr);
                    }
                    return;
                }
                RpcCommand::Reconfigure {
                    enabled: new_en,
                    client_id: new_id,
                } => {
                    let id_changed = new_id.trim() != client_id.trim();
                    enabled = new_en;
                    client_id = new_id;
                    if !enabled || client_id.trim().is_empty() || id_changed {
                        conn = None;
                        last_sent_presence = None;
                        set_status(&status, initial_status(enabled, &client_id));
                        last_connect_attempt = Instant::now() - Duration::from_secs(30);
                    }
                }
                RpcCommand::UpdatePresence(p) => {
                    latest_presence = p;
                }
            }
        }

        if !enabled {
            set_status(&status, DiscordRpcStatus::Disabled);
            continue;
        }
        if client_id.trim().is_empty() {
            set_status(&status, DiscordRpcStatus::NeedsClientId);
            continue;
        }

        if conn.is_none() && last_connect_attempt.elapsed() >= Duration::from_secs(6) {
            last_connect_attempt = Instant::now();
            if let Some(mut c) = connect_discord_ipc() {
                let hs = serde_json::json!({
                    "v": 1,
                    "client_id": client_id.trim(),
                })
                .to_string();
                if send_ipc_frame(&mut *c, OP_HANDSHAKE, &hs).is_ok()
                    && read_ipc_frame(&mut *c).is_ok()
                {
                    conn = Some(c);
                    last_sent_presence = None;
                    set_status(&status, DiscordRpcStatus::Connected);
                } else {
                    set_status(&status, DiscordRpcStatus::Disconnected);
                }
            } else {
                set_status(&status, DiscordRpcStatus::Disconnected);
            }
        }

        if let Some(ref mut c) = conn {
            if presence_needs_send(&last_sent_presence, &latest_presence) {
                let resolved_cover = latest_presence.as_ref().and_then(|p| {
                    if p.cover_url.is_some() {
                        None
                    } else {
                        fetch_itunes_cover_url_cached(&mut cover_cache, &p.artist, &p.title)
                    }
                });
                nonce += 1;
                let payload = build_set_activity_json(
                    latest_presence.as_ref(),
                    pid,
                    nonce,
                    now_unix_secs(),
                    resolved_cover.as_deref(),
                );
                if send_ipc_frame(&mut **c, OP_FRAME, &payload).is_ok() {
                    if let Ok((op, _)) = read_ipc_frame(&mut **c) {
                        if op == OP_PING {
                            let _ = send_ipc_frame(&mut **c, OP_PONG, "{}");
                        }
                    }
                    last_sent_presence = latest_presence.clone();
                } else {
                    conn = None;
                    last_sent_presence = None;
                    set_status(&status, DiscordRpcStatus::Disconnected);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_and_decodes_discord_ipc_frames() {
        let frame = encode_ipc_frame(OP_FRAME, "{\"ok\":true}");
        assert_eq!(frame.len(), 8 + 11);
        let hdr: [u8; 8] = frame[..8].try_into().unwrap();
        assert_eq!(decode_ipc_header(hdr), (OP_FRAME, 11));
        assert_eq!(&frame[8..], b"{\"ok\":true}");
    }

    #[test]
    fn builds_listening_activity_with_timestamps_and_assets() {
        let p = DiscordTrackPresence {
            track_key: "ytm://DiDUIfMk7go".to_string(),
            title: "Спокойная ночь".to_string(),
            artist: "Кино".to_string(),
            album: "Последний герой".to_string(),
            source_badge: "YouTube Music".to_string(),
            cover_url: Some("https://yt3.googleusercontent.com/cover".to_string()),
            track_web_url: Some("https://music.youtube.com/watch?v=DiDUIfMk7go".to_string()),
            position_secs: 60.0,
            duration_secs: 383.0,
            is_playing: true,
        };
        let raw = build_set_activity_json(Some(&p), 4242, 7, 1_700_000_100, None);
        let val: serde_json::Value = serde_json::from_str(&raw).expect("valid json");
        assert_eq!(val["cmd"], "SET_ACTIVITY");
        assert_eq!(val["args"]["pid"], 4242);
        assert_eq!(val["args"]["activity"]["type"], 2);
        assert_eq!(val["args"]["activity"]["details"], "Спокойная ночь");
        assert_eq!(val["args"]["activity"]["state"], "Кино • YouTube Music");
        assert_eq!(val["args"]["activity"]["timestamps"]["start"], 1_700_000_040);
        assert_eq!(val["args"]["activity"]["timestamps"]["end"], 1_700_000_423);
        assert_eq!(
            val["args"]["activity"]["assets"]["large_image"],
            "https://yt3.googleusercontent.com/cover"
        );
        assert_eq!(val["args"]["activity"]["assets"]["small_image"], "void_logo");
        assert_eq!(val["args"]["activity"]["buttons"][0]["label"], "Listen");
    }

    #[test]
    fn unix_ipc_candidates_include_flatpak_and_snap_sockets() {
        let paths = unix_ipc_candidate_paths(Some("/run/user/1000/"), Some("/var/tmp"));
        assert!(paths.contains(&"/run/user/1000/discord-ipc-0".to_string()));
        assert!(paths.contains(&"/run/user/1000/app/com.discordapp.Discord/discord-ipc-0".to_string()));
        assert!(paths.contains(&"/run/user/1000/app/com.discordapp.Discord/discord-ipc-9".to_string()));
        assert!(paths.contains(&"/run/user/1000/snap.discord/discord-ipc-0".to_string()));
        assert!(paths.contains(&"/run/user/1000/snap.discord/discord-ipc-9".to_string()));
        assert!(paths.contains(&"/var/tmp/discord-ipc-0".to_string()));
        assert!(paths.contains(&"/tmp/discord-ipc-0".to_string()));
    }
}
