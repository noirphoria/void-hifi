use lofty::file::TaggedFileExt;
use lofty::tag::ItemKey;
use std::fs;
use std::path::{Path, PathBuf};

/// Official publishable client key (`sl_pk_...`) for VOID (`github.com/noirphoria/void-hifi`).
pub const BUILTIN_SPICY_PUBLIC_KEY: &str =
    "sl_pk_hgkmIeWGfJbj4JUtV-WhDF3eMbARH15aL5SbrEhmprE";

#[derive(Debug, Clone)]
pub enum SpicyLookupOutcome {
    Found(LyricsDocument),
    NotFound,
    NetworkError,
}

#[derive(Debug, Clone)]
pub enum ResolvedLyricsResult {
    Found(LyricsDocument),
    Missing { spicy_network_err: bool },
}

/// Word-level or syllable-level timed span inside an enhanced `.lrc`, `.ttml`, or SpicyLyrics sync.
#[derive(Debug, Clone)]
pub struct LyricWordSpan {
    pub start_secs: f64,
    pub end_secs: f64,
    pub text: String,
    pub is_part_of_word: bool,
}

#[derive(Debug, Clone)]
pub struct LyricLine {
    pub time_secs: f64,
    pub end_secs: f64,
    pub text: String,
    /// Populated when the line contains word/syllable inline timestamps (`<mm:ss.xx>`, TTML `<span>`, or SpicyLyrics `Syllable`).
    pub word_spans: Vec<LyricWordSpan>,
    /// Optional secondary background vocals (`Background` in SpicyLyrics / `ttm:role="x-bg"`), rendered beneath lead line.
    pub bg_text: String,
    pub bg_spans: Vec<LyricWordSpan>,
    /// True for secondary vocalist lines in duets (`OppositeAligned` in SpicyLyrics / `ttm:agent="v2"` in TTML).
    pub opposite_aligned: bool,
    /// True when the line has an authoritative studio end timestamp (`SpicyLyrics` / `.ttml`).
    pub has_explicit_end: bool,
    /// Optional romanization / transliteration (Romaji, Korean RR, Latin, Pinyin) rendered under the line.
    pub romanized: Option<String>,
    /// Optional translated subtitle rendered under the line.
    pub translated: Option<String>,
}

/// Official SpicyLyrics attribution metadata (rendered conditionally per `developers.spicylyrics.org/docs/attribution`).
#[derive(Debug, Clone, Default)]
pub struct SpicyAttribution {
    pub provider_label: String,
    pub uploader: Option<(String, String)>,
    pub maker: Option<(String, String)>,
}

#[derive(Debug, Clone, Default)]
pub struct LyricsDocument {
    pub lines: Vec<LyricLine>,
    pub is_synced: bool,
    pub source_label: String,
    pub user_offset_secs: f64,
    pub attribution: Option<SpicyAttribution>,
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
        if adjusted + 0.025 < self.lines[0].time_secs {
            return None;
        }
        let idx = self
            .lines
            .partition_point(|line| line.time_secs <= adjusted + 0.025);
        if idx == 0 {
            return None;
        }

        let mut cand = idx - 1;

        // If several lines share virtually the same timestamp (e.g. duplicate LRC stamps or duet start),
        // prefer the earliest non-empty textual line that is still active.
        let base_ts = self.lines[cand].time_secs;
        let mut group_start = cand;
        while group_start > 0 && (base_ts - self.lines[group_start - 1].time_secs).abs() <= 0.025 {
            group_start -= 1;
        }
        if group_start < cand {
            if let Some(best) = (group_start..=cand).find(|&i| {
                let l = &self.lines[i];
                let is_text = !l.text.trim().is_empty() && l.text.trim() != "• • •";
                is_text && (!l.has_explicit_end || adjusted <= l.end_secs + 0.12)
            }) {
                cand = best;
            }
        }

        // If the latest started line is a short overlapping ad-lib/duet that already ended while
        // an earlier line is still actively being sung, keep highlighting the active earlier line.
        if self.lines[cand].has_explicit_end && adjusted > self.lines[cand].end_secs + 0.12 {
            let lookback_start = cand.saturating_sub(4);
            for prev_i in (lookback_start..cand).rev() {
                let prev = &self.lines[prev_i];
                let is_text = !prev.text.trim().is_empty() && prev.text.trim() != "• • •";
                if is_text && prev.time_secs <= adjusted + 0.025 && adjusted <= prev.end_secs + 0.10
                {
                    return Some(prev_i);
                }
            }
        }

