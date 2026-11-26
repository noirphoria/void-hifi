use lofty::file::TaggedFileExt;
use lofty::tag::ItemKey;
use std::fs;
use std::path::{Path, PathBuf};

/// Word-level or syllable-level timed span inside an enhanced `.lrc` line (`<mm:ss.xx>word`).
#[derive(Debug, Clone)]
pub struct LyricWordSpan {
    pub start_secs: f64,
    pub end_secs: f64,
    pub text: String,
}

#[derive(Debug, Clone)]
pub struct LyricLine {
    pub time_secs: f64,
    pub text: String,
    /// Populated when the `.lrc` line contains word/syllable inline timestamps (`<mm:ss.xx>` or multiple inline `[mm:ss.xx]` words).
    pub word_spans: Vec<LyricWordSpan>,
}

#[derive(Debug, Clone, Default)]
pub struct LyricsDocument {
    pub lines: Vec<LyricLine>,
    pub is_synced: bool,
    pub source_label: String,
    pub user_offset_secs: f64,
}

impl LyricsDocument {
    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    pub fn active_index_at(&self, playback_secs: f64) -> Option<usize> {
        if !self.is_synced || self.lines.is_empty() {
            return None;
        }
        let adjusted = playback_secs - self.user_offset_secs;
        if adjusted + 0.02 < self.lines[0].time_secs {
            return None;
        }
        let idx = self
            .lines
            .partition_point(|line| line.time_secs <= adjusted + 0.02);
        if idx == 0 {
            None
        } else {
            Some(idx - 1)
        }
    }

    pub fn center_focus_index(&self, playback_secs: f64) -> usize {
        self.active_index_at(playback_secs).unwrap_or(0)
    }

    /// Adjusted playback timestamp accounting for user offset.
    pub fn adjusted_time(&self, playback_secs: f64) -> f64 {
        (playback_secs - self.user_offset_secs).max(0.0)
    }

    pub fn load_for_track(track_path: &Path, override_lrc: Option<&Path>) -> Self {
        if let Some(custom) = override_lrc {
            if let Some(doc) = Self::from_file(custom) {
                return doc;
            }
        }

        if let Some(lrc_path) = find_sidecar_file(track_path, "lrc") {
            if let Some(doc) = Self::from_file(&lrc_path) {
                return doc;
            }
        }

        if let Some(raw_lyrics) = extract_embedded_lyrics_from_file(track_path) {
            let mut doc = Self::parse_str(&raw_lyrics);
            doc.source_label = "FLAC/TAG".to_string();
            if !doc.is_empty() {
                return doc;
            }
        }

        if let Some(txt_path) = find_sidecar_file(track_path, "txt") {
            if let Some(doc) = Self::from_file(&txt_path) {
                return doc;
            }
        }

        Self::default()
    }

    pub fn from_file(path: &Path) -> Option<Self> {
        let bytes = fs::read(path).ok()?;
        let text = decode_text_smart(&bytes);
        let mut doc = Self::parse_str(&text);
        doc.source_label = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("lyrics.lrc")
            .to_string();
        if doc.is_empty() {
            None
        } else {
            Some(doc)
        }
    }

    pub fn parse_str(raw: &str) -> Self {
        let normalized_raw = normalize_and_split_single_line_lrc(raw);
        let raw = normalized_raw.trim_start_matches('\u{feff}');
        let mut global_offset_ms: i64 = 0;
        let mut raw_synced: Vec<(f64, String)> = Vec::new();
        let mut plain_lines: Vec<String> = Vec::new();

        for raw_line in raw.lines() {
            let mut rest = raw_line.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}');
            if rest.is_empty() {
                if !plain_lines.is_empty()
                    && plain_lines.last().map(|s| !s.is_empty()).unwrap_or(false)
                {
                    plain_lines.push(String::new());
                }
                continue;
            }

            let mut timestamps: Vec<f64> = Vec::new();
            let mut had_meta_bracket = false;

            while rest.starts_with('[') {
                let Some(end_idx) = rest.find(']') else {
                    break;
                };
                let token = rest[1..end_idx].trim();
                if let Some(ts) = parse_lrc_timestamp(token) {
                    timestamps.push(ts);
                    rest = rest[end_idx + 1..].trim_start();
                } else if let Some((k, v)) = token.split_once(':') {
                    let key = k.trim().to_ascii_lowercase();
                    if key == "offset" {
                        if let Ok(ms) = v.trim().replace('+', "").parse::<i64>() {
                            global_offset_ms = ms;
                        }
                    }
                    if matches!(
                        key.as_str(),
                        "ar" | "ti" | "al" | "by" | "offset" | "length" | "re" | "ve" | "id" | "au" | "la"
                    ) {
                        had_meta_bracket = true;
                        rest = rest[end_idx + 1..].trim_start();
                        continue;
                    }
                    break;
                } else {
                    break;
                }
            }

            if !timestamps.is_empty() {
                for ts in timestamps {
                    raw_synced.push((ts, rest.trim().to_string()));
                }
            } else if !had_meta_bracket && !rest.is_empty() {
                plain_lines.push(rest.to_string());
            }
        }

