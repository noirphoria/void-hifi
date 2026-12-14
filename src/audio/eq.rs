use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;

pub const EQ_BANDS: usize = 10;
pub const EQ_FREQS_HZ: [f32; EQ_BANDS] = [
    31.0, 62.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0,
];
pub const EQ_LABELS: [&str; EQ_BANDS] = [
    "31", "62", "125", "250", "500", "1k", "2k", "4k", "8k", "16k",
];

/// Computes negative headroom preamp (in dB) required to prevent digital clipping
/// when one or more EQ bands have positive gain.
/// Returns `0.0` when all gains are `<= 0.0`.
pub fn compute_auto_preamp_db(gains: &[f32; EQ_BANDS]) -> f32 {
    let mut max_positive = 0.0_f32;
    for &g in gains {
        if g.is_finite() && g > max_positive {
            max_positive = g;
        }
    }
    if max_positive > 0.0 {
        -max_positive
    } else {
        0.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EqPreset {
    Flat,
    BassBoost,
    Electronic,
    Rock,
    Vocal,
    SoftNight,
    TrebleAir,
    HarmanV,
    Custom,
}

impl EqPreset {
    pub const ALL: [EqPreset; 9] = [
        EqPreset::Flat,
        EqPreset::BassBoost,
        EqPreset::Electronic,
        EqPreset::Rock,
        EqPreset::Vocal,
        EqPreset::SoftNight,
        EqPreset::TrebleAir,
        EqPreset::HarmanV,
        EqPreset::Custom,
    ];

    pub fn gains_db(self) -> Option<[f32; EQ_BANDS]> {
        match self {
            EqPreset::Flat => Some([0.0; EQ_BANDS]),
            EqPreset::BassBoost => Some([6.5, 5.5, 3.5, 1.0, 0.0, -0.5, 0.0, 0.5, 1.0, 1.0]),
            EqPreset::Electronic => Some([5.0, 4.5, 1.5, 0.0, -1.5, 0.0, 1.5, 3.5, 4.5, 4.5]),
            EqPreset::Rock => Some([4.5, 3.5, 1.5, -1.0, -1.5, 1.0, 3.0, 4.0, 4.0, 3.5]),
            EqPreset::Vocal => Some([-2.5, -1.5, 0.0, 2.5, 4.5, 4.5, 3.0, 1.0, 0.0, -1.0]),
            EqPreset::SoftNight => Some([2.5, 2.0, 1.0, 0.0, 0.5, -1.0, -2.0, -2.5, -3.0, -3.5]),
            EqPreset::TrebleAir => Some([0.0, 0.0, 0.0, 0.0, 0.5, 1.5, 3.0, 4.5, 5.5, 6.0]),
            EqPreset::HarmanV => Some([5.0, 4.0, 1.5, -1.0, -2.0, -1.0, 1.5, 3.5, 4.5, 4.0]),
            EqPreset::Custom => None,
        }
    }

    pub fn label_ru(self) -> &'static str {
        match self {
            EqPreset::Flat => "Чистый (Flat)",
            EqPreset::BassBoost => "Бас+",
            EqPreset::Electronic => "Электроника",
            EqPreset::Rock => "Рок",
            EqPreset::Vocal => "Вокал",
            EqPreset::SoftNight => "Ночной мягкий",
            EqPreset::TrebleAir => "Воздух / ВЧ",
            EqPreset::HarmanV => "Harman V",
            EqPreset::Custom => "Свой",
        }
    }

    pub fn label_en(self) -> &'static str {
        match self {
            EqPreset::Flat => "Flat",
            EqPreset::BassBoost => "Bass Boost",
            EqPreset::Electronic => "Electronic",
            EqPreset::Rock => "Rock",
            EqPreset::Vocal => "Vocal",
            EqPreset::SoftNight => "Late Night",
            EqPreset::TrebleAir => "Treble Air",
            EqPreset::HarmanV => "Harman V",
            EqPreset::Custom => "Custom",
        }
    }
}

/// Lock-free shared EQ parameters read by the real-time audio output callback.
pub struct SharedEqParams {
    pub enabled: AtomicBool,
    pub auto_preamp: AtomicBool,
    pub ab_bypass: AtomicBool,
    pub preamp_db_bits: AtomicU32,
    pub band_db_bits: [AtomicU32; EQ_BANDS],
    pub revision: AtomicU32,
}

impl SharedEqParams {
    pub fn new(enabled: bool, preamp_db: f32, bands_db: [f32; EQ_BANDS]) -> Arc<Self> {
        Arc::new(Self {
            enabled: AtomicBool::new(enabled),
            auto_preamp: AtomicBool::new(true),
            ab_bypass: AtomicBool::new(false),
            preamp_db_bits: AtomicU32::new(preamp_db.clamp(-12.0, 12.0).to_bits()),
            band_db_bits: std::array::from_fn(|i| {
                AtomicU32::new(bands_db[i].clamp(-12.0, 12.0).to_bits())
            }),
            revision: AtomicU32::new(1),
        })
    }

