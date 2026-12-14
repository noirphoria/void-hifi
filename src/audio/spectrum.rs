#![allow(dead_code)]
use rustfft::{num_complex::Complex, Fft, FftPlanner};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

pub const NUM_BANDS: usize = 64;
pub const FFT_SIZE: usize = 2048;
const TAP_RING_CAP: usize = 16_384; // Power of 2, ample slack over FFT_SIZE

pub struct SpectrumTap {
    ring: Box<[AtomicU32]>,
    write_pos: AtomicUsize,
    valid_len: AtomicUsize,
    clear_gen: AtomicU64,
}

impl SpectrumTap {
    pub fn new() -> Arc<Self> {
        let mut vec = Vec::with_capacity(TAP_RING_CAP);
        for _ in 0..TAP_RING_CAP {
            vec.push(AtomicU32::new(0));
        }
        Arc::new(Self {
            ring: vec.into_boxed_slice(),
            write_pos: AtomicUsize::new(0),
            valid_len: AtomicUsize::new(0),
            clear_gen: AtomicU64::new(0),
        })
    }

    /// Wait-free lockless push from the real-time audio callback.
    pub fn push_mono_slice(&self, mono: &[f32]) {
        if mono.is_empty() {
            return;
        }
        let mask = TAP_RING_CAP - 1;
        let mut wp = self.write_pos.load(Ordering::Relaxed);
        for &s in mono {
            self.ring[wp & mask].store(s.to_bits(), Ordering::Relaxed);
            wp = wp.wrapping_add(1);
        }
        self.write_pos.store(wp, Ordering::Release);
        let prev_valid = self.valid_len.load(Ordering::Relaxed);
        let next_valid = (prev_valid.saturating_add(mono.len())).min(TAP_RING_CAP);
        self.valid_len.store(next_valid, Ordering::Release);
    }

    pub fn clear(&self) {
        self.clear_gen.fetch_add(1, Ordering::AcqRel);
        self.valid_len.store(0, Ordering::Release);
    }

    pub fn snapshot(&self, out: &mut [f32; FFT_SIZE]) -> bool {
        let gen_before = self.clear_gen.load(Ordering::Acquire);
        let valid = self.valid_len.load(Ordering::Acquire);
        if valid == 0 {
            out.fill(0.0);
            return false;
        }
        let wp = self.write_pos.load(Ordering::Acquire);
        let mask = TAP_RING_CAP - 1;
        if valid >= FFT_SIZE {
            let start = wp.wrapping_sub(FFT_SIZE);
            for (i, slot) in out.iter_mut().enumerate() {
                let bits = self.ring[start.wrapping_add(i) & mask].load(Ordering::Relaxed);
                *slot = f32::from_bits(bits);
            }
        } else {
            let pad = FFT_SIZE - valid;
            out[..pad].fill(0.0);
            let start = wp.wrapping_sub(valid);
            for i in 0..valid {
                let bits = self.ring[start.wrapping_add(i) & mask].load(Ordering::Relaxed);
                out[pad + i] = f32::from_bits(bits);
            }
        }
        if self.clear_gen.load(Ordering::Acquire) != gen_before {
            out.fill(0.0);
            return false;
        }
        true
    }
}

#[derive(Clone, Copy)]
pub struct SpectrumSnapshot {
    pub bands: [f32; NUM_BANDS],
    pub peaks: [f32; NUM_BANDS],
    pub bass_energy: f32,
    pub max_energy: f32,
}

impl Default for SpectrumSnapshot {
    fn default() -> Self {
        Self {
            bands: [0.0; NUM_BANDS],
            peaks: [0.0; NUM_BANDS],
            bass_energy: 0.0,
            max_energy: 0.0,
        }
    }
}

/// Shared onset-aware beat envelope + BPM tempo tracker + underdamped bounce physics for Live Beats.
/// Adapts sensitivity when beats hit rapidly (high BPM / dense kicks): dampens sustained glow and
/// tightens decay so Diffuse breathes instead of staying lit, while accelerating fluid flow with BPM.
#[derive(Clone, Copy, Debug)]
pub struct BeatReactiveState {
    pub bass_floor: f32,
    pub prev_bass: f32,
    pub smooth_bass: f32,
    pub smooth_rms: f32,
    pub bounce_offset: f32,
    pub bounce_vel: f32,
    pub beat_density: f32,
    pub tempo_drive: f32,
    pub time_since_onset: f32,
    pub bpm_est: f32,
}