        if !raw_synced.is_empty() {
            let offset_secs = global_offset_ms as f64 / 1000.0;
            raw_synced.sort_by(|a, b| {
                a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal)
            });

            let total = raw_synced.len();
            let mut synced_lines: Vec<LyricLine> = Vec::with_capacity(total);

            for idx in 0..total {
                let line_ts = (raw_synced[idx].0 - offset_secs).max(0.0);
                let next_line_ts = raw_synced
                    .get(idx + 1)
                    .map(|(t, _)| (*t - offset_secs).max(line_ts + 0.3))
                    .unwrap_or(line_ts + 5.0);

                let (clean_text, word_spans) =
                    parse_word_spans(&raw_synced[idx].1, line_ts, next_line_ts, offset_secs);

                synced_lines.push(LyricLine {
                    time_secs: line_ts,
                    text: if clean_text.is_empty() {
                        "• • •".to_string()
                    } else {
                        clean_text
                    },
                    word_spans,
                });
            }

            Self {
                lines: synced_lines,
                is_synced: true,
                source_label: String::new(),
                user_offset_secs: 0.0,
            }
        } else {
            let lines = plain_lines
                .into_iter()
                .enumerate()
                .map(|(idx, text)| LyricLine {
                    time_secs: idx as f64,
                    text,
                    word_spans: Vec::new(),
                })
                .collect();
            Self {
                lines,
                is_synced: false,
                source_label: String::new(),
                user_offset_secs: 0.0,
            }
        }
    }
}

/// Parses enhanced word-by-word LRC tags `<mm:ss.xx>word` (or inline `[mm:ss.xx]word`) into timed `LyricWordSpan`s!
fn parse_word_spans(
    raw_body: &str,
    line_start_secs: f64,
    next_line_secs: f64,
    offset_secs: f64,
) -> (String, Vec<LyricWordSpan>) {
    // Tokenize `<ts>` or `[ts]` markers interleaved with text segments
    let mut raw_tokens: Vec<(Option<f64>, String)> = Vec::new();
    let mut cur_ts: Option<f64> = None;
    let mut cur_buf = String::new();
    let mut has_any_inline_ts = false;

    let mut chars = raw_body.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '<' || ch == '[' {
            let close_ch = if ch == '<' { '>' } else { ']' };
            let mut inner = String::new();
            let mut closed = false;
            let mut clone_iter = chars.clone();
            while let Some(nc) = clone_iter.next() {
                if nc == close_ch {
                    closed = true;
                    break;
                }
                inner.push(nc);
            }
            if closed {
                if let Some(parsed) = parse_lrc_timestamp(&inner) {
                    has_any_inline_ts = true;
                    // Advance main iterator past closing bracket
                    for _ in 0..=inner.chars().count() {
                        chars.next();
                    }
                    if !cur_buf.is_empty() {
                        raw_tokens.push((cur_ts, std::mem::take(&mut cur_buf)));
                    }
                    cur_ts = Some((parsed - offset_secs).max(0.0));
                    continue;
                }
            }
        }
        cur_buf.push(ch);
    }
    if !cur_buf.is_empty() {
        raw_tokens.push((cur_ts, cur_buf));
    } else if has_any_inline_ts && cur_ts.is_some() {
        // Trailing end timestamp `<00:15.20>` at end of line!
        raw_tokens.push((cur_ts, String::new()));
    }

    if !has_any_inline_ts {
        return (raw_body.trim().to_string(), Vec::new());
    }

    let mut full_clean = String::new();
    let mut spans: Vec<LyricWordSpan> = Vec::new();

    for i in 0..raw_tokens.len() {
        let (ts_opt, ref txt) = raw_tokens[i];
        if txt.is_empty() {
            continue;
        }
        let start = ts_opt.unwrap_or(line_start_secs);
        // Find next token's timestamp for exact end_secs
        let mut end = next_line_secs;
        for (next_ts_opt, _) in raw_tokens.iter().skip(i + 1) {
            if let Some(nts) = *next_ts_opt {
                end = nts.max(start + 0.04);
                break;
            }
        }
        full_clean.push_str(txt);
        spans.push(LyricWordSpan {
            start_secs: start,
            end_secs: end,
            text: txt.clone(),
        });
    }

    (full_clean.trim().to_string(), spans)
}