    pub fn update(&self, enabled: bool, preamp_db: f32, bands_db: &[f32; EQ_BANDS]) {
        self.enabled.store(enabled, Ordering::Relaxed);
        self.preamp_db_bits
            .store(preamp_db.clamp(-12.0, 12.0).to_bits(), Ordering::Relaxed);
        for (i, &g) in bands_db.iter().enumerate() {
            self.band_db_bits[i].store(g.clamp(-12.0, 12.0).to_bits(), Ordering::Relaxed);
        }
        self.revision.fetch_add(1, Ordering::Release);
    }

    pub fn set_auto_preamp(&self, enabled: bool) {
        self.auto_preamp.store(enabled, Ordering::Relaxed);
        self.revision.fetch_add(1, Ordering::Release);
    }

    #[cfg(test)]
    pub fn is_auto_preamp(&self) -> bool {
        self.auto_preamp.load(Ordering::Relaxed)
    }

    pub fn bands_db(&self) -> [f32; EQ_BANDS] {
        std::array::from_fn(|i| f32::from_bits(self.band_db_bits[i].load(Ordering::Relaxed)))
    }

    #[allow(dead_code)]
    pub fn preamp_db(&self) -> f32 {
        f32::from_bits(self.preamp_db_bits.load(Ordering::Relaxed))
    }

    /// Returns the active auto-preamp attenuation in dB (<= 0.0), or `0.0` when disabled.
    pub fn auto_preamp_db(&self) -> f32 {
        if !self.auto_preamp.load(Ordering::Relaxed) {
            return 0.0;
        }
        let bands = self.bands_db();
        compute_auto_preamp_db(&bands)
    }

    /// Instant A/B compare bypass toggle: when `true`, audio bypasses EQ without altering saved bands.
    pub fn set_ab_bypass(&self, bypassed: bool) {
        self.ab_bypass.store(bypassed, Ordering::Relaxed);
    }

    pub fn is_ab_bypass(&self) -> bool {
        self.ab_bypass.load(Ordering::Relaxed)
    }

    pub fn toggle_ab_bypass(&self) -> bool {
        let prev = self.ab_bypass.fetch_xor(true, Ordering::AcqRel);
        !prev
    }

    /// Returns `true` when EQ DSP is actually processing audio (enabled and not A/B bypassed).
    pub fn is_processing_active(&self) -> bool {
        self.enabled.load(Ordering::Relaxed) && !self.ab_bypass.load(Ordering::Relaxed)
    }
}

#[derive(Clone, Copy, Default)]
struct BiquadStereo {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
    z1_l: f64,
    z2_l: f64,
    z1_r: f64,
    z2_r: f64,
}

impl BiquadStereo {
    fn set_peaking(&mut self, sample_rate: f64, freq_hz: f64, gain_db: f64, q: f64) {
        if gain_db.abs() < 0.01 || freq_hz >= sample_rate * 0.48 {
            self.b0 = 1.0;
            self.b1 = 0.0;
            self.b2 = 0.0;
            self.a1 = 0.0;
            self.a2 = 0.0;
            return;
        }
        let a = 10.0_f64.powf(gain_db / 40.0);
        let w0 = 2.0 * std::f64::consts::PI * freq_hz / sample_rate;
        let cos_w0 = w0.cos();
        let alpha = w0.sin() / (2.0 * q);

        let b0 = 1.0 + alpha * a;
        let b1 = -2.0 * cos_w0;
        let b2 = 1.0 - alpha * a;
        let a0 = 1.0 + alpha / a;
        let a1 = -2.0 * cos_w0;
        let a2 = 1.0 - alpha / a;

        self.b0 = b0 / a0;
        self.b1 = b1 / a0;
        self.b2 = b2 / a0;
        self.a1 = a1 / a0;
        self.a2 = a2 / a0;
    }

    #[inline]
    fn process_stereo(&mut self, l: f64, r: f64) -> (f64, f64) {
        let out_l = self.b0 * l + self.z1_l;
        self.z1_l = self.b1 * l - self.a1 * out_l + self.z2_l;
        self.z2_l = self.b2 * l - self.a2 * out_l;

        let out_r = self.b0 * r + self.z1_r;
        self.z1_r = self.b1 * r - self.a1 * out_r + self.z2_r;
        self.z2_r = self.b2 * r - self.a2 * out_r;

        (out_l, out_r)
    }

    fn reset_state(&mut self) {
        self.z1_l = 0.0;
        self.z2_l = 0.0;
        self.z1_r = 0.0;
        self.z2_r = 0.0;
    }
}

