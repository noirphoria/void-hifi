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
    pub preamp_db_bits: AtomicU32,
    pub band_db_bits: [AtomicU32; EQ_BANDS],
    pub revision: AtomicU32,
}

impl SharedEqParams {
    pub fn new(enabled: bool, preamp_db: f32, bands_db: [f32; EQ_BANDS]) -> Arc<Self> {
        Arc::new(Self {
            enabled: AtomicBool::new(enabled),
            preamp_db_bits: AtomicU32::new(preamp_db.to_bits()),
            band_db_bits: std::array::from_fn(|i| AtomicU32::new(bands_db[i].to_bits())),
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
    preamp_lin: f64,
    stages: [BiquadStereo; EQ_BANDS],
}

impl DspEqualizer {
    pub fn new(sample_rate: u32) -> Self {
        let mut eq = Self {
            sample_rate: sample_rate.max(8000),
            applied_revision: 0,
            preamp_lin: 1.0,
            stages: [BiquadStereo::default(); EQ_BANDS],
        };
        for st in &mut eq.stages {
            st.b0 = 1.0;
        }
        eq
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

        let preamp_db = f32::from_bits(shared.preamp_db_bits.load(Ordering::Relaxed)) as f64;
        self.preamp_lin = 10.0_f64.powf(preamp_db / 20.0);

        let sr_f = sr as f64;
        for (i, stage) in self.stages.iter_mut().enumerate() {
            let db = f32::from_bits(shared.band_db_bits[i].load(Ordering::Relaxed)) as f64;
            stage.set_peaking(sr_f, EQ_FREQS_HZ[i] as f64, db, 1.41);
        }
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
        // Gentle soft-limiter above 0.96 so heavy +12dB bass boost never harsh-clips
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
}