        let line = &self.lines[cand];
        // If this line has an explicit studio/LRC EndTime and a long instrumental interlude follows,
        // release active status once the vocal line + settle window finishes.
        if line.has_explicit_end && adjusted > line.end_secs + 0.35 {
            let next_start = self
                .lines
                .get(cand + 1)
                .map(|nl| nl.time_secs)
                .unwrap_or(line.end_secs + 10.0);
            if next_start - line.end_secs >= 3.8 {
                return None;
            }
        }
        Some(cand)
    }

    /// Returns `Some((line_idx, start_secs, end_secs))` when `playback_secs` is inside an instrumental intro
    /// (`>= 4.0s` before line 0) or an instrumental interlude (`>= 4.5s` gap after an explicit `end_secs`).
    pub fn active_interlude_at(&self, playback_secs: f64) -> Option<(usize, f64, f64)> {
        if !self.is_synced || self.lines.is_empty() {
            return None;
        }
        let adj = (playback_secs - self.user_offset_secs).max(0.0);
        let first_start = self.lines[0].time_secs;
        if first_start >= 2.5 && adj < first_start - 0.08 {
            return Some((0, 0.0, first_start - 0.12));
        }
        for i in 0..self.lines.len().saturating_sub(1) {
            let prev = &self.lines[i];
            let next = &self.lines[i + 1];
            if prev.has_explicit_end && next.time_secs - prev.end_secs >= 3.8 {
                let gap_s = prev.end_secs + 0.28;
                let gap_e = next.time_secs - 0.12;
                if adj >= gap_s && adj < gap_e && gap_e > gap_s + 0.5 {
                    return Some((i + 1, gap_s, gap_e));
                }
            } else if !prev.has_explicit_end && next.time_secs - prev.time_secs >= 7.5 {
                let gap_s = prev.time_secs + 3.2;
                let gap_e = next.time_secs - 0.12;
                if adj >= gap_s && adj < gap_e && gap_e > gap_s + 0.5 {
                    return Some((i + 1, gap_s, gap_e));
                }
            }
        }
        None
    }

    pub fn center_focus_index(&self, playback_secs: f64) -> usize {
        if let Some((interlude_idx, _, _)) = self.active_interlude_at(playback_secs) {
            return interlude_idx.min(self.lines.len().saturating_sub(1));
        }
        if let Some(active) = self.active_index_at(playback_secs) {
            return active;
        }
        let adj = playback_secs - self.user_offset_secs;
        self.lines
            .partition_point(|l| l.time_secs <= adj)
            .saturating_sub(1)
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

        for ext in ["ttml", "lrc"] {
            if let Some(sidecar) = find_sidecar_file(track_path, ext) {
                if let Some(doc) = Self::from_file(&sidecar) {
                    return doc;
                }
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
        if doc.source_label.is_empty() {
            doc.source_label = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("lyrics.lrc")
                .to_string();
        }
        if doc.is_empty() {
            None
        } else {
            Some(doc)
        }
    }

    pub fn parse_str(raw: &str) -> Self {
        let trimmed = raw.trim_start_matches('\u{feff}').trim();
        if trimmed.starts_with('{') {
            if let Some(doc) = Self::parse_spicy_json(trimmed) {
                if !doc.is_empty() {
                    return doc;
                }
            }
        }
        if trimmed.contains("<tt") && (trimmed.contains("<p ") || trimmed.contains("<p>")) {
            if let Some(doc) = Self::parse_ttml(trimmed) {
                if !doc.is_empty() {
                    return doc;
                }
            }
        }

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
                let raw_text = raw_synced[idx].1.trim();
                // Standard LRC blank timestamp `[mm:ss.xx]` marks the end of the previous line (vocal pause).
                // Attach it as an explicit end timestamp instead of spawning a fake `• • •` line that hijacks highlight.
                if raw_text.is_empty() {
                    if let Some(prev) = synced_lines.last_mut() {
                        if line_ts > prev.time_secs + 0.12 {
                            prev.end_secs = line_ts;
                            prev.has_explicit_end = true;
                            for sp in &mut prev.word_spans {
                                if sp.end_secs > line_ts {
                                    sp.end_secs = line_ts.max(sp.start_secs + 0.04);
                                }
                            }
                        }
                    }
                    continue;
                }

                // Look ahead to the next timestamp (including a blank stop marker) to bound this line cleanly.
                let next_line_ts = raw_synced
                    .get(idx + 1)
                    .map(|(t, _)| (*t - offset_secs).max(line_ts + 0.3))
                    .unwrap_or(line_ts + 5.0);

                let (clean_text, mut word_spans) =
                    parse_word_spans(raw_text, line_ts, next_line_ts, offset_secs);
                if word_spans.is_empty() && !clean_text.is_empty() && clean_text != "• • •" {
                    word_spans =
                        synthesize_proportional_word_spans(&clean_text, line_ts, next_line_ts);
                }

                let line_end = word_spans
                    .last()
                    .map(|s| s.end_secs)
                    .unwrap_or(next_line_ts)
                    .max(line_ts + 0.25);

                synced_lines.push(LyricLine {
                    time_secs: line_ts,
                    end_secs: line_end,
                    text: if clean_text.is_empty() {
                        "• • •".to_string()
                    } else {
                        clean_text
                    },
                    word_spans,
                    bg_text: String::new(),
                    bg_spans: Vec::new(),
                    opposite_aligned: false,
                    has_explicit_end: false,
                    romanized: None,
                    translated: None,
                });
            }

            Self {
                lines: synced_lines,
                is_synced: true,
                source_label: String::new(),
                user_offset_secs: 0.0,
                attribution: None,
            }
        } else {
            let lines = plain_lines
                .into_iter()
                .enumerate()
                .map(|(idx, text)| LyricLine {
                    time_secs: idx as f64,
                    end_secs: idx as f64 + 1.0,
                    text,
                    word_spans: Vec::new(),
                    bg_text: String::new(),
                    bg_spans: Vec::new(),
                    opposite_aligned: false,
                    has_explicit_end: false,
                    romanized: None,
                    translated: None,
                })
                .collect();
            Self {
                lines,
                is_synced: false,
                source_label: String::new(),
                user_offset_secs: 0.0,
                attribution: None,
            }
        }
    }

    /// Parses SpicyLyrics JSON (`LyricsEnvelope` from `api.spicylyrics.org/v1/lyrics/{id}` or local JSON export).
    pub fn parse_spicy_json(raw: &str) -> Option<Self> {
        let root: serde_json::Value = serde_json::from_str(raw).ok()?;
        let body = root.get("Body").unwrap_or(&root);
        let sync_type = body.get("Type")?.as_str()?;

        let source_code = body
            .get("source")
            .and_then(|s| s.as_str())
            .unwrap_or("spicy_lyrics");
        let provider_label = match source_code {
            "spicy_lyrics" => "Spicy Lyrics",
            "apple_music" => "Apple Music (via Spicy Lyrics)",
            "spotify" => "Spotify (via Spicy Lyrics)",
            _ => "Spicy Lyrics",
        }
        .to_string();

        // Conditional attribution strictly per https://developers.spicylyrics.org/docs/attribution
        let attribution = if source_code == "spicy_lyrics" {
            let up_obj = body.get("UploadAttribution");
            let uploader = up_obj
                .and_then(|u| u.get("Uploader"))
                .and_then(|c| {
                    let name = c.get("username")?.as_str()?.trim();
                    let url = c.get("url")?.as_str()?.trim();
                    let id = c.get("id").and_then(|v| v.as_str()).unwrap_or("");
                    if name.is_empty() {
                        None
                    } else {
                        Some((id.to_string(), name.to_string(), url.to_string()))
                    }
                });
            let maker = up_obj
                .and_then(|u| u.get("Maker"))
                .and_then(|c| {
                    let name = c.get("username")?.as_str()?.trim();
                    let url = c.get("url")?.as_str()?.trim();
                    let id = c.get("id").and_then(|v| v.as_str()).unwrap_or("");
                    if name.is_empty() {
                        None
                    } else {
                        Some((id.to_string(), name.to_string(), url.to_string()))
                    }
                });
            let dedup_maker = match (&uploader, maker) {
                (Some((uid, _, _)), Some((mid, mname, murl))) if !uid.is_empty() && uid == &mid => {
                    let _ = (mname, murl);
                    None
                }
                (_, Some((_, mname, murl))) => Some((mname, murl)),
                _ => None,
            };
            Some(SpicyAttribution {
                provider_label,
                uploader: uploader.map(|(_, n, u)| (n, u)),
                maker: dedup_maker,
            })
        } else {
            Some(SpicyAttribution {
                provider_label,
                uploader: None,
                maker: None,
            })
        };

        let mut lines = Vec::new();
        let mut is_synced = true;

        match sync_type {
            "Syllable" => {
                let content = body.get("Content")?.as_array()?;
                for item in content {
                    let opposite = item
                        .get("OppositeAligned")
                        .and_then(|b| b.as_bool())
                        .unwrap_or(false);
                    let lead = item.get("Lead").unwrap_or(item);
                    let Some(syls) = lead.get("Syllables").and_then(|s| s.as_array()) else {
                        continue;
                    };

                    let mut word_spans = Vec::new();
                    let mut full_text = String::new();
                    let mut line_start: Option<f64> = lead
                        .get("StartTime")
                        .or_else(|| item.get("StartTime"))
                        .and_then(|v| v.as_f64());

                    let mut line_end: Option<f64> = lead
                        .get("EndTime")
                        .or_else(|| item.get("EndTime"))
                        .and_then(|v| v.as_f64());

                    for (idx, syl) in syls.iter().enumerate() {
                        let Some(txt) = syl.get("Text").and_then(|t| t.as_str()) else {
                            continue;
                        };
                        let st = syl
                            .get("StartTime")
                            .and_then(|v| v.as_f64())
                            .or(line_start)
                            .unwrap_or(0.0);
                        let et = syl
                            .get("EndTime")
                            .and_then(|v| v.as_f64())
                            .unwrap_or(st + 0.25)
                            .max(st + 0.04);
                        line_start = Some(line_start.map_or(st, |cur| cur.min(st)));
                        line_end = Some(line_end.map_or(et, |cur| cur.max(et)));
                        let is_part_of_word = syl
                            .get("IsPartOfWord")
                            .and_then(|b| b.as_bool())
                            .unwrap_or(false);
                        let mut piece = txt.to_string();
                        if !is_part_of_word
                            && idx + 1 < syls.len()
                            && !piece.ends_with(' ')
                        {
                            piece.push(' ');
                        }
                        full_text.push_str(&piece);
                        word_spans.push(LyricWordSpan {
                            start_secs: st,
                            end_secs: et,
                            text: piece,
                            is_part_of_word,
                        });
                    }

                    // Parse optional secondary Background vocals into their own dedicated `.bg-line` spans!
                    let mut bg_text = String::new();
                    let mut bg_spans: Vec<LyricWordSpan> = Vec::new();
                    if let Some(bgs) = item.get("Background").and_then(|b| b.as_array()) {
                        for bg in bgs {
                            if let Some(bg_syls) = bg.get("Syllables").and_then(|s| s.as_array()) {
                                if !bg_syls.is_empty() {
                                    if !bg_text.is_empty() && !bg_text.ends_with(' ') {
                                        bg_text.push(' ');
                                        if let Some(last) = bg_spans.last_mut() {
                                            last.text.push(' ');
                                        }
                                    }
                                    for (b_i, bs) in bg_syls.iter().enumerate() {
                                        let Some(bt) = bs.get("Text").and_then(|t| t.as_str()) else {
                                            continue;
                                        };
                                        let bst = bs
                                            .get("StartTime")
                                            .and_then(|v| v.as_f64())
                                            .unwrap_or_else(|| line_start.unwrap_or(0.0));
                                        let bet = bs
                                            .get("EndTime")
                                            .and_then(|v| v.as_f64())
                                            .unwrap_or(bst + 0.25)
                                            .max(bst + 0.04);
                                        line_end = Some(line_end.map_or(bet, |cur| cur.max(bet)));
                                        let part = bs
                                            .get("IsPartOfWord")
                                            .and_then(|b| b.as_bool())
                                            .unwrap_or(false);
                                        let mut bpiece = String::new();
                                        if b_i == 0 {
                                            bpiece.push('(');
                                        }
                                        bpiece.push_str(bt);
                                        if b_i + 1 == bg_syls.len() {
                                            bpiece.push(')');
                                        } else if !part && !bpiece.ends_with(' ') {
                                            bpiece.push(' ');
                                        }
                                        bg_text.push_str(&bpiece);
                                        bg_spans.push(LyricWordSpan {
                                            start_secs: bst,
                                            end_secs: bet,
                                            text: bpiece,
                                            is_part_of_word: part && b_i + 1 < bg_syls.len(),
                                        });
                                    }
                                }
                            }
                        }
                    }

                    let clean = full_text.trim().to_string();
                    if !clean.is_empty() {
                        let st = line_start.unwrap_or(0.0).max(0.0);
                        let et = line_end.unwrap_or(st + 2.5).max(st + 0.15);
                        lines.push(LyricLine {
                            time_secs: st,
                            end_secs: et,
                            text: clean,
                            word_spans,
                            bg_text: bg_text.trim().to_string(),
                            bg_spans,
                            opposite_aligned: opposite,
                            has_explicit_end: true,
                            romanized: None,
                            translated: None,
                        });
                    }
                }
            }
            "Line" => {
                let content = body.get("Content")?.as_array()?;
                for (idx, item) in content.iter().enumerate() {
                    let Some(txt) = item.get("Text").and_then(|t| t.as_str()) else {
                        continue;
                    };
                    let st = item
                        .get("StartTime")
                        .and_then(|v| v.as_f64())
                        .unwrap_or(0.0)
                        .max(0.0);
                    let next_st = item
                        .get("EndTime")
                        .and_then(|v| v.as_f64())
                        .or_else(|| {
                            content
                                .get(idx + 1)
                                .and_then(|nx| nx.get("StartTime"))
                                .and_then(|v| v.as_f64())
                        })
                        .unwrap_or(st + 3.6)
                        .max(st + 0.35);
                    let opposite = item
                        .get("OppositeAligned")
                        .and_then(|b| b.as_bool())
                        .unwrap_or(false);
                    let clean = txt.trim();
                    let word_spans = if clean.is_empty() || clean == "• • •" {
                        Vec::new()
                    } else {
                        synthesize_proportional_word_spans(clean, st, next_st)
                    };
                    let has_end = item.get("EndTime").and_then(|v| v.as_f64()).is_some();
                    lines.push(LyricLine {
                        time_secs: st,
                        end_secs: next_st,
                        text: if clean.is_empty() {
                            "• • •".to_string()
                        } else {
                            clean.to_string()
                        },
                        word_spans,
                        bg_text: String::new(),
                        bg_spans: Vec::new(),
                        opposite_aligned: opposite,
                        has_explicit_end: has_end,
                        romanized: None,
                        translated: None,
                    });
                }
            }
            "Static" => {
                is_synced = false;
                let static_lines = body
                    .get("Lines")
                    .or_else(|| body.get("Content"))?
                    .as_array()?;
                for (idx, item) in static_lines.iter().enumerate() {
                    let Some(txt) = item.get("Text").and_then(|t| t.as_str()) else {
                        continue;
                    };
                    lines.push(LyricLine {
                        time_secs: idx as f64,
                        end_secs: idx as f64 + 1.0,
                        text: txt.trim().to_string(),
                        word_spans: Vec::new(),
                        bg_text: String::new(),
                        bg_spans: Vec::new(),
                        opposite_aligned: false,
                        has_explicit_end: false,
                        romanized: None,
                        translated: None,
                    });
                }
            }
            _ => return None,
        }

        if lines.is_empty() {
            return None;
        }
        if is_synced {
            lines.sort_by(|a, b| {
                a.time_secs
                    .partial_cmp(&b.time_secs)
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
        }
        Some(Self {
            lines,
            is_synced,
            source_label: "SpicyLyrics".to_string(),
            user_offset_secs: 0.0,
            attribution,
        })
    }

    /// Parses SpicyLyrics / Apple Music `.ttml` (Timed Text Markup Language XML) with syllable `<span>` timings.
    pub fn parse_ttml(raw: &str) -> Option<Self> {
        let mut lines = Vec::new();
        let mut search_from = 0usize;

        while let Some(rel_p) = raw[search_from..].find("<p") {
            let p_start = search_from + rel_p;
            let after_p = raw.get(p_start + 2..)?;
            if !after_p.starts_with(|c: char| c.is_whitespace() || c == '>') {
                search_from = p_start + 2;
                continue;
            }
            let Some(rel_open_end) = raw[p_start..].find('>') else {
                break;
            };
            let p_open_end = p_start + rel_open_end;
            let p_attrs = &raw[p_start + 2..p_open_end];
            if p_attrs.trim_end().ends_with('/') {
                search_from = p_open_end + 1;
                continue;
            }
            let Some(rel_close) = raw[p_open_end + 1..].find("</p>") else {
                break;
            };
            let p_inner = &raw[p_open_end + 1..p_open_end + 1 + rel_close];
            search_from = p_open_end + 1 + rel_close + 4;

            let p_begin = extract_xml_attr(p_attrs, "begin").and_then(|s| parse_ttml_time(&s));
            let p_end = extract_xml_attr(p_attrs, "end").and_then(|s| parse_ttml_time(&s));
            let opposite = extract_xml_attr(p_attrs, "ttm:agent")
                .or_else(|| extract_xml_attr(p_attrs, "agent"))
                .map(|a| a.trim() == "v2")
                .unwrap_or(false);

            let (clean_text, mut word_spans, first_span_ts) = parse_ttml_p_inner(p_inner, p_begin);
            let clean = clean_text.trim().to_string();
            if !clean.is_empty() {
                let st = p_begin.or(first_span_ts).unwrap_or(0.0).max(0.0);
                let last_sp_end = word_spans.last().map(|s| s.end_secs);
                let et = p_end.or(last_sp_end).unwrap_or(st + 3.4).max(st + 0.25);
                if word_spans.is_empty() && p_begin.is_some() {
                    word_spans = synthesize_proportional_word_spans(&clean, st, et);
                }
                lines.push(LyricLine {
                    time_secs: st,
                    end_secs: et,
                    text: clean,
                    word_spans,
                    bg_text: String::new(),
                    bg_spans: Vec::new(),
                    opposite_aligned: opposite,
                    has_explicit_end: p_end.is_some() || last_sp_end.is_some(),
                    romanized: None,
                    translated: None,
                });
            }
        }

        if lines.is_empty() {
            return None;
        }
        let is_synced = lines.iter().any(|l| l.time_secs > 0.0 || !l.word_spans.is_empty());
        if is_synced {
            lines.sort_by(|a, b| {
                a.time_secs
                    .partial_cmp(&b.time_secs)
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
        }
        Some(Self {
            lines,
            is_synced,
            source_label: "TTML".to_string(),
            user_offset_secs: 0.0,
            attribution: None,
        })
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
            is_part_of_word: !txt.ends_with(char::is_whitespace),
        });
    }

    (full_clean.trim().to_string(), spans)
}

pub fn has_sidecar_lrc(track_path: &Path) -> bool {
    find_sidecar_file(track_path, "lrc").is_some()
        || find_sidecar_file(track_path, "ttml").is_some()
}

fn extract_xml_attr(attrs: &str, name: &str) -> Option<String> {
    for quote in ['"', '\''] {
        let pat = format!("{name}={quote}");
        if let Some(idx) = attrs.find(&pat) {
            let rest = &attrs[idx + pat.len()..];
            if let Some(end) = rest.find(quote) {
                return Some(rest[..end].to_string());
            }
        }
    }
    None
}

fn decode_xml_entities(s: &str) -> String {
    s.replace("&amp;", "&")
        .replace("&apos;", "'")
        .replace("&#39;", "'")
        .replace("&quot;", "\"")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
}

fn parse_ttml_time(raw: &str) -> Option<f64> {
    let s = raw.trim();
    if let Some(sec_s) = s.strip_suffix("ms") {
        return sec_s.trim().parse::<f64>().ok().map(|ms| ms / 1000.0);
    }
    if let Some(sec_s) = s.strip_suffix('s') {
        return sec_s.trim().parse::<f64>().ok();
    }
    if s.contains(':') {
        return parse_lrc_timestamp(s);
    }
    s.parse::<f64>().ok()
}

fn parse_ttml_p_inner(
    inner: &str,
    p_begin: Option<f64>,
) -> (String, Vec<LyricWordSpan>, Option<f64>) {
    let mut spans: Vec<LyricWordSpan> = Vec::new();
    let mut full_text = String::new();
    let mut first_ts: Option<f64> = None;

    if !inner.contains("<span") {
        let stripped = strip_xml_tags(inner);
        return (decode_xml_entities(&stripped), spans, first_ts);
    }

    let mut pos = 0usize;
    while pos < inner.len() {
        if let Some(rel_sp) = inner[pos..].find("<span") {
            let sp_idx = pos + rel_sp;
            let between = &inner[pos..sp_idx];
            if between.chars().any(|c| c.is_whitespace()) && !full_text.is_empty() && !full_text.ends_with(' ') {
                full_text.push(' ');
                if let Some(last) = spans.last_mut() {
                    if !last.text.ends_with(' ') {
                        last.text.push(' ');
                        last.is_part_of_word = false;
                    }
                }
            }
            let Some(rel_gt) = inner[sp_idx..].find('>') else {
                break;
            };
            let gt_idx = sp_idx + rel_gt;
            let attrs = &inner[sp_idx + 5..gt_idx];
            if attrs.trim_end().ends_with('/') {
                pos = gt_idx + 1;
                continue;
            }
            // If this is a container `<span ttm:role="x-bg">` with nested timed spans, step into it cleanly
            let after_gt = &inner[gt_idx + 1..];
            let next_open = after_gt.find("<span");
            let next_close = after_gt.find("</span>");
            if let (Some(no), Some(nc)) = (next_open, next_close) {
                if no < nc {
                    pos = gt_idx + 1;
                    continue;
                }
            }
            let Some(rel_end_sp) = after_gt.find("</span>") else {
                break;
            };
            let raw_txt = decode_xml_entities(&strip_xml_tags(&after_gt[..rel_end_sp]));
            pos = gt_idx + 1 + rel_end_sp + 7;

            if raw_txt.is_empty() {
                continue;
            }
            let st = extract_xml_attr(attrs, "begin")
                .and_then(|v| parse_ttml_time(&v))
                .or(p_begin)
                .unwrap_or(0.0);
            let et = extract_xml_attr(attrs, "end")
                .and_then(|v| parse_ttml_time(&v))
                .unwrap_or(st + 0.30)
                .max(st + 0.04);
            if first_ts.is_none() {
                first_ts = Some(st);
            }
            full_text.push_str(&raw_txt);
            let ends_ws = raw_txt.ends_with(char::is_whitespace);
            spans.push(LyricWordSpan {
                start_secs: st,
                end_secs: et,
                text: raw_txt,
                is_part_of_word: !ends_ws,
            });
        } else {
            let tail = decode_xml_entities(&strip_xml_tags(&inner[pos..]));
            let t_trim = tail.trim();
            if !t_trim.is_empty() {
                if !full_text.ends_with(' ') && !full_text.is_empty() {
                    full_text.push(' ');
                }
                full_text.push_str(t_trim);
            }
            break;
        }
    }

    (full_text, spans, first_ts)
}

fn strip_xml_tags(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_tag = false;
    for ch in s.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out
}

fn extract_track_isrc(track_path: &Path) -> Option<String> {
    let tagged = lofty::read_from_path(track_path).ok()?;
    for tag in tagged.tags() {
        if let Some(isrc) = tag.get_string(&ItemKey::Isrc) {
            let clean: String = isrc.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
            if clean.len() == 12 {
                return Some(clean.to_ascii_uppercase());
            }
        }
        for item in tag.items() {
            if let ItemKey::Unknown(k) = item.key() {
                let kl = k.trim().to_ascii_lowercase();
                if kl == "isrc" || kl == "tsrc" {
                    if let Some(val) = item.value().text() {
                        let clean: String =
                            val.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
                        if clean.len() == 12 {
                            return Some(clean.to_ascii_uppercase());
                        }
                    }
                }
            }
        }
    }
    None
}

/// Synthesizes smooth proportional word-by-word spans for line-synced lyrics that lack syllable tags,
/// ensuring progressive word-by-word karaoke fill works across 100% of synced tracks!
pub fn synthesize_proportional_word_spans(
    text: &str,
    line_start_secs: f64,
    next_line_secs: f64,
) -> Vec<LyricWordSpan> {
    let words: Vec<&str> = text.split_whitespace().collect();
    if words.is_empty() {
        return Vec::new();
    }
    let total_chars: usize = words.iter().map(|w| w.chars().count().max(1)).sum();
    if total_chars == 0 {
        return Vec::new();
    }
    let natural_sing_secs = (total_chars as f64 * 0.082).clamp(0.55, 5.4);
    let avail_window = (next_line_secs - line_start_secs - 0.06).max(0.28);
    let active_dur = avail_window.min(natural_sing_secs);

    let mut spans = Vec::with_capacity(words.len());
    let mut cursor_t = line_start_secs;
    for (idx, w) in words.iter().enumerate() {
        let weight = w.chars().count().max(1) as f64 / total_chars as f64;
        let seg_dur = (active_dur * weight).max(0.045);
        let end_t = if idx + 1 == words.len() {
            (line_start_secs + active_dur).max(cursor_t + 0.045)
        } else {
            cursor_t + seg_dur
        };
        let mut piece = (*w).to_string();
        if idx + 1 < words.len() {
            piece.push(' ');
        }
        spans.push(LyricWordSpan {
            start_secs: cursor_t,
            end_secs: end_t,
            text: piece,
            is_part_of_word: false,
        });
        cursor_t = end_t;
    }
    spans
}

fn spicy_https_get_status(url: &str, bearer_key: &str) -> Result<(u16, String), ()> {
    let auth = format!("Bearer {}", bearer_key.trim());
    let headers = [
        ("Authorization", auth.as_str()),
        ("Accept", "application/json"),
    ];
    let resp = crate::http::get(url, &headers, 8).map_err(|_| ())?;
    if resp.status == 0 {
        return Err(());
    }
    Ok((resp.status, resp.text()))
}

pub fn spicy_cache_hash(title: &str, artist: &str, duration_secs: f64) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    artist.trim().to_lowercase().hash(&mut hasher);
    title.trim().to_lowercase().hash(&mut hasher);
    ((duration_secs.round() as i64) / 2).hash(&mut hasher);
    hasher.finish()
}