impl Default for BeatReactiveState {
    fn default() -> Self {
        Self {
            bass_floor: 0.0,
            prev_bass: 0.0,
            smooth_bass: 0.0,
            smooth_rms: 0.0,
            bounce_offset: 0.0,
            bounce_vel: 0.0,
            beat_density: 0.0,
            tempo_drive: 0.0,
            time_since_onset: 1.0,
            bpm_est: 0.0,
        }
    }
}

impl BeatReactiveState {
    /// Computes Diffuse animation speed in `[speed_min, speed_max * 1.65]`, accelerating
    /// smoothly with detected BPM / beat tempo rather than pinning brightness on rapid beats.
    pub fn diffuse_speed(&self, speed_min: f32, speed_max: f32) -> f32 {
        let s_min = speed_min.clamp(0.02, 1.5);
        let s_max = speed_max.clamp(s_min, 2.5);
        let base_drive = (self.tempo_drive * 0.72
            + self.smooth_bass * 0.42
            + self.smooth_rms * 0.22)
            .clamp(0.0, 1.0);
        let base_speed = s_min + (s_max - s_min) * base_drive;
        // High-BPM tempo boost accelerates fluid motion smoothly when beats fire rapidly
        let bpm_boost = 1.0 + self.tempo_drive * 0.62;
        base_speed * bpm_boost
    }

