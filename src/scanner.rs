use crate::config::AppConfig;
use crate::lyrics::{
    extract_embedded_lyrics_from_tagged, has_cached_spicy_lyrics, has_sidecar_lrc,
};
use crate::models::{parse_and_format_artists, Track};
use lofty::config::WriteOptions;
use lofty::file::{AudioFile, TaggedFileExt};
use lofty::picture::{Picture, PictureType};
use lofty::probe::Probe;
use lofty::tag::{Accessor, ItemKey, Tag};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use walkdir::WalkDir;

#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

const LOSSLESS_AUDIO_EXTS: &[&str] = &[
    "flac", "wav", "wave", "aiff", "aif", "alac", "ape", "wv", "dsf", "dff", "pcm", "caf", "tta",
    "tak",
];

const LOSSY_AUDIO_EXTS: &[&str] = &[
    "mp3", "m4a", "aac", "ogg", "oga", "opus", "wma", "mka", "mp2", "ac3", "dts",
];

pub enum ScanEvent {
    Progress { scanned: usize },
    Finished(Vec<Track>),
}

pub fn spawn_library_scan(
    folders: Vec<PathBuf>,
    cached_tracks: Vec<Track>,
) -> mpsc::Receiver<ScanEvent> {
    let (tx, rx) = mpsc::channel();
    thread::Builder::new()
        .name("void-hifi-scanner".to_string())
        .spawn(move || {
            let mut cache_map: std::collections::HashMap<String, Track> =
                std::collections::HashMap::with_capacity(cached_tracks.len());
            for t in cached_tracks {
                if t.file_size > 0 {
                    cache_map.insert(t.path.to_string_lossy().to_lowercase(), t);
                }
            }
            let mut tracks = Vec::new();
            let mut seen = std::collections::HashSet::new();

            for root in folders {
                if !root.exists() {
                    continue;
                }
                for entry in WalkDir::new(&root)
                    .follow_links(false)
                    .into_iter()
                    .filter_map(|e| e.ok())
                {
                    let path = entry.path();
                    if !path.is_file() {
                        continue;
                    }
                    if classify_audio_extension(path).is_none() {
                        continue;
                    }
                    let canonical_key = path.to_string_lossy().to_lowercase();
                    if !seen.insert(canonical_key.clone()) {
                        continue;
                    }

                    let track_opt = if let Some(cached) = cache_map.get(&canonical_key) {
                        let (cur_size, cur_mtime) = read_file_sig(path);
                        if cur_size > 0
                            && cur_size == cached.file_size
                            && cur_mtime == cached.file_mtime_secs
                        {
                            let mut reused = cached.clone();
                            if !reused.has_lrc && has_sidecar_lrc(path) {
                                reused.has_lrc = true;
                            }
                            Some(reused)
                        } else {
                            inspect_audio_file(path)
                        }
                    } else {
                        inspect_audio_file(path)
                    };

                    if let Some(track) = track_opt {
                        let scanned = tracks.len() + 1;
                        if scanned % 10 == 1 {
                            let _ = tx.send(ScanEvent::Progress { scanned });
                        }
                        tracks.push(track);
                    }
                }
            }

            let _ = tx.send(ScanEvent::Finished(tracks));
        })
        .expect("Failed to spawn scanner thread");
    rx
}

fn read_file_sig(path: &Path) -> (u64, u64) {
    let Ok(meta) = fs::metadata(path) else {
        return (0, 0);
    };
    let size = meta.len();
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    (size, mtime)
}

pub fn inspect_single_file(path: &Path) -> Option<Track> {
    inspect_audio_file(path)
}

fn classify_audio_extension(path: &Path) -> Option<(bool, String)> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    if LOSSLESS_AUDIO_EXTS.contains(&ext.as_str()) {
        let codec = match ext.as_str() {
            "wave" => "WAV".to_string(),
            "aif" => "AIFF".to_string(),
            "wv" => "WavPack".to_string(),
            "dsf" | "dff" => "DSD".to_string(),
            other => other.to_ascii_uppercase(),
        };
        return Some((true, codec));
    }
    if LOSSY_AUDIO_EXTS.contains(&ext.as_str()) {
        let codec = match ext.as_str() {
            "m4a" => "M4A".to_string(),
            "oga" => "OGG".to_string(),
            other => other.to_ascii_uppercase(),
        };
        return Some((false, codec));
    }
    None
}