pub fn has_sidecar_lrc(track_path: &Path) -> bool {
    find_sidecar_file(track_path, "lrc").is_some()
}

/// Inspects all Vorbis/FLAC/ID3/MP4 tag items for embedded synced or unsynced lyrics.
pub fn extract_embedded_lyrics_from_tagged(tagged: &lofty::file::TaggedFile) -> Option<String> {
    let mut candidates: Vec<String> = Vec::new();

    for tag in tagged.tags() {
        if let Some(s) = tag.get_string(&ItemKey::Lyrics) {
            if !s.trim().is_empty() {
                candidates.push(s.to_string());
            }
        }
        for item in tag.items() {
            let is_lyric_key = match item.key() {
                ItemKey::Lyrics => true,
                ItemKey::Unknown(k) => {
                    let kl = k.trim().to_ascii_lowercase();
                    kl.contains("lyric")
                        || kl == "lrc"
                        || kl == "uslt"
                        || kl == "sylt"
                        || kl.ends_with(":lyrics")
                        || kl.ends_with(":lrc")
                }
                _ => false,
            };
            if is_lyric_key {
                if let Some(val) = item.value().text() {
                    if !val.trim().is_empty() && !candidates.iter().any(|c| c == val) {
                        candidates.push(val.to_string());
                    }
                }
            }
        }
    }

    // Prefer synced LRC candidate if both synced and plain text exist in tags!
    for c in &candidates {
        if c.contains('[') && c.contains(':') && c.contains(']') {
            return Some(c.clone());
        }
    }
    candidates.into_iter().next()
}

pub fn extract_embedded_lyrics_from_file(track_path: &Path) -> Option<String> {
    if let Ok(tagged) = lofty::read_from_path(track_path) {
        // Lofty already parsed all Vorbis/ID3/MP4 tags — return immediately without spawning ffprobe!
        return extract_embedded_lyrics_from_tagged(&tagged);
    }

    // Fallback via ffprobe ONLY for exotic/video containers that lofty could not parse
    let mut cmd = std::process::Command::new("ffprobe");
    cmd.args(["-v", "quiet", "-print_format", "json", "-show_format", "-show_streams"])
        .arg(track_path)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null());
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let out = cmd.output().ok()?;
    let val: serde_json::Value = serde_json::from_slice(&out.stdout).ok()?;

    let mut candidates = Vec::new();
    if let Some(tags) = val.get("format").and_then(|f| f.get("tags")).and_then(|t| t.as_object()) {
        for (k, v) in tags {
            let kl = k.to_ascii_lowercase();
            if kl.contains("lyric") || kl == "lrc" {
                if let Some(s) = v.as_str() {
                    if !s.trim().is_empty() {
                        candidates.push(s.to_string());
                    }
                }
            }
        }
    }
    if let Some(streams) = val.get("streams").and_then(|s| s.as_array()) {
        for st in streams {
            if let Some(tags) = st.get("tags").and_then(|t| t.as_object()) {
                for (k, v) in tags {
                    let kl = k.to_ascii_lowercase();
                    if kl.contains("lyric") || kl == "lrc" {
                        if let Some(s) = v.as_str() {
                            if !s.trim().is_empty() {
                                candidates.push(s.to_string());
                            }
                        }
                    }
                }
            }
        }
    }
    for c in &candidates {
        if c.contains('[') && c.contains(':') && c.contains(']') {
            return Some(c.clone());
        }
    }
    candidates.into_iter().next()
}