pub fn has_cached_spicy_lyrics(
    title: &str,
    artist: &str,
    duration_secs: f64,
    cache_root: &Path,
) -> bool {
    let h = spicy_cache_hash(title, artist, duration_secs);
    cache_root
        .join("spicy_cache")
        .join(format!("sl_{h:016x}.json"))
        .is_file()
}

pub fn has_cached_spicy_miss(
    title: &str,
    artist: &str,
    duration_secs: f64,
    cache_root: &Path,
) -> bool {
    let h = spicy_cache_hash(title, artist, duration_secs);
    cache_root
        .join("spicy_cache")
        .join(format!("sl_v2_{h:016x}.miss"))
        .is_file()
}

pub fn sanitize_lyrics_title(raw: &str) -> String {
    let mut base = raw.trim().to_string();
    for sep in [" | ", " // "] {
        if let Some((left, _)) = base.split_once(sep) {
            let l = left.trim();
            if !l.is_empty() {
                base = l.to_string();
            }
        }
    }

    const NOISE_KEYWORDS: &[&str] = &[
        "official",
        "music video",
        "lyric",
        "lyrics",
        "audio",
        "visualizer",
        "mv",
        "m/v",
        "hd",
        "4k",
        "hq",
        "clip",
        "клип",
        "премьера",
        "текст",
        "лирик",
        "feat",
        "ft.",
        "prod.",
        "explicit",
        "clean",
        "radio edit",
        "remaster",
        "version",
        "topic",
        "video",
        "видео",
    ];

    let mut out = String::with_capacity(base.len());
    let chars: Vec<char> = base.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let open = chars[i];
        let close = match open {
            '(' => Some(')'),
            '[' => Some(']'),
            '【' => Some('】'),
            _ => None,
        };
        if let Some(close_ch) = close {
            if let Some(rel_end) = chars[i + 1..].iter().position(|&c| c == close_ch) {
                let end_idx = i + 1 + rel_end;
                let inner: String = chars[i + 1..end_idx].iter().collect();
                let inner_low = inner.to_lowercase();
                if NOISE_KEYWORDS.iter().any(|kw| inner_low.contains(kw)) {
                    i = end_idx + 1;
                    continue;
                }
            }
        }
        out.push(open);
        i += 1;
    }

    let collapsed = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let trimmed = collapsed
        .trim_matches(|c: char| c.is_whitespace() || matches!(c, '-' | '—' | '–' | '|' | '/'))
        .trim();
    if trimmed.is_empty() {
        raw.trim().to_string()
    } else {
        trimmed.to_string()
    }
}

