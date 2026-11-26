#![allow(dead_code)]
use rustfft::{num_complex::Complex, Fft, FftPlanner};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Instant;

pub const NUM_BANDS: usize = 64;
pub const FFT_SIZE: usize = 2048;

pub struct SpectrumTap {
    samples: Mutex<VecDeque<f32>>,
}

impl SpectrumTap {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            samples: Mutex::new(VecDeque::with_capacity(FFT_SIZE * 2)),
        })
    }

    /// Non-blocking push from real-time audio callback.
    pub fn push_mono_slice(&self, mono: &[f32]) {
        if let Ok(mut buf) = self.samples.try_lock() {
            for &s in mono {
                if buf.len() >= FFT_SIZE * 2 {
                    buf.pop_front();
                }
                buf.push_back(s);
            }
        }
    }

    pub fn clear(&self) {
        if let Ok(mut buf) = self.samples.try_lock() {
            buf.clear();
        }
    }

    pub fn snapshot(&self, out: &mut [f32; FFT_SIZE]) -> bool {
        if let Ok(buf) = self.samples.lock() {
            if buf.is_empty() {
                out.fill(0.0);
                return false;
            }
            let len = buf.len();
            if len >= FFT_SIZE {
                let skip = len - FFT_SIZE;
                for (i, &val) in buf.iter().skip(skip).enumerate() {
                    out[i] = val;
                }
            } else {
                let pad = FFT_SIZE - len;
                out[..pad].fill(0.0);
                for (i, &val) in buf.iter().enumerate() {
                    out[pad + i] = val;
                }
            }
            true
        } else {
            false
        }
    }
}

pub struct SpectrumAnalyzer {
    tap: Arc<SpectrumTap>,
    fft: Arc<dyn Fft<f32>>,
    fft_scratch: Vec<Complex<f32>>,
    hann_window: Vec<f32>,
    raw_input: Box<[f32; FFT_SIZE]>,
    fft_buf: Vec<Complex<f32>>,
    last_fft_time: Option<Instant>,
    pub bands: [f32; NUM_BANDS],
    pub peaks: [f32; NUM_BANDS],
    peak_hold_frames: [u8; NUM_BANDS],
    pub band_center_hz: [f32; NUM_BANDS],
}

impl SpectrumAnalyzer {
    pub fn new(tap: Arc<SpectrumTap>) -> Self {
        let mut planner = FftPlanner::new();
        let fft = planner.plan_fft_forward(FFT_SIZE);
        let scratch_len = fft.get_inplace_scratch_len();

        let hann_window: Vec<f32> = (0..FFT_SIZE)
            .map(|i| {
                let phase = 2.0 * std::f32::consts::PI * (i as f32) / ((FFT_SIZE - 1) as f32);
                0.5 * (1.0 - phase.cos())
            })
            .collect();

        let min_f = 24.0_f32;
        let max_f = 19_500.0_f32;
        let ratio = max_f / min_f;
        let mut band_center_hz = [0.0_f32; NUM_BANDS];
        for (i, slot) in band_center_hz.iter_mut().enumerate() {
            let t = (i as f32 + 0.5) / (NUM_BANDS as f32);
            *slot = min_f * ratio.powf(t);
        }

        Self {
            tap,
            fft,
            fft_scratch: vec![Complex::new(0.0, 0.0); scratch_len],
            hann_window,
            raw_input: Box::new([0.0; FFT_SIZE]),
            fft_buf: vec![Complex::new(0.0, 0.0); FFT_SIZE],
            last_fft_time: None,
            bands: [0.0; NUM_BANDS],
            peaks: [0.0; NUM_BANDS],
            peak_hold_frames: [0; NUM_BANDS],
            band_center_hz,
        }
    }

    pub fn update(&mut self, sample_rate: u32, is_active: bool) {
        if !is_active {
            for i in 0..NUM_BANDS {
                self.bands[i] *= 0.84;
                if self.bands[i] < 0.002 {
                    self.bands[i] = 0.0;
                }
                if self.peak_hold_frames[i] > 0 {
                    self.peak_hold_frames[i] -= 1;
                } else {
                    self.peaks[i] = (self.peaks[i] - 0.014).max(self.bands[i]);
                }
            }
            return;
        }

        // Throttle heavy FFT computation to ~45 Hz max to keep CPU usage ultra-low!
        let now = Instant::now();
        if let Some(prev_t) = self.last_fft_time {
            if now.duration_since(prev_t).as_secs_f32() < 0.021 {
                return;
            }
        }
        self.last_fft_time = Some(now);

        let sr = sample_rate.max(8000) as f32;
        let has_signal = self.tap.snapshot(&mut self.raw_input);

        if !has_signal {
            for i in 0..NUM_BANDS {
                self.bands[i] *= 0.84;
                if self.bands[i] < 0.002 {
                    self.bands[i] = 0.0;
                }
            }
            return;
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

        let mut analyzer = SpectrumAnalyzer::new(tap);
        analyzer.update(sr, true);
        let (dom_hz, zone) = analyzer.dominant_frequency().expect("Should detect 1kHz peak");
        assert!(dom_hz > 800.0 && dom_hz < 1250.0, "Dominant Hz was {dom_hz}");
        assert_eq!(zone, "MID");
    }
}
