#![allow(dead_code)]
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{DecoderOptions, CODEC_TYPE_NULL};
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub const WAVEFORM_BINS: usize = 200;

pub struct WaveformState {
    generation: AtomicU64,
    target_peaks: Mutex<[f32; WAVEFORM_BINS]>,
    pub display_peaks: [f32; WAVEFORM_BINS],
}

impl WaveformState {
    pub fn new() -> Arc<Mutex<Self>> {
        Arc::new(Mutex::new(Self {
            generation: AtomicU64::new(0),
            target_peaks: Mutex::new([0.08; WAVEFORM_BINS]),
            display_peaks: [0.08; WAVEFORM_BINS],
        }))
    }
}

pub struct WaveformExtractor {
    generation: Arc<AtomicU64>,
    target_peaks: Arc<Mutex<[f32; WAVEFORM_BINS]>>,
    pub display_peaks: [f32; WAVEFORM_BINS],
}

impl WaveformExtractor {
    pub fn new() -> Self {
        let initial = default_idle_waveform();
        Self {
            generation: Arc::new(AtomicU64::new(0)),
            target_peaks: Arc::new(Mutex::new(initial)),
            display_peaks: [0.05; WAVEFORM_BINS],
        }
    }

    pub fn clear_to_idle(&mut self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
        if let Ok(mut g) = self.target_peaks.lock() {
            *g = default_idle_waveform();
        }
    }

    pub fn start_extract(&mut self, path: PathBuf, force_ffmpeg: bool) {
        let gen_id = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        // Set subtle placeholder silhouette while computing real track peaks
        if let Ok(mut g) = self.target_peaks.lock() {
            for (i, v) in g.iter_mut().enumerate() {
                let phase = (i as f32 / WAVEFORM_BINS as f32) * std::f32::consts::TAU * 3.0;
                *v = 0.14 + 0.06 * phase.sin().abs();
            }
        }

        let gen_ref = Arc::clone(&self.generation);
        let peaks_ref = Arc::clone(&self.target_peaks);

        thread::Builder::new()
            .name("void-waveform".to_string())
            .spawn(move || {
                let computed = if !force_ffmpeg {
                    extract_via_symphonia(&path, &gen_ref, gen_id)
                        .or_else(|| extract_via_ffmpeg(&path, &gen_ref, gen_id))
                } else {
                    extract_via_ffmpeg(&path, &gen_ref, gen_id)
                };

                if gen_ref.load(Ordering::Acquire) == gen_id {
                    if let Some(bins) = computed {
                        if let Ok(mut g) = peaks_ref.lock() {
                            *g = bins;
                        }
                    }
                }
            })
            .ok();
    }

    /// Smoothly interpolates `display_peaks` toward `target_peaks`. Returns `true` if still animating.
    pub fn tick_animation(&mut self, dt: f32) -> bool {
        let target = match self.target_peaks.try_lock() {
            Ok(g) => *g,
            Err(_) => return true,
        };
        let alpha = 1.0 - (-11.0 * dt.clamp(0.001, 0.05)).exp();
        let mut moving = false;
        for i in 0..WAVEFORM_BINS {
            let diff = target[i] - self.display_peaks[i];
            if diff.abs() > 0.002 {
                self.display_peaks[i] += diff * alpha;
                moving = true;
            } else {
                self.display_peaks[i] = target[i];
            }
        }
        moving
    }
}

fn default_idle_waveform() -> [f32; WAVEFORM_BINS] {
    [0.06; WAVEFORM_BINS]
}

fn normalize_bins(raw_rms: &[f32]) -> [f32; WAVEFORM_BINS] {
    let mut out = [0.10_f32; WAVEFORM_BINS];
    if raw_rms.is_empty() {
        return out;
    }

    // Resample arbitrary bucket vector onto WAVEFORM_BINS
    let n = raw_rms.len();
    for (i, slot) in out.iter_mut().enumerate() {
        let f0 = (i as f32 / WAVEFORM_BINS as f32) * (n as f32);
        let f1 = ((i + 1) as f32 / WAVEFORM_BINS as f32) * (n as f32);
        let i0 = (f0.floor() as usize).min(n - 1);
        let i1 = (f1.ceil() as usize).clamp(i0 + 1, n);
        let mut max_v = 0.0_f32;
        let mut sum_v = 0.0_f32;
        for &v in &raw_rms[i0..i1] {
            max_v = max_v.max(v);
            sum_v += v;
        }
        let avg_v = sum_v / ((i1 - i0) as f32);
        *slot = 0.65 * max_v + 0.35 * avg_v;
    }

    let peak = out
        .iter()
        .copied()
        .fold(0.0_f32, f32::max)
        .max(1e-5);

    for slot in &mut out {
        // Perceptual compression so dynamic range reads cleanly on the timeline
        let norm = (*slot / peak).clamp(0.0, 1.0).powf(0.62);
        *slot = (0.10 + norm * 0.90).clamp(0.10, 1.0);
    }
    out
}