fn strip_all_brackets(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut depth_paren = 0usize;
    let mut depth_square = 0usize;
    let mut depth_cjk = 0usize;
    for ch in raw.chars() {
        match ch {
            '(' => depth_paren += 1,
            ')' if depth_paren > 0 => depth_paren -= 1,
            '[' => depth_square += 1,
            ']' if depth_square > 0 => depth_square -= 1,
            '【' => depth_cjk += 1,
            '】' if depth_cjk > 0 => depth_cjk -= 1,
            _ if depth_paren == 0 && depth_square == 0 && depth_cjk == 0 => out.push(ch),
            _ => {}
        }
    }
    let collapsed = out.split_whitespace().collect::<Vec<_>>().join(" ");
    collapsed
        .trim_matches(|c: char| c.is_whitespace() || matches!(c, '-' | '—' | '–' | '|' | '/'))
        .trim()
        .to_string()
}

pub fn sanitize_lyrics_artist(raw: &str) -> String {
    let mut s = raw.trim().to_string();
    for suffix in [" - Topic", "VEVO", "vevo", " - Official", " Official"] {
        if let Some(stripped) = s.strip_suffix(suffix) {
            let t = stripped.trim();
            if !t.is_empty() {
                s = t.to_string();
            }
        }
    }
    let sb = s.as_bytes();
    for sep in [",", ";", "/", " feat.", " feat ", " ft.", " ft ", " & ", " x "] {
        let nb = sep.as_bytes();
        if nb.len() <= sb.len() {
            for i in 0..=(sb.len() - nb.len()) {
                if s.is_char_boundary(i)
                    && s.is_char_boundary(i + nb.len())
                    && sb[i..i + nb.len()].eq_ignore_ascii_case(nb)
                {
                    let head = s[..i].trim();
                    if !head.is_empty() {
                        return head.to_string();
                    }
                    break;
                }
            }
        }
    }
    s.trim().to_string()
}

fn has_cyrillic(s: &str) -> bool {
    s.chars().any(|c| ('\u{0400}'..='\u{04FF}').contains(&c))
}

fn has_latin(s: &str) -> bool {
    s.chars().any(|c| c.is_ascii_alphabetic())
}

pub fn cyrillic_to_latin(input: &str) -> String {
    let mut out = String::with_capacity(input.len() * 2);
    for ch in input.chars() {
        let lower = ch.to_lowercase().next().unwrap_or(ch);
        let mapped = match lower {
            'а' => "a",
            'б' => "b",
            'в' => "v",
            'г' => "g",
            'д' => "d",
            'е' => "e",
            'ё' => "yo",
            'ж' => "zh",
            'з' => "z",
            'и' => "i",
            'й' => "y",
            'к' => "k",
            'л' => "l",
            'м' => "m",
            'н' => "n",
            'о' => "o",
            'п' => "p",
            'р' => "r",
            'с' => "s",
            'т' => "t",
            'у' => "u",
            'ф' => "f",
            'х' => "kh",
            'ц' => "ts",
            'ч' => "ch",
            'ш' => "sh",
            'щ' => "shch",
            'ъ' | 'ь' => "",
            'ы' => "y",
            'э' => "e",
            'ю' => "yu",
            'я' => "ya",
            'і' => "i",
            'ї' => "yi",
            'є' => "ye",
            'ґ' => "g",
            _ => {
                out.push(ch);
                continue;
            }
        };
        if ch.is_uppercase() && !mapped.is_empty() {
            let mut mchars = mapped.chars();
            if let Some(first) = mchars.next() {
                for uc in first.to_uppercase() {
                    out.push(uc);
                }
                out.push_str(mchars.as_str());
            }
        } else {
            out.push_str(mapped);
        }
    }
    out
}

pub fn latin_to_cyrillic(input: &str) -> String {
    let chars: Vec<char> = input.chars().collect();
    let mut out = String::with_capacity(chars.len());
    let mut i = 0;
    while i < chars.len() {
        let rest_low: String = chars[i..].iter().take(4).collect::<String>().to_lowercase();
        let (consume, cyr) = if rest_low.starts_with("shch") {
            (4, 'щ')
        } else if rest_low.starts_with("zh") {
            (2, 'ж')
        } else if rest_low.starts_with("kh") {
            (2, 'х')
        } else if rest_low.starts_with("ts") {
            (2, 'ц')
        } else if rest_low.starts_with("ch") {
            (2, 'ч')
        } else if rest_low.starts_with("sh") {
            (2, 'ш')
        } else if rest_low.starts_with("yu") {
            (2, 'ю')
        } else if rest_low.starts_with("ya") {
            (2, 'я')
        } else if rest_low.starts_with("yo") {
            (2, 'ё')
        } else if rest_low.starts_with("ye") {
            (2, 'е')
        } else {
            let c = match chars[i].to_ascii_lowercase() {
                'a' => 'а',
                'b' => 'б',
                'c' => 'к',
                'd' => 'д',
                'e' => 'е',
                'f' => 'ф',
                'g' => 'г',
                'h' => 'х',
                'i' => 'и',
                'j' => 'й',
                'k' => 'к',
                'l' => 'л',
                'm' => 'м',
                'n' => 'н',
                'o' => 'о',
                'p' => 'п',
                'q' => 'к',
                'r' => 'р',
                's' => 'с',
                't' => 'т',
                'u' => 'у',
                'v' => 'в',
                'w' => 'в',
                'x' => 'к',
                'y' => 'й',
                'z' => 'з',
                other => {
                    out.push(other);
                    i += 1;
                    continue;
                }
            };
            (1, c)
        };
        if chars[i].is_uppercase() {
            for uc in cyr.to_uppercase() {
                out.push(uc);
            }
        } else {
            out.push(cyr);
        }
        i += consume;
    }
    out
}

