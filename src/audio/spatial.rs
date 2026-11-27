use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;

/// Real-time psychoacoustic output acoustic profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum OutputAcousticMode {
    /// Bit-transparent uncolored stereo (default neutral mode).
    Direct,
    /// Bauer Stereophonic-to-Binaural (BS2B-inspired) crossfeed + interaural head-shadow delay
    /// (`700 Hz` low-pass cross-blend + `0.26 ms` ITD) for fatigue-free, forward headphone soundstage.
    Headphones,
    /// Mid/Side (`M/S`) nearfield speaker stage: keeps sub-bass `< 180 Hz` tight & phase-coherent
    /// in the center while opening stereo air & presence `> 180 Hz` for desktop speakers.
    Speakers,
}

impl OutputAcousticMode {
    pub fn to_u8(self) -> u8 {
        match self {
            OutputAcousticMode::Direct => 0,
            OutputAcousticMode::Headphones => 1,
            OutputAcousticMode::Speakers => 2,
        }
    }

    pub fn from_u8(v: u8) -> Self {
        match v {
            1 => OutputAcousticMode::Headphones,
            2 => OutputAcousticMode::Speakers,
            _ => OutputAcousticMode::Direct,
        }
    }
}

pub struct SharedSpatialParams {
    mode: AtomicU8,
}

impl SharedSpatialParams {
    pub fn new(initial: OutputAcousticMode) -> Arc<Self> {
        Arc::new(Self {
            mode: AtomicU8::new(initial.to_u8()),
        })
    }

    pub fn set_mode(&self, mode: OutputAcousticMode) {
        self.mode.store(mode.to_u8(), Ordering::Relaxed);
    }

    pub fn mode(&self) -> OutputAcousticMode {
        OutputAcousticMode::from_u8(self.mode.load(Ordering::Relaxed))
    }
}

const MAX_DELAY_SAMPLES: usize = 128;

pub struct SpatialDspProcessor {
    sample_rate: u32,
    // Headphones binaural crossfeed state (~0.26 ms ITD delay + 700 Hz 1-pole LP)
    delay_l: [f32; MAX_DELAY_SAMPLES],
    delay_r: [f32; MAX_DELAY_SAMPLES],
    delay_len: usize,
    write_idx: usize,
    xf_lp_coeff: f32,
    xf_lp_l: f32,
    xf_lp_r: f32,
    // Speakers Mid/Side crossover state (~180 Hz Side split + subtle warm bass shelf)
    spk_lp_coeff: f32,
    side_lp: f32,
    mid_bass_lp: f32,
}

impl SpatialDspProcessor {
    pub fn new(sample_rate: u32) -> Self {
        let mut s = Self {
            sample_rate: 0,
            delay_l: [0.0; MAX_DELAY_SAMPLES],
            delay_r: [0.0; MAX_DELAY_SAMPLES],
            delay_len: 12,
            write_idx: 0,
            xf_lp_coeff: 0.08,
            xf_lp_l: 0.0,
            xf_lp_r: 0.0,
            spk_lp_coeff: 0.02,
            side_lp: 0.0,
            mid_bass_lp: 0.0,
        };
        s.update_sample_rate(sample_rate);
        s
    }

    pub fn update_sample_rate(&mut self, sr: u32) {
        let sr = sr.max(8_000);
        if self.sample_rate == sr {
            return;
        }
        self.sample_rate = sr;
        let sr_f = sr as f32;

        // ~0.26 ms interaural time difference (human head acoustic shadow)
        self.delay_len = ((sr_f * 0.00026).round() as usize).clamp(2, MAX_DELAY_SAMPLES - 1);
        self.xf_lp_coeff = 1.0 - (-std::f32::consts::TAU * 700.0 / sr_f).exp();
        self.spk_lp_coeff = 1.0 - (-std::f32::consts::TAU * 180.0 / sr_f).exp();
        self.delay_l.fill(0.0);
        self.delay_r.fill(0.0);
        self.write_idx = 0;
        self.xf_lp_l = 0.0;
        self.xf_lp_r = 0.0;
        self.side_lp = 0.0;
        self.mid_bass_lp = 0.0;
    }

