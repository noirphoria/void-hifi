use crate::config::AppConfig;
use crate::models::Track;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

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
        entry.listen_secs += clamped_delta;
        self.total_listen_secs += clamped_delta;

        if count_new_play {
            entry.play_count += 1;
            self.total_plays += 1;
            entry.last_played_unix = now_unix_secs();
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
}