    pub fn step(
        &mut self,
        dt: f32,
        bass_energy: f32,
        live_rms: f32,
        sound_live: bool,
        enabled: bool,
        strength: f32,
    ) {
        let dt = dt.clamp(0.001, 0.05);
        let react_mul = if enabled && sound_live {
            strength.clamp(0.0, 1.6)
        } else {
            0.0
        };
        let raw_bass = if react_mul > 0.0 {
            bass_energy.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let raw_rms = if react_mul > 0.0 {
            live_rms.clamp(0.0, 1.0)
        } else {
            0.0
        };

        // Adaptive floor tracker rises faster on dense/sustained bass so constant sub-bass
        // never keeps Diffuse pinned bright.
        let floor_rise = 3.2 + self.beat_density * 2.4;
        if raw_bass > self.bass_floor {
            self.bass_floor += (raw_bass - self.bass_floor) * (1.0 - (-floor_rise * dt).exp());
        } else {
            self.bass_floor += (raw_bass - self.bass_floor) * (1.0 - (-1.8 * dt).exp());
        }

        // Dynamic sensitivity threshold: tighter as beat density climbs
        let floor_scale = 0.86 + self.beat_density * 0.12;
        let transient = (raw_bass - self.bass_floor * floor_scale).max(0.0);
        let rising = (raw_bass - self.prev_bass).max(0.0);
        self.prev_bass = raw_bass;

        // Onset + BPM tempo cadence estimator (debounced at 160ms = max ~375 hits/min)
        self.time_since_onset = (self.time_since_onset + dt).min(4.0);
        let onset_thresh = 0.08 + self.beat_density * 0.05;
        if react_mul > 0.0 && transient > onset_thresh && rising > 0.015 && self.time_since_onset >= 0.16 {
            let interval = self.time_since_onset;
            self.time_since_onset = 0.0;
            if interval <= 1.25 {
                let inst_bpm = (60.0 / interval).clamp(55.0, 220.0);
                if self.bpm_est < 1.0 {
                    self.bpm_est = inst_bpm;
                } else {
                    self.bpm_est = self.bpm_est * 0.72 + inst_bpm * 0.28;
                }
            }
            self.beat_density = (self.beat_density + 0.24).clamp(0.0, 1.0);
        } else {
            // Smooth density decay between beats (faster when silent/paused)
            let dens_decay = if react_mul > 0.0 { 0.52 } else { 2.4 };
            self.beat_density *= (-dens_decay * dt).exp();
            if self.time_since_onset > 1.6 || react_mul == 0.0 {
                self.bpm_est *= (-(if react_mul > 0.0 { 0.8 } else { 3.0 }) * dt).exp();
            }
        }

        let target_tempo = if react_mul > 0.0 && self.bpm_est > 40.0 {
            let bpm_norm = ((self.bpm_est - 65.0) / 115.0).clamp(0.0, 1.0);
            (bpm_norm * 0.70 + self.beat_density * 0.45).clamp(0.0, 1.0)
        } else if react_mul > 0.0 {
            (self.beat_density * 0.55).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let tempo_rate = if target_tempo > self.tempo_drive { 3.2 } else { 1.4 };
        self.tempo_drive += (target_tempo - self.tempo_drive) * (1.0 - (-tempo_rate * dt).exp());

        // Adaptive glow sensitivity: when beats fire very fast, dampen sustained brightness
        // and snap decay faster so Diffuse pulses crisply instead of staying permanently lit.
        let glow_damp = 1.0 - self.beat_density * 0.52;
        let driven_bass =
            ((raw_bass * 0.10 + transient * 1.55) * glow_damp * react_mul).clamp(0.0, 1.35);
        let driven_rms = (raw_rms * (0.65 + 0.35 * glow_damp) * react_mul).clamp(0.0, 1.15);

        let decay_rate = 9.0 + self.beat_density * 14.0;
        if driven_bass > self.smooth_bass {
            self.smooth_bass += (driven_bass - self.smooth_bass) * (1.0 - (-28.0 * dt).exp());
        } else {
            self.smooth_bass += (driven_bass - self.smooth_bass) * (1.0 - (-decay_rate * dt).exp());
        }
        self.smooth_rms += (driven_rms - self.smooth_rms) * (1.0 - (-10.0 * dt).exp());

        let bounce_target =
            ((transient * 1.75 + raw_bass * 0.08) * glow_damp * react_mul).clamp(0.0, 1.30);
        let steps = if dt > 0.025 { 2 } else { 1 };
        let sub_dt = dt / (steps as f32);
        for _ in 0..steps {
            let force = (bounce_target - self.bounce_offset) * 220.0 - self.bounce_vel * 15.0;
            self.bounce_vel += force * sub_dt;
            self.bounce_offset = (self.bounce_offset + self.bounce_vel * sub_dt).clamp(-0.10, 1.30);
        }

        if react_mul == 0.0 {
            if self.smooth_bass < 1e-4 {
                self.smooth_bass = 0.0;
            }
            if self.smooth_rms < 1e-4 {
                self.smooth_rms = 0.0;
            }
            if self.beat_density < 1e-4 {
                self.beat_density = 0.0;
            }
            if self.tempo_drive < 1e-4 {
                self.tempo_drive = 0.0;
            }
            if self.bounce_offset.abs() < 1e-4 && self.bounce_vel.abs() < 1e-4 {
                self.bounce_offset = 0.0;
                self.bounce_vel = 0.0;
            }
        }
    }
}

pub struct SharedSpectrumState {
    snapshot: Mutex<SpectrumSnapshot>,
    active: AtomicBool,
    sample_rate: AtomicU32,
    stop: AtomicBool,
    wake_mu: Mutex<()>,
    wake_cv: Condvar,
}

impl SharedSpectrumState {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            snapshot: Mutex::new(SpectrumSnapshot::default()),
            active: AtomicBool::new(false),
            sample_rate: AtomicU32::new(48_000),
            stop: AtomicBool::new(false),
            wake_mu: Mutex::new(()),
            wake_cv: Condvar::new(),
        })
    }

    pub fn latest(&self) -> SpectrumSnapshot {
        match self.snapshot.lock() {
            Ok(g) => *g,
            Err(p) => *p.into_inner(),
        }
    }

    pub fn set_showcase_snapshot(&self, bands: [f32; NUM_BANDS], peaks: [f32; NUM_BANDS]) {
        let sum: f32 = bands[0..10].iter().sum();
        let bass_energy = (sum / 10.0).clamp(0.0, 1.0);
        let max_energy = bands.iter().copied().fold(0.0_f32, f32::max);
        if let Ok(mut g) = self.snapshot.lock() {
            *g = SpectrumSnapshot {
                bands,
                peaks,
                bass_energy,
                max_energy,
            };
        }
    }
}

struct SpectrumWorkerCore {
    tap: Arc<SpectrumTap>,
    fft: Arc<dyn Fft<f32>>,
    fft_scratch: Vec<Complex<f32>>,
    hann_window: Vec<f32>,
    raw_input: Box<[f32; FFT_SIZE]>,
    fft_buf: Vec<Complex<f32>>,
    bands: [f32; NUM_BANDS],
    peaks: [f32; NUM_BANDS],
    peak_hold_frames: [u8; NUM_BANDS],
    band_center_hz: [f32; NUM_BANDS],
}

