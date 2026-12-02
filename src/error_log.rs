use crate::config::AppConfig;
use std::collections::{HashMap, VecDeque};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub const GITHUB_ISSUES_NEW_URL: &str = "https://github.com/noirphoria/void-hifi/issues/new";
const MAX_MEMORY_ENTRIES: usize = 200;
const MAX_LOG_FILE_BYTES: u64 = 512 * 1024;
const AUTO_SEND_COOLDOWN_SECS: u64 = 300;
const AUTO_SEND_MAX_PER_SESSION: usize = 10;

#[derive(Debug, Clone)]
pub struct ErrorLogEntry {
    pub timestamp_utc: String,
    pub level: String,
    pub category: String,
    pub message: String,
}

struct ErrorLogState {
    enabled: bool,
    auto_send: bool,
    webhook_url: String,
    entries: VecDeque<ErrorLogEntry>,
    loaded_from_disk: bool,
    last_sent_fingerprints: HashMap<String, Instant>,
    session_auto_sent: usize,
}

impl Default for ErrorLogState {
    fn default() -> Self {
        Self {
            enabled: true,
            auto_send: true,
            webhook_url: built_in_webhook_url().unwrap_or_default().to_string(),
            entries: VecDeque::with_capacity(MAX_MEMORY_ENTRIES),
            loaded_from_disk: false,
            last_sent_fingerprints: HashMap::new(),
            session_auto_sent: 0,
        }
    }
}

pub fn built_in_webhook_url() -> Option<&'static str> {
    option_env!("VOID_ERROR_WEBHOOK_URL")
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

pub fn effective_webhook_url(user_url: &str) -> Option<String> {
    let trimmed = user_url.trim();
    if !trimmed.is_empty() {
        Some(trimmed.to_string())
    } else {
        built_in_webhook_url().map(str::to_string)
    }
}

pub fn has_active_webhook() -> bool {
    state()
        .lock()
        .ok()
        .map(|st| !st.webhook_url.trim().is_empty())
        .unwrap_or_else(|| built_in_webhook_url().is_some())
}

static ERROR_LOG: OnceLock<Mutex<ErrorLogState>> = OnceLock::new();

fn state() -> &'static Mutex<ErrorLogState> {
    ERROR_LOG.get_or_init(|| Mutex::new(ErrorLogState::default()))
}

pub fn log_file_path() -> PathBuf {
    AppConfig::app_data_dir().join("void_errors.log")
}

/// Pure-Rust UTC timestamp (`YYYY-MM-DD HH:MM:SSZ`) using Howard Hinnant's civil-from-days formula.
pub fn utc_timestamp_now() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format_utc_timestamp(secs)
}

fn format_utc_timestamp(unix_secs: u64) -> String {
    let days = (unix_secs / 86_400) as i64;
    let sod = unix_secs % 86_400;
    let hour = sod / 3_600;
    let minute = (sod % 3_600) / 60;
    let second = sod % 60;

    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + if m <= 2 { 1 } else { 0 };

    format!("{year:04}-{m:02}-{d:02} {hour:02}:{minute:02}:{second:02}Z")
}

/// Redacts auth tokens, secrets, cookies, and OS usernames from paths before storing or sending.
pub fn sanitize_error_text(raw: &str) -> String {
    let mut s: String = raw
        .chars()
        .map(|c| match c {
            '\r' | '\n' | '\t' => ' ',
            c if c.is_control() => ' ',
            other => other,
        })
        .collect();

    s = redact_auth_schemes(&s);
    s = redact_kv_secrets(&s);
    s = redact_prefix_token(&s, "y0_");
    s = redact_user_paths(&s);

    let trimmed = s.split_whitespace().collect::<Vec<_>>().join(" ");
    truncate_chars(&trimmed, 600)
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    let mut count = 0usize;
    for (idx, _) in s.char_indices() {
        if count == max_chars {
            return format!("{}...", &s[..idx]);
        }
        count += 1;
    }
    s.to_string()
}