fn normalize_match_key(s: &str) -> String {
    let stripped = strip_all_brackets(s);
    let mut out = String::with_capacity(stripped.len());
    let mut last_space = true;
    for ch in stripped.chars() {
        let low = ch.to_lowercase().next().unwrap_or(ch);
        let mapped = if low == 'ё' { 'е' } else { low };
        if mapped.is_alphanumeric() {
            out.push(mapped);
            last_space = false;
        } else if !last_space {
            out.push(' ');
            last_space = true;
        }
    }
    out.trim().to_string()
}

fn scripts_loosely_equal(a: &str, b: &str) -> bool {
    let ka = normalize_match_key(a);
    let kb = normalize_match_key(b);
    if ka.is_empty() || kb.is_empty() {
        return false;
    }
    if ka == kb {
        return true;
    }
    let la = normalize_match_key(&cyrillic_to_latin(&ka));
    let lb = normalize_match_key(&cyrillic_to_latin(&kb));
    if !la.is_empty() && la == lb {
        return true;
    }
    if la.len() >= 4 && lb.len() >= 4 && (la.contains(&lb) || lb.contains(&la)) {
        return true;
    }
    false
}

fn collect_spicy_search_candidates(
    search_json: &str,
    want_title: &str,
    want_artist: &str,
    duration_secs: f64,
    out: &mut Vec<(i32, String)>,
) {
    let Ok(val) = serde_json::from_str::<serde_json::Value>(search_json) else {
        return;
    };
    let Some(results) = val
        .get("Body")
        .and_then(|b| b.get("results"))
        .and_then(|r| r.as_array())
    else {
        return;
    };

    for res in results {
        let Some(id) = res.get("id").and_then(|i| i.as_str()).filter(|s| !s.is_empty()) else {
            continue;
        };
        let tier = res.get("tier").and_then(|t| t.as_str()).unwrap_or("");
        let res_title = res.get("title").and_then(|t| t.as_str()).unwrap_or("");
        let res_dur = res.get("duration").and_then(|d| d.as_f64()).unwrap_or(0.0);
        let dur_close =
            duration_secs <= 1.0 || res_dur <= 1.0 || (res_dur - duration_secs).abs() <= 12.0;

        let title_matches = scripts_loosely_equal(res_title, want_title);
        let artist_matches = !want_artist.trim().is_empty()
            && res
                .get("artists")
                .and_then(|a| a.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str())
                        .any(|cand_art| scripts_loosely_equal(cand_art, want_artist))
                })
                .unwrap_or(false);

        let score = match tier {
            "exact" => 100,
            "likely" => 80,
            "related" | "other_artist" if title_matches && artist_matches => 70,
            "related" | "other_artist" if title_matches && dur_close => 50,
            _ => continue,
        };

        if let Some(existing) = out.iter_mut().find(|(_, eid)| eid == id) {
            if score > existing.0 {
                existing.0 = score;
            }
        } else {
            out.push((score, id.to_string()));
        }
    }
    out.sort_by(|a, b| b.0.cmp(&a.0));
}

/// Queries `api.spicylyrics.org` using VOID's built-in publishable key (`sl_pk_...`) and local `spicy_cache/`.
pub fn lookup_spicy_lyrics_for_track(
    track_path: &Path,
    title: &str,
    artist: &str,
    album: &str,
    duration_secs: f64,
    cache_root: &Path,
    force_refresh: bool,
) -> SpicyLookupOutcome {
    let cache_dir = cache_root.join("spicy_cache");
    let _ = fs::create_dir_all(&cache_dir);

    let hash = spicy_cache_hash(title, artist, duration_secs);
    let cache_file = cache_dir.join(format!("sl_{hash:016x}.json"));
    let miss_file = cache_dir.join(format!("sl_v2_{hash:016x}.miss"));

    if force_refresh {
        let _ = fs::remove_file(&miss_file);
    } else if let Ok(cached_json) = fs::read_to_string(&cache_file) {
        if let Some(doc) = LyricsDocument::parse_spicy_json(&cached_json) {
            return SpicyLookupOutcome::Found(doc);
        }
    }

    let api_key = BUILTIN_SPICY_PUBLIC_KEY;

    // Fast path for Spotify virtual tracks (`spotify://<22-char-id>`): direct SpicyLyrics ID lookup!
    if let Some(sp_id) = track_path.to_str().and_then(|s| s.strip_prefix("spotify://")) {
        if sp_id.len() == 22 && sp_id.chars().all(|c| c.is_ascii_alphanumeric()) {
            let lyr_url = format!(
                "https://api.spicylyrics.org/v1/lyrics/{}",
                crate::http::url_encode(sp_id)
            );
            if let Ok((status, lyr_json)) = spicy_https_get_status(&lyr_url, api_key) {
                if (200..300).contains(&status) {
                    if let Some(doc) = LyricsDocument::parse_spicy_json(&lyr_json) {
                        let _ = fs::write(&cache_file, lyr_json.as_bytes());
                        let _ = fs::remove_file(&miss_file);
                        return SpicyLookupOutcome::Found(doc);
                    }
                }
            }
        }
    }

    let mut clean_title = sanitize_lyrics_title(title);
    let mut clean_artist = sanitize_lyrics_artist(artist);
    let artist_is_placeholder = clean_artist.is_empty()
        || clean_artist.eq_ignore_ascii_case("YouTube Music")
        || clean_artist.eq_ignore_ascii_case("Unknown Artist")
        || clean_artist == "Неизвестный артист";
    if artist_is_placeholder {
        for sep in [" - ", " — ", " – "] {
            if let Some((left, right)) = clean_title.split_once(sep) {
                let l = sanitize_lyrics_artist(left);
                let r = sanitize_lyrics_title(right);
                if !l.is_empty() && !r.is_empty() {
                    clean_artist = l;
                    clean_title = r;
                    break;
                }
            }
        }
    }
    if clean_title.is_empty() {
        return SpicyLookupOutcome::NotFound;
    }

    let base_title = {
        let s = strip_all_brackets(&clean_title);
        if s.is_empty() {
            clean_title.clone()
        } else {
            s
        }
    };

    let has_valid_album = !album.trim().is_empty()
        && !album.contains("Неизвестный")
        && !album.eq_ignore_ascii_case("Unknown Album");

    let mut passes: Vec<(String, String, bool, bool)> = Vec::new();
    let mut push_pass = |qt: String, qa: String, use_alb: bool, use_dur: bool| {
        let qt = qt.trim().to_string();
        let qa = qa.trim().to_string();
        if qt.is_empty() {
            return;
        }
        let item = (qt, qa, use_alb, use_dur);
        if !passes.contains(&item) {
            passes.push(item);
        }
    };

    if has_valid_album {
        push_pass(clean_title.clone(), clean_artist.clone(), true, true);
    }
    push_pass(clean_title.clone(), clean_artist.clone(), false, true);
    if base_title != clean_title {
        push_pass(base_title.clone(), clean_artist.clone(), false, true);
    }
    if has_cyrillic(&clean_artist) {
        push_pass(base_title.clone(), cyrillic_to_latin(&clean_artist), false, true);
    }
    if has_cyrillic(&base_title) {
        push_pass(
            cyrillic_to_latin(&base_title),
            cyrillic_to_latin(&clean_artist),
            false,
            true,
        );
    }
    if has_latin(&base_title) && !has_cyrillic(&base_title) {
        push_pass(latin_to_cyrillic(&base_title), clean_artist.clone(), false, true);
        if has_latin(&clean_artist) {
            push_pass(
                latin_to_cyrillic(&base_title),
                latin_to_cyrillic(&clean_artist),
                false,
                true,
            );
        }
    }
    // No-duration fallback for YouTube videos with intro/outro silence
    push_pass(
        base_title.clone(),
        if has_cyrillic(&clean_artist) {
            cyrillic_to_latin(&clean_artist)
        } else {
            clean_artist.clone()
        },
        false,
        false,
    );
    // Title-only fallback (when channel/uploader name differs from artist)
    push_pass(base_title.clone(), String::new(), false, true);
    if has_cyrillic(&base_title) {
        push_pass(cyrillic_to_latin(&base_title), String::new(), false, true);
    }

    let mut candidate_ids: Vec<(i32, String)> = Vec::new();
    let mut had_network_ok = false;

    for (q_title, q_artist, use_alb, use_dur) in passes.into_iter().take(6) {
        let mut search_url = format!(
            "https://api.spicylyrics.org/v1/tracks/search?title={}",
            crate::http::url_encode(&q_title),
        );
        if !q_artist.is_empty() {
            search_url.push_str(&format!("&artist={}", crate::http::url_encode(&q_artist)));
        }
        if use_alb && has_valid_album {
            search_url.push_str(&format!("&album={}", crate::http::url_encode(album.trim())));
        }
        if use_dur && duration_secs > 1.0 {
            search_url.push_str(&format!("&duration={duration_secs:.3}"));
        }

        match spicy_https_get_status(&search_url, api_key) {
            Ok((status, raw)) if (200..300).contains(&status) => {
                had_network_ok = true;
                collect_spicy_search_candidates(
                    &raw,
                    &base_title,
                    &clean_artist,
                    duration_secs,
                    &mut candidate_ids,
                );
                if candidate_ids.first().map(|(s, _)| *s >= 70).unwrap_or(false) {
                    break;
                }
            }
            Ok((429, _)) | Ok((500..=599, _)) | Err(()) => {
                if !had_network_ok {
                    return SpicyLookupOutcome::NetworkError;
                }
            }
            _ => {}
        }
    }

    // Also include embedded ISRC if present in the lossless/audio file tags
    if let Some(isrc) = extract_track_isrc(track_path) {
        if !candidate_ids.iter().any(|(_, id)| id == &isrc) {
            candidate_ids.push((90, isrc));
            candidate_ids.sort_by(|a, b| b.0.cmp(&a.0));
        }
    }

    for (_, cid) in candidate_ids {
        let lyr_url = format!(
            "https://api.spicylyrics.org/v1/lyrics/{}",
            crate::http::url_encode(&cid)
        );
        match spicy_https_get_status(&lyr_url, api_key) {
            Ok((status, lyr_json)) if (200..300).contains(&status) => {
                had_network_ok = true;
                if let Some(doc) = LyricsDocument::parse_spicy_json(&lyr_json) {
                    let _ = fs::write(&cache_file, lyr_json.as_bytes());
                    let _ = fs::remove_file(&miss_file);
                    return SpicyLookupOutcome::Found(doc);
                }
            }
            Ok((404, _)) => {
                had_network_ok = true;
            }
            Ok((429, _)) | Ok((500..=599, _)) | Err(()) => {
                if !had_network_ok {
                    return SpicyLookupOutcome::NetworkError;
                }
            }
            _ => {}
        }
    }

    if had_network_ok {
        let _ = fs::write(&miss_file, b"404");
        SpicyLookupOutcome::NotFound
    } else {
        SpicyLookupOutcome::NetworkError
    }
}