impl SpectrumWorkerCore {
    fn new(tap: Arc<SpectrumTap>) -> Self {
        let mut planner = FftPlanner::new();
        let fft = planner.plan_fft_forward(FFT_SIZE);
        let scratch_len = fft.get_inplace_scratch_len();

        let hann_window: Vec<f32> = (0..FFT_SIZE)
            .map(|i| {
                let phase = 2.0 * std::f32::consts::PI * (i as f32) / ((FFT_SIZE - 1) as f32);
                0.5 * (1.0 - phase.cos())
            })
            .collect();

        let band_center_hz = compute_band_centers(48_000);

        Self {
            tap,
            fft,
            fft_scratch: vec![Complex::new(0.0, 0.0); scratch_len],
            hann_window,
            raw_input: Box::new([0.0; FFT_SIZE]),
            fft_buf: vec![Complex::new(0.0, 0.0); FFT_SIZE],
            bands: [0.0; NUM_BANDS],
            peaks: [0.0; NUM_BANDS],
            peak_hold_frames: [0; NUM_BANDS],
            band_center_hz,
        }
    }

    fn step(&mut self, sample_rate: u32, is_active: bool) -> (SpectrumSnapshot, bool) {
        if !is_active {
            let mut any_nonzero = false;
            for i in 0..NUM_BANDS {
                self.bands[i] *= 0.84;
                if self.bands[i] < 0.002 {
                    self.bands[i] = 0.0;
                } else {
                    any_nonzero = true;
                }
                if self.peak_hold_frames[i] > 0 {
                    self.peak_hold_frames[i] -= 1;
                    any_nonzero = true;
                } else {
                    self.peaks[i] = (self.peaks[i] - 0.014).max(self.bands[i]);
                    if self.peaks[i] > 0.002 {
                        any_nonzero = true;
                    }
                }
            }
            return (self.build_snapshot(), any_nonzero);
        }

        let sr = sample_rate.max(8000) as f32;
        let has_signal = self.tap.snapshot(&mut self.raw_input);

        if !has_signal {
            let mut any_nonzero = false;
            for i in 0..NUM_BANDS {
                self.bands[i] *= 0.84;
                if self.bands[i] < 0.002 {
                    self.bands[i] = 0.0;
                } else {
                    any_nonzero = true;
                }
                if self.peaks[i] > 0.002 {
                    self.peaks[i] = (self.peaks[i] - 0.014).max(self.bands[i]);
                    any_nonzero = true;
                }
            }
            return (self.build_snapshot(), any_nonzero);
        }

        for i in 0..FFT_SIZE {
            self.fft_buf[i] = Complex::new(self.raw_input[i] * self.hann_window[i], 0.0);
        }

        self.fft
            .process_with_scratch(&mut self.fft_buf, &mut self.fft_scratch);

        let nyquist_bins = FFT_SIZE / 2;
        let bin_hz = sr / (FFT_SIZE as f32);
        let min_f = 24.0_f32;
        let max_f = (sr * 0.47).clamp(4_000.0, 19_800.0);
        let ratio = max_f / min_f;
        let norm_factor = 2.0 / (FFT_SIZE as f32);

        for b in 0..NUM_BANDS {
            let t0 = (b as f32) / (NUM_BANDS as f32);
            let t1 = ((b + 1) as f32) / (NUM_BANDS as f32);
            let f_lo = min_f * ratio.powf(t0);
            let f_hi = min_f * ratio.powf(t1);
            let center_f = (f_lo * f_hi).sqrt();
            self.band_center_hz[b] = center_f;

            let mut k_lo = (f_lo / bin_hz).floor() as usize;
            let mut k_hi = (f_hi / bin_hz).ceil() as usize;
            k_lo = k_lo.clamp(1, nyquist_bins - 1);
            k_hi = k_hi.clamp(k_lo, nyquist_bins - 1);

            let mut max_mag = 0.0_f32;
            let mut sum_sq = 0.0_f32;
            let count = (k_hi - k_lo + 1) as f32;
            for k in k_lo..=k_hi {
                let mag = self.fft_buf[k].norm() * norm_factor;
                max_mag = max_mag.max(mag);
                sum_sq += mag * mag;
            }
            let rms_mag = (sum_sq / count).sqrt();
            let blended_mag = 0.65 * max_mag + 0.35 * rms_mag;

            // Gentle +3 dB/octave pink-noise tilt so treble & air frequencies read clearly alongside sub-bass
            let tilt = (center_f / 180.0).powf(0.28).clamp(0.65, 3.6);
            let weighted = (blended_mag * tilt).max(1e-7);
            let db = 20.0 * weighted.log10();
            let target = ((db + 64.0) / 56.0).clamp(0.0, 1.0);

            // Fast musical attack, smooth exponential release
            let prev = self.bands[b];
            let next = if target > prev {
                prev + (target - prev) * 0.56
            } else {
                prev * 0.86 + target * 0.14
            };
            self.bands[b] = if next < 0.003 { 0.0 } else { next };

            if self.bands[b] >= self.peaks[b] {
                self.peaks[b] = self.bands[b];
                self.peak_hold_frames[b] = 18;
            } else if self.peak_hold_frames[b] > 0 {
                self.peak_hold_frames[b] -= 1;
            } else {
                self.peaks[b] = (self.peaks[b] - 0.012).max(self.bands[b]);
            }
        }

        (self.build_snapshot(), true)
    }