fn inspect_audio_file(path: &Path) -> Option<Track> {
    let (mut is_lossless, mut codec) = classify_audio_extension(path)?;

    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Unknown Track");
    let (fallback_artist, fallback_title) = parse_artist_title_from_stem(stem);

    let mut title = fallback_title;
    let mut raw_artists: Vec<String> = Vec::new();
    let mut album = String::from("Неизвестный альбом");
    let mut genre = String::from("Без жанра");
    let mut duration_secs = 0.0_f64;
    let mut sample_rate = None;
    let mut bit_depth = None;
    let mut channels = None;
    let mut bitrate_kbps = None;
    let mut has_embedded_lrc = false;

    if let Ok(tagged) = lofty::read_from_path(path) {
        let props = tagged.properties();
        duration_secs = props.duration().as_secs_f64();
        sample_rate = props.sample_rate();
        bit_depth = props.bit_depth();
        channels = props.channels();
        bitrate_kbps = props.audio_bitrate().or_else(|| props.overall_bitrate());

        if codec == "M4A" {
            if bit_depth.unwrap_or(0) >= 16 && bitrate_kbps.unwrap_or(0) > 450 {
                is_lossless = true;
                codec = "ALAC".to_string();
            } else {
                codec = "AAC".to_string();
            }
        }

        if extract_embedded_lyrics_from_tagged(&tagged).is_some() {
            has_embedded_lrc = true;
        }

        if let Some(tag) = tagged.primary_tag().or_else(|| tagged.first_tag()) {
            if let Some(t) = tag.title() {
                if !t.trim().is_empty() {
                    title = t.trim().to_string();
                }
            }
            for a_val in tag.get_strings(&ItemKey::TrackArtist) {
                if !a_val.trim().is_empty() {
                    raw_artists.push(a_val.trim().to_string());
                }
            }
            if raw_artists.is_empty() {
                if let Some(a) = tag.artist() {
                    if !a.trim().is_empty() {
                        raw_artists.push(a.trim().to_string());
                    }
                }
            }
            if let Some(al) = tag.album() {
                if !al.trim().is_empty() {
                    album = al.trim().to_string();
                }
            }
            if let Some(g) = tag.genre() {
                if !g.trim().is_empty() {
                    genre = normalize_genre(g.trim());
                }
            }
        }
    }

    // Fallback probe via ffprobe ONLY for exotic audio containers (DSD, APE, TAK) where duration wasn't read
    if duration_secs <= 0.01 {
        if let Some(meta) = ffprobe_metadata(path) {
            if meta.duration_secs > 0.0 {
                duration_secs = meta.duration_secs;
            }
            if sample_rate.is_none() {
                sample_rate = meta.sample_rate;
            }
            if let Some(t) = meta.title {
                if !t.trim().is_empty() {
                    title = t;
                }
            }
            if let Some(a) = meta.artist {
                if !a.trim().is_empty() && raw_artists.is_empty() {
                    raw_artists.push(a);
                }
            }
            if let Some(g) = meta.genre {
                if !g.trim().is_empty() {
                    genre = normalize_genre(&g);
                }
            }
            if meta.has_lyrics {
                has_embedded_lrc = true;
            }
            if let Some(acodec) = meta.audio_codec {
                let ac = acodec.to_ascii_lowercase();
                if matches!(
                    ac.as_str(),
                    "flac" | "alac" | "pcm_s16le" | "pcm_s24le" | "pcm_s32le" | "pcm_f32le" | "wavpack" | "ape"
                ) {
                    is_lossless = true;
                }
                if ac == "alac" {
                    is_lossless = true;
                    codec = "ALAC".to_string();
                }
            }
        }
    }

    if raw_artists.is_empty() {
        raw_artists.push(fallback_artist);
    }
    let (artists, artist) = parse_and_format_artists(&raw_artists, &title);
    let data_dir = AppConfig::app_data_dir();
    let has_lrc = has_embedded_lrc
        || has_sidecar_lrc(path)
        || has_cached_spicy_lyrics(&title, &artist, duration_secs, &data_dir);

    let (file_size, file_mtime_secs) = read_file_sig(path);

    let mut tr = Track {
        path: path.to_path_buf(),
        title,
        artist,
        artists,
        album,
        genre,
        duration_secs,
        sample_rate,
        bit_depth,
        channels,
        bitrate_kbps,
        codec,
        is_lossless,
        has_lrc,
        file_size,
        file_mtime_secs,
        search_blob: String::new(),
    };
    tr.ensure_search_blob();
    Some(tr)
}

fn parse_artist_title_from_stem(stem: &str) -> (String, String) {
    let cleaned = stem.replace('_', " ");
    for sep in [" - ", " – ", " — "] {
        if let Some((left, right)) = cleaned.split_once(sep) {
            let l = left.trim();
            let r = right.trim();
            let l_stripped = l
                .trim_start_matches(|c: char| c.is_ascii_digit() || c == '.' || c == ' ')
                .trim();
            if !l_stripped.is_empty() && !r.is_empty() {
                return (l_stripped.to_string(), r.to_string());
            } else if !r.is_empty() {
                return ("Неизвестный артист".to_string(), r.to_string());
            }
        }
    }
    ("Неизвестный артист".to_string(), cleaned.trim().to_string())
}