/// Complete lyrics resolution pipeline strictly following VOID's priority order:
/// 1) Explicit user-attached file override (unless `force_spicy_refresh` is requested)
/// 2) SpicyLyrics auto-scan (`sl_pk_...` + local `spicy_cache/`)
/// 3) Local `.ttml` / `.lrc` sidecar file & embedded `FLAC` / audio tags
/// 4) Missing -> triggers UI Error Screen with `[↻ Перезагрузить SpicyLyrics]` and `[+ Приложить файл]`!
pub fn resolve_track_lyrics_pipeline(
    track_path: &Path,
    title: &str,
    artist: &str,
    album: &str,
    duration_secs: f64,
    custom_override: Option<&Path>,
    enable_spicy: bool,
    cache_root: &Path,
    force_spicy_refresh: bool,
) -> ResolvedLyricsResult {
    if !force_spicy_refresh {
        if let Some(custom) = custom_override {
            if let Some(doc) = LyricsDocument::from_file(custom) {
                return ResolvedLyricsResult::Found(doc);
            }
        }
    }

    let mut spicy_network_err = false;
    if enable_spicy || force_spicy_refresh {
        match lookup_spicy_lyrics_for_track(
            track_path,
            title,
            artist,
            album,
            duration_secs,
            cache_root,
            force_spicy_refresh,
        ) {
            SpicyLookupOutcome::Found(doc) => return ResolvedLyricsResult::Found(doc),
            SpicyLookupOutcome::NotFound => {}
            SpicyLookupOutcome::NetworkError => {
                spicy_network_err = true;
            }
        }
    }

    // Fallback: search `.lrc` / `.ttml` sidecar files and embedded `FLAC` / audio tags!
    let local_doc = LyricsDocument::load_for_track(track_path, custom_override);
    if !local_doc.is_empty() {
        return ResolvedLyricsResult::Found(local_doc);
    }

    ResolvedLyricsResult::Missing { spicy_network_err }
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
    let mut cmd = std::process::Command::new(crate::streaming::ytmusic::resolve_cli_binary("ffprobe"));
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
        0x85 => '…',
        0x91 => '‘',
        0x92 => '’',
        0x93 => '“',
        0x94 => '”',
        0x95 => '•',
        0x96 => '-',
        0x97 => '-',
        0xA8 => 'Ё',
        0xB8 => 'ё',
        0xAA => 'Є',
        0xAF => 'Ї',
        0xB2 => 'І',
        0xB3 => 'і',
        0xB9 => '№',
        0xBA => 'є',
        0xBF => 'ї',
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

    #[test]
    fn parses_spicylyrics_syllable_json_and_ttml() {
        let spicy_json = r#"{
            "Status": 200,
            "Type": "object",
            "Body": {
                "Type": "Syllable",
                "source": "spicy_lyrics",
                "UploadAttribution": {
                    "Uploader": { "id": "1", "username": "spikerko", "url": "https://spicylyrics.org/uid/1" }
                },
                "Content": [
                    {
                        "Type": "Vocal",
                        "OppositeAligned": false,
                        "Lead": {
                            "StartTime": 7.0,
                            "EndTime": 9.0,
                            "Syllables": [
                                { "Text": "Звук", "StartTime": 7.0, "EndTime": 7.5, "IsPartOfWord": false },
                                { "Text": "дол", "StartTime": 7.5, "EndTime": 7.9, "IsPartOfWord": true },
                                { "Text": "бит", "StartTime": 7.9, "EndTime": 8.4, "IsPartOfWord": false }
                            ]
                        }
                    }
                ]
            }
        }"#;
        let doc = LyricsDocument::parse_str(spicy_json);
        assert!(doc.is_synced);
        assert_eq!(doc.lines.len(), 1);
        assert_eq!(doc.lines[0].text, "Звук долбит");
        assert_eq!(doc.lines[0].word_spans.len(), 3);
        assert_eq!(doc.lines[0].word_spans[0].text, "Звук ");
        assert_eq!(doc.lines[0].word_spans[1].text, "дол");
        assert_eq!(doc.lines[0].word_spans[2].text, "бит");
        assert!(doc.attribution.as_ref().and_then(|a| a.uploader.as_ref()).is_some());

        let ttml = r#"<tt xmlns="http://www.w3.org/ns/ttml" xmlns:ttm="http://www.w3.org/ns/ttml#metadata">
            <body><div>
                <p begin="00:10.20" end="00:13.00" ttm:agent="v2"><span begin="00:10.20" end="00:11.00">Web</span> <span begin="00:11.00" end="00:12.50">2.0</span></p>
            </div></body>
        </tt>"#;
        let tdoc = LyricsDocument::parse_str(ttml);
        assert!(tdoc.is_synced);
        assert_eq!(tdoc.lines.len(), 1);
        assert!(tdoc.lines[0].opposite_aligned);
        assert_eq!(tdoc.lines[0].text, "Web 2.0");
        assert_eq!(tdoc.lines[0].word_spans.len(), 2);
    }

    #[test]
    fn synthesizes_word_spans_for_line_synced_lyrics() {
        let line_lrc = "[00:10.00]Каждый слог горит плавно\n[00:14.00]Следующая строка\n";
        let doc = LyricsDocument::parse_str(line_lrc);
        assert!(doc.is_synced);
        assert_eq!(doc.lines[0].word_spans.len(), 4);
        assert_eq!(doc.lines[0].word_spans[0].text, "Каждый ");
        assert_eq!(doc.lines[0].word_spans[3].text, "плавно");
        assert!(doc.lines[0].word_spans[0].end_secs > doc.lines[0].word_spans[0].start_secs);
    }

    #[test]
    fn sanitizes_youtube_video_noise_from_titles() {
        assert_eq!(
            sanitize_lyrics_title("Спокойная ночь (Music Video) [HD]"),
            "Спокойная ночь"
        );
        assert_eq!(
            sanitize_lyrics_title("Get Lucky (feat. Pharrell Williams) (Official Audio) | VEVO"),
            "Get Lucky"
        );
        assert_eq!(
            sanitize_lyrics_artist("Кино - Topic"),
            "Кино"
        );
    }

    #[test]
    fn transliterates_cyrillic_and_latin_bidirectionally() {
        assert_eq!(cyrillic_to_latin("Кино"), "Kino");
        assert_eq!(cyrillic_to_latin("Спокойная ночь"), "Spokoynaya noch");
        assert_eq!(latin_to_cyrillic("Kino"), "Кино");
    }

    #[test]
    fn matches_spicy_candidates_across_cyrillic_and_latin_scripts() {
        let json = r#"{
            "Body": {
                "results": [
                    {
                        "id": "wrong_inst",
                        "title": "Спокойная ночь (Instrumental)",
                        "artists": ["Random"],
                        "duration": 96.0,
                        "tier": "related"
                    },
                    {
                        "id": "0u6SJZRhC1KSguPxLACkt9",
                        "title": "Спокойная ночь",
                        "artists": ["Kino"],
                        "duration": 382.8,
                        "tier": "other_artist"
                    }
                ]
            }
        }"#;
        let mut out = Vec::new();
        collect_spicy_search_candidates(json, "Спокойная ночь", "Кино", 383.0, &mut out);
        assert_eq!(out.first().map(|(_, id)| id.as_str()), Some("0u6SJZRhC1KSguPxLACkt9"));
    }

    #[test]
    fn active_index_handles_blank_lrc_pause_and_overlapping_lines() {
        let lrc = "[00:10.00]First line\n[00:12.00]\n[00:16.50]Second line\n";
        let doc = LyricsDocument::parse_str(lrc);
        assert_eq!(doc.lines.len(), 2, "Blank LRC marker should close previous line instead of adding fake dots");
        assert!(doc.lines[0].has_explicit_end);
        assert!((doc.lines[0].end_secs - 12.0).abs() < 0.01);
        assert_eq!(doc.active_index_at(11.0), Some(0));
        assert_eq!(doc.active_index_at(13.5), None);
        assert_eq!(doc.active_index_at(16.6), Some(1));

        // Overlapping short ad-lib inside a longer line
        let mut overlap = LyricsDocument {
            is_synced: true,
            lines: vec![
                LyricLine {
                    time_secs: 10.0,
                    end_secs: 15.0,
                    text: "Holding long note".into(),
                    word_spans: vec![],
                    bg_text: String::new(),
                    bg_spans: vec![],
                    opposite_aligned: false,
                    has_explicit_end: true,
                    romanized: None,
                    translated: None,
                },
                LyricLine {
                    time_secs: 11.0,
                    end_secs: 11.6,
                    text: "Yeah".into(),
                    word_spans: vec![],
                    bg_text: String::new(),
                    bg_spans: vec![],
                    opposite_aligned: true,
                    has_explicit_end: true,
                    romanized: None,
                    translated: None,
                },
            ],
            ..Default::default()
        };
        assert_eq!(overlap.active_index_at(11.3), Some(1));
        assert_eq!(overlap.active_index_at(12.5), Some(0));
        overlap.lines[1].time_secs = 10.0;
        assert_eq!(overlap.active_index_at(10.1), Some(0));
    }

    #[test]
    fn romanizes_japanese_korean_cyrillic_and_skips_plain_latin() {
        assert_eq!(romanize_lyric_line("Hello world 123!"), None);
        let jp = romanize_lyric_line("こんにちは トーキョー きって").unwrap();
        assert!(jp.contains("konnichiha") || jp.contains("konnichiwa"), "jp={jp}");
        assert!(jp.contains("tookyoo") || jp.contains("tokyoo") || jp.contains("to-kyoo") || jp.contains("kitte"), "jp={jp}");
        assert!(jp.contains("kitte"), "jp={jp}");

        let kr = romanize_lyric_line("안녕하세요 사랑해").unwrap();
        assert!(kr.to_lowercase().contains("annyeonghaseyo"), "kr={kr}");
        assert!(kr.to_lowercase().contains("saranghae"), "kr={kr}");

        let ru = romanize_lyric_line("Спокойная ночь").unwrap();
        assert_eq!(ru, "Spokoynaya noch");
    }
}