    fn build_snapshot(&self) -> SpectrumSnapshot {
        let sum: f32 = self.bands[0..10].iter().sum();
        let bass_energy = (sum / 10.0).clamp(0.0, 1.0);
        let max_energy = self.bands.iter().copied().fold(0.0_f32, f32::max);
        SpectrumSnapshot {
            bands: self.bands,
            peaks: self.peaks,
            bass_energy,
            max_energy,
        }
    }
}

fn compute_band_centers(sr: u32) -> [f32; NUM_BANDS] {
    let sr_f = sr.max(8000) as f32;
    let min_f = 24.0_f32;
    let max_f = (sr_f * 0.47).clamp(4_000.0, 19_800.0);
    let ratio = max_f / min_f;
    let mut out = [0.0_f32; NUM_BANDS];
    for (i, slot) in out.iter_mut().enumerate() {
        let t0 = (i as f32) / (NUM_BANDS as f32);
        let t1 = ((i + 1) as f32) / (NUM_BANDS as f32);
        let f_lo = min_f * ratio.powf(t0);
        let f_hi = min_f * ratio.powf(t1);
        *slot = (f_lo * f_hi).sqrt();
    }
    out
}

pub struct SpectrumAnalyzer {
    tap: Arc<SpectrumTap>,
    shared: Arc<SharedSpectrumState>,
    _worker: Option<thread::JoinHandle<()>>,
    last_sr: u32,
    pub bands: [f32; NUM_BANDS],
    pub peaks: [f32; NUM_BANDS],
    pub band_center_hz: [f32; NUM_BANDS],
}

impl Drop for SpectrumAnalyzer {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Release);
        self.shared.wake_cv.notify_all();
    }
}

impl SpectrumAnalyzer {
    pub fn new(tap: Arc<SpectrumTap>) -> Self {
        let shared = SharedSpectrumState::new();
        let worker_tap = Arc::clone(&tap);
        let worker_shared = Arc::clone(&shared);

        let worker = thread::Builder::new()
            .name("void-fft-worker".to_string())
            .spawn(move || {
                let mut core = SpectrumWorkerCore::new(worker_tap);
                let step_dur = Duration::from_millis(28); // ~35.7 Hz fixed FFT cadence
                loop {
                    if worker_shared.stop.load(Ordering::Acquire) {
                        break;
                    }
                    let active = worker_shared.active.load(Ordering::Acquire);
                    let sr = worker_shared.sample_rate.load(Ordering::Relaxed);
                    let tick_start = Instant::now();
                    let (snap, still_animating) = core.step(sr, active);
                    if let Ok(mut g) = worker_shared.snapshot.lock() {
                        *g = snap;
                    }
                    if !active && !still_animating {
                        let guard = match worker_shared.wake_mu.lock() {
                            Ok(g) => g,
                            Err(p) => p.into_inner(),
                        };
                        if !worker_shared.active.load(Ordering::Acquire)
                            && !worker_shared.stop.load(Ordering::Acquire)
                        {
                            let _ = worker_shared
                                .wake_cv
                                .wait_timeout(guard, Duration::from_millis(200));
                        }
                    } else {
                        let spent = tick_start.elapsed();
                        if spent < step_dur {
                            thread::sleep(step_dur - spent);
                        }
                    }
                }
            })
            .ok();

        Self {
            tap,
            shared,
            _worker: worker,
            last_sr: 48_000,
            bands: [0.0; NUM_BANDS],
            peaks: [0.0; NUM_BANDS],
            band_center_hz: compute_band_centers(48_000),
        }
    }