/// Real-time 10-band stereo Biquad DSP processor running inside the audio output thread.
pub struct DspEqualizer {
    sample_rate: u32,
    applied_revision: u32,
    auto_preamp: bool,
    auto_preamp_db: f32,
    manual_preamp_db: f32,
    bands_db: [f32; EQ_BANDS],
    preamp_lin: f64,
    stages: [BiquadStereo; EQ_BANDS],
}

impl DspEqualizer {
    pub fn new(sample_rate: u32) -> Self {
        let mut eq = Self {
            sample_rate: sample_rate.max(8000),
            applied_revision: 0,
            auto_preamp: true,
            auto_preamp_db: 0.0,
            manual_preamp_db: 0.0,
            bands_db: [0.0; EQ_BANDS],
            preamp_lin: 1.0,
            stages: [BiquadStereo::default(); EQ_BANDS],
        };
        for st in &mut eq.stages {
            st.b0 = 1.0;
        }
        eq
    }

    #[cfg(test)]
    pub fn set_auto_preamp(&mut self, enabled: bool) {
        self.auto_preamp = enabled;
        self.recompute_preamp_linear();
    }

    #[cfg(test)]
    pub fn is_auto_preamp(&self) -> bool {
        self.auto_preamp
    }

    #[cfg(test)]
    pub fn auto_preamp_db(&self) -> f32 {
        if self.auto_preamp {
            self.auto_preamp_db
        } else {
            0.0
        }
    }

    fn recompute_preamp_linear(&mut self) {
        self.auto_preamp_db = if self.auto_preamp {
            compute_auto_preamp_db(&self.bands_db)
        } else {
            0.0
        };
        let total_preamp_db = (self.manual_preamp_db + self.auto_preamp_db).clamp(-24.0, 12.0) as f64;
        self.preamp_lin = 10.0_f64.powf(total_preamp_db / 20.0);
    }

    pub fn reset_state(&mut self) {
        for st in &mut self.stages {
            st.reset_state();
        }
    }

    pub fn sync_params(&mut self, sample_rate: u32, shared: &SharedEqParams) {
        let sr = sample_rate.max(8000);
        let rev = shared.revision.load(Ordering::Acquire);
        if sr == self.sample_rate && rev == self.applied_revision {
            return;
        }
        if sr != self.sample_rate {
            self.sample_rate = sr;
            self.reset_state();
        }
        self.applied_revision = rev;

        self.auto_preamp = shared.auto_preamp.load(Ordering::Relaxed);
        self.manual_preamp_db = f32::from_bits(shared.preamp_db_bits.load(Ordering::Relaxed));

        let sr_f = sr as f64;
        for (i, stage) in self.stages.iter_mut().enumerate() {
            let db = f32::from_bits(shared.band_db_bits[i].load(Ordering::Relaxed));
            self.bands_db[i] = db;
            stage.set_peaking(sr_f, EQ_FREQS_HZ[i] as f64, db as f64, 1.41);
        }
        self.recompute_preamp_linear();
    }

    #[inline]
    pub fn process_frame(&mut self, l: f32, r: f32) -> (f32, f32) {
        let mut xl = (l as f64) * self.preamp_lin;
        let mut xr = (r as f64) * self.preamp_lin;
        for st in &mut self.stages {
            let (nl, nr) = st.process_stereo(xl, xr);
            xl = nl;
            xr = nr;
        }
        // Gentle soft-limiter above 0.95 so heavy boosts never harsh-clip
        (soft_clip(xl as f32), soft_clip(xr as f32))
    }
}