fn normalize_genre(raw: &str) -> String {
    let first = raw.split([';', '/', ',']).next().unwrap_or(raw).trim();
    if first.is_empty() {
        "Без жанра".to_string()
    } else {
        first.to_string()
    }
}

struct FfprobeMeta {
    duration_secs: f64,
    sample_rate: Option<u32>,
    audio_codec: Option<String>,
    title: Option<String>,
    artist: Option<String>,
    genre: Option<String>,
    has_lyrics: bool,
}

fn ffprobe_metadata(path: &Path) -> Option<FfprobeMeta> {
    let mut cmd = Command::new(crate::streaming::ytmusic::resolve_cli_binary("ffprobe"));
    cmd.args([
        "-v",
        "quiet",
        "-print_format",
        "json",
        "-show_format",
        "-show_streams",
    ])
    .arg(path)
    .stdout(Stdio::piped())
    .stderr(Stdio::null());

    #[cfg(target_os = "windows")]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let out = cmd.output().ok()?;
    let val: serde_json::Value = serde_json::from_slice(&out.stdout).ok()?;

    let duration_secs = val
        .get("format")
        .and_then(|f| f.get("duration"))
        .and_then(|d| d.as_str())
        .and_then(|s| s.parse::<f64>().ok())
        .unwrap_or(0.0);

    let tags = val.get("format").and_then(|f| f.get("tags"));
    let get_tag = |keys: &[&str]| -> Option<String> {
        let obj = tags?.as_object()?;
        for (k, v) in obj {
            for target in keys {
                if k.eq_ignore_ascii_case(target) {
                    if let Some(s) = v.as_str() {
                        if !s.trim().is_empty() {
                            return Some(s.trim().to_string());
                        }
                    }
                }
            }
        }
        None
    };

    let mut sample_rate = None;
    let mut audio_codec = None;
    if let Some(streams) = val.get("streams").and_then(|s| s.as_array()) {
        for st in streams {
            if st.get("codec_type").and_then(|c| c.as_str()) == Some("audio") {
                audio_codec = st
                    .get("codec_name")
                    .and_then(|c| c.as_str())
                    .map(|s| s.to_string());
                sample_rate = st
                    .get("sample_rate")
                    .and_then(|r| r.as_str())
                    .and_then(|s| s.parse::<u32>().ok());
                break;
            }
        }
    }

    let has_lyrics = tags
        .and_then(|t| t.as_object())
        .map(|obj| {
            obj.iter().any(|(k, v)| {
                let kl = k.to_ascii_lowercase();
                (kl.contains("lyric") || kl == "lrc")
                    && v.as_str().map(|s| !s.trim().is_empty()).unwrap_or(false)
            })
        })
        .unwrap_or(false);

    Some(FfprobeMeta {
        duration_secs,
        sample_rate,
        audio_codec,
        title: get_tag(&["title"]),
        artist: get_tag(&["artist", "album_artist"]),
        genre: get_tag(&["genre"]),
        has_lyrics,
    })
}

fn resize_cover_high_quality(img: image::DynamicImage, max_dim: u32) -> (usize, usize, Vec<u8>) {
    let max_dim = max_dim.max(32);
    let resized = if img.width() > max_dim || img.height() > max_dim {
        img.resize(max_dim, max_dim, image::imageops::FilterType::Lanczos3)
    } else {
        img
    };
    let rgba = resized.to_rgba8();
    (rgba.width() as usize, rgba.height() as usize, rgba.into_raw())
}

/// Extracts album artwork into RGBA pixels (`max_dim x max_dim`) with high-quality Lanczos3 resampling.
pub fn load_track_artwork_rgba_sized(track: &Track, max_dim: u32) -> Option<(usize, usize, Vec<u8>)> {
    if let Ok(tagged) = lofty::read_from_path(&track.path) {
        for tag in tagged.tags() {
            if let Some(pic) = tag.pictures().first() {
                if let Ok(img) = image::load_from_memory(pic.data()) {
                    return Some(resize_cover_high_quality(img, max_dim));
                }
            }
        }
    }

    if let Some(parent) = track.path.parent() {
        for name in [
            "cover.jpg",
            "cover.jpeg",
            "cover.png",
            "folder.jpg",
            "folder.png",
            "front.jpg",
            "artwork.jpg",
            "artwork.png",
        ] {
            let candidate = parent.join(name);
            if candidate.is_file() {
                if let Ok(bytes) = fs::read(&candidate) {
                    if let Ok(img) = image::load_from_memory(&bytes) {
                        return Some(resize_cover_high_quality(img, max_dim));
                    }
                }
            }
        }
    }

    None
}