/// Repairs `.lrc` / embedded tag lyrics that arrive on a single line:
/// 1) Converts `\r\n`, lone `\r`, and literal escaped `\n` (`"\\n"`) into real `\n`.
/// 2) Splits concatenated `[mm:ss.xx]Line 1 [mm:ss.xx]Line 2` into separate lines while keeping
///    adjacent chorus tags `[00:10.00][00:40.00]Chorus` and `<mm:ss.xx>` word-level tags intact!
fn normalize_and_split_single_line_lrc(raw: &str) -> String {
    let mut text = raw.replace("\r\n", "\n").replace('\r', "\n");
    if text.lines().count() <= 2 && (text.contains("\\n") || text.contains("\\r")) {
        text = text.replace("\\r\\n", "\n").replace("\\n", "\n").replace("\\r", "\n");
    }

    let mut out = String::with_capacity(text.len() + 32);
    for line in text.split('\n') {
        let has_angle_word_tags = line.contains('<') && line.contains('>');
        if has_angle_word_tags {
            out.push_str(line);
            out.push('\n');
            continue;
        }

        let chars: Vec<char> = line.chars().collect();
        let mut i = 0;
        let mut had_non_ws_since_bracket = false;

        while i < chars.len() {
            if chars[i] == '[' {
                let mut close = None;
                for (offset, &ch) in chars[i + 1..].iter().enumerate().take(24) {
                    if ch == ']' {
                        close = Some(i + 1 + offset);
                        break;
                    }
                }
                if let Some(end_idx) = close {
                    let inner: String = chars[i + 1..end_idx].iter().collect();
                    let inner_trim = inner.trim();
                    let is_ts_or_meta = parse_lrc_timestamp(inner_trim).is_some()
                        || inner_trim
                            .split_once(':')
                            .map(|(k, _)| {
                                matches!(
                                    k.trim().to_ascii_lowercase().as_str(),
                                    "ar" | "ti" | "al" | "by" | "offset" | "length" | "re" | "ve"
                                )
                            })
                            .unwrap_or(false);

                    if is_ts_or_meta {
                        if had_non_ws_since_bracket {
                            out.push('\n');
                        }
                        for &ch in &chars[i..=end_idx] {
                            out.push(ch);
                        }
                        had_non_ws_since_bracket = false;
                        i = end_idx + 1;
                        continue;
                    }
                }
            }
            if !chars[i].is_whitespace() {
                had_non_ws_since_bracket = true;
            }
            out.push(chars[i]);
            i += 1;
        }
        out.push('\n');
    }

    // If plain unsynced text is still jammed onto 1 single long line separated by " / ", split it!
    let non_empty_lines = out.lines().filter(|l| !l.trim().is_empty()).count();
    if non_empty_lines == 1 && !out.contains('[') && out.len() > 90 && out.contains(" / ") {
        out = out.replace(" / ", "\n");
    }

    out
}

fn normalize_stem_key(s: &str) -> String {
    s.chars()
        .map(|c| if c == '_' { ' ' } else { c })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn find_sidecar_file(track_path: &Path, ext: &str) -> Option<PathBuf> {
    let direct = track_path.with_extension(ext);
    if direct.is_file() {
        return Some(direct);
    }

    let raw_stem = track_path.file_stem()?.to_str()?;
    let norm_stem = normalize_stem_key(raw_stem);
    let title_part = norm_stem
        .split_once(" - ")
        .map(|(_, right)| right.trim().to_string());

    let parent = track_path.parent()?;
    let candidate_dirs = [
        parent.to_path_buf(),
        parent.join("lyrics"),
        parent.join("Lyrics"),
    ];

    for dir in candidate_dirs {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        let mut fallback_match: Option<PathBuf> = None;
        for entry in entries.flatten() {
            let p = entry.path();
            if !p.is_file() {
                continue;
            }
            let matches_ext = p
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.eq_ignore_ascii_case(ext))
                .unwrap_or(false);
            if !matches_ext {
                continue;
            }
            let Some(cand_stem) = p.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            let cand_norm = normalize_stem_key(cand_stem);
            if cand_norm == norm_stem {
                return Some(p);
            }
            if let Some(ref tp) = title_part {
                if !tp.is_empty() && cand_norm == *tp {
                    fallback_match = Some(p);
                }
            }
        }
        if fallback_match.is_some() {
            return fallback_match;
        }
    }
    None
}