fn redact_auth_schemes(input: &str) -> String {
    let lower = input.to_ascii_lowercase();
    let schemes = ["bearer ", "oauth ", "basic "];
    let mut out = String::with_capacity(input.len());
    let mut i = 0usize;
    while i < input.len() {
        let mut matched = None;
        for scheme in schemes {
            if lower[i..].starts_with(scheme) {
                matched = Some(scheme.len());
                break;
            }
        }
        if let Some(prefix_len) = matched {
            out.push_str(&input[i..i + prefix_len]);
            out.push_str("[REDACTED]");
            i += prefix_len;
            while i < input.len() {
                let ch = input[i..].chars().next().unwrap_or(' ');
                if ch.is_whitespace() || matches!(ch, '"' | '\'' | ',' | ';' | ')' | ']') {
                    break;
                }
                i += ch.len_utf8();
            }
        } else {
            let ch = input[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

fn redact_kv_secrets(input: &str) -> String {
    let lower = input.to_ascii_lowercase();
    let keys = [
        "access_token=",
        "refresh_token=",
        "user_auth_token=",
        "client_secret=",
        "api_key=",
        "password=",
        "pwd=",
        "cookie=",
        "token=",
    ];
    let mut out = String::with_capacity(input.len());
    let mut i = 0usize;
    while i < input.len() {
        let mut matched = None;
        for key in keys {
            if lower[i..].starts_with(key) {
                matched = Some(key.len());
                break;
            }
        }
        if let Some(key_len) = matched {
            out.push_str(&input[i..i + key_len]);
            out.push_str("[REDACTED]");
            i += key_len;
            while i < input.len() {
                let ch = input[i..].chars().next().unwrap_or(' ');
                if ch.is_whitespace() || matches!(ch, '&' | '"' | '\'' | ',' | ';' | ')' | ']') {
                    break;
                }
                i += ch.len_utf8();
            }
        } else {
            let ch = input[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

fn redact_prefix_token(input: &str, prefix: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut i = 0usize;
    while i < input.len() {
        if input[i..].starts_with(prefix) {
            out.push_str("[REDACTED]");
            i += prefix.len();
            while i < input.len() {
                let ch = input[i..].chars().next().unwrap_or(' ');
                if ch.is_whitespace() || matches!(ch, '&' | '"' | '\'' | ',' | ';' | ')' | ']') {
                    break;
                }
                i += ch.len_utf8();
            }
        } else {
            let ch = input[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

fn redact_user_paths(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut i = 0usize;
    while i < input.len() {
        // Windows: C:\Users\<name>\ or C:/Users/<name>/
        if i + 9 <= input.len()
            && bytes[i].is_ascii_alphabetic()
            && bytes[i + 1] == b':'
            && (bytes[i + 2] == b'\\' || bytes[i + 2] == b'/')
            && input[i + 3..i + 8].eq_ignore_ascii_case("users")
            && (bytes[i + 8] == b'\\' || bytes[i + 8] == b'/')
        {
            let sep = bytes[i + 8] as char;
            let rest = &input[i + 9..];
            if let Some(end_rel) = rest.find(['\\', '/']) {
                out.push_str("<USER>");
                out.push(sep);
                i += 9 + end_rel + 1;
                continue;
            }
        }

        // macOS: /Users/<name>/
        if input[i..].starts_with("/Users/") {
            let rest = &input[i + 7..];
            if let Some(end_rel) = rest.find('/') {
                out.push_str("<USER>/");
                i += 7 + end_rel + 1;
                continue;
            }
        }

        // Linux: /home/<name>/
        if input[i..].starts_with("/home/") {
            let rest = &input[i + 6..];
            if let Some(end_rel) = rest.find('/') {
                out.push_str("<USER>/");
                i += 6 + end_rel + 1;
                continue;
            }
        }

        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn parse_log_line(line: &str) -> Option<ErrorLogEntry> {
    let line = line.trim();
    if !line.starts_with('[') {
        return None;
    }
    let ts_end = line.find(']')?;
    let timestamp_utc = line[1..ts_end].trim().to_string();
    let rest = line[ts_end + 1..].trim_start();
    if !rest.starts_with('[') {
        return None;
    }
    let lvl_end = rest.find(']')?;
    let level = rest[1..lvl_end].trim().to_string();
    let rest2 = rest[lvl_end + 1..].trim_start();
    if !rest2.starts_with('[') {
        return None;
    }
    let cat_end = rest2.find(']')?;
    let category = rest2[1..cat_end].trim().to_string();
    let message = rest2[cat_end + 1..].trim().to_string();
    Some(ErrorLogEntry {
        timestamp_utc,
        level,
        category,
        message,
    })
}

fn load_tail_from_disk_locked(st: &mut ErrorLogState) {
    if st.loaded_from_disk {
        return;
    }
    st.loaded_from_disk = true;
    let path = log_file_path();
    let Ok(content) = fs::read_to_string(path) else {
        return;
    };
    let parsed: Vec<ErrorLogEntry> = content.lines().filter_map(parse_log_line).collect();
    let skip = parsed.len().saturating_sub(60);
    for entry in parsed.into_iter().skip(skip) {
        if st.entries.len() >= MAX_MEMORY_ENTRIES {
            st.entries.pop_front();
        }
        st.entries.push_back(entry);
    }
}

fn append_line_to_disk(line: &str) {
    let path = log_file_path();
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(meta) = fs::metadata(&path) {
        if meta.len() > MAX_LOG_FILE_BYTES {
            if let Ok(existing) = fs::read_to_string(&path) {
                let keep_from = existing.len().saturating_sub(256 * 1024);
                let aligned = existing[keep_from..]
                    .find('\n')
                    .map(|off| keep_from + off + 1)
                    .unwrap_or(keep_from);
                let _ = fs::write(&path, &existing[aligned..]);
            }
        }
    }
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(file, "{line}");
    }
}

fn is_discord_webhook(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    lower.contains("discord.com/api/webhooks/") || lower.contains("discordapp.com/api/webhooks/")
}

fn format_webhook_payload(webhook_url: &str, app_version: &str, report_text: &str) -> String {
    if is_discord_webhook(webhook_url) {
        let content = truncate_chars(report_text, 1900);
        serde_json::json!({
            "username": "VOID Diagnostics",
            "content": content,
        })
        .to_string()
    } else {
        serde_json::json!({
            "app": "VOID",
            "version": app_version,
            "os": std::env::consts::OS,
            "arch": std::env::consts::ARCH,
            "report": report_text,
        })
        .to_string()
    }
}

fn post_webhook_blocking(webhook_url: &str, payload: &str, timeout_secs: u32) -> Result<(), String> {
    let trimmed = webhook_url.trim();
    if !trimmed.starts_with("http://") && !trimmed.starts_with("https://") {
        return Err("Webhook URL must start with http:// or https://".to_string());
    }

    let curl_bin = if cfg!(target_os = "windows") {
        "curl.exe"
    } else {
        "curl"
    };

    let mut cmd = Command::new(curl_bin);
    cmd.args([
        "-sS",
        "-f",
        "--max-time",
        &timeout_secs.to_string(),
        "-X",
        "POST",
        "-H",
        "Content-Type: application/json",
        "--data-binary",
        "@-",
        trimmed,
    ])
    .stdin(Stdio::piped())
    .stdout(Stdio::null())
    .stderr(Stdio::piped());

    #[cfg(target_os = "windows")]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Failed to spawn curl: {e}"))?;

    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(payload.as_bytes());
    }

    let output = child
        .wait_with_output()
        .map_err(|e| format!("Webhook request error: {e}"))?;

    if output.status.success() {
        Ok(())
    } else {
        let err = String::from_utf8_lossy(&output.stderr).trim().to_string();
        if err.is_empty() {
            Err(format!("Webhook HTTP error ({})", output.status))
        } else {
            Err(sanitize_error_text(&err))
        }
    }
}

pub fn install_panic_hook() {
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let payload_str = if let Some(s) = info.payload().downcast_ref::<&str>() {
            (*s).to_string()
        } else if let Some(s) = info.payload().downcast_ref::<String>() {
            s.clone()
        } else {
            "Unknown panic payload".to_string()
        };

        let loc = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_else(|| "unknown location".to_string());

        let sanitized = sanitize_error_text(&format!("{payload_str} @ {loc}"));
        let ts = utc_timestamp_now();
        let line = format!("[{ts}] [PANIC] [panic] {sanitized}");

        let (enabled, webhook) = if let Ok(mut st) = state().lock() {
            if st.enabled {
                if st.entries.len() >= MAX_MEMORY_ENTRIES {
                    st.entries.pop_front();
                }
                st.entries.push_back(ErrorLogEntry {
                    timestamp_utc: ts.clone(),
                    level: "PANIC".to_string(),
                    category: "panic".to_string(),
                    message: sanitized.clone(),
                });
                let hook = if st.auto_send && !st.webhook_url.trim().is_empty() {
                    Some(st.webhook_url.clone())
                } else {
                    None
                };
                (true, hook)
            } else {
                (false, None)
            }
        } else {
            (true, None)
        };

        if enabled {
            append_line_to_disk(&line);
            if let Some(url) = webhook {
                let report = format!(
                    "**VOID Crash Report** (v{} · {}/{})\n```\n{line}\n```",
                    env!("CARGO_PKG_VERSION"),
                    std::env::consts::OS,
                    std::env::consts::ARCH
                );
                let payload = format_webhook_payload(&url, env!("CARGO_PKG_VERSION"), &report);
                let _ = post_webhook_blocking(&url, &payload, 4);
            }
        }

        prev(info);
    }));
}

pub fn configure(enabled: bool, auto_send: bool, webhook_url: String) {
    if let Ok(mut st) = state().lock() {
        load_tail_from_disk_locked(&mut st);
        st.enabled = enabled;
        st.auto_send = auto_send;
        st.webhook_url = effective_webhook_url(&webhook_url).unwrap_or_default();
    }
}

pub fn record(category: &str, message: &str) {
    if message.trim().is_empty() {
        return;
    }
    let sanitized = sanitize_error_text(message);
    if sanitized.is_empty() {
        return;
    }
    let ts = utc_timestamp_now();
    let cat = category.trim();
    let cat = if cat.is_empty() { "general" } else { cat };
    let line = format!("[{ts}] [ERROR] [{cat}] {sanitized}");

    let webhook_to_send: Option<String> = {
        let Ok(mut st) = state().lock() else {
            return;
        };
        load_tail_from_disk_locked(&mut st);
        if !st.enabled {
            return;
        }
        if st.entries.len() >= MAX_MEMORY_ENTRIES {
            st.entries.pop_front();
        }
        st.entries.push_back(ErrorLogEntry {
            timestamp_utc: ts.clone(),
            level: "ERROR".to_string(),
            category: cat.to_string(),
            message: sanitized.clone(),
        });

        let mut send_url = None;
        if st.auto_send
            && !st.webhook_url.is_empty()
            && st.session_auto_sent < AUTO_SEND_MAX_PER_SESSION
        {
            let fp_msg: String = sanitized.chars().take(80).collect();
            let fp = format!("{cat}:{fp_msg}");
            let now = Instant::now();
            let cooled_down = st
                .last_sent_fingerprints
                .get(&fp)
                .map(|prev| now.duration_since(*prev).as_secs() >= AUTO_SEND_COOLDOWN_SECS)
                .unwrap_or(true);
            if cooled_down {
                st.last_sent_fingerprints.insert(fp, now);
                st.session_auto_sent += 1;
                send_url = Some(st.webhook_url.clone());
            }
        }
        send_url
    };

    append_line_to_disk(&line);

    if let Some(url) = webhook_to_send {
        let report = format!(
            "**VOID Error** (v{} · {}/{})\n```\n{line}\n```",
            env!("CARGO_PKG_VERSION"),
            std::env::consts::OS,
            std::env::consts::ARCH
        );
        let payload = format_webhook_payload(&url, env!("CARGO_PKG_VERSION"), &report);
        std::thread::spawn(move || {
            let _ = post_webhook_blocking(&url, &payload, 6);
        });
    }
}

pub fn recent_entries() -> Vec<ErrorLogEntry> {
    let Ok(mut st) = state().lock() else {
        return Vec::new();
    };
    load_tail_from_disk_locked(&mut st);
    st.entries.iter().cloned().collect()
}

pub fn entry_count() -> usize {
    let Ok(mut st) = state().lock() else {
        return 0;
    };
    load_tail_from_disk_locked(&mut st);
    st.entries.len()
}

pub fn clear_logs() {
    if let Ok(mut st) = state().lock() {
        st.entries.clear();
        st.last_sent_fingerprints.clear();
        st.loaded_from_disk = true;
    }
    let path = log_file_path();
    let _ = fs::remove_file(path);
}

pub fn build_diagnostic_report(app_version: &str) -> String {
    let entries = recent_entries();
    let total = entries.len();
    let mut out = String::new();
    out.push_str(&format!(
        "VOID v{app_version} ({}/{})\n",
        std::env::consts::OS,
        std::env::consts::ARCH
    ));
    out.push_str(&format!("Recorded events: {total}\n"));
    if entries.is_empty() {
        out.push_str("No errors recorded.\n");
        return out;
    }
    out.push_str("\nRecent logs (newest last):\n");
    let skip = entries.len().saturating_sub(25);
    for e in entries.into_iter().skip(skip) {
        out.push_str(&format!(
            "[{}] [{}] [{}] {}\n",
            e.timestamp_utc, e.level, e.category, e.message
        ));
    }
    out
}

pub fn build_github_issue_url(app_version: &str) -> String {
    let entries = recent_entries();
    let title = if let Some(last) = entries.last() {
        format!(
            "[Bug] {}: {}",
            last.category,
            truncate_chars(&last.message, 60)
        )
    } else {
        format!("[Bug Report] VOID v{app_version}")
    };

    let report = build_diagnostic_report(app_version);
    let body_raw = format!(
        "### Description\nDescribe what happened:\n\n### Diagnostic Log\n```\n{}\n```",
        report.trim()
    );
    let body = truncate_chars(&body_raw, 1800);

    format!(
        "{GITHUB_ISSUES_NEW_URL}?title={}&body={}",
        percent_encode_query(&title),
        percent_encode_query(&body)
    )
}

pub fn send_report_now(app_version: &str, webhook_url: &str) -> Result<(), String> {
    let Some(url) = effective_webhook_url(webhook_url) else {
        return Err("Webhook URL is empty".to_string());
    };
    let report = build_diagnostic_report(app_version);
    let md = format!("**VOID Diagnostic Report**\n```\n{}\n```", report.trim());
    let payload = format_webhook_payload(&url, app_version, &md);
    post_webhook_blocking(&url, &payload, 10)
}

fn percent_encode_query(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 2);
    for b in s.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*b as char);
            }
            b' ' => out.push_str("%20"),
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizes_tokens_and_user_paths() {
        let raw = "HTTP 401 Authorization: Bearer secret_abc123; access_token=tok_xyz&refresh_token=ref_999; y0_AgAAAA12345; path C:\\Users\\Alice\\Music\\song.flac and /home/bob/audio.mp3";
        let clean = sanitize_error_text(raw);
        assert!(!clean.contains("secret_abc123"));
        assert!(!clean.contains("tok_xyz"));
        assert!(!clean.contains("ref_999"));
        assert!(!clean.contains("AgAAAA12345"));
        assert!(!clean.contains("Alice"));
        assert!(!clean.contains("bob"));
        assert!(clean.contains("Bearer [REDACTED]"));
        assert!(clean.contains("access_token=[REDACTED]"));
        assert!(clean.contains("refresh_token=[REDACTED]"));
        assert!(clean.contains("<USER>\\Music\\song.flac"));
        assert!(clean.contains("<USER>/audio.mp3"));
    }

    #[test]
    fn builds_github_issue_url_within_length_limit() {
        let url = build_github_issue_url("1.1.0");
        assert!(url.starts_with("https://github.com/noirphoria/void-hifi/issues/new?title="));
        assert!(url.len() <= 3600);
    }

    #[test]
    fn formats_utc_timestamp_cleanly() {
        let ts = format_utc_timestamp(1_700_000_000);
        assert_eq!(ts, "2023-11-14 22:13:20Z");
    }

    #[test]
    fn resolves_effective_webhook_url() {
        assert_eq!(
            effective_webhook_url(" https://discord.com/api/webhooks/1/2 ").as_deref(),
            Some("https://discord.com/api/webhooks/1/2")
        );
    }
}