#[inline]
fn soft_clip(x: f32) -> f32 {
    if x.abs() <= 0.95 {
        x
    } else {
        x.signum() * (0.95 + 0.05 * ((x.abs() - 0.95) * 8.0).tanh())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn biquad_eq_boosts_bass_without_nan_or_clipping() {
        let shared = SharedEqParams::new(true, 0.0, EqPreset::BassBoost.gains_db().unwrap());
        shared.set_auto_preamp(false);
        let mut dsp = DspEqualizer::new(48_000);
        dsp.sync_params(48_000, &shared);

        let mut peak_out = 0.0_f32;
        for i in 0..2048 {
            let s = (2.0 * std::f32::consts::PI * 62.0 * (i as f32) / 48_000.0).sin() * 0.4;
            let (ol, or) = dsp.process_frame(s, s);
            assert!(ol.is_finite() && or.is_finite());
            peak_out = peak_out.max(ol.abs());
        }
        assert!(peak_out > 0.55 && peak_out <= 1.0);
    }

    #[test]
    fn compute_auto_preamp_db_handles_positive_negative_and_flat_curves() {
        assert_eq!(compute_auto_preamp_db(&[0.0; EQ_BANDS]), 0.0);
        assert_eq!(
            compute_auto_preamp_db(&[-4.0, -2.5, -1.0, 0.0, -3.0, -1.5, 0.0, -0.5, -2.0, -6.0]),
            0.0
        );
        let harman = EqPreset::HarmanV.gains_db().unwrap();
        assert!((compute_auto_preamp_db(&harman) - (-5.0)).abs() < 1e-5);

        let bass = EqPreset::BassBoost.gains_db().unwrap();
        assert!((compute_auto_preamp_db(&bass) - (-6.5)).abs() < 1e-5);

        let with_nan = [f32::NAN, 3.2, f32::INFINITY, -2.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];
        assert!((compute_auto_preamp_db(&with_nan) - (-3.2)).abs() < 1e-5);
    }

    #[test]
    fn auto_preamp_prevents_clipping_on_harman_v_boost() {
        let harman = EqPreset::HarmanV.gains_db().unwrap();
        let shared = SharedEqParams::new(true, 0.0, harman);
        assert!(shared.is_auto_preamp());
        assert!((shared.auto_preamp_db() - (-5.0)).abs() < 1e-5);

        let mut dsp = DspEqualizer::new(48_000);
        assert!(dsp.is_auto_preamp());
        dsp.sync_params(48_000, &shared);
        assert!((dsp.auto_preamp_db() - (-5.0)).abs() < 1e-5);

        // Single-band +5 dB peak test with near-full-scale input (0.90)
        let single_boost = [0.0, 0.0, 0.0, 0.0, 0.0, 5.0, 0.0, 0.0, 0.0, 0.0];
        shared.update(true, 0.0, &single_boost);
        dsp.sync_params(48_000, &shared);
        assert!((dsp.auto_preamp_db() - (-5.0)).abs() < 1e-5);

        let mut peak_with_auto = 0.0_f32;
        for i in 0..4096 {
            let s = (2.0 * std::f32::consts::PI * 1000.0 * (i as f32) / 48_000.0).sin() * 0.90;
            let (ol, or) = dsp.process_frame(s, s);
            assert!(ol.is_finite() && or.is_finite());
            if i > 512 {
                peak_with_auto = peak_with_auto.max(ol.abs());
            }
        }
        // With -5 dB auto-preamp compensating +5 dB boost, steady-state peak stays right around 0.90 (< 0.95, zero clipping)
        assert!(
            peak_with_auto > 0.80 && peak_with_auto < 0.95,
            "expected unclipped peak ~0.90, got {peak_with_auto}"
        );

        // Now verify Harman V at 31 Hz stays cleanly below 1.0 even on 0.85 amplitude input
        shared.update(true, 0.0, &harman);
        dsp.sync_params(48_000, &shared);
        let mut peak_harman = 0.0_f32;
        for i in 0..4096 {
            let s = (2.0 * std::f32::consts::PI * 31.0 * (i as f32) / 48_000.0).sin() * 0.85;
            let (ol, or) = dsp.process_frame(s, s);
            assert!(ol.is_finite() && or.is_finite());
            peak_harman = peak_harman.max(ol.abs());
        }
        assert!(peak_harman < 1.0);

        // Disabling auto-preamp on DspEqualizer directly zeroes auto_preamp_db and increases output level
        dsp.set_auto_preamp(false);
        assert_eq!(dsp.auto_preamp_db(), 0.0);
        dsp.reset_state();
        let mut peak_without_auto = 0.0_f32;
        for i in 0..4096 {
            let s = (2.0 * std::f32::consts::PI * 1000.0 * (i as f32) / 48_000.0).sin() * 0.40;
            let (ol, _) = dsp.process_frame(s, s);
            if i > 512 {
                peak_without_auto = peak_without_auto.max(ol.abs());
            }
        }
        dsp.set_auto_preamp(true);
        dsp.reset_state();
        let mut peak_re_enabled = 0.0_f32;
        for i in 0..4096 {
            let s = (2.0 * std::f32::consts::PI * 1000.0 * (i as f32) / 48_000.0).sin() * 0.40;
            let (ol, _) = dsp.process_frame(s, s);
            if i > 512 {
                peak_re_enabled = peak_re_enabled.max(ol.abs());
            }
        }
        assert!(peak_without_auto > peak_re_enabled * 1.4);
    }

    #[test]
    fn shared_eq_ab_bypass_toggles_processing_without_losing_enabled_state() {
        let shared = SharedEqParams::new(true, 0.0, EqPreset::Rock.gains_db().unwrap());
        assert!(shared.is_processing_active());
        assert!(!shared.is_ab_bypass());

        assert!(shared.toggle_ab_bypass());
        assert!(shared.is_ab_bypass());
        assert!(!shared.is_processing_active());
        assert!(shared.enabled.load(Ordering::Relaxed));

        shared.set_ab_bypass(false);
        assert!(shared.is_processing_active());
    }
}