/// Returns true when `s` contains CJK Unified Ideographs (Japanese Kanji / Chinese Hanzi)
/// that need network-assisted romaji/pinyin rather than pure phonetic kana/hangul rules.
pub fn has_han_chars(s: &str) -> bool {
    s.chars().any(|c| {
        matches!(
            c as u32,
            0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF
        )
    })
}

fn is_kana(c: char) -> bool {
    matches!(c as u32, 0x3041..=0x3096 | 0x30A1..=0x30FA | 0x30FC)
}

fn to_hiragana(c: char) -> char {
    let code = c as u32;
    if (0x30A1..=0x30F6).contains(&code) {
        char::from_u32(code - 0x60).unwrap_or(c)
    } else {
        c
    }
}

fn kana_digraph(a: char, b: char) -> Option<&'static str> {
    match (a, b) {
        ('き', 'ゃ') => Some("kya"), ('き', 'ゅ') => Some("kyu"), ('き', 'ょ') => Some("kyo"),
        ('し', 'ゃ') => Some("sha"), ('し', 'ゅ') => Some("shu"), ('し', 'ょ') => Some("sho"),
        ('ち', 'ゃ') => Some("cha"), ('ち', 'ゅ') => Some("chu"), ('ち', 'ょ') => Some("cho"),
        ('に', 'ゃ') => Some("nya"), ('に', 'ゅ') => Some("nyu"), ('に', 'ょ') => Some("nyo"),
        ('ひ', 'ゃ') => Some("hya"), ('ひ', 'ゅ') => Some("hyu"), ('ひ', 'ょ') => Some("hyo"),
        ('み', 'ゃ') => Some("mya"), ('み', 'ゅ') => Some("myu"), ('み', 'ょ') => Some("myo"),
        ('り', 'ゃ') => Some("rya"), ('り', 'ゅ') => Some("ryu"), ('り', 'ょ') => Some("ryo"),
        ('ぎ', 'ゃ') => Some("gya"), ('ぎ', 'ゅ') => Some("gyu"), ('ぎ', 'ょ') => Some("gyo"),
        ('じ', 'ゃ') => Some("ja"),  ('じ', 'ゅ') => Some("ju"),  ('じ', 'ょ') => Some("jo"),
        ('ぢ', 'ゃ') => Some("ja"),  ('ぢ', 'ゅ') => Some("ju"),  ('ぢ', 'ょ') => Some("jo"),
        ('び', 'ゃ') => Some("bya"), ('び', 'ゅ') => Some("byu"), ('び', 'ょ') => Some("byo"),
        ('ぴ', 'ゃ') => Some("pya"), ('ぴ', 'ゅ') => Some("pyu"), ('ぴ', 'ょ') => Some("pyo"),
        ('ふ', 'ぁ') => Some("fa"),  ('ふ', 'ぃ') => Some("fi"),  ('ふ', 'ぇ') => Some("fe"),  ('ふ', 'ぉ') => Some("fo"),
        ('て', 'ぃ') => Some("ti"),  ('で', 'ぃ') => Some("di"),  ('う', 'ぃ') => Some("wi"),  ('う', 'ぇ') => Some("we"),
        ('ゔ', 'ぁ') => Some("va"),  ('ゔ', 'ぃ') => Some("vi"),  ('ゔ', 'ぇ') => Some("ve"),  ('ゔ', 'ぉ') => Some("vo"),
        _ => None,
    }
}

fn kana_monograph(c: char) -> Option<&'static str> {
    match c {
        'あ' | 'ぁ' => Some("a"),  'い' | 'ぃ' => Some("i"),  'う' | 'ぅ' => Some("u"),
        'え' | 'ぇ' => Some("e"),  'お' | 'ぉ' => Some("o"),
        'か' => Some("ka"), 'き' => Some("ki"), 'く' => Some("ku"), 'け' => Some("ke"), 'こ' => Some("ko"),
        'さ' => Some("sa"), 'し' => Some("shi"),'す' => Some("su"), 'せ' => Some("se"), 'そ' => Some("so"),
        'た' => Some("ta"), 'ち' => Some("chi"),'つ' => Some("tsu"),'て' => Some("te"), 'と' => Some("to"),
        'な' => Some("na"), 'に' => Some("ni"), 'ぬ' => Some("nu"), 'ね' => Some("ne"), 'の' => Some("no"),
        'は' => Some("ha"), 'ひ' => Some("hi"), 'ふ' => Some("fu"), 'へ' => Some("he"), 'ほ' => Some("ho"),
        'ま' => Some("ma"), 'み' => Some("mi"), 'む' => Some("mu"), 'め' => Some("me"), 'も' => Some("mo"),
        'や' | 'ゃ' => Some("ya"), 'ゆ' | 'ゅ' => Some("yu"), 'よ' | 'ょ' => Some("yo"),
        'ら' => Some("ra"), 'り' => Some("ri"), 'る' => Some("ru"), 'れ' => Some("re"), 'ろ' => Some("ro"),
        'わ' | 'ゎ' => Some("wa"), 'ゐ' => Some("wi"), 'ゑ' => Some("we"), 'を' => Some("wo"), 'ん' => Some("n"),
        'が' => Some("ga"), 'ぎ' => Some("gi"), 'ぐ' => Some("gu"), 'げ' => Some("ge"), 'ご' => Some("go"),
        'ざ' => Some("za"), 'じ' => Some("ji"), 'ず' => Some("zu"), 'ぜ' => Some("ze"), 'ぞ' => Some("zo"),
        'だ' => Some("da"), 'ぢ' => Some("ji"), 'づ' => Some("zu"), 'で' => Some("de"), 'ど' => Some("do"),
        'ば' => Some("ba"), 'び' => Some("bi"), 'ぶ' => Some("bu"), 'べ' => Some("be"), 'ぼ' => Some("bo"),
        'ぱ' => Some("pa"), 'ぴ' => Some("pi"), 'ぷ' => Some("pu"), 'ぺ' => Some("pe"), 'ぽ' => Some("po"),
        'ゔ' => Some("vu"),
        _ => None,
    }
}

fn hangul_syllable_to_rr(c: char) -> Option<String> {
    let code = c as u32;
    if !(0xAC00..=0xD7A3).contains(&code) {
        return None;
    }
    const LEAD: [&str; 19] = [
        "g", "kk", "n", "d", "tt", "r", "m", "b", "pp", "s", "ss", "", "j", "jj", "ch", "k", "t",
        "p", "h",
    ];
    const VOWEL: [&str; 21] = [
        "a", "ae", "ya", "yae", "eo", "e", "yeo", "ye", "o", "wa", "wae", "oe", "yo", "u", "wo",
        "we", "wi", "yu", "eu", "ui", "i",
    ];
    const TAIL: [&str; 28] = [
        "", "k", "k", "k", "n", "n", "n", "t", "l", "l", "l", "l", "l", "l", "l", "l", "m", "p",
        "p", "t", "t", "ng", "t", "t", "k", "t", "p", "t",
    ];
    let idx = (code - 0xAC00) as usize;
    let l = idx / 588;
    let v = (idx % 588) / 28;
    let t = idx % 28;
    Some(format!("{}{}{}", LEAD[l], VOWEL[v], TAIL[t]))
}