    #[inline]
    pub fn process_frame(&mut self, l: f32, r: f32, mode: OutputAcousticMode) -> (f32, f32) {
        match mode {
            OutputAcousticMode::Direct => (l, r),
            OutputAcousticMode::Headphones => {
                // Read delayed opposite-ear samples
                let read_idx = (self.write_idx + MAX_DELAY_SAMPLES - self.delay_len) % MAX_DELAY_SAMPLES;
                let del_l = self.delay_l[read_idx];
                let del_r = self.delay_r[read_idx];

                self.delay_l[self.write_idx] = l;
                self.delay_r[self.write_idx] = r;
                self.write_idx = (self.write_idx + 1) % MAX_DELAY_SAMPLES;

                // 700 Hz head-shadow low-pass on cross-mixed signal
                self.xf_lp_l += self.xf_lp_coeff * (del_l - self.xf_lp_l);
                self.xf_lp_r += self.xf_lp_coeff * (del_r - self.xf_lp_r);

                // Bauer crossfeed: blend 32% opposite low-mid while gently compensating direct low-mid
                // so center-panned bass keeps natural punch without muddiness, and hard-panned stereo moves out-of-head!
                let cross_gain = 0.32_f32;
                let direct_comp = 0.86_f32;
                let out_l = (l * direct_comp + (l - self.xf_lp_l) * 0.12 + self.xf_lp_r * cross_gain)
                    .clamp(-1.2, 1.2);
                let out_r = (r * direct_comp + (r - self.xf_lp_r) * 0.12 + self.xf_lp_l * cross_gain)
                    .clamp(-1.2, 1.2);
                (out_l, out_r)
            }
            OutputAcousticMode::Speakers => {
                // Mid/Side spatial widener + tight mono-anchored sub-bass + subtle warm punch for desktop speakers
                let mid = (l + r) * 0.5;
                let side = (l - r) * 0.5;

                self.side_lp += self.spk_lp_coeff * (side - self.side_lp);
                let side_high = side - self.side_lp;

                self.mid_bass_lp += self.spk_lp_coeff * (mid - self.mid_bass_lp);

                let enhanced_mid = mid + self.mid_bass_lp * 0.14;
                let enhanced_side = self.side_lp * 0.78 + side_high * 1.36;

                let out_l = ((enhanced_mid + enhanced_side) * 0.92).clamp(-1.2, 1.2);
                let out_r = ((enhanced_mid - enhanced_side) * 0.92).clamp(-1.2, 1.2);
                (out_l, out_r)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spatial_modes_produce_finite_distinct_stereo_image() {
        let mut dsp = SpatialDspProcessor::new(48_000);
        // Feed hard-left 400 Hz tone: Headphones crossfeed should bleed natural low-mid into Right ear;
        // Speakers mode should widen high-frequency stereo difference without NaNs.
        let mut right_energy_hp = 0.0_f32;
        for n in 0..512 {
            let sig = ((n as f32) * std::f32::consts::TAU * 400.0 / 48_000.0).sin() * 0.5;
            let (ol, or) = dsp.process_frame(sig, 0.0, OutputAcousticMode::Headphones);
            assert!(ol.is_finite() && or.is_finite());
            right_energy_hp += or * or;
        }
        assert!(right_energy_hp > 0.05, "Headphones crossfeed must blend low-mid into opposite ear");

        let mut dsp_spk = SpatialDspProcessor::new(48_000);
        let mut side_energy_spk = 0.0_f32;
        let mut side_energy_dir = 0.0_f32;
        for n in 0..512 {
            let sig = ((n as f32) * std::f32::consts::TAU * 2_400.0 / 48_000.0).sin() * 0.5;
            let (dl, dr) = dsp_spk.process_frame(sig, -sig, OutputAcousticMode::Direct);
            let (sl, sr) = dsp_spk.process_frame(sig, -sig, OutputAcousticMode::Speakers);
            assert!(sl.is_finite() && sr.is_finite());
            side_energy_dir += (dl - dr).powi(2);
            side_energy_spk += (sl - sr).powi(2);
        }
        assert!(side_energy_spk > side_energy_dir, "Speakers mode must widen high-mid stereo stage");
    }
}