    pub fn shared_state(&self) -> Arc<SharedSpectrumState> {
        Arc::clone(&self.shared)
    }

    pub fn shared_ref(&self) -> &SharedSpectrumState {
        &self.shared
    }

    /// Lightweight UI-thread sync: updates atomics and pulls the latest background FFT snapshot.
    /// Zero FFT work is executed on the UI thread.
    pub fn update(&mut self, sample_rate: u32, is_active: bool) {
        let prev_active = self.shared.active.swap(is_active, Ordering::AcqRel);
        let sr = sample_rate.max(8000);
        self.shared.sample_rate.store(sr, Ordering::Relaxed);
        if sr != self.last_sr {
            self.last_sr = sr;
            self.band_center_hz = compute_band_centers(sr);
        }
        if is_active && !prev_active {
            self.shared.wake_cv.notify_one();
        }
        let snap = self.shared.latest();
        self.bands = snap.bands;
        self.peaks = snap.peaks;
    }

    pub fn push_showcase_to_shared(&self) {
        self.shared.set_showcase_snapshot(self.bands, self.peaks);
    }

    pub fn bass_energy(&self) -> f32 {
        let sum: f32 = self.bands[0..10].iter().sum();
        (sum / 10.0).clamp(0.0, 1.0)
    }

    pub fn dominant_frequency(&self) -> Option<(f32, &'static str)> {
        let mut best_idx = 0;
        let mut best_val = 0.0_f32;
        for (i, &v) in self.bands.iter().enumerate() {
            if v > best_val {
                best_val = v;
                best_idx = i;
            }
        }
        if best_val < 0.05 {
            return None;
        }
        let hz = self.band_center_hz[best_idx];
        let zone = if hz < 60.0 {
            "SUB-BASS"
        } else if hz < 250.0 {
            "BASS"
        } else if hz < 500.0 {
            "LOW-MID"
        } else if hz < 2_000.0 {
            "MID"
        } else if hz < 6_000.0 {
            "PRESENCE"
        } else {
            "BRILLIANCE"
        };
        Some((hz, zone))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_1khz_sine_wave_in_mid_spectrum() {
        let tap = SpectrumTap::new();
        let sr = 48_000_u32;
        let sine: Vec<f32> = (0..FFT_SIZE)
            .map(|i| (2.0 * std::f32::consts::PI * 1000.0 * (i as f32) / (sr as f32)).sin() * 0.8)
            .collect();
        tap.push_mono_slice(&sine);

        let mut core = SpectrumWorkerCore::new(Arc::clone(&tap));
        let (snap, active) = core.step(sr, true);
        assert!(active);

        let mut analyzer = SpectrumAnalyzer::new(tap);
        analyzer.bands = snap.bands;
        analyzer.peaks = snap.peaks;
        analyzer.band_center_hz = compute_band_centers(sr);
        let (dom_hz, zone) = analyzer.dominant_frequency().expect("Should detect 1kHz peak");
        assert!(dom_hz > 800.0 && dom_hz < 1250.0, "Dominant Hz was {dom_hz}");
        assert_eq!(zone, "MID");
    }

    #[test]
    fn spectrum_tap_atomic_clear_and_wraparound() {
        let tap = SpectrumTap::new();
        let big = vec![0.25_f32; TAP_RING_CAP + 512];
        tap.push_mono_slice(&big);
        let mut out = [0.0_f32; FFT_SIZE];
        assert!(tap.snapshot(&mut out));
        assert!((out[0] - 0.25).abs() < 1e-6);
        assert!((out[FFT_SIZE - 1] - 0.25).abs() < 1e-6);

        tap.clear();
        assert!(!tap.snapshot(&mut out));
        assert_eq!(out[0], 0.0);
    }

    #[test]
    fn spectrum_analyzer_updates_shared_bass_energy_on_60hz_sine() {
        let tap = SpectrumTap::new();
        let sr = 48_000_u32;
        let sub_sine: Vec<f32> = (0..(FFT_SIZE * 2))
            .map(|i| (2.0 * std::f32::consts::PI * 60.0 * (i as f32) / (sr as f32)).sin() * 0.85)
            .collect();
        tap.push_mono_slice(&sub_sine);

        let mut analyzer = SpectrumAnalyzer::new(Arc::clone(&tap));
        analyzer.update(sr, true);
        let deadline = Instant::now() + Duration::from_secs(2);
        while analyzer.bass_energy() <= 0.15 && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(25));
            analyzer.update(sr, true);
        }
        assert!(
            analyzer.bass_energy() > 0.15,
            "Expected active analyzer bass_energy > 0.15, got {}",
            analyzer.bass_energy()
        );
        assert!(analyzer.shared_ref().latest().bass_energy > 0.15);