/// Fast offline phonetic romanization for Japanese Kana, Korean Hangul, Cyrillic, and Greek.
/// Returns `None` if the line is already plain Latin / punctuation.
pub fn romanize_lyric_line(text: &str) -> Option<String> {
    let trimmed = text.trim();
    if trimmed.is_empty() || trimmed == "• • •" {
        return None;
    }
    let has_non_latin = trimmed.chars().any(|c| {
        is_kana(c)
            || matches!(c as u32, 0xAC00..=0xD7A3)
            || matches!(c, 'А'..='Я' | 'а'..='я' | 'Ё' | 'ё' | 'І' | 'і' | 'Ї' | 'ї' | 'Є' | 'є')
            || matches!(c as u32, 0x0370..=0x03FF)
    });
    if !has_non_latin {
        return None;
    }

    let chars: Vec<char> = trimmed.chars().collect();
    let mut out = String::with_capacity(trimmed.len() * 2);
    let mut i = 0usize;
    let mut geminate = false;
    while i < chars.len() {
        let ch = chars[i];
        if is_kana(ch) {
            if ch == 'ー' {
                if let Some(last) = out.chars().last() {
                    if matches!(last, 'a' | 'i' | 'u' | 'e' | 'o') {
                        out.push(last);
                    }
                }
                i += 1;
                continue;
            }
            let h = to_hiragana(ch);
            if h == 'っ' {
                geminate = true;
                i += 1;
                continue;
            }
            let rom = if i + 1 < chars.len() && is_kana(chars[i + 1]) {
                let h2 = to_hiragana(chars[i + 1]);
                if let Some(di) = kana_digraph(h, h2) {
                    i += 2;
                    Some(di)
                } else {
                    i += 1;
                    kana_monograph(h)
                }
            } else {
                i += 1;
                kana_monograph(h)
            };
            if let Some(r) = rom {
                if geminate {
                    if let Some(first_c) = r.chars().next() {
                        if first_c.is_ascii_alphabetic() {
                            out.push(if r.starts_with("ch") { 't' } else { first_c });
                        }
                    }
                    geminate = false;
                }
                out.push_str(r);
            }
            continue;
        }
        geminate = false;
        if let Some(kr) = hangul_syllable_to_rr(ch) {
            out.push_str(&kr);
            i += 1;
            continue;
        }
        if matches!(ch, 'А'..='Я' | 'а'..='я' | 'Ё' | 'ё' | 'І' | 'і' | 'Ї' | 'ї' | 'Є' | 'є') {
            let start = i;
            while i < chars.len()
                && matches!(
                    chars[i],
                    'А'..='Я' | 'а'..='я' | 'Ё' | 'ё' | 'І' | 'і' | 'Ї' | 'ї' | 'Є' | 'є'
                )
            {
                i += 1;
            }
            let chunk: String = chars[start..i].iter().collect();
            out.push_str(&cyrillic_to_latin(&chunk));
            continue;
        }
        if matches!(ch as u32, 0x0370..=0x03FF) {
            let gr = match ch.to_lowercase().next().unwrap_or(ch) {
                'α' | 'ά' => "a", 'β' => "v", 'γ' => "g", 'δ' => "d", 'ε' | 'έ' => "e",
                'ζ' => "z", 'η' | 'ή' => "i", 'θ' => "th", 'ι' | 'ί' | 'ϊ' => "i", 'κ' => "k",
                'λ' => "l", 'μ' => "m", 'ν' => "n", 'ξ' => "x", 'ο' | 'ό' => "o", 'π' => "p",
                'ρ' => "r", 'σ' | 'ς' => "s", 'τ' => "t", 'υ' | 'ύ' | 'ϋ' => "y", 'φ' => "f",
                'χ' => "ch", 'ψ' => "ps", 'ω' | 'ώ' => "o",
                _ => "",
            };
            if ch.is_uppercase() {
                let mut cs = gr.chars();
                if let Some(f) = cs.next() {
                    out.extend(f.to_uppercase());
                    out.push_str(cs.as_str());
                }
            } else {
                out.push_str(gr);
            }
            i += 1;
            continue;
        }
        out.push(ch);
        i += 1;
    }

    let cleaned = out.trim().to_string();
    if cleaned.is_empty() || cleaned.eq_ignore_ascii_case(trimmed) {
        None
    } else {
        Some(cleaned)
    }
}

pub fn apply_local_romanization(doc: &mut LyricsDocument) {
    for line in &mut doc.lines {
        if line.romanized.is_none() {
            line.romanized = romanize_lyric_line(&line.text);
        }
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
struct CachedLyricsTranslation {
    translations: Vec<Option<String>>,
    romanizations: Vec<Option<String>>,
}

fn lyrics_tr_cache_path(cache_dir: &Path, lines: &[String], target_lang: &str) -> PathBuf {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for l in lines {
        for &b in l.as_bytes() {
            h ^= b as u64;
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
        h ^= 0x0a;
    }
    cache_dir
        .join("lyrics_tr_cache")
        .join(format!("{h:016x}_{target_lang}.json"))
}

fn google_translate_chunk(
    chunk: &[String],
    target_lang: &str,
) -> Result<(Option<String>, Vec<String>, Option<Vec<String>>), String> {
    let joined = chunk.join("\n");
    let url = format!(
        "https://translate.googleapis.com/translate_a/single?client=gtx&sl=auto&tl={}&dt=t&dt=rm",
        crate::http::url_encode(target_lang)
    );
    let resp = crate::http::post_form(&url, &[], &[("q", joined.as_str())], 10)
        .map_err(|e| format!("HTTP error: {e}"))?;
    if !resp.is_success() || resp.body.is_empty() {
        return Err(format!("Translation request failed (HTTP {})", resp.status));
    }
    let val: serde_json::Value =
        serde_json::from_slice(&resp.body).map_err(|e| format!("JSON parse error: {e}"))?;
    let detected_lang = val
        .get(2)
        .and_then(|v| v.as_str())
        .map(|s| s.to_ascii_lowercase());
    let segs = val
        .get(0)
        .and_then(|v| v.as_array())
        .ok_or_else(|| "Unexpected translation payload".to_string())?;

    let mut translated_all = String::new();
    let mut romaji_all = String::new();
    for seg in segs {
        let Some(arr) = seg.as_array() else {
            continue;
        };
        if let Some(t) = arr.first().and_then(|v| v.as_str()) {
            translated_all.push_str(t);
        } else if let Some(rm) = arr.get(3).and_then(|v| v.as_str()) {
            romaji_all.push_str(rm);
        }
    }

    let tr_lines: Vec<String> = translated_all
        .split('\n')
        .map(|s| s.trim().to_string())
        .collect();
    let rm_lines = if romaji_all.trim().is_empty() {
        None
    } else {
        Some(
            romaji_all
                .split('\n')
                .map(|s| s.trim().to_string())
                .collect(),
        )
    };
    Ok((detected_lang, tr_lines, rm_lines))
}

/// Fetches line-by-line lyrics translation + CJK romanization asynchronously (with local disk cache).
pub fn fetch_lyrics_translations_and_romaji(
    lines: &[String],
    target_lang: &str,
    need_translation: bool,
    need_romaji: bool,
    cache_dir: &Path,
) -> Result<(Vec<Option<String>>, Vec<Option<String>>), String> {
    let n = lines.len();
    let mut translations = vec![None; n];
    let mut romanizations = vec![None; n];
    if n == 0 {
        return Ok((translations, romanizations));
    }

    let cache_path = lyrics_tr_cache_path(cache_dir, lines, target_lang);
    if let Ok(bytes) = fs::read(&cache_path) {
        if let Ok(cached) = serde_json::from_slice::<CachedLyricsTranslation>(&bytes) {
            if cached.translations.len() == n && cached.romanizations.len() == n {
                return Ok((cached.translations, cached.romanizations));
            }
        }
    }

    // Fill pure kana/hangul/cyrillic lines locally first
    for (i, line) in lines.iter().enumerate() {
        if !has_han_chars(line) {
            romanizations[i] = romanize_lyric_line(line);
        }
    }

    let need_network = need_translation || (need_romaji && lines.iter().any(|l| has_han_chars(l)));
    if !need_network {
        return Ok((translations, romanizations));
    }

    // Batch non-empty lines into <= 1200-char chunks for clean newline alignment
    let mut active_indices: Vec<usize> = Vec::new();
    let mut active_texts: Vec<String> = Vec::new();
    for (i, l) in lines.iter().enumerate() {
        let t = l.trim();
        if !t.is_empty() && t != "• • •" {
            active_indices.push(i);
            active_texts.push(t.replace('\n', " "));
        }
    }

    let mut cursor = 0usize;
    while cursor < active_texts.len() {
        let mut end = cursor;
        let mut chars_sum = 0usize;
        while end < active_texts.len() {
            let add_len = active_texts[end].chars().count() + 1;
            if end > cursor && chars_sum + add_len > 1200 {
                break;
            }
            chars_sum += add_len;
            end += 1;
        }
        let chunk = &active_texts[cursor..end];
        let (detected_lang, tr_lines, rm_lines) = google_translate_chunk(chunk, target_lang)?;
        let same_lang = detected_lang
            .as_deref()
            .map(|dl| dl.split('-').next().unwrap_or(dl) == target_lang)
            .unwrap_or(false);

        for (offset, &orig_idx) in active_indices[cursor..end].iter().enumerate() {
            let orig = lines[orig_idx].trim();
            if !same_lang {
                if let Some(tr) = tr_lines.get(offset) {
                    if !tr.is_empty() && !tr.eq_ignore_ascii_case(orig) {
                        translations[orig_idx] = Some(tr.clone());
                    }
                }
            }
            if romanizations[orig_idx].is_none() {
                if let Some(rm) = rm_lines.as_ref().and_then(|v| v.get(offset)) {
                    if !rm.is_empty() && !rm.eq_ignore_ascii_case(orig) {
                        romanizations[orig_idx] = Some(rm.clone());
                    }
                }
            }
        }
        cursor = end;
    }

    if let Some(parent) = cache_path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_vec(&CachedLyricsTranslation {
        translations: translations.clone(),
        romanizations: romanizations.clone(),
    }) {
        let _ = fs::write(&cache_path, json);
    }

    Ok((translations, romanizations))
}