pub fn load_track_artwork_rgba(track: &Track) -> Option<(usize, usize, Vec<u8>)> {
    load_track_artwork_rgba_sized(track, 800)
}

pub fn write_track_tags_and_cover(
    path: &Path,
    title: &str,
    artist: &str,
    album: &str,
    genre: &str,
    year: Option<u32>,
    cover_bytes: Option<&[u8]>,
) -> Result<(), String> {
    let mut tagged_file = Probe::open(path)
        .map_err(|e| format!("Failed to open file: {e}"))?
        .read()
        .map_err(|e| format!("Failed to read audio tags: {e}"))?;

    let primary_type = tagged_file.primary_tag_type();
    if tagged_file.primary_tag().is_none() {
        tagged_file.insert_tag(Tag::new(primary_type));
    }

    if let Some(tag) = tagged_file.primary_tag_mut() {
        tag.set_title(title.trim().to_string());
        tag.set_artist(artist.trim().to_string());
        tag.set_album(album.trim().to_string());
        tag.set_genre(genre.trim().to_string());
        if let Some(y) = year {
            tag.set_year(y);
        }
        if let Some(bytes) = cover_bytes {
            let mut cursor = std::io::Cursor::new(bytes);
            if let Ok(mut pic) = Picture::from_reader(&mut cursor) {
                pic.set_pic_type(PictureType::CoverFront);
                tag.remove_picture_type(PictureType::CoverFront);
                tag.push_picture(pic);
            }
        }
    }

    tagged_file
        .save_to_path(path, WriteOptions::default())
        .map_err(|e| format!("Failed to save tags: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scans_sample_library_audio_and_lrc() {
        let sample_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("sample_library");
        if !sample_dir.exists() {
            return;
        }
        let rx = spawn_library_scan(vec![sample_dir], Vec::new());
        let mut finished = Vec::new();
        while let Ok(ev) = rx.recv() {
            if let ScanEvent::Finished(tracks) = ev {
                finished = tracks;
                break;
            }
        }
        assert_eq!(finished.len(), 2);
        let flac = finished
            .iter()
            .find(|t| t.title == "Pulsar Horizon")
            .expect("FLAC track");
        assert!(flac.is_lossless);
        assert!(flac.is_hires());
        assert!(flac.has_lrc);
        assert_eq!(flac.genre, "Synthwave");
    }

    #[test]
    fn writes_and_reads_tags_on_temp_copy() {
        let sample = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("sample_library")
            .join("01_pulsar_horizon.flac");
        if !sample.exists() {
            return;
        }
        let tmp = std::env::temp_dir().join("void_test_tag_edit.flac");
        let _ = fs::copy(&sample, &tmp);
        let res = write_track_tags_and_cover(
            &tmp,
            "Edited Title",
            "Edited Artist",
            "Edited Album",
            "Electronic",
            Some(2026),
            None,
        );
        assert!(res.is_ok(), "write_track_tags_and_cover failed: {res:?}");
        let inspected = inspect_single_file(&tmp).expect("inspect edited flac");
        assert_eq!(inspected.title, "Edited Title");
        assert_eq!(inspected.artist, "Edited Artist");
        assert_eq!(inspected.album, "Edited Album");
        assert_eq!(inspected.genre, "Electronic");
        let _ = fs::remove_file(&tmp);
    }

    #[test]
    fn incremental_scan_reuses_unchanged_cached_track() {
        let sample = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("sample_library")
            .join("01_pulsar_horizon.flac");
        if !sample.exists() {
            return;
        }
        let dir = std::env::temp_dir().join("void_inc_scan_test");
        let _ = fs::create_dir_all(&dir);
        let copy_path = dir.join("track.flac");
        let _ = fs::copy(&sample, &copy_path);

        let mut cached = inspect_single_file(&copy_path).expect("inspect copy");
        assert!(cached.file_size > 0);
        cached.title = "SentinelCachedTitle".to_string();

        let rx = spawn_library_scan(vec![dir.clone()], vec![cached]);
        let mut finished = Vec::new();
        while let Ok(ev) = rx.recv() {
            if let ScanEvent::Finished(tracks) = ev {
                finished = tracks;
                break;
            }
        }
        assert_eq!(finished.len(), 1);
        assert_eq!(finished[0].title, "SentinelCachedTitle");
        let _ = fs::remove_dir_all(&dir);
    }
}