        analyzer.update(sr, false);
        assert!(!analyzer.shared_ref().active.load(Ordering::Acquire));
    }

    #[test]
    fn beat_reactive_state_punches_on_kicks_and_zeros_when_disabled_or_paused() {
        let mut st = BeatReactiveState::default();

        // Steady bass floor followed by a kick onset
        for _ in 0..40 {
            st.step(0.025, 0.30, 0.20, true, true, 1.0);
        }
        let steady_bass = st.smooth_bass;
        let steady_bounce = st.bounce_offset;

        for _ in 0..4 {
            st.step(0.025, 0.82, 0.45, true, true, 1.0);
        }
        assert!(
            st.smooth_bass > steady_bass + 0.20,
            "Kick onset should jump smooth_bass: steady={steady_bass}, peak={}",
            st.smooth_bass
        );
        assert!(
            st.bounce_offset > steady_bounce + 0.15,
            "Kick onset should bounce: steady={steady_bounce}, peak={}",
            st.bounce_offset
        );

        // Disabled Live Beats must stay strictly zero
        let mut off = BeatReactiveState::default();
        for _ in 0..20 {
            off.step(0.025, 0.90, 0.75, true, false, 1.4);
        }
        assert_eq!(off.smooth_bass, 0.0);
        assert_eq!(off.smooth_rms, 0.0);
        assert_eq!(off.bounce_offset, 0.0);

        // Paused playback must decay back down to zero
        for _ in 0..80 {
            st.step(0.025, 0.90, 0.75, false, true, 1.0);
        }
        assert!(st.smooth_bass < 0.01 && st.bounce_offset.abs() < 0.01);
    }

    #[test]
    fn rapid_high_bpm_beats_accelerate_tempo_without_pinning_glow() {
        let simulate_bpm = |bpm: f32| -> (BeatReactiveState, f32, f32) {
            let mut st = BeatReactiveState::default();
            let dt = 0.016_f32;
            let period = 60.0 / bpm;
            let mut trough_min = 1.0_f32;
            let mut peak_max = 0.0_f32;
            let mut t = 0.0_f32;
            while t < 4.5 {
                let phase = t % period;
                let is_kick = phase < 0.065;
                let bass = if is_kick { 0.88 } else { 0.24 };
                let rms = if is_kick { 0.62 } else { 0.30 };
                st.step(dt, bass, rms, true, true, 1.0);
                if t > 2.5 {
                    trough_min = trough_min.min(st.smooth_bass);
                    peak_max = peak_max.max(st.smooth_bass);
                }
                t += dt;
            }
            (st, trough_min, peak_max)
        };

        let (slow_st, _, _) = simulate_bpm(78.0);
        let (fast_st, fast_trough, fast_peak) = simulate_bpm(172.0);

        let slow_spd = slow_st.diffuse_speed(0.15, 0.85);
        let fast_spd = fast_st.diffuse_speed(0.15, 0.85);
        assert!(
            fast_st.tempo_drive > slow_st.tempo_drive + 0.15 && fast_spd > slow_spd * 1.15,
            "High BPM should accelerate Diffuse speed: slow_spd={slow_spd:.3} (tempo={:.3}), fast_spd={fast_spd:.3} (tempo={:.3})",
            slow_st.tempo_drive,
            fast_st.tempo_drive
        );
        assert!(
            fast_trough < 0.18 && fast_peak > fast_trough + 0.12 && fast_peak < 0.95,
            "Rapid beats must breathe instead of staying pinned lit: trough={fast_trough:.3}, peak={fast_peak:.3}"
        );
    }
}