fn extract_via_symphonia(
    path: &Path,
    gen_ref: &AtomicU64,
    my_gen: u64,
) -> Option<[f32; WAVEFORM_BINS]> {
    let file = File::open(path).ok()?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }
    let probed = symphonia::default::get_probe()
        .format(
            &hint,
            mss,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .ok()?;
    let mut format = probed.format;
    let track = format
        .tracks()
        .iter()
        .find(|t| t.codec_params.codec != CODEC_TYPE_NULL && t.codec_params.sample_rate.is_some())?;
    let track_id = track.id;
    let params = track.codec_params.clone();
    let sr = params.sample_rate.unwrap_or(44_100).max(8000);

    let mut decoder = symphonia::default::get_codecs()
        .make(&params, &DecoderOptions::default())
        .ok()?;

    // Collect ~20ms RMS chunks so we don't even need known n_frames upfront!
    let frames_per_chunk = ((sr as usize) / 40).max(256);
    let mut chunks: Vec<f32> = Vec::with_capacity(4096);
    let mut cur_sum_sq = 0.0_f32;
    let mut cur_peak = 0.0_f32;
    let mut cur_count = 0_usize;
    let mut pkt_counter = 0_u32;

    loop {
        pkt_counter = pkt_counter.wrapping_add(1);
        if pkt_counter % 64 == 0 && gen_ref.load(Ordering::Relaxed) != my_gen {
            return None;
        }

        let packet = match format.next_packet() {
            Ok(p) => p,
            Err(SymphoniaError::IoError(ref e))
                if e.kind() == std::io::ErrorKind::UnexpectedEof =>
            {
                break;
            }
            Err(_) => break,
        };
        if packet.track_id() != track_id {
            continue;
        }
        let Ok(decoded) = decoder.decode(&packet) else {
            continue;
        };
        let spec = *decoded.spec();
        let frames = decoded.frames();
        if frames == 0 {
            continue;
        }
        let ch = spec.channels.count().max(1);
        let mut sbuf = SampleBuffer::<f32>::new(decoded.capacity() as u64, spec);
        sbuf.copy_interleaved_ref(decoded);
        let raw = sbuf.samples();

        // Sub-sample every 4th frame for blazing speed on 96kHz/192kHz Hi-Res files
        let step = if sr >= 88_200 { 4 } else { 2 };
        let mut f = 0;
        while f < frames {
            let base = f * ch;
            let mono = if ch >= 2 {
                (raw[base].abs() + raw[base + 1].abs()) * 0.5
            } else {
                raw[base].abs()
            };
            cur_sum_sq += mono * mono;
            cur_peak = cur_peak.max(mono);
            cur_count += step;

            if cur_count >= frames_per_chunk {
                let rms = (cur_sum_sq / (cur_count / step).max(1) as f32).sqrt();
                chunks.push(0.55 * rms + 0.45 * cur_peak);
                cur_sum_sq = 0.0;
                cur_peak = 0.0;
                cur_count = 0;
            }
            f += step;
        }
    }

    if cur_count > 0 {
        let rms = (cur_sum_sq / (cur_count / 2).max(1) as f32).sqrt();
        chunks.push(0.55 * rms + 0.45 * cur_peak);
    }

    if chunks.is_empty() {
        None
    } else {
        Some(normalize_bins(&chunks))
    }
}

fn extract_via_ffmpeg(
    path: &Path,
    gen_ref: &AtomicU64,
    my_gen: u64,
) -> Option<[f32; WAVEFORM_BINS]> {
    let mut cmd = Command::new(crate::streaming::ytmusic::resolve_cli_binary("ffmpeg"));
    cmd.args([
        "-nostdin",
        "-hide_banner",
        "-loglevel",
        "error",
        "-i",
    ])
    .arg(path)
    .args(["-vn", "-ac", "1", "-ar", "3000", "-f", "f32le", "pipe:1"])
    .stdout(Stdio::piped())
    .stderr(Stdio::null());

    #[cfg(target_os = "windows")]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let mut child = cmd.spawn().ok()?;
    let mut stdout = child.stdout.take()?;

    let mut chunks: Vec<f32> = Vec::with_capacity(2048);
    let mut buf = [0_u8; 300 * 4]; // ~100ms chunks at 3000 Hz
    let mut leftover = Vec::<u8>::with_capacity(4);

    loop {
        if gen_ref.load(Ordering::Relaxed) != my_gen {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        let n = match stdout.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(_) => break,
        };
        leftover.extend_from_slice(&buf[..n]);
        let aligned = (leftover.len() / 4) * 4;
        if aligned >= 120 {
            let mut sum_sq = 0.0_f32;
            let mut max_p = 0.0_f32;
            let count = aligned / 4;
            for c in leftover[..aligned].chunks_exact(4) {
                let s = f32::from_le_bytes([c[0], c[1], c[2], c[3]]).abs();
                let v = if s.is_finite() { s } else { 0.0 };
                sum_sq += v * v;
                max_p = max_p.max(v);
            }
            let rms = (sum_sq / count as f32).sqrt();
            chunks.push(0.55 * rms + 0.45 * max_p);
            leftover.drain(..aligned);
        }
    }
    let _ = child.wait();

    if chunks.is_empty() {
        None
    } else {
        Some(normalize_bins(&chunks))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_real_waveform_from_sample_flac() {
        let sample = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("sample_library")
            .join("Nebula Drift - Pulsar Horizon.flac");
        if !sample.exists() {
            return;
        }
        let gen = AtomicU64::new(1);
        let bins = extract_via_symphonia(&sample, &gen, 1).expect("Waveform bins");
        assert_eq!(bins.len(), WAVEFORM_BINS);
        assert!(bins.iter().all(|&v| (0.10..=1.0).contains(&v)));
        assert!(bins.iter().any(|&v| v > 0.7));
    }
}