fn parse_lrc_timestamp(token: &str) -> Option<f64> {
    let token = token.trim();
    if token.is_empty() || !token.chars().next()?.is_ascii_digit() {
        return None;
    }

    let parts: Vec<&str> = token.split(':').collect();
    match parts.as_slice() {
        [mm_str, sec_part] => {
            let mins: f64 = mm_str.trim().parse().ok()?;
            let secs = parse_sec_fraction(sec_part)?;
            if !(0.0..600.0).contains(&secs) {
                return None;
            }
            Some(mins * 60.0 + secs)
        }
        [first, second, third] => {
            let a: u64 = first.trim().parse().ok()?;
            let b: u64 = second.trim().parse().ok()?;
            let third_trimmed = third.trim();
            if !third_trimmed.contains('.')
                && !third_trimmed.contains(',')
                && third_trimmed.len() <= 3
            {
                if let Ok(sub) = third_trimmed.parse::<u64>() {
                    let divisor = match third_trimmed.len() {
                        1 => 10.0,
                        2 => 100.0,
                        3 => 1000.0,
                        _ => 100.0,
                    };
                    return Some(a as f64 * 60.0 + b as f64 + (sub as f64 / divisor));
                }
            }
            let secs = parse_sec_fraction(third_trimmed)?;
            Some(a as f64 * 3600.0 + b as f64 * 60.0 + secs)
        }
        _ => None,
    }
}

fn parse_sec_fraction(s: &str) -> Option<f64> {
    let normalized = s.trim().replace(',', ".");
    normalized.parse::<f64>().ok()
}

fn decode_text_smart(bytes: &[u8]) -> String {
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        if let Ok(s) = std::str::from_utf8(&bytes[3..]) {
            return s.to_string();
        }
    }
    if bytes.starts_with(&[0xFF, 0xFE]) {
        let u16s: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        return String::from_utf16_lossy(&u16s);
    }
    if bytes.starts_with(&[0xFE, 0xFF]) {
        let u16s: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|c| u16::from_be_bytes([c[0], c[1]]))
            .collect();
        return String::from_utf16_lossy(&u16s);
    }
    if let Ok(s) = std::str::from_utf8(bytes) {
        return s.to_string();
    }
    bytes.iter().map(|&b| cp1251_to_char(b)).collect()
}

fn cp1251_to_char(b: u8) -> char {
    match b {
        0x00..=0x7F => b as char,
        0xA8 => 'Ё',
        0xB8 => 'ё',
        0xAA => 'Є',
        0xAF => 'Ї',
        0xB2 => 'І',
        0xB3 => 'і',
        0xBA => 'є',
        0xBF => 'ї',
        0x96 => '–',
        0x97 => '—',
        0xAB => '«',
        0xBB => '»',
        0xC0..=0xFF => char::from_u32(0x0410 + (b - 0xC0) as u32).unwrap_or('?'),
        _ => ' ',
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_word_level_enhanced_lrc_spans() {
        let raw = "\u{feff}[ti:Тест][00:02:500][00:10.50] <00:02.60>Звёздный <00:03.20>путь<00:04.00>\r\n\
[offset:+500]\r\n\
[00:05.25]Тишина орбиты\r\n";
        let doc = LyricsDocument::parse_str(raw);
        assert!(doc.is_synced);
        assert_eq!(doc.lines.len(), 3);
        assert_eq!(doc.lines[0].text, "Звёздный путь");
        assert_eq!(doc.lines[0].word_spans.len(), 2);
        assert_eq!(doc.lines[0].word_spans[0].text, "Звёздный ");
        assert!((doc.lines[0].word_spans[0].start_secs - 2.10).abs() < 1e-3);
        assert!((doc.lines[0].word_spans[0].end_secs - 2.70).abs() < 1e-3);
        assert_eq!(doc.lines[0].word_spans[1].text, "путь");
    }

    #[test]
    fn decodes_cp1251_cyrillic_bytes() {
        let bytes = [0xCF, 0xF0, 0xE8, 0xE2, 0xE5, 0xF2];
        assert_eq!(decode_text_smart(&bytes), "Привет");
    }

    #[test]
    fn splits_single_line_concatenated_lrc_cleanly() {
        let jammed = "[00:01.00]Первая строчка [00:04.50]Вторая строчка [00:08.20]Третья строчка";
        let doc = LyricsDocument::parse_str(jammed);
        assert!(doc.is_synced);
        assert_eq!(doc.lines.len(), 3);
        assert_eq!(doc.lines[0].text, "Первая строчка");
        assert_eq!(doc.lines[1].text, "Вторая строчка");
        assert_eq!(doc.lines[2].text, "Третья строчка");
    }
}
