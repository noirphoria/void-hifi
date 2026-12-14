use crate::config::AppConfig;
use crate::models::Track;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_PLAY_EVENTS: usize = 20_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum StatsTimeRange {
    Days7,
    Days30,
    Year,
    #[default]
    AllTime,
}

impl StatsTimeRange {
    pub const ALL: [StatsTimeRange; 4] = [
        StatsTimeRange::Days7,
        StatsTimeRange::Days30,
        StatsTimeRange::Year,
        StatsTimeRange::AllTime,
    ];

    pub fn label(self, is_ru: bool) -> &'static str {
        match (self, is_ru) {
            (StatsTimeRange::Days7, true) => "7 дней",
            (StatsTimeRange::Days7, false) => "7 Days",
            (StatsTimeRange::Days30, true) => "30 дней",
            (StatsTimeRange::Days30, false) => "30 Days",
            (StatsTimeRange::Year, true) => "Год",
            (StatsTimeRange::Year, false) => "Year",
            (StatsTimeRange::AllTime, true) => "Всё время",
            (StatsTimeRange::AllTime, false) => "All Time",
        }
    }

    pub fn window_secs(self) -> Option<u64> {
        match self {
            StatsTimeRange::Days7 => Some(7 * 86_400),
            StatsTimeRange::Days30 => Some(30 * 86_400),
            StatsTimeRange::Year => Some(365 * 86_400),
            StatsTimeRange::AllTime => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct PlayEvent {
    pub track_key: String,
    pub title: String,
    pub artist: String,
    pub duration_secs: u64,
    pub timestamp_unix: u64,
    pub format: String,
    pub is_hires: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FormatBreakdown {
    pub hires_lossless_count: u64,
    pub cd_lossless_count: u64,
    pub dsd_count: u64,
    pub lossy_count: u64,
    pub total_count: u64,
}

impl FormatBreakdown {
    fn pct(part: u64, total: u64) -> f32 {
        if total == 0 {
            0.0
        } else {
            (part as f32 / total as f32) * 100.0
        }
    }

    pub fn hires_lossless_pct(&self) -> f32 {
        Self::pct(self.hires_lossless_count, self.total_count)
    }

    pub fn cd_lossless_pct(&self) -> f32 {
        Self::pct(self.cd_lossless_count, self.total_count)
    }

    pub fn dsd_pct(&self) -> f32 {
        Self::pct(self.dsd_count, self.total_count)
    }

    pub fn lossy_pct(&self) -> f32 {
        Self::pct(self.lossy_count, self.total_count)
    }

    pub fn total_lossless_pct(&self) -> f32 {
        Self::pct(
            self.hires_lossless_count + self.cd_lossless_count + self.dsd_count,
            self.total_count,
        )
    }

    fn record(&mut self, format: &str, is_hires: bool, weight: u64) {
        if weight == 0 {
            return;
        }
        let upper = format.trim().to_ascii_uppercase();
        if upper.contains("DSD") || upper == "DSF" || upper == "DFF" {
            self.dsd_count += weight;
        } else if is_hires {
            self.hires_lossless_count += weight;
        } else if matches!(
            upper.as_str(),
            "FLAC"
                | "ALAC"
                | "WAV"
                | "WAVE"
                | "AIFF"
                | "AIF"
                | "APE"
                | "WV"
                | "WAVPACK"
                | "PCM"
                | "LOSSLESS"
        ) {
            self.cd_lossless_count += weight;
        } else {
            self.lossy_count += weight;
        }
        self.total_count += weight;
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct StatsRangeSummary {
    pub range: StatsTimeRange,
    pub total_plays: u64,
    pub total_listen_secs: f64,
    pub unique_tracks: usize,
    pub format_breakdown: FormatBreakdown,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct TrackStat {
    pub path: PathBuf,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub genre: String,
    pub play_count: u64,
    pub listen_secs: f64,
    pub last_played_unix: u64,
    #[serde(default)]
    pub format: String,
    #[serde(default)]
    pub is_hires: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AggregatedStat {
    pub name: String,
    pub subtitle: String,
    pub play_count: u64,
    pub listen_secs: f64,
    pub track_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ListeningStats {
    pub total_plays: u64,
    pub total_listen_secs: f64,
    pub tracks: HashMap<PathBuf, TrackStat>,
    #[serde(default)]
    pub play_events: Vec<PlayEvent>,
}

fn infer_format_from_track(track: &Track) -> String {
    let codec = track.codec.trim();
    if !codec.is_empty() && !codec.eq_ignore_ascii_case("unknown") {
        return codec.to_ascii_uppercase();
    }
    infer_format_from_path(&track.path)
}

fn infer_format_from_path(path: &std::path::Path) -> String {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|s| s.trim().to_ascii_uppercase())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "AUDIO".to_string())
}

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

impl ListeningStats {
    pub fn stats_path() -> PathBuf {
        AppConfig::app_data_dir().join("listening_stats.json")
    }

    pub fn load() -> Self {
        let path = Self::stats_path();
        if let Ok(bytes) = fs::read(&path) {
            if let Ok(stats) = serde_json::from_slice::<Self>(&bytes) {
                return stats;
            }
        }
        Self::default()
    }

    pub fn save(&self) {
        if crate::config::disk_writes_disabled() {
            return;
        }
        let path = Self::stats_path();
        if let Ok(json) = serde_json::to_vec_pretty(self) {
            let tmp = path.with_extension("json.tmp");
            if fs::write(&tmp, &json).is_ok() {
                let _ = fs::rename(&tmp, &path).or_else(|_| fs::write(&path, &json));
            } else {
                let _ = fs::write(&path, &json);
            }
        }
    }

    pub fn record_listen_delta(&mut self, track: &Track, delta_secs: f64, count_new_play: bool) {
        if !delta_secs.is_finite() || delta_secs < 0.0 {
            return;
        }
        let clamped_delta = delta_secs.clamp(0.0, 5.0);
        let entry = self
            .tracks
            .entry(track.path.clone())
            .or_insert_with(|| TrackStat {
                path: track.path.clone(),
                ..Default::default()
            });

        entry.title = track.title.clone();
        entry.artist = track.artist.clone();
        entry.album = track.album.clone();
        entry.genre = track.genre.clone();
        let fmt = infer_format_from_track(track);
        let is_hires = track.is_hires();
        entry.format = fmt.clone();
        entry.is_hires = is_hires;
        entry.listen_secs += clamped_delta;
        self.total_listen_secs += clamped_delta;

        if count_new_play {
            let now = now_unix_secs();
            entry.play_count += 1;
            self.total_plays += 1;
            entry.last_played_unix = now;
            self.record_play_event(PlayEvent {
                track_key: track.path.to_string_lossy().into_owned(),
                title: track.title.clone(),
                artist: track.artist.clone(),
                duration_secs: track.duration_secs.max(0.0).round() as u64,
                timestamp_unix: now,
                format: fmt,
                is_hires,
            });
        }
    }

    pub fn record_play_event(&mut self, event: PlayEvent) {
        self.play_events.push(event);
        if self.play_events.len() > MAX_PLAY_EVENTS {
            let excess = self.play_events.len() - MAX_PLAY_EVENTS;
            self.play_events.drain(0..excess);
        }
    }

    pub fn top_tracks_for_range(
        &self,
        range: StatsTimeRange,
        by_plays: bool,
        limit: usize,
    ) -> Vec<TrackStat> {
        self.top_tracks_for_range_at(range, by_plays, limit, now_unix_secs())
    }

    pub fn top_tracks_for_range_at(
        &self,
        range: StatsTimeRange,
        by_plays: bool,
        limit: usize,
        now_unix: u64,
    ) -> Vec<TrackStat> {
        let Some(window) = range.window_secs() else {
            return self.top_tracks(by_plays, limit);
        };
        let cutoff = now_unix.saturating_sub(window);
        let mut by_key: HashMap<&str, TrackStat> = HashMap::new();
        for ev in &self.play_events {
            if ev.timestamp_unix < cutoff {
                continue;
            }
            let entry = by_key.entry(ev.track_key.as_str()).or_insert_with(|| {
                let path = PathBuf::from(&ev.track_key);
                let meta = self.tracks.get(&path);
                TrackStat {
                    path,
                    title: ev.title.clone(),
                    artist: ev.artist.clone(),
                    album: meta.map(|m| m.album.clone()).unwrap_or_default(),
                    genre: meta.map(|m| m.genre.clone()).unwrap_or_default(),
                    play_count: 0,
                    listen_secs: 0.0,
                    last_played_unix: ev.timestamp_unix,
                    format: ev.format.clone(),
                    is_hires: ev.is_hires,
                }
            });
            entry.play_count += 1;
            entry.listen_secs += ev.duration_secs as f64;
            if ev.timestamp_unix > entry.last_played_unix {
                entry.last_played_unix = ev.timestamp_unix;
            }
        }
        let mut list: Vec<TrackStat> = by_key.into_values().collect();
        sort_stat_items(&mut list, by_plays, |t| (t.play_count, t.listen_secs, &t.title));
        list.truncate(limit);
        list
    }

    pub fn summary_for_range(&self, range: StatsTimeRange) -> StatsRangeSummary {
        self.summary_for_range_at(range, now_unix_secs())
    }

    pub fn summary_for_range_at(&self, range: StatsTimeRange, now_unix: u64) -> StatsRangeSummary {
        let Some(window) = range.window_secs() else {
            let mut breakdown = FormatBreakdown::default();
            if !self.play_events.is_empty() {
                for ev in &self.play_events {
                    breakdown.record(&ev.format, ev.is_hires, 1);
                }
            } else {
                for t in self.tracks.values() {
                    if t.play_count == 0 && t.listen_secs < 1.0 {
                        continue;
                    }
                    let fmt = if t.format.trim().is_empty() {
                        infer_format_from_path(&t.path)
                    } else {
                        t.format.clone()
                    };
                    breakdown.record(&fmt, t.is_hires, t.play_count.max(1));
                }
            }
            return StatsRangeSummary {
                range,
                total_plays: self.total_plays,
                total_listen_secs: self.total_listen_secs,
                unique_tracks: self.active_track_count(),
                format_breakdown: breakdown,
            };
        };

        let cutoff = now_unix.saturating_sub(window);
        let mut total_plays = 0u64;
        let mut total_listen_secs = 0.0f64;
        let mut unique = HashSet::new();
        let mut breakdown = FormatBreakdown::default();

        for ev in &self.play_events {
            if ev.timestamp_unix < cutoff {
                continue;
            }
            total_plays += 1;
            total_listen_secs += ev.duration_secs as f64;
            unique.insert(ev.track_key.as_str());
            breakdown.record(&ev.format, ev.is_hires, 1);
        }

        StatsRangeSummary {
            range,
            total_plays,
            total_listen_secs,
            unique_tracks: unique.len(),
            format_breakdown: breakdown,
        }
    }

    pub fn active_track_count(&self) -> usize {
        self.tracks
            .values()
            .filter(|t| t.listen_secs >= 1.0 || t.play_count > 0)
            .count()
    }

    pub fn unique_artist_count(&self) -> usize {
        let mut seen = HashSet::new();
        for t in self.tracks.values() {
            if t.listen_secs < 1.0 && t.play_count == 0 {
                continue;
            }
            for part in t.artist.split(',') {
                let trimmed = part.trim();
                if !trimmed.is_empty() {
                    seen.insert(trimmed.to_lowercase());
                }
            }
        }
        seen.len()
    }

    pub fn top_tracks(&self, by_plays: bool, limit: usize) -> Vec<TrackStat> {
        let mut list: Vec<TrackStat> = self
            .tracks
            .values()
            .filter(|t| t.listen_secs >= 1.0 || t.play_count > 0)
            .cloned()
            .collect();
        sort_stat_items(&mut list, by_plays, |t| (t.play_count, t.listen_secs, &t.title));
        list.truncate(limit);
        list
    }

    pub fn top_artists(&self, by_plays: bool, limit: usize) -> Vec<AggregatedStat> {
        struct Acc {
            display: String,
            play_count: u64,
            listen_secs: f64,
            tracks: HashSet<PathBuf>,
        }
        let mut map: HashMap<String, Acc> = HashMap::new();
        for t in self.tracks.values() {
            if t.listen_secs < 1.0 && t.play_count == 0 {
                continue;
            }
            let mut per_track_seen = HashSet::new();
            for part in t.artist.split(',') {
                let name = part.trim();
                if name.is_empty() {
                    continue;
                }
                let key = name.to_lowercase();
                if !per_track_seen.insert(key.clone()) {
                    continue;
                }
                let acc = map.entry(key).or_insert_with(|| Acc {
                    display: name.to_string(),
                    play_count: 0,
                    listen_secs: 0.0,
                    tracks: HashSet::new(),
                });
                acc.play_count += t.play_count;
                acc.listen_secs += t.listen_secs;
                acc.tracks.insert(t.path.clone());
            }
        }
        let mut out: Vec<AggregatedStat> = map
            .into_values()
            .map(|a| AggregatedStat {
                name: a.display,
                subtitle: String::new(),
                play_count: a.play_count,
                listen_secs: a.listen_secs,
                track_count: a.tracks.len(),
            })
            .collect();
        sort_stat_items(&mut out, by_plays, |a| (a.play_count, a.listen_secs, &a.name));
        out.truncate(limit);
        out
    }

    pub fn top_albums(&self, by_plays: bool, limit: usize) -> Vec<AggregatedStat> {
        struct Acc {
            display: String,
            artist: String,
            play_count: u64,
            listen_secs: f64,
            tracks: HashSet<PathBuf>,
        }
        let mut map: HashMap<String, Acc> = HashMap::new();
        for t in self.tracks.values() {
            if t.listen_secs < 1.0 && t.play_count == 0 {
                continue;
            }
            let album = t.album.trim();
            if album.is_empty() {
                continue;
            }
            let key = album.to_lowercase();
            let acc = map.entry(key).or_insert_with(|| Acc {
                display: album.to_string(),
                artist: t.artist.trim().to_string(),
                play_count: 0,
                listen_secs: 0.0,
                tracks: HashSet::new(),
            });
            acc.play_count += t.play_count;
            acc.listen_secs += t.listen_secs;
            acc.tracks.insert(t.path.clone());
        }
        let mut out: Vec<AggregatedStat> = map
            .into_values()
            .map(|a| AggregatedStat {
                name: a.display,
                subtitle: a.artist,
                play_count: a.play_count,
                listen_secs: a.listen_secs,
                track_count: a.tracks.len(),
            })
            .collect();
        sort_stat_items(&mut out, by_plays, |a| (a.play_count, a.listen_secs, &a.name));
        out.truncate(limit);
        out
    }

    pub fn top_genres(&self, by_plays: bool, limit: usize) -> Vec<AggregatedStat> {
        struct Acc {
            display: String,
            play_count: u64,
            listen_secs: f64,
            tracks: HashSet<PathBuf>,
        }
        let mut map: HashMap<String, Acc> = HashMap::new();
        for t in self.tracks.values() {
            if t.listen_secs < 1.0 && t.play_count == 0 {
                continue;
            }
            let mut per_track_seen = HashSet::new();
            for part in t.genre.split([',', ';', '/']) {
                let genre = part.trim();
                if genre.is_empty() {
                    continue;
                }
                let key = genre.to_lowercase();
                if !per_track_seen.insert(key.clone()) {
                    continue;
                }
                let acc = map.entry(key).or_insert_with(|| Acc {
                    display: genre.to_string(),
                    play_count: 0,
                    listen_secs: 0.0,
                    tracks: HashSet::new(),
                });
                acc.play_count += t.play_count;
                acc.listen_secs += t.listen_secs;
                acc.tracks.insert(t.path.clone());
            }
        }
        let mut out: Vec<AggregatedStat> = map
            .into_values()
            .map(|a| AggregatedStat {
                name: a.display,
                subtitle: String::new(),
                play_count: a.play_count,
                listen_secs: a.listen_secs,
                track_count: a.tracks.len(),
            })
            .collect();
        sort_stat_items(&mut out, by_plays, |a| (a.play_count, a.listen_secs, &a.name));
        out.truncate(limit);
        out
    }

    pub fn clear(&mut self) {
        self.total_plays = 0;
        self.total_listen_secs = 0.0;
        self.tracks.clear();
        self.play_events.clear();
    }
}

fn sort_stat_items<T, F>(items: &mut [T], by_plays: bool, key_fn: F)
where
    F: Fn(&T) -> (u64, f64, &str),
{
    items.sort_by(|a, b| {
        let (pa, sa, na) = key_fn(a);
        let (pb, sb, nb) = key_fn(b);
        let primary = if by_plays {
            pb.cmp(&pa).then_with(|| sb.total_cmp(&sa))
        } else {
            sb.total_cmp(&sa).then_with(|| pb.cmp(&pa))
        };
        primary.then_with(|| na.to_lowercase().cmp(&nb.to_lowercase()))
    });
}

pub fn format_listen_duration(secs: f64, is_ru: bool) -> String {
    let total = secs.max(0.0).floor() as u64;
    let hours = total / 3600;
    let mins = (total % 3600) / 60;
    let rem_s = total % 60;
    if hours > 0 {
        if is_ru {
            format!("{hours} ч {mins} м")
        } else {
            format!("{hours}h {mins}m")
        }
    } else if mins > 0 {
        if is_ru {
            format!("{mins} м {rem_s} с")
        } else {
            format!("{mins}m {rem_s}s")
        }
    } else if is_ru {
        format!("{rem_s} с")
    } else {
        format!("{rem_s}s")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dummy_track(path: &str, title: &str, artist: &str, album: &str, genre: &str) -> Track {
        Track {
            path: PathBuf::from(path),
            title: title.to_string(),
            artist: artist.to_string(),
            artists: Vec::new(),
            album: album.to_string(),
            genre: genre.to_string(),
            duration_secs: 180.0,
            sample_rate: Some(44100),
            bit_depth: Some(16),
            channels: Some(2),
            bitrate_kbps: None,
            codec: "FLAC".to_string(),
            is_lossless: true,
            has_lrc: false,
            file_size: 0,
            file_mtime_secs: 0,
            search_blob: String::new(),
        }
    }

    #[test]
    fn records_listen_time_and_aggregates_top_entities() {
        let mut stats = ListeningStats::default();
        let t1 = dummy_track("a.flac", "Midnight", "Artist A, Artist B", "Nocturne", "Electronic");
        let t2 = dummy_track("b.flac", "Dawn", "Artist A", "Nocturne", "Electronic, Ambient");

        stats.record_listen_delta(&t1, 4.0, true);
        stats.record_listen_delta(&t1, 4.0, false);
        stats.record_listen_delta(&t2, 3.0, true);
        stats.record_listen_delta(&t2, 3.0, true);

        assert_eq!(stats.total_plays, 3);
        assert!((stats.total_listen_secs - 14.0).abs() < 1e-6);
        assert_eq!(stats.active_track_count(), 2);
        assert_eq!(stats.unique_artist_count(), 2);

        let top_by_time = stats.top_tracks(false, 10);
        assert_eq!(top_by_time[0].title, "Midnight");

        let top_by_plays = stats.top_tracks(true, 10);
        assert_eq!(top_by_plays[0].title, "Dawn");
        assert_eq!(top_by_plays[0].play_count, 2);

        let artists = stats.top_artists(false, 10);
        assert_eq!(artists[0].name, "Artist A");
        assert_eq!(artists[0].track_count, 2);
        assert_eq!(artists[0].play_count, 3);
        assert_eq!(artists[1].name, "Artist B");

        let albums = stats.top_albums(false, 10);
        assert_eq!(albums.len(), 1);
        assert_eq!(albums[0].name, "Nocturne");
        assert_eq!(albums[0].track_count, 2);

        let genres = stats.top_genres(false, 10);
        assert_eq!(genres[0].name, "Electronic");
        assert_eq!(genres[0].track_count, 2);
        assert_eq!(genres[1].name, "Ambient");

        assert_eq!(format_listen_duration(42.0, false), "42s");
        assert_eq!(format_listen_duration(125.0, true), "2 м 5 с");
        assert_eq!(format_listen_duration(3900.0, false), "1h 5m");
    }

    #[test]
    fn time_ranges_and_hifi_format_breakdown_work_and_stay_backward_compatible() {
        let legacy_json = r#"{"total_plays":4,"total_listen_secs":600.0,"tracks":{}}"#;
        let decoded: ListeningStats = serde_json::from_str(legacy_json).expect("legacy stats json");
        assert_eq!(decoded.total_plays, 4);
        assert!(decoded.play_events.is_empty());

        let now: u64 = 1_750_000_000;
        let day: u64 = 86_400;
        let mut stats = ListeningStats::default();
        stats.total_plays = 5;
        stats.total_listen_secs = 1000.0;

        stats.record_play_event(PlayEvent {
            track_key: "hires.flac".to_string(),
            title: "HiRes Track".to_string(),
            artist: "Studio".to_string(),
            duration_secs: 240,
            timestamp_unix: now - 2 * day,
            format: "FLAC".to_string(),
            is_hires: true,
        });
        stats.record_play_event(PlayEvent {
            track_key: "hires.flac".to_string(),
            title: "HiRes Track".to_string(),
            artist: "Studio".to_string(),
            duration_secs: 240,
            timestamp_unix: now - 1 * day,
            format: "FLAC".to_string(),
            is_hires: true,
        });
        stats.record_play_event(PlayEvent {
            track_key: "cd.flac".to_string(),
            title: "CD Track".to_string(),
            artist: "Label".to_string(),
            duration_secs: 180,
            timestamp_unix: now - 15 * day,
            format: "FLAC".to_string(),
            is_hires: false,
        });
        stats.record_play_event(PlayEvent {
            track_key: "sacd.dsf".to_string(),
            title: "DSD Track".to_string(),
            artist: "Audiophile".to_string(),
            duration_secs: 300,
            timestamp_unix: now - 90 * day,
            format: "DSD".to_string(),
            is_hires: true,
        });
        stats.record_play_event(PlayEvent {
            track_key: "old.mp3".to_string(),
            title: "Old MP3".to_string(),
            artist: "Archive".to_string(),
            duration_secs: 150,
            timestamp_unix: now - 400 * day,
            format: "MP3".to_string(),
            is_hires: false,
        });

        let s7 = stats.summary_for_range_at(StatsTimeRange::Days7, now);
        assert_eq!(s7.total_plays, 2);
        assert_eq!(s7.unique_tracks, 1);
        assert!((s7.total_listen_secs - 480.0).abs() < 1e-6);
        assert_eq!(s7.format_breakdown.hires_lossless_count, 2);
        assert!((s7.format_breakdown.hires_lossless_pct() - 100.0).abs() < 1e-4);

        let s30 = stats.summary_for_range_at(StatsTimeRange::Days30, now);
        assert_eq!(s30.total_plays, 3);
        assert_eq!(s30.unique_tracks, 2);
        assert_eq!(s30.format_breakdown.cd_lossless_count, 1);

        let sy = stats.summary_for_range_at(StatsTimeRange::Year, now);
        assert_eq!(sy.total_plays, 4);
        assert_eq!(sy.format_breakdown.dsd_count, 1);
        assert_eq!(sy.format_breakdown.lossy_count, 0);
        assert!((sy.format_breakdown.total_lossless_pct() - 100.0).abs() < 1e-4);

        let sall = stats.summary_for_range_at(StatsTimeRange::AllTime, now);
        assert_eq!(sall.format_breakdown.total_count, 5);
        assert_eq!(sall.format_breakdown.lossy_count, 1);
        assert!((sall.format_breakdown.lossy_pct() - 20.0).abs() < 1e-4);

        let top7 = stats.top_tracks_for_range_at(StatsTimeRange::Days7, true, 5, now);
        assert_eq!(top7.len(), 1);
        assert_eq!(top7[0].title, "HiRes Track");
        assert_eq!(top7[0].play_count, 2);
    }

    #[test]
    fn play_events_buffer_caps_at_20000_newest() {
        let mut stats = ListeningStats::default();
        for i in 0..(MAX_PLAY_EVENTS + 25) {
            stats.record_play_event(PlayEvent {
                track_key: format!("t_{i}"),
                title: format!("T{i}"),
                artist: "A".to_string(),
                duration_secs: 60,
                timestamp_unix: i as u64,
                format: "FLAC".to_string(),
                is_hires: false,
            });
        }
        assert_eq!(stats.play_events.len(), MAX_PLAY_EVENTS);
        assert_eq!(stats.play_events.first().unwrap().timestamp_unix, 25);
        assert_eq!(
            stats.play_events.last().unwrap().timestamp_unix,
            (MAX_PLAY_EVENTS + 24) as u64
        );
    }
}
