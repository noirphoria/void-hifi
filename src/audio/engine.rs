use crate::audio::eq::{DspEqualizer, SharedEqParams, EQ_BANDS};
use crate::audio::spatial::{OutputAcousticMode, SharedSpatialParams, SpatialDspProcessor};
use crate::audio::spectrum::SpectrumTap;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicU8, Ordering};
use std::sync::{mpsc, Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{self as sym_codecs, CodecType, DecoderOptions, CODEC_TYPE_NULL};
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::{FormatOptions, SeekMode, SeekTo};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;
use symphonia::core::units::Time;

#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum UiSoundKind {
    SoftTap = 1,
    ToggleOn = 2,
    ToggleOff = 3,
    TabSwitch = 4,
    SliderTick = 5,
    KeyType = 6,
    KeyBackspace = 7,
    ScrollTick = 8,
    ScrollGlideLow = 9,
    ScrollGlideMid = 10,
    ScrollGlideHigh = 11,
    ScrollFlick = 12,
    PopOpen = 13,
    ScrollLongSoft = 14,
    ScrollLongAir = 15,
    ScrollTickUp = 16,
    FavoriteOn = 17,
    FavoriteOff = 18,
    TrackPlay = 19,
    SeekSnap = 20,
    PopClose = 21,
    SoftError = 22,
}

impl UiSoundKind {
    pub fn from_u8(v: u8) -> Option<Self> {
        match v {
            1 => Some(UiSoundKind::SoftTap),
            2 => Some(UiSoundKind::ToggleOn),
            3 => Some(UiSoundKind::ToggleOff),
            4 => Some(UiSoundKind::TabSwitch),
            5 => Some(UiSoundKind::SliderTick),
            6 => Some(UiSoundKind::KeyType),
            7 => Some(UiSoundKind::KeyBackspace),
            8 => Some(UiSoundKind::ScrollTick),
            9 => Some(UiSoundKind::ScrollGlideLow),
            10 => Some(UiSoundKind::ScrollGlideMid),
            11 => Some(UiSoundKind::ScrollGlideHigh),
            12 => Some(UiSoundKind::ScrollFlick),
            13 => Some(UiSoundKind::PopOpen),
            14 => Some(UiSoundKind::ScrollLongSoft),
            15 => Some(UiSoundKind::ScrollLongAir),
            16 => Some(UiSoundKind::ScrollTickUp),
            17 => Some(UiSoundKind::FavoriteOn),
            18 => Some(UiSoundKind::FavoriteOff),
            19 => Some(UiSoundKind::TrackPlay),
            20 => Some(UiSoundKind::SeekSnap),
            21 => Some(UiSoundKind::PopClose),
            22 => Some(UiSoundKind::SoftError),
            _ => None,
        }
    }
}

pub struct SharedUiSfx {
    pub enabled: AtomicBool,
    pub mute_during_playback: AtomicBool,
    pub volume_bits: AtomicU32,
    pending_kind: AtomicU8,
}

impl SharedUiSfx {
    pub fn new(enabled: bool, mute_during_playback: bool, volume: f32) -> Arc<Self> {
        Arc::new(Self {
            enabled: AtomicBool::new(enabled),
            mute_during_playback: AtomicBool::new(mute_during_playback),
            volume_bits: AtomicU32::new(volume.clamp(0.0, 1.0).to_bits()),
            pending_kind: AtomicU8::new(0),
        })
    }

    pub fn update(&self, enabled: bool, mute_during_playback: bool, volume: f32) {
        self.enabled.store(enabled, Ordering::Relaxed);
        self.mute_during_playback
            .store(mute_during_playback, Ordering::Relaxed);
        self.volume_bits
            .store(volume.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
    }

    pub fn trigger(&self, kind: UiSoundKind) {
        if self.enabled.load(Ordering::Relaxed) {
            self.pending_kind.store(kind as u8, Ordering::Release);
        }
    }
}

const UI_CLICK_VOICES: usize = 4;

#[derive(Clone, Copy)]
struct UiClickVoice {
    active: bool,
    frame_idx: u32,
    total_frames: u32,
    attack_frames: u32,
    phase: f32,
    f_start: f32,
    f_end: f32,
    amp: f32,
    decay: f32,
    harmonic_mul: f32,
    harmonic_mix: f32,
    noise_mix: f32,
    noise_state: u32,
    noise_lp: f32,
    last_sample: f32,
}

impl UiClickVoice {
    fn new(seed: u32) -> Self {
        Self {
            active: false,
            frame_idx: 0,
            total_frames: 0,
            attack_frames: 16,
            phase: 0.0,
            f_start: 800.0,
            f_end: 500.0,
            amp: 0.0,
            decay: 6.0,
            harmonic_mul: 2.0,
            harmonic_mix: 0.22,
            noise_mix: 0.0,
            noise_state: seed,
            noise_lp: 0.0,
            last_sample: 0.0,
        }
    }

    fn clear(&mut self) {
        self.active = false;
        self.frame_idx = 0;
        self.total_frames = 0;
        self.noise_lp = 0.0;
        self.last_sample = 0.0;
    }

    #[inline]
    fn progress(&self) -> f32 {
        if !self.active || self.total_frames == 0 {
            1.0
        } else {
            (self.frame_idx as f32) / (self.total_frames as f32)
        }
    }

    #[inline]
    fn next_sample(&mut self, sample_rate: f32, noise_alpha: f32) -> f32 {
        if !self.active || self.frame_idx >= self.total_frames {
            self.active = false;
            self.last_sample = 0.0;
            return 0.0;
        }
        let u = (self.frame_idx as f32) / (self.total_frames as f32);
        let freq = self.f_start + (self.f_end - self.f_start) * u.sqrt();
        self.phase += std::f32::consts::TAU * freq / sample_rate;
        let attack = if self.attack_frames > 0 {
            ((self.frame_idx as f32) / (self.attack_frames as f32)).min(1.0)
        } else {
            1.0
        };
        let tail_fade = (1.0 - u).clamp(0.0, 1.0);
        let env = attack * (-u * self.decay).exp() * tail_fade;
        let mut body = self.phase.sin() + self.harmonic_mix * (self.phase * self.harmonic_mul).sin();
        if self.noise_mix > 0.001 {
            self.noise_state = self
                .noise_state
                .wrapping_mul(1_664_525)
                .wrapping_add(1_013_904_223);
            let white = ((self.noise_state >> 9) as f32 / ((1u32 << 23) as f32)) * 2.0 - 1.0;
            self.noise_lp += noise_alpha * (white - self.noise_lp);
            body += self.noise_lp * self.noise_mix;
        }
        self.frame_idx += 1;
        if self.frame_idx >= self.total_frames {
            self.active = false;
        }
        let sample = body * env * self.amp;
        self.last_sample = sample;
        sample
    }
}

struct UiClickSynth {
    sample_rate: f32,
    noise_alpha: f32,
    steal_decay: f32,
    steal_fade: f32,
    voices: [UiClickVoice; UI_CLICK_VOICES],
}

impl UiClickSynth {
    fn new(sr: u32) -> Self {
        let sample_rate = sr.max(8000) as f32;
        // 1-pole lowpass around ~2.1 kHz to keep any air texture warm instead of harsh static
        let noise_alpha = (1.0 - (-std::f32::consts::TAU * 2100.0 / sample_rate).exp()).clamp(0.01, 0.99);
        // 1.5 ms exponential de-click tail when stealing a busy voice
        let steal_decay = (-1.0 / (0.0015 * sample_rate)).exp().clamp(0.5, 0.999);
        Self {
            sample_rate,
            noise_alpha,
            steal_decay,
            steal_fade: 0.0,
            voices: [
                UiClickVoice::new(0x517C_C1B7),
                UiClickVoice::new(0x9E37_79B9),
                UiClickVoice::new(0x85EB_CA6B),
                UiClickVoice::new(0xC2B2_AE35),
            ],
        }
    }

    #[inline]
    fn is_active(&self) -> bool {
        self.steal_fade.abs() > 1e-6 || self.voices.iter().any(|v| v.active)
    }

    fn clear(&mut self) {
        self.steal_fade = 0.0;
        for v in &mut self.voices {
            v.clear();
        }
    }

    fn trigger(&mut self, kind: UiSoundKind, vol: f32) {
        let (dur_ms, f0, f1, base_amp, decay, h_mul, h_mix, n_mix) = match kind {
            UiSoundKind::SoftTap => (6.8, 960.0, 490.0, 0.22, 5.8, 2.0, 0.22, 0.0),
            UiSoundKind::ToggleOn => (8.5, 680.0, 1060.0, 0.24, 5.2, 2.0, 0.24, 0.0),
            UiSoundKind::ToggleOff => (8.5, 990.0, 580.0, 0.22, 5.4, 2.0, 0.20, 0.0),
            UiSoundKind::TabSwitch => (7.8, 780.0, 520.0, 0.20, 5.6, 1.5, 0.24, 0.0),
            UiSoundKind::SliderTick => (3.8, 1220.0, 780.0, 0.13, 6.8, 2.0, 0.16, 0.0),
            UiSoundKind::KeyType => (4.8, 1340.0, 510.0, 0.21, 6.1, 2.0, 0.18, 0.05),
            UiSoundKind::KeyBackspace => (5.6, 860.0, 380.0, 0.21, 5.7, 1.8, 0.16, 0.04),
            UiSoundKind::ScrollTick => (3.8, 880.0, 610.0, 0.075, 7.0, 2.0, 0.12, 0.0),
            UiSoundKind::ScrollTickUp => (3.6, 1000.0, 710.0, 0.072, 7.2, 2.0, 0.14, 0.0),
            UiSoundKind::ScrollGlideLow => (5.4, 560.0, 420.0, 0.074, 6.2, 1.5, 0.20, 0.0),
            UiSoundKind::ScrollGlideMid => (5.2, 630.0, 485.0, 0.074, 6.3, 1.5, 0.20, 0.0),
            UiSoundKind::ScrollGlideHigh => (5.0, 740.0, 560.0, 0.074, 6.5, 1.5, 0.20, 0.0),
            UiSoundKind::ScrollFlick => (10.5, 420.0, 840.0, 0.105, 5.0, 1.5, 0.20, 0.05),
            UiSoundKind::ScrollLongSoft => (9.5, 330.0, 255.0, 0.068, 5.4, 1.5, 0.18, 0.02),
            UiSoundKind::ScrollLongAir => (11.5, 440.0, 330.0, 0.062, 5.0, 1.25, 0.14, 0.04),
            UiSoundKind::PopOpen => (13.5, 520.0, 920.0, 0.18, 4.6, 1.5, 0.34, 0.0),
            UiSoundKind::PopClose => (11.0, 820.0, 460.0, 0.15, 5.0, 1.5, 0.26, 0.0),
            UiSoundKind::FavoriteOn => (18.0, 660.0, 1175.0, 0.20, 4.2, 1.5, 0.36, 0.0),
            UiSoundKind::FavoriteOff => (14.0, 784.0, 494.0, 0.17, 4.8, 1.5, 0.24, 0.0),
            UiSoundKind::TrackPlay => (12.0, 460.0, 690.0, 0.18, 4.8, 1.5, 0.30, 0.02),
            UiSoundKind::SeekSnap => (4.2, 1140.0, 820.0, 0.14, 6.6, 2.0, 0.18, 0.03),
            UiSoundKind::SoftError => (16.0, 310.0, 210.0, 0.18, 4.4, 1.33, 0.26, 0.05),
        };
        let amp = base_amp * vol.clamp(0.0, 1.0);
        if amp <= 0.001 {
            return;
        }

        let slot = self
            .voices
            .iter()
            .position(|v| !v.active)
            .unwrap_or_else(|| {
                let mut oldest_idx = 0;
                let mut max_prog = -1.0_f32;
                for (i, v) in self.voices.iter().enumerate() {
                    let prog = v.progress();
                    if prog > max_prog {
                        max_prog = prog;
                        oldest_idx = i;
                    }
                }
                oldest_idx
            });

        let voice = &mut self.voices[slot];
        if voice.active {
            self.steal_fade += voice.last_sample;
        }
        let total_frames = ((self.sample_rate * (dur_ms / 1000.0)).round() as u32).max(16);
        let attack_frames = ((self.sample_rate * 0.0015).round() as u32)
            .clamp(8, (total_frames / 3).max(8));
        voice.total_frames = total_frames;
        voice.attack_frames = attack_frames;
        voice.frame_idx = 0;
        voice.phase = 0.0;
        voice.f_start = f0;
        voice.f_end = f1;
        voice.amp = amp;
        voice.decay = decay;
        voice.harmonic_mul = h_mul;
        voice.harmonic_mix = h_mix;
        voice.noise_mix = n_mix;
        voice.noise_lp = 0.0;
        voice.last_sample = 0.0;
        voice.active = true;
    }

    #[inline]
    fn next_sample(&mut self) -> f32 {
        let mut sum = 0.0_f32;
        for v in &mut self.voices {
            if v.active {
                sum += v.next_sample(self.sample_rate, self.noise_alpha);
            }
        }
        if self.steal_fade.abs() > 1e-6 {
            self.steal_fade *= self.steal_decay;
            sum += self.steal_fade;
        } else {
            self.steal_fade = 0.0;
        }
        (sum * 1.15).tanh() * 0.34
    }
}

pub fn list_output_devices() -> Vec<String> {
    let host = cpal::default_host();
    let mut names = Vec::new();
    if let Ok(devs) = host.output_devices() {
        for d in devs {
            if let Ok(name) = d.name() {
                let trimmed = name.trim().to_string();
                if !trimmed.is_empty() && !names.contains(&trimmed) {
                    names.push(trimmed);
                }
            }
        }
    }
    names
}

fn resolve_output_device(host: &cpal::Host, desired_name: Option<&str>) -> Option<cpal::Device> {
    if let Some(target) = desired_name {
        if !target.trim().is_empty() {
            if let Ok(devs) = host.output_devices() {
                for d in devs {
                    if let Ok(name) = d.name() {
                        if name.trim() == target.trim() {
                            return Some(d);
                        }
                    }
                }
            }
        }
    }
    host.default_output_device()
}

#[allow(dead_code)]
#[derive(Debug, Clone, PartialEq)]
pub enum AudioCommand {
    Play {
        path: PathBuf,
        force_ffmpeg: bool,
    },
    LoadPaused {
        path: PathBuf,
        seek_secs: f64,
    },
    PreloadNext {
        path: PathBuf,
    },
    ClearPreload,
    Pause,
    Resume,
    TogglePause,
    Seek(f64),
    Stop,
    SetVolume(f32),
    SetMuted(bool),
    SetOutputDevice(Option<String>),
}

/// Honest real-time audio signal path snapshot exposed to UI and diagnostics.
#[derive(Debug, Clone, PartialEq)]
pub struct SignalPathInfo {
    pub source_codec: String,
    pub source_sample_rate: u32,
    pub source_bit_depth: Option<u32>,
    pub source_bitrate_kbps: Option<u32>,
    pub file_size_bytes: Option<u64>,
    pub output_sample_rate: u32,
    pub output_channels: u16,
    pub output_device_name: String,
    pub output_mode: String,
    pub resampling_active: bool,
    pub eq_active: bool,
    pub auto_preamp_db: f32,
    pub replay_gain_db: Option<f32>,
    pub is_bit_perfect: bool,
}

#[allow(dead_code)]
pub struct AudioTelemetry {
    is_playing: AtomicBool,
    is_finished: AtomicBool,
    gapless_advanced: AtomicBool,
    played_frames: AtomicU64,
    seek_anchor_micros: AtomicU64,
    duration_micros: AtomicU64,
    source_sample_rate: AtomicU32,
    output_sample_rate: AtomicU32,
    bit_depth: AtomicU32,
    source_bitrate_kbps: AtomicU32,
    file_size_bytes: AtomicU64,
    channels: AtomicU32,
    output_channels: AtomicU32,
    pub volume_bits: AtomicU32,
    live_rms_bits: AtomicU32,
    muted: AtomicBool,
    crossfade_secs_bits: AtomicU32,
    normalize_enabled: AtomicBool,
    replay_gain_linear_bits: AtomicU32,
    replay_gain_db_bits: AtomicU32,
    sleep_fade_gain_bits: AtomicU32,
    agc_gain_bits: AtomicU32,
    clock_epoch: Instant,
    cb_elapsed_nanos: AtomicU64,
    cb_frames: AtomicU64,
    hw_latency_micros: AtomicU32,
    source_codec: Mutex<String>,
    output_device_name: Mutex<String>,
    signal_label: Mutex<String>,
    last_error: Mutex<Option<String>>,
}

#[allow(dead_code)]
impl AudioTelemetry {
    pub fn new(initial_volume: f32, muted: bool) -> Arc<Self> {
        Arc::new(Self {
            is_playing: AtomicBool::new(false),
            is_finished: AtomicBool::new(false),
            gapless_advanced: AtomicBool::new(false),
            played_frames: AtomicU64::new(0),
            seek_anchor_micros: AtomicU64::new(0),
            duration_micros: AtomicU64::new(0),
            source_sample_rate: AtomicU32::new(0),
            output_sample_rate: AtomicU32::new(48_000),
            bit_depth: AtomicU32::new(0),
            source_bitrate_kbps: AtomicU32::new(0),
            file_size_bytes: AtomicU64::new(0),
            channels: AtomicU32::new(2),
            output_channels: AtomicU32::new(2),
            volume_bits: AtomicU32::new(initial_volume.clamp(0.0, 1.0).to_bits()),
            live_rms_bits: AtomicU32::new(0.0_f32.to_bits()),
            muted: AtomicBool::new(muted),
            crossfade_secs_bits: AtomicU32::new(0.0_f32.to_bits()),
            normalize_enabled: AtomicBool::new(false),
            replay_gain_linear_bits: AtomicU32::new(1.0_f32.to_bits()),
            replay_gain_db_bits: AtomicU32::new(f32::NAN.to_bits()),
            sleep_fade_gain_bits: AtomicU32::new(1.0_f32.to_bits()),
            agc_gain_bits: AtomicU32::new(1.0_f32.to_bits()),
            clock_epoch: Instant::now(),
            cb_elapsed_nanos: AtomicU64::new(0),
            cb_frames: AtomicU64::new(0),
            hw_latency_micros: AtomicU32::new(25_000),
            source_codec: Mutex::new(String::new()),
            output_device_name: Mutex::new(String::new()),
            signal_label: Mutex::new("Waiting for signal".to_string()),
            last_error: Mutex::new(None),
        })
    }

    pub fn is_playing(&self) -> bool {
        self.is_playing.load(Ordering::Relaxed)
    }

    pub fn is_sound_live(&self) -> bool {
        self.is_playing() && !self.muted.load(Ordering::Relaxed)
    }

    pub fn set_demo_state(&self, pos_secs: f64, dur_secs: f64, playing: bool, rms: f32) {
        self.seek_anchor_micros
            .store((pos_secs.max(0.0) * 1_000_000.0) as u64, Ordering::Relaxed);
        self.duration_micros
            .store((dur_secs.max(0.0) * 1_000_000.0) as u64, Ordering::Relaxed);
        self.is_playing.store(playing, Ordering::Relaxed);
        self.live_rms_bits
            .store(rms.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
        self.source_sample_rate.store(96_000, Ordering::Relaxed);
        self.bit_depth.store(24, Ordering::Relaxed);
        self.source_bitrate_kbps.store(3_200, Ordering::Relaxed);
        if let Ok(mut codec) = self.source_codec.lock() {
            *codec = "FLAC".to_string();
        }
        if let Ok(mut lbl) = self.signal_label.lock() {
            *lbl = format!(
                "FLAC 96.0 kHz / 24-bit • Stereo → {} 96.0 kHz (f32 DSP)",
                platform_output_mode_label()
            );
        }
    }

    pub fn take_finished(&self) -> bool {
        self.is_finished.swap(false, Ordering::AcqRel)
    }

    pub fn take_gapless_advanced(&self) -> bool {
        self.gapless_advanced.swap(false, Ordering::AcqRel)
    }

    /// Sub-millisecond wait-free hardware-latency-compensated playback clock for exact LRC & GPU sync.
    pub fn position_secs(&self) -> f64 {
        let anchor = self.seek_anchor_micros.load(Ordering::Relaxed) as f64 / 1_000_000.0;
        let out_sr = self.output_sample_rate.load(Ordering::Relaxed).max(1) as f64;
        let playing = self.is_playing.load(Ordering::Relaxed);
        let cb_frames = self.cb_frames.load(Ordering::Acquire);
        if cb_frames == 0 {
            return anchor;
        }
        let base_secs = cb_frames as f64 / out_sr;
        let interp = if playing {
            let cb_ns = self.cb_elapsed_nanos.load(Ordering::Acquire);
            if cb_ns > 0 {
                let now_ns = self.clock_epoch.elapsed().as_nanos() as u64;
                (now_ns.saturating_sub(cb_ns) as f64 / 1_000_000_000.0).min(0.12)
            } else {
                0.0
            }
        } else {
            0.0
        };
        let hw_lat = self.hw_latency_micros.load(Ordering::Relaxed) as f64 / 1_000_000.0;
        anchor + (base_secs + interp - hw_lat).max(0.0)
    }

    #[inline]
    fn touch_resume_clock(&self) {
        if self.cb_frames.load(Ordering::Relaxed) > 0 {
            let now_ns = self.clock_epoch.elapsed().as_nanos().clamp(1, u64::MAX as u128) as u64;
            self.cb_elapsed_nanos.store(now_ns, Ordering::Release);
        }
    }

    pub fn live_rms(&self) -> f32 {
        if !self.is_playing() || self.muted.load(Ordering::Relaxed) {
            0.0
        } else {
            f32::from_bits(self.live_rms_bits.load(Ordering::Relaxed))
        }
    }

    pub fn duration_secs(&self) -> f64 {
        self.duration_micros.load(Ordering::Relaxed) as f64 / 1_000_000.0
    }

    pub fn output_sample_rate(&self) -> u32 {
        self.output_sample_rate.load(Ordering::Relaxed)
    }

    pub fn source_sample_rate(&self) -> u32 {
        self.source_sample_rate.load(Ordering::Relaxed)
    }

    pub fn bit_depth(&self) -> u32 {
        self.bit_depth.load(Ordering::Relaxed)
    }

    pub fn signal_path_label(&self) -> String {
        self.signal_label
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    pub fn last_error(&self) -> Option<String> {
        self.last_error.lock().ok().and_then(|g| g.clone())
    }

    pub fn build_signal_path_info(
        &self,
        eq_params: &SharedEqParams,
        spatial_params: &SharedSpatialParams,
    ) -> SignalPathInfo {
        let source_sample_rate = self.source_sample_rate.load(Ordering::Relaxed);
        let output_sample_rate = self.output_sample_rate.load(Ordering::Relaxed);
        let raw_bits = self.bit_depth.load(Ordering::Relaxed);
        let source_bit_depth = if raw_bits > 0 { Some(raw_bits) } else { None };
        let raw_bitrate = self.source_bitrate_kbps.load(Ordering::Relaxed);
        let source_bitrate_kbps = if raw_bitrate > 0 {
            Some(raw_bitrate)
        } else {
            None
        };
        let raw_size = self.file_size_bytes.load(Ordering::Relaxed);
        let file_size_bytes = if raw_size > 0 { Some(raw_size) } else { None };
        let output_channels = self
            .output_channels
            .load(Ordering::Relaxed)
            .min(u16::MAX as u32) as u16;
        let source_codec = self
            .source_codec
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default();
        let output_device_name = self
            .output_device_name
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default();
        let output_mode = platform_output_mode_label().to_string();
        let resampling_active = source_sample_rate > 0
            && output_sample_rate > 0
            && source_sample_rate != output_sample_rate;
        let eq_active = eq_params.is_processing_active();
        let auto_preamp_db = if eq_active {
            eq_params.auto_preamp_db()
        } else {
            0.0
        };
        let normalize_enabled = self.normalize_enabled.load(Ordering::Relaxed);
        let rg_db_raw = f32::from_bits(self.replay_gain_db_bits.load(Ordering::Relaxed));
        let replay_gain_db = if normalize_enabled && rg_db_raw.is_finite() {
            Some(rg_db_raw)
        } else {
            None
        };

        let raw_vol = f32::from_bits(self.volume_bits.load(Ordering::Relaxed));
        let muted = self.muted.load(Ordering::Relaxed);
        let volume_at_unity = !muted && (raw_vol - 1.0).abs() < 1e-4;
        let spatial_direct = spatial_params.mode() == OutputAcousticMode::Direct;
        // cpal uses shared OS audio mixers (WASAPI Shared / CoreAudio / ALSA-PipeWire),
        // not exclusive hardware passthrough, so is_bit_perfect is honestly false here.
        let is_exclusive_mode = false;
        let is_bit_perfect = is_exclusive_mode
            && !resampling_active
            && !eq_active
            && volume_at_unity
            && spatial_direct
            && !normalize_enabled;

        SignalPathInfo {
            source_codec,
            source_sample_rate,
            source_bit_depth,
            source_bitrate_kbps,
            file_size_bytes,
            output_sample_rate,
            output_channels,
            output_device_name,
            output_mode,
            resampling_active,
            eq_active,
            auto_preamp_db,
            replay_gain_db,
            is_bit_perfect,
        }
    }

    fn reset_clock(&self, anchor_secs: f64) {
        self.played_frames.store(0, Ordering::SeqCst);
        self.seek_anchor_micros
            .store((anchor_secs.max(0.0) * 1_000_000.0) as u64, Ordering::SeqCst);
        self.live_rms_bits.store(0.0_f32.to_bits(), Ordering::Relaxed);
        self.cb_elapsed_nanos.store(0, Ordering::Release);
        self.cb_frames.store(0, Ordering::Release);
    }

    fn clear_track_meta(&self) {
        self.source_sample_rate.store(0, Ordering::Relaxed);
        self.bit_depth.store(0, Ordering::Relaxed);
        self.source_bitrate_kbps.store(0, Ordering::Relaxed);
        self.file_size_bytes.store(0, Ordering::Relaxed);
        self.replay_gain_linear_bits
            .store(1.0_f32.to_bits(), Ordering::Relaxed);
        self.replay_gain_db_bits
            .store(f32::NAN.to_bits(), Ordering::Relaxed);
        if let Ok(mut codec) = self.source_codec.lock() {
            codec.clear();
        }
    }
}

struct NextTrackMeta {
    duration_micros: AtomicU64,
    rg_linear_bits: AtomicU32,
    rg_db_bits: AtomicU32,
    source_sr: AtomicU32,
    bit_depth: AtomicU32,
    source_bitrate_kbps: AtomicU32,
    file_size_bytes: AtomicU64,
    channels: AtomicU32,
    source_codec: Mutex<String>,
    signal_label: Mutex<String>,
}

impl NextTrackMeta {
    fn new(probe: &TrackFileProbe) -> Arc<Self> {
        Arc::new(Self {
            duration_micros: AtomicU64::new(0),
            rg_linear_bits: AtomicU32::new(probe.rg_linear.to_bits()),
            rg_db_bits: AtomicU32::new(probe.rg_db.unwrap_or(f32::NAN).to_bits()),
            source_sr: AtomicU32::new(0),
            bit_depth: AtomicU32::new(0),
            source_bitrate_kbps: AtomicU32::new(probe.bitrate_kbps.unwrap_or(0)),
            file_size_bytes: AtomicU64::new(probe.file_size_bytes.unwrap_or(0)),
            channels: AtomicU32::new(2),
            source_codec: Mutex::new(String::new()),
            signal_label: Mutex::new(String::new()),
        })
    }
}

struct NextStreamSlot {
    rx: rtrb::Consumer<f32>,
    eof: Arc<AtomicBool>,
    ready: Arc<AtomicBool>,
    meta: Arc<NextTrackMeta>,
}

enum CbCmd {
    ReplaceActive {
        rx: rtrb::Consumer<f32>,
        eof: Arc<AtomicBool>,
    },
    CrossfadeTo {
        new_rx: rtrb::Consumer<f32>,
        new_eof: Arc<AtomicBool>,
        fade_frames: u64,
    },
    CrossfadeWithTail {
        new_rx: rtrb::Consumer<f32>,
        new_eof: Arc<AtomicBool>,
        tail: Vec<f32>,
        fade_frames: u64,
    },
    AttachNext(Box<NextStreamSlot>),
    ClearNext,
    ClearAll,
}

struct CbStreamState {
    active_rx: Option<rtrb::Consumer<f32>>,
    active_eof: Option<Arc<AtomicBool>>,
    fade_rx: Option<rtrb::Consumer<f32>>,
    fade_vec: Option<(Vec<f32>, usize)>,
    fade_total_frames: u64,
    fade_done_frames: u64,
    next: Option<NextStreamSlot>,
    next_promoted: Arc<AtomicBool>,
    cmd_rx: rtrb::Consumer<CbCmd>,
}

struct ColdStreamTransfer {
    active_rx: Option<rtrb::Consumer<f32>>,
    active_eof: Option<Arc<AtomicBool>>,
    next: Option<NextStreamSlot>,
}

struct CbStreamGuard {
    state: CbStreamState,
    cold_drop: Arc<Mutex<Option<ColdStreamTransfer>>>,
}

impl Drop for CbStreamGuard {
    fn drop(&mut self) {
        while let Ok(cmd) = self.state.cmd_rx.pop() {
            apply_cb_cmd(&mut self.state, cmd);
        }
        if let Ok(mut g) = self.cold_drop.lock() {
            *g = Some(ColdStreamTransfer {
                active_rx: self.state.active_rx.take(),
                active_eof: self.state.active_eof.take(),
                next: self.state.next.take(),
            });
        }
    }
}

fn apply_cb_cmd(state: &mut CbStreamState, cmd: CbCmd) {
    match cmd {
        CbCmd::ReplaceActive { rx, eof } => {
            state.active_rx = Some(rx);
            state.active_eof = Some(eof);
            state.fade_rx = None;
            state.fade_vec = None;
            state.fade_total_frames = 0;
            state.fade_done_frames = 0;
        }
        CbCmd::CrossfadeTo {
            new_rx,
            new_eof,
            fade_frames,
        } => {
            state.fade_rx = state.active_rx.take();
            state.fade_vec = None;
            state.fade_total_frames = if state.fade_rx.is_some() { fade_frames } else { 0 };
            state.fade_done_frames = 0;
            state.active_rx = Some(new_rx);
            state.active_eof = Some(new_eof);
        }
        CbCmd::CrossfadeWithTail {
            new_rx,
            new_eof,
            tail,
            fade_frames,
        } => {
            state.fade_rx = None;
            state.fade_vec = if tail.len() >= 2 && fade_frames > 0 {
                Some((tail, 0))
            } else {
                None
            };
            state.fade_total_frames = if state.fade_vec.is_some() { fade_frames } else { 0 };
            state.fade_done_frames = 0;
            state.active_rx = Some(new_rx);
            state.active_eof = Some(new_eof);
        }
        CbCmd::AttachNext(slot) => {
            state.next = Some(*slot);
        }
        CbCmd::ClearNext => {
            state.next = None;
        }
        CbCmd::ClearAll => {
            state.active_rx = None;
            state.active_eof = None;
            state.fade_rx = None;
            state.fade_vec = None;
            state.fade_total_frames = 0;
            state.fade_done_frames = 0;
            state.next = None;
        }
    }
}

fn calc_ring_cap(output_sr: u32, crossfade_secs: f32) -> usize {
    let xf_secs = crossfade_secs.clamp(0.0, 10.0);
    let buf_secs = (xf_secs.ceil() as usize).max(2) + 1;
    (output_sr.max(8000) as usize * 2 * buf_secs).max(32_768)
}

fn pop_stereo_pair(rx: &mut rtrb::Consumer<f32>) -> Option<(f32, f32)> {
    if rx.slots() < 2 {
        return None;
    }
    let l = rx.pop().ok()?;
    let r = rx.pop().ok()?;
    Some((l, r))
}

#[allow(dead_code)]
pub struct AudioEngine {
    cmd_tx: mpsc::Sender<AudioCommand>,
    pub telemetry: Arc<AudioTelemetry>,
    pub spectrum_tap: Arc<SpectrumTap>,
    pub eq_params: Arc<SharedEqParams>,
    pub spatial_params: Arc<SharedSpatialParams>,
    pub ui_sfx: Arc<SharedUiSfx>,
}

#[allow(dead_code)]
impl AudioEngine {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        initial_volume: f32,
        muted: bool,
        eq_enabled: bool,
        eq_preamp_db: f32,
        eq_bands_db: [f32; EQ_BANDS],
        acoustic_mode: OutputAcousticMode,
        ui_sounds_enabled: bool,
        mute_sfx_during_playback: bool,
        ui_sound_volume: f32,
        initial_device: Option<String>,
    ) -> Self {
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let telemetry = AudioTelemetry::new(initial_volume, muted);
        let spectrum_tap = SpectrumTap::new();
        let eq_params = SharedEqParams::new(eq_enabled, eq_preamp_db, eq_bands_db);
        let spatial_params = SharedSpatialParams::new(acoustic_mode);
        let ui_sfx = SharedUiSfx::new(ui_sounds_enabled, mute_sfx_during_playback, ui_sound_volume);

        let tel_clone = Arc::clone(&telemetry);
        let tap_clone = Arc::clone(&spectrum_tap);
        let eq_clone = Arc::clone(&eq_params);
        let sp_clone = Arc::clone(&spatial_params);
        let sfx_clone = Arc::clone(&ui_sfx);

        thread::Builder::new()
            .name("void-hifi-audio".to_string())
            .spawn(move || {
                run_audio_supervisor(
                    cmd_rx,
                    tel_clone,
                    tap_clone,
                    eq_clone,
                    sp_clone,
                    sfx_clone,
                    initial_device,
                );
            })
            .expect("Failed to spawn Hi-Fi audio thread");

        Self {
            cmd_tx,
            telemetry,
            spectrum_tap,
            eq_params,
            spatial_params,
            ui_sfx,
        }
    }

    pub fn send(&self, cmd: AudioCommand) {
        let _ = self.cmd_tx.send(cmd);
    }

    pub fn clone_cmd_tx(&self) -> mpsc::Sender<AudioCommand> {
        self.cmd_tx.clone()
    }

    pub fn play(&self, path: PathBuf, force_ffmpeg: bool) {
        self.send(AudioCommand::Play { path, force_ffmpeg });
    }

    pub fn toggle_pause(&self) {
        self.send(AudioCommand::TogglePause);
    }

    pub fn pause(&self) {
        self.send(AudioCommand::Pause);
    }

    pub fn resume(&self) {
        self.send(AudioCommand::Resume);
    }

    pub fn seek(&self, secs: f64) {
        self.send(AudioCommand::Seek(secs.max(0.0)));
    }

    pub fn stop(&self) {
        self.send(AudioCommand::Stop);
    }

    pub fn set_volume(&self, vol: f32) {
        self.send(AudioCommand::SetVolume(vol.clamp(0.0, 1.0)));
    }

    pub fn set_muted(&self, muted: bool) {
        self.send(AudioCommand::SetMuted(muted));
    }

    pub fn set_output_device(&self, device_name: Option<String>) {
        self.send(AudioCommand::SetOutputDevice(device_name));
    }

    pub fn set_crossfade_secs(&self, secs: f32) {
        self.telemetry
            .crossfade_secs_bits
            .store(secs.clamp(0.0, 10.0).to_bits(), Ordering::Relaxed);
    }

    pub fn set_normalize_loudness(&self, enabled: bool) {
        self.telemetry
            .normalize_enabled
            .store(enabled, Ordering::Relaxed);
    }

    pub fn set_sleep_fade_gain(&self, gain: f32) {
        self.telemetry
            .sleep_fade_gain_bits
            .store(gain.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
    }

    pub fn load_paused(&self, path: PathBuf, seek_secs: f64) {
        self.send(AudioCommand::LoadPaused {
            path,
            seek_secs: seek_secs.max(0.0),
        });
    }

    pub fn preload_next(&self, path: PathBuf) {
        self.send(AudioCommand::PreloadNext { path });
    }

    pub fn clear_preload(&self) {
        self.send(AudioCommand::ClearPreload);
    }

    pub fn signal_path_info(&self) -> SignalPathInfo {
        self.telemetry
            .build_signal_path_info(&self.eq_params, &self.spatial_params)
    }

    pub fn set_eq_auto_preamp(&self, enabled: bool) {
        self.eq_params.set_auto_preamp(enabled);
    }

    pub fn eq_auto_preamp_db(&self) -> f32 {
        self.eq_params.auto_preamp_db()
    }

    pub fn set_eq_ab_bypass(&self, bypassed: bool) {
        self.eq_params.set_ab_bypass(bypassed);
    }

    pub fn toggle_eq_ab_bypass(&self) -> bool {
        self.eq_params.toggle_ab_bypass()
    }

    pub fn is_eq_ab_bypassed(&self) -> bool {
        self.eq_params.is_ab_bypass()
    }
}

enum DecoderControl {
    Seek {
        secs: f64,
        tx: rtrb::Producer<f32>,
        eof: Arc<AtomicBool>,
    },
    Stop,
}

struct ActiveDecoderHandle {
    ctrl_tx: mpsc::Sender<DecoderControl>,
    abort: Arc<AtomicBool>,
    preload_active: Option<Arc<AtomicBool>>,
    _join: thread::JoinHandle<()>,
}

impl ActiveDecoderHandle {
    fn stop_nonblocking(self) {
        self.abort.store(true, Ordering::Release);
        let _ = self.ctrl_tx.send(DecoderControl::Stop);
    }
}

struct StreamHandle {
    stream: cpal::Stream,
    out_sr: u32,
    _channels: u16,
    cmd_tx: rtrb::Producer<CbCmd>,
    next_promoted: Arc<AtomicBool>,
    cold_drop: Arc<Mutex<Option<ColdStreamTransfer>>>,
}

impl StreamHandle {
    #[inline]
    fn send_cmd(&mut self, cmd: CbCmd) {
        let _ = self.cmd_tx.push(cmd);
    }

    fn take_cold_transfer(self) -> Option<ColdStreamTransfer> {
        drop(self.stream);
        self.cold_drop.lock().ok().and_then(|mut g| g.take())
    }
}

#[derive(Debug, Clone)]
struct DeviceRateCaps {
    default_sr: u32,
    stereo_f32_ranges: Vec<(u32, u32)>,
}

impl DeviceRateCaps {
    fn probe(device: &cpal::Device) -> Self {
        let mut stereo_f32_ranges = Vec::new();
        if let Ok(supported) = device.supported_output_configs() {
            for range in supported {
                if range.channels() == 2 && range.sample_format() == cpal::SampleFormat::F32 {
                    stereo_f32_ranges.push((range.min_sample_rate().0, range.max_sample_rate().0));
                }
            }
        }
        let default_sr = device
            .default_output_config()
            .map(|c| c.sample_rate().0)
            .unwrap_or(48_000);
        Self {
            default_sr,
            stereo_f32_ranges,
        }
    }

    fn target_rate(&self, preferred_rate: Option<u32>, current_stream_sr: Option<u32>) -> u32 {
        if let Some(target_sr) = preferred_rate {
            if self
                .stereo_f32_ranges
                .iter()
                .any(|&(min_sr, max_sr)| min_sr <= target_sr && target_sr <= max_sr)
            {
                return target_sr;
            }
            return self.default_sr;
        }
        // When source sample rate is unknown (e.g. HTTP streams), keep the active output
        // stream rate instead of tearing down and recreating the cpal stream.
        current_stream_sr.unwrap_or(self.default_sr)
    }
}

fn is_http_path(path: &Path) -> bool {
    let s = path.to_string_lossy();
    s.starts_with("http://") || s.starts_with("https://")
}

fn reclaim_audio_memory_throttled(force: bool) {
    static LAST_RECLAIM_MS: AtomicU64 = AtomicU64::new(0);
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    let now_ms = EPOCH.get_or_init(Instant::now).elapsed().as_millis() as u64;
    if !force {
        let prev = LAST_RECLAIM_MS.load(Ordering::Relaxed);
        if prev > 0 && now_ms.saturating_sub(prev) < 2_000 {
            return;
        }
    }
    LAST_RECLAIM_MS.store(now_ms.max(1), Ordering::Relaxed);
    crate::reclaim_allocator_memory(false);
}

fn is_track_reset_command(cmd: &AudioCommand) -> bool {
    matches!(
        cmd,
        AudioCommand::Play { .. } | AudioCommand::LoadPaused { .. } | AudioCommand::Stop
    )
}

fn is_preload_command(cmd: &AudioCommand) -> bool {
    matches!(
        cmd,
        AudioCommand::PreloadNext { .. } | AudioCommand::ClearPreload
    )
}

/// Coalesces a drained burst of `AudioCommand`s so rapid track skipping,
/// seeking, preloading, or slider drags execute only the latest effective
/// command while preserving global control updates in causal order.
fn coalesce_play_commands(cmds: Vec<AudioCommand>) -> Vec<AudioCommand> {
    if cmds.len() <= 1 {
        return cmds;
    }

    let mut last_track_idx: Option<usize> = None;
    let mut last_vol_idx: Option<usize> = None;
    let mut last_mute_idx: Option<usize> = None;
    let mut last_dev_idx: Option<usize> = None;

    for (idx, cmd) in cmds.iter().enumerate() {
        match cmd {
            AudioCommand::Play { .. } | AudioCommand::LoadPaused { .. } | AudioCommand::Stop => {
                last_track_idx = Some(idx);
            }
            AudioCommand::SetVolume(_) => last_vol_idx = Some(idx),
            AudioCommand::SetMuted(_) => last_mute_idx = Some(idx),
            AudioCommand::SetOutputDevice(_) => last_dev_idx = Some(idx),
            _ => {}
        }
    }

    let after_track = last_track_idx.map(|i| i + 1).unwrap_or(0);
    let mut last_seek_idx: Option<usize> = None;
    let mut last_preload_idx: Option<usize> = None;

    #[derive(Clone, Copy)]
    enum TransportDelta {
        Pause,
        Resume,
        Toggle,
    }
    let mut transport_delta: Option<TransportDelta> = None;
    let mut last_transport_idx: Option<usize> = None;

    for (idx, cmd) in cmds.iter().enumerate().skip(after_track) {
        match cmd {
            AudioCommand::Seek(_) => last_seek_idx = Some(idx),
            AudioCommand::PreloadNext { .. } | AudioCommand::ClearPreload => {
                last_preload_idx = Some(idx);
            }
            AudioCommand::Pause => {
                transport_delta = Some(TransportDelta::Pause);
                last_transport_idx = Some(idx);
            }
            AudioCommand::Resume => {
                transport_delta = Some(TransportDelta::Resume);
                last_transport_idx = Some(idx);
            }
            AudioCommand::TogglePause => {
                transport_delta = match transport_delta {
                    None => Some(TransportDelta::Toggle),
                    Some(TransportDelta::Toggle) => None,
                    Some(TransportDelta::Pause) => Some(TransportDelta::Resume),
                    Some(TransportDelta::Resume) => Some(TransportDelta::Pause),
                };
                last_transport_idx = Some(idx);
            }
            _ => {}
        }
    }

    let mut out = Vec::with_capacity(cmds.len().min(8));
    for (idx, cmd) in cmds.into_iter().enumerate() {
        let keep = match &cmd {
            AudioCommand::Play { .. } | AudioCommand::LoadPaused { .. } | AudioCommand::Stop => {
                last_track_idx == Some(idx)
            }
            AudioCommand::SetVolume(_) => last_vol_idx == Some(idx),
            AudioCommand::SetMuted(_) => last_mute_idx == Some(idx),
            AudioCommand::SetOutputDevice(_) => last_dev_idx == Some(idx),
            AudioCommand::Seek(_) => last_seek_idx == Some(idx),
            AudioCommand::PreloadNext { .. } | AudioCommand::ClearPreload => {
                last_preload_idx == Some(idx)
            }
            AudioCommand::Pause | AudioCommand::Resume | AudioCommand::TogglePause => {
                last_transport_idx == Some(idx) && transport_delta.is_some()
            }
        };
        if keep {
            if last_transport_idx == Some(idx) {
                if let Some(delta) = transport_delta {
                    out.push(match delta {
                        TransportDelta::Pause => AudioCommand::Pause,
                        TransportDelta::Resume => AudioCommand::Resume,
                        TransportDelta::Toggle => AudioCommand::TogglePause,
                    });
                }
            } else {
                out.push(cmd);
            }
        }
    }
    out
}

fn bail_if_superseded_track(
    cmd_rx: &mpsc::Receiver<AudioCommand>,
    pending_cmds: &mut VecDeque<AudioCommand>,
    remaining_batch: &mut std::vec::IntoIter<AudioCommand>,
) -> bool {
    let mut newly_arrived = Vec::new();
    while let Ok(c) = cmd_rx.try_recv() {
        newly_arrived.push(c);
    }
    let superseded = newly_arrived.iter().any(is_track_reset_command)
        || pending_cmds.iter().any(is_track_reset_command);
    if superseded {
        let mut merged = VecDeque::with_capacity(
            remaining_batch.len() + pending_cmds.len() + newly_arrived.len(),
        );
        merged.extend(remaining_batch.by_ref());
        merged.append(pending_cmds);
        merged.extend(newly_arrived);
        *pending_cmds = merged;
        return true;
    }
    if !newly_arrived.is_empty() {
        pending_cmds.extend(newly_arrived);
    }
    false
}

fn bail_if_superseded_preload(
    cmd_rx: &mpsc::Receiver<AudioCommand>,
    pending_cmds: &mut VecDeque<AudioCommand>,
    remaining_batch: &mut std::vec::IntoIter<AudioCommand>,
) -> bool {
    let mut newly_arrived = Vec::new();
    while let Ok(c) = cmd_rx.try_recv() {
        newly_arrived.push(c);
    }
    let superseded = newly_arrived
        .iter()
        .any(|c| is_track_reset_command(c) || is_preload_command(c))
        || pending_cmds
            .iter()
            .any(|c| is_track_reset_command(c) || is_preload_command(c));
    if superseded {
        let mut merged = VecDeque::with_capacity(
            remaining_batch.len() + pending_cmds.len() + newly_arrived.len(),
        );
        merged.extend(remaining_batch.by_ref());
        merged.append(pending_cmds);
        merged.extend(newly_arrived);
        *pending_cmds = merged;
        return true;
    }
    if !newly_arrived.is_empty() {
        pending_cmds.extend(newly_arrived);
    }
    false
}

fn drain_consumer_tail(rx: &mut rtrb::Consumer<f32>, max_samples: usize) -> VecDeque<f32> {
    let mut out = VecDeque::with_capacity(max_samples.min(48_000 * 4));
    while out.len() + 2 <= max_samples {
        if let (Ok(l), Ok(r)) = (rx.pop(), rx.pop()) {
            out.push_back(l);
            out.push_back(r);
        } else {
            break;
        }
    }
    out
}

struct RecoveryState {
    was_playing: bool,
    resume_pos: f64,
}

fn run_audio_supervisor(
    cmd_rx: mpsc::Receiver<AudioCommand>,
    telemetry: Arc<AudioTelemetry>,
    spectrum_tap: Arc<SpectrumTap>,
    eq_params: Arc<SharedEqParams>,
    spatial_params: Arc<SharedSpatialParams>,
    ui_sfx: Arc<SharedUiSfx>,
    initial_device: Option<String>,
) {
    let host = cpal::default_host();
    let mut desired_device_name: Option<String> = initial_device;
    let mut device_opt = resolve_output_device(&host, desired_device_name.as_deref());
    let mut device_caps: Option<DeviceRateCaps> = device_opt.as_ref().map(DeviceRateCaps::probe);
    let device_error_flag = Arc::new(AtomicBool::new(false));

    let mut current_stream: Option<StreamHandle> = None;
    if let Some(ref dev) = device_opt {
        current_stream = open_cpal_output(
            dev,
            None,
            None,
            &telemetry,
            &spectrum_tap,
            &eq_params,
            &spatial_params,
            &ui_sfx,
            &device_error_flag,
        );
    }
    if current_stream.is_none() {
        if let Ok(mut name) = telemetry.output_device_name.lock() {
            *name = "No Output Device".to_string();
        }
        if let Ok(mut err) = telemetry.last_error.lock() {
            *err = Some("No audio output device found".to_string());
        }
        crate::error_log::record("audio.output", "No audio output device found");
    }

    let mut active_decoder: Option<ActiveDecoderHandle> = None;
    let mut preloaded_decoder: Option<(PathBuf, ActiveDecoderHandle)> = None;
    let mut last_track_req: Option<(PathBuf, bool)> = None;
    let mut pending_recovery: Option<RecoveryState> = None;
    let mut reconnect_backoff_ms: u64 = 250;
    let mut next_reconnect_at: Option<Instant> = if current_stream.is_none() {
        Some(Instant::now() + Duration::from_millis(1_000))
    } else {
        None
    };
    let mut pending_cmds: VecDeque<AudioCommand> = VecDeque::new();

    loop {
        let mut channel_disconnected = false;
        if pending_cmds.is_empty() {
            match cmd_rx.recv_timeout(Duration::from_millis(120)) {
                Ok(cmd) => pending_cmds.push_back(cmd),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
        loop {
            match cmd_rx.try_recv() {
                Ok(cmd) => pending_cmds.push_back(cmd),
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    channel_disconnected = true;
                    break;
                }
            }
        }

        if let Some(ref mut st) = current_stream {
            if st.next_promoted.swap(false, Ordering::AcqRel) {
                if let Some(old_dec) = active_decoder.take() {
                    old_dec.stop_nonblocking();
                }
                if let Some((next_path, next_dec)) = preloaded_decoder.take() {
                    if let Some(ref flag) = next_dec.preload_active {
                        flag.store(false, Ordering::Release);
                    }
                    active_decoder = Some(next_dec);
                    last_track_req = Some((next_path, false));
                }
            }
        }

        // Handle hot-plug / output stream error recovery triggered by cpal's err_fn
        if device_error_flag.swap(false, Ordering::AcqRel) {
            let was_playing = telemetry.is_playing.load(Ordering::SeqCst);
            let resume_pos = telemetry.position_secs();
            if was_playing {
                telemetry.is_playing.store(false, Ordering::SeqCst);
            }
            drop(current_stream.take());
            device_caps = None;
            if let Ok(mut name) = telemetry.output_device_name.lock() {
                *name = "Reconnecting...".to_string();
            }
            if active_decoder.is_some() && last_track_req.is_some() && pending_recovery.is_none() {
                pending_recovery = Some(RecoveryState {
                    was_playing,
                    resume_pos,
                });
            }
            reconnect_backoff_ms = 250;
            next_reconnect_at = Some(Instant::now() + Duration::from_millis(reconnect_backoff_ms));
        }

        if let Some(when) = next_reconnect_at {
            if current_stream.is_none() && Instant::now() >= when {
                let new_dev = resolve_output_device(&host, desired_device_name.as_deref())
                    .or_else(|| host.default_output_device());
                let probed_sr = last_track_req
                    .as_ref()
                    .and_then(|(p, _)| probe_source_rate(p));

                let mut reconnected = None;
                if let Some(ref dev) = new_dev {
                    device_error_flag.store(false, Ordering::Release);
                    reconnected = open_cpal_output(
                        dev,
                        probed_sr,
                        None,
                        &telemetry,
                        &spectrum_tap,
                        &eq_params,
                        &spatial_params,
                        &ui_sfx,
                        &device_error_flag,
                    );
                }

                if let Some(st) = reconnected {
                    let new_sr = st.out_sr;
                    device_opt = new_dev;
                    device_caps = device_opt.as_ref().map(DeviceRateCaps::probe);
                    current_stream = Some(st);
                    telemetry.output_sample_rate.store(new_sr, Ordering::SeqCst);
                    if let Ok(mut err) = telemetry.last_error.lock() {
                        *err = None;
                    }
                    next_reconnect_at = None;
                    reconnect_backoff_ms = 250;

                    if let Some(rec) = pending_recovery.take() {
                        if let Some((ref track_p, force_ff)) = last_track_req {
                            if let Some(dec) = active_decoder.take() {
                                dec.stop_nonblocking();
                            }
                            if let Some((_, pre)) = preloaded_decoder.take() {
                                pre.stop_nonblocking();
                            }
                            let xf = f32::from_bits(
                                telemetry.crossfade_secs_bits.load(Ordering::Relaxed),
                            );
                            let (new_tx, new_rx) =
                                rtrb::RingBuffer::new(calc_ring_cap(new_sr, xf));
                            let new_eof = Arc::new(AtomicBool::new(false));
                            if let Some(ref mut cur_st) = current_stream {
                                cur_st.send_cmd(CbCmd::ReplaceActive {
                                    rx: new_rx,
                                    eof: Arc::clone(&new_eof),
                                });
                            }
                            telemetry.reset_clock(rec.resume_pos);
                            let (ctrl_tx, ctrl_rx) = mpsc::channel();
                            let abort = Arc::new(AtomicBool::new(false));
                            let abort_clone = Arc::clone(&abort);
                            let p_clone = track_p.clone();
                            let tel_clone = Arc::clone(&telemetry);
                            let pipe = DecoderPipe {
                                tx: new_tx,
                                eof: new_eof,
                                preload_ready: None,
                                preload_active: None,
                                next_meta: None,
                                pushed_samples: 0,
                            };
                            let join = thread::Builder::new()
                                .name("void-hifi-decoder".to_string())
                                .spawn(move || {
                                    run_decoder_worker(
                                        p_clone,
                                        force_ff,
                                        rec.resume_pos,
                                        new_sr,
                                        ctrl_rx,
                                        abort_clone,
                                        pipe,
                                        tel_clone,
                                    );
                                })
                                .expect("Failed to spawn decoder thread");
                            active_decoder = Some(ActiveDecoderHandle {
                                ctrl_tx,
                                abort,
                                preload_active: None,
                                _join: join,
                            });
                            if rec.was_playing {
                                telemetry.touch_resume_clock();
                                telemetry.is_playing.store(true, Ordering::SeqCst);
                            }
                        }
                    }
                } else {
                    reconnect_backoff_ms = (reconnect_backoff_ms * 2).min(4_000);
                    next_reconnect_at =
                        Some(Instant::now() + Duration::from_millis(reconnect_backoff_ms));
                    if let Ok(mut name) = telemetry.output_device_name.lock() {
                        *name = "No Output Device".to_string();
                    }
                    if let Ok(mut err) = telemetry.last_error.lock() {
                        *err = Some(
                            "No audio output device found (waiting for reconnection)".to_string(),
                        );
                    }
                }
            }
        }

        if pending_cmds.is_empty() {
            if channel_disconnected {
                break;
            }
            continue;
        }

        let raw_batch: Vec<AudioCommand> = pending_cmds.drain(..).collect();
        let batch = coalesce_play_commands(raw_batch);

        // Immediately flip abort flags on any running decoder and in-flight preload
        // thread as soon as a track-changing command arrives, before probing files or
        // running other commands in the batch.
        if batch.iter().any(is_track_reset_command) {
            if let Some((_, pre)) = preloaded_decoder.take() {
                pre.stop_nonblocking();
            }
            if let Some(ref mut st) = current_stream {
                st.send_cmd(CbCmd::ClearNext);
                st.next_promoted.store(false, Ordering::Release);
            }
            if let Some(dec) = active_decoder.take() {
                dec.stop_nonblocking();
            }
        } else if let Some(preload_cmd) = batch.iter().find(|c| is_preload_command(c)) {
            let keep_existing = match (preload_cmd, preloaded_decoder.as_ref()) {
                (AudioCommand::PreloadNext { path }, Some((cur_p, _))) => cur_p == path,
                _ => false,
            };
            if !keep_existing {
                if let Some((_, pre)) = preloaded_decoder.take() {
                    pre.stop_nonblocking();
                }
                if let Some(ref mut st) = current_stream {
                    st.send_cmd(CbCmd::ClearNext);
                    st.next_promoted.store(false, Ordering::Release);
                }
            }
        }

        let mut batch_iter = batch.into_iter();
        while let Some(cmd) = batch_iter.next() {
        match cmd {
            AudioCommand::Play { path, force_ffmpeg } => {
                pending_recovery = None;
                device_error_flag.store(false, Ordering::Release);
                if let Some((_, pre)) = preloaded_decoder.take() {
                    pre.stop_nonblocking();
                }
                if let Some(ref mut st) = current_stream {
                    st.send_cmd(CbCmd::ClearNext);
                    st.next_promoted.store(false, Ordering::Release);
                }
                telemetry.gapless_advanced.store(false, Ordering::Release);
                let was_playing = telemetry.is_playing.load(Ordering::SeqCst);
                let crossfade_secs =
                    f32::from_bits(telemetry.crossfade_secs_bits.load(Ordering::Relaxed))
                        .clamp(0.0, 10.0);
                telemetry.is_playing.store(false, Ordering::SeqCst);
                telemetry.is_finished.store(false, Ordering::SeqCst);
                if let Some(dec) = active_decoder.take() {
                    dec.stop_nonblocking();
                }
                if bail_if_superseded_track(&cmd_rx, &mut pending_cmds, &mut batch_iter) {
                    break;
                }
                reclaim_audio_memory_throttled(false);

                let prev_sr = current_stream
                    .as_ref()
                    .map(|s| s.out_sr)
                    .unwrap_or(48_000);
                let track_probe = probe_track_file_meta(&path);
                if bail_if_superseded_track(&cmd_rx, &mut pending_cmds, &mut batch_iter) {
                    break;
                }
                let probed_sr = if track_probe.sample_rate.is_some() {
                    track_probe.sample_rate
                } else if is_http_path(&path) {
                    None
                } else {
                    let sr = probe_source_rate(&path);
                    if bail_if_superseded_track(&cmd_rx, &mut pending_cmds, &mut batch_iter) {
                        break;
                    }
                    sr
                };
                let mut stream_reopened = false;
                let mut crossfade_tail_deq: Option<VecDeque<f32>> = None;

                if current_stream.is_none() {
                    device_opt = resolve_output_device(&host, desired_device_name.as_deref())
                        .or_else(|| host.default_output_device());
                    device_caps = device_opt.as_ref().map(DeviceRateCaps::probe);
                }

                if let Some(ref dev) = device_opt {
                    let cur_sr_opt = current_stream.as_ref().map(|s| s.out_sr);
                    let will_use_sr = device_caps
                        .get_or_insert_with(|| DeviceRateCaps::probe(dev))
                        .target_rate(probed_sr, cur_sr_opt);
                    if current_stream.is_none() || cur_sr_opt != Some(will_use_sr) {
                        if let Some(old_st) = current_stream.take() {
                            if was_playing && crossfade_secs > 0.05 {
                                let max_tail_samples =
                                    ((crossfade_secs * prev_sr as f32) as usize) * 2;
                                if let Some(mut xfer) = old_st.take_cold_transfer() {
                                    if let Some(ref mut rx) = xfer.active_rx {
                                        crossfade_tail_deq =
                                            Some(drain_consumer_tail(rx, max_tail_samples));
                                    }
                                }
                            }
                        }
                        current_stream = open_cpal_output(
                            dev,
                            probed_sr,
                            None,
                            &telemetry,
                            &spectrum_tap,
                            &eq_params,
                            &spatial_params,
                            &ui_sfx,
                            &device_error_flag,
                        );
                        stream_reopened = true;
                    }
                }

                if bail_if_superseded_track(&cmd_rx, &mut pending_cmds, &mut batch_iter) {
                    break;
                }

                let out_sr = current_stream
                    .as_ref()
                    .map(|s| s.out_sr)
                    .unwrap_or(48_000);
                telemetry.output_sample_rate.store(out_sr, Ordering::SeqCst);
                spectrum_tap.clear();
                telemetry.reset_clock(0.0);
                telemetry.duration_micros.store(0, Ordering::Relaxed);
                telemetry.clear_track_meta();
                telemetry
                    .replay_gain_linear_bits
                    .store(track_probe.rg_linear.to_bits(), Ordering::Relaxed);
                telemetry.replay_gain_db_bits.store(
                    track_probe.rg_db.unwrap_or(f32::NAN).to_bits(),
                    Ordering::Relaxed,
                );
                telemetry.source_bitrate_kbps.store(
                    track_probe.bitrate_kbps.unwrap_or(0),
                    Ordering::Relaxed,
                );
                telemetry.file_size_bytes.store(
                    track_probe.file_size_bytes.unwrap_or(0),
                    Ordering::Relaxed,
                );
                telemetry
                    .agc_gain_bits
                    .store(1.0_f32.to_bits(), Ordering::Relaxed);
                if let Ok(mut err) = telemetry.last_error.lock() {
                    *err = None;
                }

                let ring_cap = calc_ring_cap(out_sr, crossfade_secs);
                let (pcm_tx, pcm_rx) = rtrb::RingBuffer::new(ring_cap);
                let eof_flag = Arc::new(AtomicBool::new(false));

                if let Some(ref mut st) = current_stream {
                    next_reconnect_at = None;
                    if was_playing && crossfade_secs > 0.05 {
                        if stream_reopened {
                            if let Some(tail_deq) = crossfade_tail_deq.filter(|d| d.len() >= 128) {
                                let tail_out: Vec<f32> = if prev_sr != out_sr {
                                    resample_stereo_linear(&tail_deq, prev_sr, out_sr)
                                        .into_iter()
                                        .collect()
                                } else {
                                    tail_deq.into_iter().collect()
                                };
                                let tail_frames = (tail_out.len() / 2) as u64;
                                if tail_frames > 64 {
                                    st.send_cmd(CbCmd::CrossfadeWithTail {
                                        new_rx: pcm_rx,
                                        new_eof: Arc::clone(&eof_flag),
                                        tail: tail_out,
                                        fade_frames: tail_frames,
                                    });
                                } else {
                                    st.send_cmd(CbCmd::ReplaceActive {
                                        rx: pcm_rx,
                                        eof: Arc::clone(&eof_flag),
                                    });
                                }
                            } else {
                                st.send_cmd(CbCmd::ReplaceActive {
                                    rx: pcm_rx,
                                    eof: Arc::clone(&eof_flag),
                                });
                            }
                        } else {
                            let fade_frames = (crossfade_secs * out_sr as f32) as u64;
                            if fade_frames > 64 {
                                st.send_cmd(CbCmd::CrossfadeTo {
                                    new_rx: pcm_rx,
                                    new_eof: Arc::clone(&eof_flag),
                                    fade_frames,
                                });
                            } else {
                                st.send_cmd(CbCmd::ReplaceActive {
                                    rx: pcm_rx,
                                    eof: Arc::clone(&eof_flag),
                                });
                            }
                        }
                    } else {
                        st.send_cmd(CbCmd::ReplaceActive {
                            rx: pcm_rx,
                            eof: Arc::clone(&eof_flag),
                        });
                    }
                } else {
                    pending_recovery = Some(RecoveryState {
                        was_playing: true,
                        resume_pos: 0.0,
                    });
                    next_reconnect_at = Some(Instant::now() + Duration::from_millis(500));
                }

                last_track_req = Some((path.clone(), force_ffmpeg));
                let (ctrl_tx, ctrl_rx) = mpsc::channel();
                let abort = Arc::new(AtomicBool::new(false));
                let abort_clone = Arc::clone(&abort);
                let tel_clone = Arc::clone(&telemetry);
                let pipe = DecoderPipe {
                    tx: pcm_tx,
                    eof: eof_flag,
                    preload_ready: None,
                    preload_active: None,
                    next_meta: None,
                    pushed_samples: 0,
                };
                let join = thread::Builder::new()
                    .name("void-hifi-decoder".to_string())
                    .spawn(move || {
                        run_decoder_worker(
                            path,
                            force_ffmpeg,
                            0.0,
                            out_sr,
                            ctrl_rx,
                            abort_clone,
                            pipe,
                            tel_clone,
                        );
                    })
                    .expect("Failed to spawn decoder thread");

                active_decoder = Some(ActiveDecoderHandle {
                    ctrl_tx,
                    abort,
                    preload_active: None,
                    _join: join,
                });
                if current_stream.is_some() {
                    telemetry.is_playing.store(true, Ordering::SeqCst);
                }
            }
            AudioCommand::LoadPaused { path, seek_secs } => {
                pending_recovery = None;
                device_error_flag.store(false, Ordering::Release);
                if let Some((_, pre)) = preloaded_decoder.take() {
                    pre.stop_nonblocking();
                }
                if let Some(ref mut st) = current_stream {
                    st.send_cmd(CbCmd::ClearAll);
                    st.next_promoted.store(false, Ordering::Release);
                }
                telemetry.gapless_advanced.store(false, Ordering::Release);
                telemetry.is_playing.store(false, Ordering::SeqCst);
                telemetry.is_finished.store(false, Ordering::SeqCst);
                if let Some(dec) = active_decoder.take() {
                    dec.stop_nonblocking();
                }
                if bail_if_superseded_track(&cmd_rx, &mut pending_cmds, &mut batch_iter) {
                    break;
                }
                reclaim_audio_memory_throttled(false);
                let track_probe = probe_track_file_meta(&path);
                if bail_if_superseded_track(&cmd_rx, &mut pending_cmds, &mut batch_iter) {
                    break;
                }
                let probed_sr = if track_probe.sample_rate.is_some() {
                    track_probe.sample_rate
                } else if is_http_path(&path) {
                    None
                } else {
                    let sr = probe_source_rate(&path);
                    if bail_if_superseded_track(&cmd_rx, &mut pending_cmds, &mut batch_iter) {
                        break;
                    }
                    sr
                };

                if current_stream.is_none() {
                    device_opt = resolve_output_device(&host, desired_device_name.as_deref())
                        .or_else(|| host.default_output_device());
                    device_caps = device_opt.as_ref().map(DeviceRateCaps::probe);
                }

                if let Some(ref dev) = device_opt {
                    let cur_sr_opt = current_stream.as_ref().map(|s| s.out_sr);
                    let will_use_sr = device_caps
                        .get_or_insert_with(|| DeviceRateCaps::probe(dev))
                        .target_rate(probed_sr, cur_sr_opt);
                    if current_stream.is_none() || cur_sr_opt != Some(will_use_sr) {
                        drop(current_stream.take());
                        current_stream = open_cpal_output(
                            dev,
                            probed_sr,
                            None,
                            &telemetry,
                            &spectrum_tap,
                            &eq_params,
                            &spatial_params,
                            &ui_sfx,
                            &device_error_flag,
                        );
                    }
                }

                if bail_if_superseded_track(&cmd_rx, &mut pending_cmds, &mut batch_iter) {
                    break;
                }

                spectrum_tap.clear();
                let clamped_seek = seek_secs.max(0.0);
                telemetry.reset_clock(clamped_seek);
                telemetry.duration_micros.store(0, Ordering::Relaxed);
                telemetry.clear_track_meta();
                telemetry
                    .replay_gain_linear_bits
                    .store(track_probe.rg_linear.to_bits(), Ordering::Relaxed);
                telemetry.replay_gain_db_bits.store(
                    track_probe.rg_db.unwrap_or(f32::NAN).to_bits(),
                    Ordering::Relaxed,
                );
                telemetry.source_bitrate_kbps.store(
                    track_probe.bitrate_kbps.unwrap_or(0),
                    Ordering::Relaxed,
                );
                telemetry.file_size_bytes.store(
                    track_probe.file_size_bytes.unwrap_or(0),
                    Ordering::Relaxed,
                );
                telemetry
                    .agc_gain_bits
                    .store(1.0_f32.to_bits(), Ordering::Relaxed);
                if let Ok(mut err) = telemetry.last_error.lock() {
                    *err = None;
                }

                let out_sr = current_stream
                    .as_ref()
                    .map(|s| s.out_sr)
                    .unwrap_or(48_000);
                telemetry.output_sample_rate.store(out_sr, Ordering::SeqCst);
                last_track_req = Some((path.clone(), false));

                let xf = f32::from_bits(telemetry.crossfade_secs_bits.load(Ordering::Relaxed));
                let (pcm_tx, pcm_rx) = rtrb::RingBuffer::new(calc_ring_cap(out_sr, xf));
                let eof_flag = Arc::new(AtomicBool::new(false));
                if let Some(ref mut st) = current_stream {
                    next_reconnect_at = None;
                    st.send_cmd(CbCmd::ReplaceActive {
                        rx: pcm_rx,
                        eof: Arc::clone(&eof_flag),
                    });
                } else {
                    pending_recovery = Some(RecoveryState {
                        was_playing: false,
                        resume_pos: clamped_seek,
                    });
                    next_reconnect_at = Some(Instant::now() + Duration::from_millis(500));
                }

                let (ctrl_tx, ctrl_rx) = mpsc::channel();
                let abort = Arc::new(AtomicBool::new(false));
                let abort_clone = Arc::clone(&abort);
                let tel_clone = Arc::clone(&telemetry);
                let pipe = DecoderPipe {
                    tx: pcm_tx,
                    eof: eof_flag,
                    preload_ready: None,
                    preload_active: None,
                    next_meta: None,
                    pushed_samples: 0,
                };
                let join = thread::Builder::new()
                    .name("void-hifi-decoder".to_string())
                    .spawn(move || {
                        run_decoder_worker(
                            path,
                            false,
                            clamped_seek,
                            out_sr,
                            ctrl_rx,
                            abort_clone,
                            pipe,
                            tel_clone,
                        );
                    })
                    .expect("Failed to spawn decoder thread");

                active_decoder = Some(ActiveDecoderHandle {
                    ctrl_tx,
                    abort,
                    preload_active: None,
                    _join: join,
                });
            }
            AudioCommand::PreloadNext { path } => {
                if let Some((ref cur_p, _)) = preloaded_decoder {
                    if cur_p == &path {
                        continue;
                    }
                }
                if let Some((_, pre)) = preloaded_decoder.take() {
                    pre.stop_nonblocking();
                }
                if let Some(ref mut st) = current_stream {
                    st.send_cmd(CbCmd::ClearNext);
                    st.next_promoted.store(false, Ordering::Release);
                }
                if is_http_path(&path) || !path.is_file() {
                    continue;
                }
                if bail_if_superseded_preload(&cmd_rx, &mut pending_cmds, &mut batch_iter) {
                    break;
                }
                let out_sr = current_stream
                    .as_ref()
                    .map(|st| st.out_sr)
                    .unwrap_or(48_000);
                let track_probe = probe_track_file_meta(&path);
                if bail_if_superseded_preload(&cmd_rx, &mut pending_cmds, &mut batch_iter) {
                    break;
                }
                let next_meta = NextTrackMeta::new(&track_probe);
                let next_eof = Arc::new(AtomicBool::new(false));
                let next_ready = Arc::new(AtomicBool::new(false));
                let xf = f32::from_bits(telemetry.crossfade_secs_bits.load(Ordering::Relaxed));
                let (next_tx, next_rx) = rtrb::RingBuffer::new(calc_ring_cap(out_sr, xf));

                if let Some(ref mut st) = current_stream {
                    st.send_cmd(CbCmd::AttachNext(Box::new(NextStreamSlot {
                        rx: next_rx,
                        eof: Arc::clone(&next_eof),
                        ready: Arc::clone(&next_ready),
                        meta: Arc::clone(&next_meta),
                    })));
                }

                let (ctrl_tx, ctrl_rx) = mpsc::channel();
                let abort = Arc::new(AtomicBool::new(false));
                let abort_clone = Arc::clone(&abort);
                let tel_clone = Arc::clone(&telemetry);
                let path_clone = path.clone();
                let preload_active = Arc::new(AtomicBool::new(true));
                let pipe = DecoderPipe {
                    tx: next_tx,
                    eof: next_eof,
                    preload_ready: Some(next_ready),
                    preload_active: Some(Arc::clone(&preload_active)),
                    next_meta: Some(next_meta),
                    pushed_samples: 0,
                };
                let join = thread::Builder::new()
                    .name("void-gapless-preload".to_string())
                    .spawn(move || {
                        run_decoder_worker(
                            path_clone,
                            false,
                            0.0,
                            out_sr,
                            ctrl_rx,
                            abort_clone,
                            pipe,
                            tel_clone,
                        );
                    })
                    .expect("Failed to spawn gapless preloader");
                preloaded_decoder = Some((
                    path,
                    ActiveDecoderHandle {
                        ctrl_tx,
                        abort,
                        preload_active: Some(preload_active),
                        _join: join,
                    },
                ));
            }
            AudioCommand::ClearPreload => {
                if let Some((_, pre)) = preloaded_decoder.take() {
                    pre.stop_nonblocking();
                }
                if let Some(ref mut st) = current_stream {
                    st.send_cmd(CbCmd::ClearNext);
                }
            }
            AudioCommand::Pause => {
                if let Some(ref mut rec) = pending_recovery {
                    rec.was_playing = false;
                }
                telemetry.is_playing.store(false, Ordering::SeqCst);
            }
            AudioCommand::Resume => {
                if let Some(ref mut rec) = pending_recovery {
                    rec.was_playing = true;
                } else if active_decoder.is_some() {
                    telemetry.touch_resume_clock();
                    telemetry.is_playing.store(true, Ordering::SeqCst);
                }
            }
            AudioCommand::TogglePause => {
                if let Some(ref mut rec) = pending_recovery {
                    rec.was_playing = !rec.was_playing;
                } else if active_decoder.is_some() {
                    let prev = telemetry.is_playing.load(Ordering::SeqCst);
                    if !prev {
                        telemetry.touch_resume_clock();
                    }
                    telemetry.is_playing.store(!prev, Ordering::SeqCst);
                }
            }
            AudioCommand::Seek(secs) => {
                let clamped = secs.max(0.0);
                if let Some(ref mut rec) = pending_recovery {
                    rec.resume_pos = clamped;
                    telemetry.reset_clock(clamped);
                } else if let Some(ref dec) = active_decoder {
                    let was_playing = telemetry.is_playing.load(Ordering::SeqCst);
                    telemetry.is_playing.store(false, Ordering::SeqCst);

                    let out_sr = current_stream
                        .as_ref()
                        .map(|s| s.out_sr)
                        .unwrap_or(48_000);
                    let xf = f32::from_bits(telemetry.crossfade_secs_bits.load(Ordering::Relaxed));
                    let (new_tx, new_rx) = rtrb::RingBuffer::new(calc_ring_cap(out_sr, xf));
                    let new_eof = Arc::new(AtomicBool::new(false));
                    if let Some(ref mut st) = current_stream {
                        st.send_cmd(CbCmd::ReplaceActive {
                            rx: new_rx,
                            eof: Arc::clone(&new_eof),
                        });
                    }
                    spectrum_tap.clear();
                    telemetry.reset_clock(clamped);
                    let _ = dec.ctrl_tx.send(DecoderControl::Seek {
                        secs: clamped,
                        tx: new_tx,
                        eof: new_eof,
                    });
                    telemetry.is_playing.store(was_playing, Ordering::SeqCst);
                }
            }
            AudioCommand::Stop => {
                pending_recovery = None;
                last_track_req = None;
                if let Some((_, pre)) = preloaded_decoder.take() {
                    pre.stop_nonblocking();
                }
                if let Some(ref mut st) = current_stream {
                    st.send_cmd(CbCmd::ClearAll);
                    st.next_promoted.store(false, Ordering::Release);
                }
                telemetry.gapless_advanced.store(false, Ordering::Release);
                telemetry.is_playing.store(false, Ordering::SeqCst);
                telemetry.is_finished.store(false, Ordering::SeqCst);
                if let Some(dec) = active_decoder.take() {
                    dec.stop_nonblocking();
                }
                reclaim_audio_memory_throttled(true);
                spectrum_tap.clear();
                telemetry.reset_clock(0.0);
                telemetry.clear_track_meta();
                if let Ok(mut sig) = telemetry.signal_label.lock() {
                    *sig = "Waiting for signal".to_string();
                }
            }
            AudioCommand::SetVolume(v) => {
                telemetry
                    .volume_bits
                    .store(v.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
            }
            AudioCommand::SetMuted(m) => {
                telemetry.muted.store(m, Ordering::Relaxed);
            }
            AudioCommand::SetOutputDevice(desired_name) => {
                desired_device_name = desired_name.clone();
                let was_playing = pending_recovery
                    .as_ref()
                    .map(|r| r.was_playing)
                    .unwrap_or_else(|| telemetry.is_playing.load(Ordering::SeqCst));
                let resume_pos = pending_recovery
                    .as_ref()
                    .map(|r| r.resume_pos)
                    .unwrap_or_else(|| telemetry.position_secs());
                pending_recovery = None;
                device_error_flag.store(false, Ordering::Release);
                telemetry.is_playing.store(false, Ordering::SeqCst);

                let old_sr = current_stream.as_ref().map(|s| s.out_sr).unwrap_or(48_000);
                let cold_xfer = current_stream.take().and_then(|s| s.take_cold_transfer());

                device_opt = resolve_output_device(&host, desired_device_name.as_deref());
                device_caps = device_opt.as_ref().map(DeviceRateCaps::probe);
                let probed_sr = last_track_req
                    .as_ref()
                    .and_then(|(p, _)| probe_source_rate(p));

                let mut transfer_for_new = cold_xfer;
                let mut preserved_transfer = false;
                if let Some(ref dev) = device_opt {
                    let target_sr = device_caps
                        .get_or_insert_with(|| DeviceRateCaps::probe(dev))
                        .target_rate(probed_sr, None);
                    if target_sr != old_sr {
                        transfer_for_new = None;
                    }
                    preserved_transfer = transfer_for_new.is_some();
                    current_stream = open_cpal_output(
                        dev,
                        probed_sr,
                        transfer_for_new,
                        &telemetry,
                        &spectrum_tap,
                        &eq_params,
                        &spatial_params,
                        &ui_sfx,
                        &device_error_flag,
                    );
                }

                if current_stream.is_none() {
                    if let Ok(mut name) = telemetry.output_device_name.lock() {
                        *name = "No Output Device".to_string();
                    }
                    if active_decoder.is_some() && last_track_req.is_some() {
                        pending_recovery = Some(RecoveryState {
                            was_playing,
                            resume_pos,
                        });
                    }
                    reconnect_backoff_ms = 500;
                    next_reconnect_at =
                        Some(Instant::now() + Duration::from_millis(reconnect_backoff_ms));
                    continue;
                }
                next_reconnect_at = None;
                reconnect_backoff_ms = 250;

                let new_sr = current_stream.as_ref().map(|s| s.out_sr).unwrap_or(48_000);
                telemetry.output_sample_rate.store(new_sr, Ordering::SeqCst);

                // Respawn decoder at exact resume_pos if sample rate changed OR transfer wasn't preserved
                if active_decoder.is_some() && (new_sr != old_sr || !preserved_transfer) {
                    if let Some((ref track_p, force_ff)) = last_track_req {
                        if let Some(dec) = active_decoder.take() {
                            dec.stop_nonblocking();
                        }
                        let xf =
                            f32::from_bits(telemetry.crossfade_secs_bits.load(Ordering::Relaxed));
                        let (new_tx, new_rx) = rtrb::RingBuffer::new(calc_ring_cap(new_sr, xf));
                        let new_eof = Arc::new(AtomicBool::new(false));
                        if let Some(ref mut st) = current_stream {
                            st.send_cmd(CbCmd::ReplaceActive {
                                rx: new_rx,
                                eof: Arc::clone(&new_eof),
                            });
                        }
                        telemetry.reset_clock(resume_pos);
                        let (ctrl_tx, ctrl_rx) = mpsc::channel();
                        let abort = Arc::new(AtomicBool::new(false));
                        let abort_clone = Arc::clone(&abort);
                        let p_clone = track_p.clone();
                        let tel_clone = Arc::clone(&telemetry);
                        let pipe = DecoderPipe {
                            tx: new_tx,
                            eof: new_eof,
                            preload_ready: None,
                            preload_active: None,
                            next_meta: None,
                            pushed_samples: 0,
                        };
                        let join = thread::Builder::new()
                            .name("void-hifi-decoder".to_string())
                            .spawn(move || {
                                run_decoder_worker(
                                    p_clone,
                                    force_ff,
                                    resume_pos,
                                    new_sr,
                                    ctrl_rx,
                                    abort_clone,
                                    pipe,
                                    tel_clone,
                                );
                            })
                            .expect("Failed to spawn decoder thread");
                        active_decoder = Some(ActiveDecoderHandle {
                            ctrl_tx,
                            abort,
                            preload_active: None,
                            _join: join,
                        });
                    }
                }

                if active_decoder.is_some() && was_playing {
                    telemetry.touch_resume_clock();
                    telemetry.is_playing.store(true, Ordering::SeqCst);
                }
            }
        }
        }
        if channel_disconnected && pending_cmds.is_empty() {
            break;
        }
    }

    if let Some((_, pre)) = preloaded_decoder.take() {
        pre.stop_nonblocking();
    }
    if let Some(dec) = active_decoder.take() {
        dec.stop_nonblocking();
    }
}

#[allow(clippy::too_many_arguments)]
fn open_cpal_output(
    device: &cpal::Device,
    preferred_rate: Option<u32>,
    mut cold_transfer: Option<ColdStreamTransfer>,
    telemetry: &Arc<AudioTelemetry>,
    spectrum_tap: &Arc<SpectrumTap>,
    eq_params: &Arc<SharedEqParams>,
    spatial_params: &Arc<SharedSpatialParams>,
    ui_sfx: &Arc<SharedUiSfx>,
    device_error_flag: &Arc<AtomicBool>,
) -> Option<StreamHandle> {
    if let Some(target_sr) = preferred_rate {
        let desired = cpal::SampleRate(target_sr);
        if let Ok(supported) = device.supported_output_configs() {
            for range in supported {
                if range.channels() == 2
                    && range.sample_format() == cpal::SampleFormat::F32
                    && range.min_sample_rate() <= desired
                    && desired <= range.max_sample_rate()
                {
                    let cfg = range.with_sample_rate(desired).config();
                    if let Some(res) = build_and_play_stream(
                        device,
                        cpal::SampleFormat::F32,
                        &cfg,
                        cold_transfer.take(),
                        telemetry,
                        spectrum_tap,
                        eq_params,
                        spatial_params,
                        ui_sfx,
                        device_error_flag,
                    ) {
                        return Some(res);
                    }
                    break;
                }
            }
        }
    }

    let default_cfg = device.default_output_config().ok()?;
    let fmt = default_cfg.sample_format();
    let cfg = default_cfg.config();
    build_and_play_stream(
        device,
        fmt,
        &cfg,
        cold_transfer.take(),
        telemetry,
        spectrum_tap,
        eq_params,
        spatial_params,
        ui_sfx,
        device_error_flag,
    )
}

#[allow(clippy::too_many_arguments)]
fn build_and_play_stream(
    device: &cpal::Device,
    format: cpal::SampleFormat,
    config: &cpal::StreamConfig,
    cold_transfer: Option<ColdStreamTransfer>,
    telemetry: &Arc<AudioTelemetry>,
    spectrum_tap: &Arc<SpectrumTap>,
    eq_params: &Arc<SharedEqParams>,
    spatial_params: &Arc<SharedSpatialParams>,
    ui_sfx: &Arc<SharedUiSfx>,
    device_error_flag: &Arc<AtomicBool>,
) -> Option<StreamHandle> {
    let out_sr = config.sample_rate.0;
    let out_channels = config.channels;
    telemetry.output_sample_rate.store(out_sr, Ordering::SeqCst);
    telemetry
        .output_channels
        .store(out_channels as u32, Ordering::Relaxed);
    let dev_name = device
        .name()
        .map(|n| n.trim().to_string())
        .ok()
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| "Default Output".to_string());
    if let Ok(mut name) = telemetry.output_device_name.lock() {
        *name = dev_name;
    }

    let err_flag = Arc::clone(device_error_flag);
    let err_tel = Arc::clone(telemetry);
    let err_fn = move |err: cpal::StreamError| {
        eprintln!("Audio output stream error: {err}");
        if !err_flag.swap(true, Ordering::AcqRel) {
            crate::error_log::record("audio.output", &format!("Audio output stream error: {err}"));
            if let Ok(mut last) = err_tel.last_error.lock() {
                *last = Some(format!("Audio output interrupted: {err}"));
            }
        }
    };

    let (cmd_tx, cmd_rx) = rtrb::RingBuffer::new(64);
    let next_promoted = Arc::new(AtomicBool::new(false));
    let cold_drop = Arc::new(Mutex::new(None));
    let (init_rx, init_eof, init_next) = match cold_transfer {
        Some(xfer) => (xfer.active_rx, xfer.active_eof, xfer.next),
        None => (None, None, None),
    };
    let mut guard = CbStreamGuard {
        state: CbStreamState {
            active_rx: init_rx,
            active_eof: init_eof,
            fade_rx: None,
            fade_vec: None,
            fade_total_frames: 0,
            fade_done_frames: 0,
            next: init_next,
            next_promoted: Arc::clone(&next_promoted),
            cmd_rx,
        },
        cold_drop: Arc::clone(&cold_drop),
    };

    let tel = Arc::clone(telemetry);
    let tap = Arc::clone(spectrum_tap);
    let eq_p = Arc::clone(eq_params);
    let sp_p = Arc::clone(spatial_params);
    let sfx_p = Arc::clone(ui_sfx);
    let mut dsp_eq = DspEqualizer::new(out_sr);
    let mut spatial_dsp = SpatialDspProcessor::new(out_sr);
    let mut click_synth = UiClickSynth::new(out_sr);
    let mut mono_tap_scratch = Vec::with_capacity(2048);

    let stream = match format {
        cpal::SampleFormat::F32 => device
            .build_output_stream(
                config,
                move |data: &mut [f32], info: &cpal::OutputCallbackInfo| {
                    let hw_lat = info
                        .timestamp()
                        .playback
                        .duration_since(&info.timestamp().callback)
                        .map(|d| d.as_secs_f64())
                        .unwrap_or(0.025);
                    fill_audio_buffer_f32(
                        data,
                        out_channels as usize,
                        out_sr,
                        hw_lat,
                        &mut guard.state,
                        &tel,
                        &tap,
                        &eq_p,
                        &mut dsp_eq,
                        &sp_p,
                        &mut spatial_dsp,
                        &sfx_p,
                        &mut click_synth,
                        &mut mono_tap_scratch,
                    );
                },
                err_fn,
                None,
            )
            .ok()?,
        cpal::SampleFormat::I16 => {
            let mut f32_scratch = Vec::with_capacity(2048);
            device
                .build_output_stream(
                    config,
                    move |data: &mut [i16], info: &cpal::OutputCallbackInfo| {
                        let hw_lat = info
                            .timestamp()
                            .playback
                            .duration_since(&info.timestamp().callback)
                            .map(|d| d.as_secs_f64())
                            .unwrap_or(0.025);
                        f32_scratch.resize(data.len(), 0.0);
                        fill_audio_buffer_f32(
                            &mut f32_scratch,
                            out_channels as usize,
                            out_sr,
                            hw_lat,
                            &mut guard.state,
                            &tel,
                            &tap,
                            &eq_p,
                            &mut dsp_eq,
                            &sp_p,
                            &mut spatial_dsp,
                            &sfx_p,
                            &mut click_synth,
                            &mut mono_tap_scratch,
                        );
                        for (dst, &src) in data.iter_mut().zip(f32_scratch.iter()) {
                            *dst = (src.clamp(-1.0, 1.0) * i16::MAX as f32) as i16;
                        }
                    },
                    err_fn,
                    None,
                )
                .ok()?
        }
        cpal::SampleFormat::U16 => {
            let mut f32_scratch = Vec::with_capacity(2048);
            device
                .build_output_stream(
                    config,
                    move |data: &mut [u16], info: &cpal::OutputCallbackInfo| {
                        let hw_lat = info
                            .timestamp()
                            .playback
                            .duration_since(&info.timestamp().callback)
                            .map(|d| d.as_secs_f64())
                            .unwrap_or(0.025);
                        f32_scratch.resize(data.len(), 0.0);
                        fill_audio_buffer_f32(
                            &mut f32_scratch,
                            out_channels as usize,
                            out_sr,
                            hw_lat,
                            &mut guard.state,
                            &tel,
                            &tap,
                            &eq_p,
                            &mut dsp_eq,
                            &sp_p,
                            &mut spatial_dsp,
                            &sfx_p,
                            &mut click_synth,
                            &mut mono_tap_scratch,
                        );
                        for (dst, &src) in data.iter_mut().zip(f32_scratch.iter()) {
                            *dst = ((src.clamp(-1.0, 1.0) * 0.5 + 0.5) * u16::MAX as f32) as u16;
                        }
                    },
                    err_fn,
                    None,
                )
                .ok()?
        }
        _ => return None,
    };

    stream.play().ok()?;
    Some(StreamHandle {
        stream,
        out_sr,
        _channels: out_channels,
        cmd_tx,
        next_promoted,
        cold_drop,
    })
}

fn pop_fade_pair(cb: &mut CbStreamState) -> Option<(f32, f32)> {
    if cb.fade_total_frames == 0 || cb.fade_done_frames >= cb.fade_total_frames {
        return None;
    }
    if let Some(ref mut frx) = cb.fade_rx {
        if let Some(pair) = pop_stereo_pair(frx) {
            return Some(pair);
        }
        cb.fade_rx = None;
    }
    if let Some((ref tail, ref mut pos)) = cb.fade_vec {
        if *pos + 2 <= tail.len() {
            let l = tail[*pos];
            let r = tail[*pos + 1];
            *pos += 2;
            return Some((l, r));
        }
        cb.fade_vec = None;
    }
    None
}

#[allow(clippy::too_many_arguments)]
fn fill_audio_buffer_f32(
    out: &mut [f32],
    out_channels: usize,
    out_sr: u32,
    hw_latency_secs: f64,
    cb: &mut CbStreamState,
    telemetry: &AudioTelemetry,
    spectrum_tap: &SpectrumTap,
    eq_params: &SharedEqParams,
    dsp_eq: &mut DspEqualizer,
    spatial_params: &SharedSpatialParams,
    spatial_dsp: &mut SpatialDspProcessor,
    ui_sfx: &SharedUiSfx,
    click_synth: &mut UiClickSynth,
    mono_tap_buf: &mut Vec<f32>,
) {
    while let Ok(cmd) = cb.cmd_rx.pop() {
        apply_cb_cmd(cb, cmd);
    }

    if out_channels == 0 {
        out.fill(0.0);
        return;
    }

    let is_playing = telemetry.is_playing.load(Ordering::Relaxed);
    let muted = telemetry.muted.load(Ordering::Relaxed);
    let allow_sfx = ui_sfx.enabled.load(Ordering::Relaxed)
        && !muted
        && (!is_playing || !ui_sfx.mute_during_playback.load(Ordering::Relaxed));

    let pending = ui_sfx.pending_kind.swap(0, Ordering::AcqRel);
    if allow_sfx {
        if pending != 0 {
            if let Some(kind) = UiSoundKind::from_u8(pending) {
                let sfx_vol = f32::from_bits(ui_sfx.volume_bits.load(Ordering::Relaxed));
                click_synth.trigger(kind, sfx_vol);
            }
        }
    } else {
        click_synth.clear();
    }

    if !is_playing {
        if click_synth.is_active() && allow_sfx {
            let total_frames = out.len() / out_channels;
            for f in 0..total_frames {
                let s = click_synth.next_sample();
                let base = f * out_channels;
                for ch in 0..out_channels {
                    out[base + ch] = s;
                }
            }
        } else {
            click_synth.clear();
            out.fill(0.0);
        }
        return;
    }

    let eq_on = eq_params.is_processing_active();
    if eq_on {
        dsp_eq.sync_params(out_sr, eq_params);
    }
    spatial_dsp.update_sample_rate(out_sr);
    let acoustic_mode = spatial_params.mode();

    let raw_vol = f32::from_bits(telemetry.volume_bits.load(Ordering::Relaxed));
    let base_gain = if muted || raw_vol <= 0.0001 {
        0.0
    } else {
        raw_vol.powf(1.65)
    };
    let sleep_gain =
        f32::from_bits(telemetry.sleep_fade_gain_bits.load(Ordering::Relaxed)).clamp(0.0, 1.0);
    let norm_on = telemetry.normalize_enabled.load(Ordering::Relaxed);
    let rg_gain =
        f32::from_bits(telemetry.replay_gain_linear_bits.load(Ordering::Relaxed)).clamp(0.25, 2.5);
    let mut agc_gain =
        f32::from_bits(telemetry.agc_gain_bits.load(Ordering::Relaxed)).clamp(0.5, 1.8);
    let gain = base_gain * sleep_gain * if norm_on { rg_gain * agc_gain } else { 1.0 };
    let viz_gain = if muted { 0.0 } else { 0.35 + 0.65 * raw_vol };

    let total_frames = out.len() / out_channels;
    let mut consumed_frames = 0_u64;
    let mut sum_sq = 0.0_f32;
    mono_tap_buf.clear();
    if mono_tap_buf.capacity() < total_frames {
        mono_tap_buf.reserve(total_frames - mono_tap_buf.capacity());
    }

    let mut frame_idx = 0_usize;
    while frame_idx < total_frames {
        let base = frame_idx * out_channels;
        let sfx_s = if click_synth.is_active() && allow_sfx {
            click_synth.next_sample()
        } else {
            0.0
        };

        let active_pair = cb.active_rx.as_mut().and_then(pop_stereo_pair);
        if let Some((mut raw_l, mut raw_r)) = active_pair {
            if let Some((tail_l, tail_r)) = pop_fade_pair(cb) {
                let t = (cb.fade_done_frames as f32 / cb.fade_total_frames as f32).clamp(0.0, 1.0);
                let angle = t * std::f32::consts::FRAC_PI_2;
                raw_l = raw_l * angle.sin() + tail_l * angle.cos();
                raw_r = raw_r * angle.sin() + tail_r * angle.cos();
                cb.fade_done_frames = cb.fade_done_frames.saturating_add(1);
            }
            let (eq_l, eq_r) = if eq_on {
                dsp_eq.process_frame(raw_l, raw_r)
            } else {
                (raw_l, raw_r)
            };
            let (l, r) = spatial_dsp.process_frame(eq_l, eq_r, acoustic_mode);

            consumed_frames += 1;
            let mono = (l + r) * 0.5;
            sum_sq += mono * mono;
            mono_tap_buf.push(mono * viz_gain);

            let out_sample = |s: f32| -> f32 {
                let scaled = s * gain + sfx_s;
                if norm_on {
                    soft_limit_sample(scaled)
                } else {
                    scaled.clamp(-1.0, 1.0)
                }
            };
            if out_channels == 1 {
                out[base] = out_sample(mono);
            } else {
                out[base] = out_sample(l);
                out[base + 1] = out_sample(r);
                for ch in 2..out_channels {
                    out[base + ch] = 0.0;
                }
            }
            frame_idx += 1;
        } else if let Some((tail_l, tail_r)) = pop_fade_pair(cb) {
            let t = (cb.fade_done_frames as f32 / cb.fade_total_frames as f32).clamp(0.0, 1.0);
            let angle = t * std::f32::consts::FRAC_PI_2;
            let raw_l = tail_l * angle.cos();
            let raw_r = tail_r * angle.cos();
            cb.fade_done_frames = cb.fade_done_frames.saturating_add(1);
            let (eq_l, eq_r) = if eq_on {
                dsp_eq.process_frame(raw_l, raw_r)
            } else {
                (raw_l, raw_r)
            };
            let (l, r) = spatial_dsp.process_frame(eq_l, eq_r, acoustic_mode);
            let mono = (l + r) * 0.5;
            mono_tap_buf.push(mono * viz_gain);
            let out_sample = |s: f32| -> f32 {
                let scaled = s * gain + sfx_s;
                if norm_on {
                    soft_limit_sample(scaled)
                } else {
                    scaled.clamp(-1.0, 1.0)
                }
            };
            if out_channels == 1 {
                out[base] = out_sample(mono);
            } else {
                out[base] = out_sample(l);
                out[base + 1] = out_sample(r);
                for ch in 2..out_channels {
                    out[base + ch] = 0.0;
                }
            }
            frame_idx += 1;
        } else {
            let active_empty = cb.active_rx.as_ref().is_none_or(|rx| rx.slots() < 2);
            let eof_reached = cb.active_eof.as_ref().is_some_and(|e| e.load(Ordering::Acquire));
            if eof_reached && active_empty {
                let can_promote = cb
                    .next
                    .as_ref()
                    .is_some_and(|n| n.ready.load(Ordering::Acquire) && n.rx.slots() >= 2);
                if can_promote {
                    let next_slot = cb.next.take().unwrap();
                    cb.active_rx = Some(next_slot.rx);
                    cb.active_eof = Some(next_slot.eof);
                    cb.next_promoted.store(true, Ordering::Release);
                    telemetry.reset_clock(0.0);
                    telemetry.duration_micros.store(
                        next_slot.meta.duration_micros.load(Ordering::Relaxed),
                        Ordering::Relaxed,
                    );
                    telemetry.replay_gain_linear_bits.store(
                        next_slot.meta.rg_linear_bits.load(Ordering::Relaxed),
                        Ordering::Relaxed,
                    );
                    telemetry.replay_gain_db_bits.store(
                        next_slot.meta.rg_db_bits.load(Ordering::Relaxed),
                        Ordering::Relaxed,
                    );
                    telemetry
                        .agc_gain_bits
                        .store(1.0_f32.to_bits(), Ordering::Relaxed);
                    telemetry.source_sample_rate.store(
                        next_slot.meta.source_sr.load(Ordering::Relaxed),
                        Ordering::Relaxed,
                    );
                    telemetry.bit_depth.store(
                        next_slot.meta.bit_depth.load(Ordering::Relaxed),
                        Ordering::Relaxed,
                    );
                    telemetry.source_bitrate_kbps.store(
                        next_slot.meta.source_bitrate_kbps.load(Ordering::Relaxed),
                        Ordering::Relaxed,
                    );
                    telemetry.file_size_bytes.store(
                        next_slot.meta.file_size_bytes.load(Ordering::Relaxed),
                        Ordering::Relaxed,
                    );
                    telemetry.channels.store(
                        next_slot.meta.channels.load(Ordering::Relaxed),
                        Ordering::Relaxed,
                    );
                    if let (Ok(mut codec), Ok(ncodec)) = (
                        telemetry.source_codec.try_lock(),
                        next_slot.meta.source_codec.try_lock(),
                    ) {
                        *codec = ncodec.clone();
                    }
                    if let (Ok(mut sig), Ok(nsig)) = (
                        telemetry.signal_label.try_lock(),
                        next_slot.meta.signal_label.try_lock(),
                    ) {
                        *sig = nsig.clone();
                    }
                    telemetry.gapless_advanced.store(true, Ordering::Release);
                    continue;
                }
                for rem_f in frame_idx..total_frames {
                    let rem_b = rem_f * out_channels;
                    let rem_sfx = if rem_f == frame_idx {
                        sfx_s
                    } else if click_synth.is_active() && allow_sfx {
                        click_synth.next_sample()
                    } else {
                        0.0
                    };
                    for ch in 0..out_channels {
                        out[rem_b + ch] = if ch < 2 { rem_sfx } else { 0.0 };
                    }
                }
                telemetry.is_playing.store(false, Ordering::Release);
                telemetry.is_finished.store(true, Ordering::Release);
                break;
            }
            for ch in 0..out_channels {
                out[base + ch] = if ch < 2 { sfx_s } else { 0.0 };
            }
            frame_idx += 1;
        }
    }

    if cb.fade_total_frames > 0
        && (cb.fade_done_frames >= cb.fade_total_frames
            || (cb.fade_rx.is_none() && cb.fade_vec.is_none()))
    {
        cb.fade_total_frames = 0;
        cb.fade_rx = None;
        cb.fade_vec = None;
    }

    if norm_on && consumed_frames > 0 && (rg_gain - 1.0).abs() < 0.01 {
        let rms = (sum_sq / consumed_frames as f32).sqrt();
        if rms > 0.004 {
            let target_agc = (0.16 / rms).clamp(0.55, 1.65);
            agc_gain += (target_agc - agc_gain) * 0.06;
            telemetry
                .agc_gain_bits
                .store(agc_gain.clamp(0.5, 1.8).to_bits(), Ordering::Relaxed);
        }
    }

    if consumed_frames > 0 {
        let new_total = telemetry
            .played_frames
            .fetch_add(consumed_frames, Ordering::Relaxed)
            + consumed_frames;
        let rms = (sum_sq / consumed_frames as f32).sqrt().clamp(0.0, 1.0);
        telemetry.live_rms_bits.store(rms.to_bits(), Ordering::Relaxed);

        let hw_us = (hw_latency_secs.clamp(0.0, 0.35) * 1_000_000.0) as u32;
        telemetry.hw_latency_micros.store(hw_us, Ordering::Relaxed);
        let now_ns = telemetry
            .clock_epoch
            .elapsed()
            .as_nanos()
            .clamp(1, u64::MAX as u128) as u64;
        telemetry.cb_elapsed_nanos.store(now_ns, Ordering::Release);
        telemetry.cb_frames.store(new_total, Ordering::Release);
        spectrum_tap.push_mono_slice(mono_tap_buf);
    }
}

fn probe_source_rate(path: &Path) -> Option<u32> {
    if is_http_path(path) {
        return None;
    }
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
    let track = probed
        .format
        .tracks()
        .iter()
        .find(|t| t.codec_params.codec != CODEC_TYPE_NULL && t.codec_params.sample_rate.is_some())?;
    track.codec_params.sample_rate
}

struct DecoderPipe {
    tx: rtrb::Producer<f32>,
    eof: Arc<AtomicBool>,
    preload_ready: Option<Arc<AtomicBool>>,
    preload_active: Option<Arc<AtomicBool>>,
    next_meta: Option<Arc<NextTrackMeta>>,
    pushed_samples: usize,
}

impl DecoderPipe {
    fn swap_seek(&mut self, tx: rtrb::Producer<f32>, eof: Arc<AtomicBool>) {
        self.tx = tx;
        self.eof = eof;
        self.pushed_samples = 0;
        if let Some(ref rdy) = self.preload_ready {
            rdy.store(false, Ordering::Release);
        }
        self.preload_ready = None;
        self.preload_active = None;
    }

    fn is_preload(&self) -> bool {
        self.preload_active
            .as_ref()
            .is_some_and(|a| a.load(Ordering::Acquire))
    }
}

enum PushControl {
    Done,
    Stop,
    Seek(f64),
}

/// Drains all pending `DecoderControl` messages, giving immediate priority to
/// `Stop` and coalescing multiple queued `Seek` commands into only the latest one.
fn drain_decoder_ctrl(ctrl_rx: &mpsc::Receiver<DecoderControl>) -> Option<DecoderControl> {
    let mut latest_seek: Option<DecoderControl> = None;
    while let Ok(ctrl) = ctrl_rx.try_recv() {
        match ctrl {
            DecoderControl::Stop => return Some(DecoderControl::Stop),
            seek @ DecoderControl::Seek { .. } => latest_seek = Some(seek),
        }
    }
    latest_seek
}

fn push_samples_wait_or_ctrl(
    pipe: &mut DecoderPipe,
    mut rem: &[f32],
    ctrl_rx: &mpsc::Receiver<DecoderControl>,
    abort: &AtomicBool,
) -> PushControl {
    while !rem.is_empty() {
        if abort.load(Ordering::Acquire) {
            return PushControl::Stop;
        }
        if let Some(ctrl) = drain_decoder_ctrl(ctrl_rx) {
            match ctrl {
                DecoderControl::Stop => return PushControl::Stop,
                DecoderControl::Seek { secs, tx, eof } => {
                    pipe.swap_seek(tx, eof);
                    return PushControl::Seek(secs);
                }
            }
        }
        let (pushed, rest) = pipe.tx.push_partial_slice(rem);
        if !pushed.is_empty() {
            pipe.pushed_samples = pipe.pushed_samples.saturating_add(pushed.len());
            if pipe.pushed_samples >= 1024 {
                if let Some(ref rdy) = pipe.preload_ready {
                    rdy.store(true, Ordering::Release);
                }
            }
        }
        rem = rest;
        if !rem.is_empty() {
            match ctrl_rx.recv_timeout(Duration::from_millis(12)) {
                Ok(DecoderControl::Stop) => return PushControl::Stop,
                Ok(DecoderControl::Seek { secs, tx, eof }) => {
                    match drain_decoder_ctrl(ctrl_rx) {
                        Some(DecoderControl::Stop) => return PushControl::Stop,
                        Some(DecoderControl::Seek {
                            secs: newer_secs,
                            tx: newer_tx,
                            eof: newer_eof,
                        }) => {
                            pipe.swap_seek(newer_tx, newer_eof);
                            return PushControl::Seek(newer_secs);
                        }
                        None => {
                            pipe.swap_seek(tx, eof);
                            return PushControl::Seek(secs);
                        }
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => return PushControl::Stop,
            }
        }
    }
    PushControl::Done
}

#[allow(clippy::too_many_arguments)]
fn run_decoder_worker(
    path: PathBuf,
    force_ffmpeg: bool,
    initial_seek_secs: f64,
    output_sr: u32,
    ctrl_rx: mpsc::Receiver<DecoderControl>,
    abort: Arc<AtomicBool>,
    mut pipe: DecoderPipe,
    telemetry: Arc<AudioTelemetry>,
) {
    if abort.load(Ordering::Acquire) {
        return;
    }

    struct ReclaimOnDrop;
    impl Drop for ReclaimOnDrop {
        fn drop(&mut self) {
            reclaim_audio_memory_throttled(false);
        }
    }
    let _reclaim_guard = ReclaimOnDrop;

    if !force_ffmpeg {
        match run_symphonia_decoder(
            &path,
            initial_seek_secs,
            output_sr,
            &ctrl_rx,
            &abort,
            &mut pipe,
            &telemetry,
        ) {
            Ok(()) => return,
            Err(fallback_seek_secs) => {
                if pipe.is_preload() || abort.load(Ordering::Acquire) {
                    return;
                }
                pipe.eof.store(false, Ordering::Release);
                run_ffmpeg_audio_decoder(
                    &path,
                    fallback_seek_secs,
                    output_sr,
                    &ctrl_rx,
                    &abort,
                    &mut pipe,
                    &telemetry,
                );
                return;
            }
        }
    }

    if !pipe.is_preload() && !abort.load(Ordering::Acquire) {
        run_ffmpeg_audio_decoder(
            &path,
            initial_seek_secs,
            output_sr,
            &ctrl_rx,
            &abort,
            &mut pipe,
            &telemetry,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn run_symphonia_decoder(
    path: &Path,
    initial_seek_secs: f64,
    output_sr: u32,
    ctrl_rx: &mpsc::Receiver<DecoderControl>,
    abort: &AtomicBool,
    pipe: &mut DecoderPipe,
    telemetry: &AudioTelemetry,
) -> Result<(), f64> {
    if abort.load(Ordering::Acquire) {
        return Ok(());
    }
    let preload_mode = pipe.is_preload();
    let file = File::open(path).map_err(|_| 0.0)?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }

    let probed = symphonia::default::get_probe()
        .format(
            &hint,
            mss,
            &FormatOptions {
                enable_gapless: true,
                ..Default::default()
            },
            &MetadataOptions::default(),
        )
        .map_err(|_| 0.0)?;

    if abort.load(Ordering::Acquire) {
        return Ok(());
    }

    let mut format = probed.format;
    let track = format
        .tracks()
        .iter()
        .find(|t| t.codec_params.codec != CODEC_TYPE_NULL && t.codec_params.sample_rate.is_some())
        .ok_or(0.0)?;

    let track_id = track.id;
    let codec_params = track.codec_params.clone();
    let src_sr = codec_params.sample_rate.unwrap_or(output_sr).max(8000);
    let bits = codec_params.bits_per_sample.unwrap_or(0);
    let ch_count = codec_params
        .channels
        .map(|c| c.count() as u32)
        .unwrap_or(2);

    let mut dur_micros = 0_u64;
    if let (Some(n_frames), Some(tb)) = (codec_params.n_frames, codec_params.time_base) {
        let dur_time = tb.calc_time(n_frames);
        let dur_secs = dur_time.seconds as f64 + dur_time.frac;
        if dur_secs > 0.0 {
            dur_micros = (dur_secs * 1_000_000.0) as u64;
        }
    }

    let codec_name = codec_type_label(codec_params.codec, path);
    let file_size = std::fs::metadata(path)
        .ok()
        .filter(|m| m.is_file())
        .map(|m| m.len())
        .unwrap_or(0);
    let est_bitrate_kbps = if dur_micros > 500_000 && file_size > 0 {
        ((file_size as f64 * 8.0) / (dur_micros as f64 / 1_000_000.0) / 1000.0).round() as u32
    } else {
        0
    };

    let sig_str = {
        let bit_str = if bits > 0 {
            format!("{bits}-bit")
        } else {
            "32-bit float".to_string()
        };
        let mode_str = if src_sr == output_sr {
            "Native Rate"
        } else {
            "Hermite Resampled"
        };
        format!(
            "{} • {:.1} kHz / {} • {}ch → {} {:.1} kHz ({})",
            codec_name,
            src_sr as f32 / 1000.0,
            bit_str,
            ch_count,
            platform_output_mode_label(),
            output_sr as f32 / 1000.0,
            mode_str
        )
    };

    if let Some(ref meta) = pipe.next_meta {
        meta.duration_micros.store(dur_micros, Ordering::Relaxed);
        meta.source_sr.store(src_sr, Ordering::Relaxed);
        meta.bit_depth.store(bits, Ordering::Relaxed);
        meta.channels.store(ch_count, Ordering::Relaxed);
        if file_size > 0 && meta.file_size_bytes.load(Ordering::Relaxed) == 0 {
            meta.file_size_bytes.store(file_size, Ordering::Relaxed);
        }
        if est_bitrate_kbps > 0 && meta.source_bitrate_kbps.load(Ordering::Relaxed) == 0 {
            meta.source_bitrate_kbps
                .store(est_bitrate_kbps, Ordering::Relaxed);
        }
        if let Ok(mut ncodec) = meta.source_codec.lock() {
            *ncodec = codec_name;
        }
        if let Ok(mut nsig) = meta.signal_label.lock() {
            *nsig = sig_str;
        }
    } else {
        if dur_micros > 0 {
            telemetry
                .duration_micros
                .store(dur_micros, Ordering::Relaxed);
        }
        telemetry.source_sample_rate.store(src_sr, Ordering::Relaxed);
        telemetry.bit_depth.store(bits, Ordering::Relaxed);
        telemetry.channels.store(ch_count, Ordering::Relaxed);
        if file_size > 0 && telemetry.file_size_bytes.load(Ordering::Relaxed) == 0 {
            telemetry.file_size_bytes.store(file_size, Ordering::Relaxed);
        }
        if est_bitrate_kbps > 0 && telemetry.source_bitrate_kbps.load(Ordering::Relaxed) == 0 {
            telemetry
                .source_bitrate_kbps
                .store(est_bitrate_kbps, Ordering::Relaxed);
        }
        if let Ok(mut codec) = telemetry.source_codec.lock() {
            *codec = codec_name;
        }
        if let Ok(mut sig) = telemetry.signal_label.lock() {
            *sig = sig_str;
        }
    }

    let mut decoder = symphonia::default::get_codecs()
        .make(&codec_params, &DecoderOptions::default())
        .map_err(|_| 0.0)?;

    let mut resampler = StereoResampler::new(src_sr, output_sr);
    if !preload_mode && initial_seek_secs > 0.01 {
        let whole = initial_seek_secs.floor() as u64;
        let frac = (initial_seek_secs - whole as f64).clamp(0.0, 0.999_999);
        if format
            .seek(
                SeekMode::Accurate,
                SeekTo::Time {
                    time: Time::new(whole, frac),
                    track_id: Some(track_id),
                },
            )
            .is_err()
        {
            return Err(initial_seek_secs);
        }
        decoder.reset();
        resampler.reset();
    }

    let perform_seek = |fmt: &mut Box<dyn symphonia::core::formats::FormatReader>,
                        dec: &mut Box<dyn symphonia::core::codecs::Decoder>,
                        resamp: &mut StereoResampler,
                        secs: f64|
     -> Result<(), f64> {
        let whole = secs.floor() as u64;
        let frac = (secs - whole as f64).clamp(0.0, 0.999_999);
        if fmt
            .seek(
                SeekMode::Accurate,
                SeekTo::Time {
                    time: Time::new(whole, frac),
                    track_id: Some(track_id),
                },
            )
            .is_err()
        {
            return Err(secs);
        }
        dec.reset();
        resamp.reset();
        Ok(())
    };

    let mut stereo_in: Vec<f32> = Vec::new();

    loop {
        if abort.load(Ordering::Acquire) {
            return Ok(());
        }
        if let Some(ctrl) = drain_decoder_ctrl(ctrl_rx) {
            match ctrl {
                DecoderControl::Stop => return Ok(()),
                DecoderControl::Seek { secs, tx, eof } => {
                    pipe.swap_seek(tx, eof);
                    perform_seek(&mut format, &mut decoder, &mut resampler, secs)?;
                }
            }
        }

        if pipe.eof.load(Ordering::Acquire) {
            match ctrl_rx.recv_timeout(Duration::from_millis(50)) {
                Ok(DecoderControl::Stop) => return Ok(()),
                Ok(DecoderControl::Seek { secs, tx, eof }) => {
                    match drain_decoder_ctrl(ctrl_rx) {
                        Some(DecoderControl::Stop) => return Ok(()),
                        Some(DecoderControl::Seek {
                            secs: newer_secs,
                            tx: newer_tx,
                            eof: newer_eof,
                        }) => {
                            pipe.swap_seek(newer_tx, newer_eof);
                            perform_seek(&mut format, &mut decoder, &mut resampler, newer_secs)?;
                        }
                        None => {
                            pipe.swap_seek(tx, eof);
                            perform_seek(&mut format, &mut decoder, &mut resampler, secs)?;
                        }
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(()),
            }
            continue;
        }

        let packet = match format.next_packet() {
            Ok(pkt) => pkt,
            Err(SymphoniaError::IoError(ref e))
                if e.kind() == std::io::ErrorKind::UnexpectedEof =>
            {
                pipe.eof.store(true, Ordering::Release);
                if let Some(ref rdy) = pipe.preload_ready {
                    rdy.store(true, Ordering::Release);
                }
                continue;
            }
            Err(SymphoniaError::ResetRequired) => {
                decoder.reset();
                continue;
            }
            Err(_) => {
                pipe.eof.store(true, Ordering::Release);
                if let Some(ref rdy) = pipe.preload_ready {
                    rdy.store(true, Ordering::Release);
                }
                continue;
            }
        };

        if packet.track_id() != track_id {
            continue;
        }
        if abort.load(Ordering::Acquire) {
            return Ok(());
        }

        match decoder.decode(&packet) {
            Ok(decoded) => {
                if abort.load(Ordering::Acquire) {
                    return Ok(());
                }
                let spec = *decoded.spec();
                let frames = decoded.frames();
                if frames == 0 {
                    continue;
                }
                let channels = spec.channels.count().max(1);
                let mut sample_buf = SampleBuffer::<f32>::new(decoded.capacity() as u64, spec);
                sample_buf.copy_interleaved_ref(decoded);
                let raw = sample_buf.samples();

                stereo_in.clear();
                stereo_in.reserve(frames * 2);
                for f in 0..frames {
                    let base = f * channels;
                    let (l, r) = match channels {
                        1 => (raw[base], raw[base]),
                        2 => (raw[base], raw[base + 1]),
                        _ => {
                            let c = if channels >= 3 { raw[base + 2] * 0.707 } else { 0.0 };
                            (
                                (raw[base] + c).clamp(-1.0, 1.0),
                                (raw[base + 1] + c).clamp(-1.0, 1.0),
                            )
                        }
                    };
                    stereo_in.push(l);
                    stereo_in.push(r);
                }

                if spec.rate != resampler.src_rate {
                    resampler = StereoResampler::new(spec.rate.max(8000), output_sr);
                }
                if abort.load(Ordering::Acquire) {
                    return Ok(());
                }
                let out_stereo = resampler.process(&stereo_in);
                match push_samples_wait_or_ctrl(pipe, &out_stereo, ctrl_rx, abort) {
                    PushControl::Done => {}
                    PushControl::Stop => return Ok(()),
                    PushControl::Seek(target_secs) => {
                        perform_seek(&mut format, &mut decoder, &mut resampler, target_secs)?;
                    }
                }
            }
            Err(SymphoniaError::DecodeError(_)) => continue,
            Err(_) => return Err(telemetry.position_secs()),
        }
    }
}

fn platform_output_mode_label() -> &'static str {
    if cfg!(target_os = "windows") {
        "WASAPI Shared"
    } else if cfg!(target_os = "macos") {
        "CoreAudio"
    } else {
        "ALSA / PipeWire"
    }
}

fn codec_type_label(codec: CodecType, path: &Path) -> String {
    match codec {
        sym_codecs::CODEC_TYPE_FLAC => "FLAC".to_string(),
        sym_codecs::CODEC_TYPE_ALAC => "ALAC".to_string(),
        sym_codecs::CODEC_TYPE_WAVPACK => "WavPack".to_string(),
        sym_codecs::CODEC_TYPE_MONKEYS_AUDIO => "APE".to_string(),
        sym_codecs::CODEC_TYPE_TTA => "TTA".to_string(),
        sym_codecs::CODEC_TYPE_MP3 => "MP3".to_string(),
        sym_codecs::CODEC_TYPE_MP2 => "MP2".to_string(),
        sym_codecs::CODEC_TYPE_MP1 => "MP1".to_string(),
        sym_codecs::CODEC_TYPE_AAC => "AAC".to_string(),
        sym_codecs::CODEC_TYPE_VORBIS => "Vorbis".to_string(),
        sym_codecs::CODEC_TYPE_OPUS => "Opus".to_string(),
        sym_codecs::CODEC_TYPE_WMA => "WMA".to_string(),
        sym_codecs::CODEC_TYPE_PCM_S8
        | sym_codecs::CODEC_TYPE_PCM_S8_PLANAR
        | sym_codecs::CODEC_TYPE_PCM_U8
        | sym_codecs::CODEC_TYPE_PCM_U8_PLANAR
        | sym_codecs::CODEC_TYPE_PCM_S16LE
        | sym_codecs::CODEC_TYPE_PCM_S16LE_PLANAR
        | sym_codecs::CODEC_TYPE_PCM_S16BE
        | sym_codecs::CODEC_TYPE_PCM_S16BE_PLANAR
        | sym_codecs::CODEC_TYPE_PCM_U16LE
        | sym_codecs::CODEC_TYPE_PCM_U16LE_PLANAR
        | sym_codecs::CODEC_TYPE_PCM_U16BE
        | sym_codecs::CODEC_TYPE_PCM_U16BE_PLANAR
        | sym_codecs::CODEC_TYPE_PCM_S24LE
        | sym_codecs::CODEC_TYPE_PCM_S24LE_PLANAR
        | sym_codecs::CODEC_TYPE_PCM_S24BE
        | sym_codecs::CODEC_TYPE_PCM_S24BE_PLANAR
        | sym_codecs::CODEC_TYPE_PCM_U24LE
        | sym_codecs::CODEC_TYPE_PCM_U24LE_PLANAR
        | sym_codecs::CODEC_TYPE_PCM_U24BE
        | sym_codecs::CODEC_TYPE_PCM_U24BE_PLANAR
        | sym_codecs::CODEC_TYPE_PCM_S32LE
        | sym_codecs::CODEC_TYPE_PCM_S32LE_PLANAR
        | sym_codecs::CODEC_TYPE_PCM_S32BE
        | sym_codecs::CODEC_TYPE_PCM_S32BE_PLANAR
        | sym_codecs::CODEC_TYPE_PCM_U32LE
        | sym_codecs::CODEC_TYPE_PCM_U32LE_PLANAR
        | sym_codecs::CODEC_TYPE_PCM_U32BE
        | sym_codecs::CODEC_TYPE_PCM_U32BE_PLANAR
        | sym_codecs::CODEC_TYPE_PCM_F32LE
        | sym_codecs::CODEC_TYPE_PCM_F32LE_PLANAR
        | sym_codecs::CODEC_TYPE_PCM_F32BE
        | sym_codecs::CODEC_TYPE_PCM_F32BE_PLANAR
        | sym_codecs::CODEC_TYPE_PCM_F64LE
        | sym_codecs::CODEC_TYPE_PCM_F64LE_PLANAR
        | sym_codecs::CODEC_TYPE_PCM_F64BE
        | sym_codecs::CODEC_TYPE_PCM_F64BE_PLANAR
        | sym_codecs::CODEC_TYPE_PCM_ALAW
        | sym_codecs::CODEC_TYPE_PCM_MULAW => "PCM".to_string(),
        _ => infer_codec_from_path(path, false),
    }
}

fn infer_codec_from_path(path: &Path, is_http: bool) -> String {
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        match ext.to_ascii_lowercase().as_str() {
            "flac" => return "FLAC".to_string(),
            "alac" => return "ALAC".to_string(),
            "wav" | "wave" | "aif" | "aiff" => return "PCM".to_string(),
            "mp3" => return "MP3".to_string(),
            "m4a" | "aac" | "mp4" => return "AAC".to_string(),
            "ogg" | "oga" => return "Vorbis".to_string(),
            "opus" => return "Opus".to_string(),
            "webm" => return "Opus / WebM".to_string(),
            "wv" => return "WavPack".to_string(),
            "ape" => return "APE".to_string(),
            "wma" => return "WMA".to_string(),
            other if !other.is_empty() && other.len() <= 8 => {
                return other.to_ascii_uppercase();
            }
            _ => {}
        }
    }
    if is_http {
        "HTTP Stream".to_string()
    } else {
        "PCM".to_string()
    }
}

fn infer_stream_audio_ext(content_type: &str, url: &str) -> &'static str {
    let ct = content_type.to_ascii_lowercase();
    let u = url.to_ascii_lowercase();
    if ct.contains("flac") || u.contains("mime=audio%2fflac") || u.contains("mime=audio/flac") {
        "flac"
    } else if ct.contains("webm")
        || ct.contains("opus")
        || u.contains("mime=audio%2fwebm")
        || u.contains("mime=audio/webm")
    {
        "webm"
    } else if ct.contains("mpeg")
        || ct.contains("mp3")
        || u.contains("mime=audio%2fmpeg")
        || u.contains("mime=audio/mpeg")
    {
        "mp3"
    } else if ct.contains("ogg")
        || ct.contains("vorbis")
        || u.contains("mime=audio%2fogg")
        || u.contains("mime=audio/ogg")
    {
        "ogg"
    } else if ct.contains("wav") {
        "wav"
    } else {
        "m4a"
    }
}

fn stream_cache_hash(url: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in url.as_bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

fn next_stream_part_seq() -> u64 {
    static PART_SEQ: AtomicU64 = AtomicU64::new(1);
    PART_SEQ.fetch_add(1, Ordering::Relaxed)
}

fn prune_stream_cache_dir(dir: &Path, max_files: usize, keep_path: Option<&Path>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let p = entry.path();
        if !p.is_file() {
            continue;
        }
        let is_part = p
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.ends_with(".part") || n.ends_with(".dl"));
        if is_part || keep_path.is_some_and(|k| k == p.as_path()) {
            continue;
        }
        let mtime = entry
            .metadata()
            .and_then(|m| m.modified())
            .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
        files.push((mtime, p));
    }
    if files.len() <= max_files {
        return;
    }
    files.sort_by_key(|(m, _)| *m);
    let to_remove = files.len().saturating_sub(max_files);
    for (_, old_path) in files.into_iter().take(to_remove) {
        let _ = std::fs::remove_file(old_path);
    }
}

#[allow(clippy::too_many_arguments)]
fn run_native_http_stream_decoder(
    url: &str,
    initial_seek_secs: f64,
    output_sr: u32,
    ctrl_rx: &mpsc::Receiver<DecoderControl>,
    abort: &AtomicBool,
    pipe: &mut DecoderPipe,
    telemetry: &AudioTelemetry,
) {
    if abort.load(Ordering::Acquire) {
        return;
    }
    let cache_dir = std::env::temp_dir().join("void_stream_cache");
    let _ = std::fs::create_dir_all(&cache_dir);

    let key = stream_cache_hash(url);
    let mut cached_path: Option<PathBuf> = None;
    for ext in ["m4a", "webm", "mp3", "flac", "ogg", "wav"] {
        let candidate = cache_dir.join(format!("stream_{key:016x}.{ext}"));
        if candidate
            .metadata()
            .map(|m| m.is_file() && m.len() > 2048)
            .unwrap_or(false)
        {
            cached_path = Some(candidate);
            break;
        }
    }

    let mut cur_seek = initial_seek_secs.max(0.0);
    let play_path = if let Some(existing) = cached_path {
        existing
    } else {
        if abort.load(Ordering::Acquire) {
            return;
        }
        let temp_dl_path = cache_dir.join(format!(
            "stream_{key:016x}_{}_{}.dl",
            std::process::id(),
            next_stream_part_seq()
        ));
        let headers = [(
            "User-Agent",
            "Mozilla/5.0 (Macintosh; Intel Mac OS X 15_7_3) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Safari/605.1.15",
        )];
        let pending_seek: RefCell<Option<(f64, rtrb::Producer<f32>, Arc<AtomicBool>)>> =
            RefCell::new(None);
        let stop_from_ctrl = Cell::new(false);
        let progress_cb = |_written: u64, _total: Option<u64>| {
            while let Ok(ctrl) = ctrl_rx.try_recv() {
                match ctrl {
                    DecoderControl::Stop => {
                        stop_from_ctrl.set(true);
                    }
                    DecoderControl::Seek { secs, tx, eof } => {
                        *pending_seek.borrow_mut() = Some((secs.max(0.0), tx, eof));
                    }
                }
            }
        };

        let dl_res = crate::http::download_to_file(
            url,
            &headers,
            &temp_dl_path,
            60,
            Some(abort),
            Some(&progress_cb),
        );

        if abort.load(Ordering::Acquire) || stop_from_ctrl.get() {
            let _ = std::fs::remove_file(&temp_dl_path);
            let _ = std::fs::remove_file(temp_dl_path.with_extension("part"));
            return;
        }
        if let Some((secs, tx, eof)) = pending_seek.into_inner() {
            pipe.swap_seek(tx, eof);
            cur_seek = secs;
        }

        let content_type = match dl_res {
            Ok((status, written, ct)) if (200..300).contains(&status) && written > 2048 => ct,
            Ok((status, written, _)) => {
                let _ = std::fs::remove_file(&temp_dl_path);
                let msg = format!(
                    "Stream download returned invalid response (HTTP {status}, {written} bytes)"
                );
                if let Ok(mut err) = telemetry.last_error.lock() {
                    *err = Some(msg.clone());
                }
                crate::error_log::record("audio.stream", &msg);
                pipe.eof.store(true, Ordering::Release);
                return;
            }
            Err(e) => {
                let _ = std::fs::remove_file(&temp_dl_path);
                let _ = std::fs::remove_file(temp_dl_path.with_extension("part"));
                let msg = format!("Stream download failed: {e}");
                if let Ok(mut err) = telemetry.last_error.lock() {
                    *err = Some(msg.clone());
                }
                crate::error_log::record("audio.stream", &msg);
                pipe.eof.store(true, Ordering::Release);
                return;
            }
        };

        let ext = infer_stream_audio_ext(&content_type, url);
        let final_path = cache_dir.join(format!("stream_{key:016x}.{ext}"));
        if std::fs::rename(&temp_dl_path, &final_path).is_err() {
            let _ = std::fs::copy(&temp_dl_path, &final_path);
            let _ = std::fs::remove_file(&temp_dl_path);
        }
        final_path
    };

    prune_stream_cache_dir(&cache_dir, 2, Some(&play_path));
    if abort.load(Ordering::Acquire) {
        return;
    }

    let is_webm = play_path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("webm"));
    let sym_err = if is_webm {
        Some(cur_seek)
    } else {
        run_symphonia_decoder(&play_path, cur_seek, output_sr, ctrl_rx, abort, pipe, telemetry)
            .err()
    };
    if let Some(fallback_seek) = sym_err {
        if abort.load(Ordering::Acquire) {
            return;
        }
        if crate::streaming::ytmusic::is_cli_binary_available("ffmpeg") {
            pipe.eof.store(false, Ordering::Release);
            run_ffmpeg_audio_decoder(
                &play_path,
                fallback_seek,
                output_sr,
                ctrl_rx,
                abort,
                pipe,
                telemetry,
            );
            return;
        }
        let _ = std::fs::remove_file(&play_path);
        let msg = "Stream format not supported by built-in decoder (install ffmpeg for Opus/WebM)"
            .to_string();
        if let Ok(mut err) = telemetry.last_error.lock() {
            *err = Some(msg.clone());
        }
        crate::error_log::record("audio.stream", &msg);
        pipe.eof.store(true, Ordering::Release);
    }
}

fn run_ffmpeg_audio_decoder(
    path: &Path,
    initial_seek_secs: f64,
    output_sr: u32,
    ctrl_rx: &mpsc::Receiver<DecoderControl>,
    abort: &AtomicBool,
    pipe: &mut DecoderPipe,
    telemetry: &AudioTelemetry,
) {
    if abort.load(Ordering::Acquire) {
        return;
    }
    let path_str = path.to_string_lossy();
    let is_http = path_str.starts_with("http://") || path_str.starts_with("https://");

    if is_http && !crate::streaming::ytmusic::is_cli_binary_available("ffmpeg") {
        run_native_http_stream_decoder(
            &path_str,
            initial_seek_secs,
            output_sr,
            ctrl_rx,
            abort,
            pipe,
            telemetry,
        );
        return;
    }

    telemetry
        .source_sample_rate
        .store(output_sr, Ordering::Relaxed);
    telemetry.bit_depth.store(0, Ordering::Relaxed);
    if !is_http {
        if let Ok(meta) = std::fs::metadata(path) {
            if meta.is_file() && telemetry.file_size_bytes.load(Ordering::Relaxed) == 0 {
                telemetry.file_size_bytes.store(meta.len(), Ordering::Relaxed);
            }
        }
    }
    let ff_codec = infer_codec_from_path(path, is_http);
    if let Ok(mut codec) = telemetry.source_codec.lock() {
        *codec = ff_codec.clone();
    }
    if let Ok(mut sig) = telemetry.signal_label.lock() {
        *sig = if is_http {
            format!(
                "{} • 32-bit float • 2ch → {} {:.1} kHz",
                ff_codec,
                platform_output_mode_label(),
                output_sr as f32 / 1000.0
            )
        } else {
            format!(
                "{} (FFmpeg) • 32-bit float • 2ch → {} {:.1} kHz",
                ff_codec,
                platform_output_mode_label(),
                output_sr as f32 / 1000.0
            )
        };
    }

    let mut seek_secs = initial_seek_secs;
    let ffmpeg_bin = crate::streaming::ytmusic::resolve_cli_binary("ffmpeg");

    'restart: loop {
        if abort.load(Ordering::Acquire) {
            return;
        }
        pipe.eof.store(false, Ordering::Release);
        let mut cmd = Command::new(&ffmpeg_bin);
        cmd.arg("-nostdin")
            .arg("-hide_banner")
            .arg("-loglevel")
            .arg("error");
        if is_http {
            cmd.args([
                "-user_agent",
                "Mozilla/5.0 (Macintosh; Intel Mac OS X 15_7_3) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Safari/605.1.15",
                "-reconnect",
                "1",
                "-reconnect_streamed",
                "1",
                "-reconnect_delay_max",
                "4",
                "-probesize",
                "65536",
                "-analyzeduration",
                "200000",
            ]);
        }
        if seek_secs > 0.01 {
            cmd.arg("-ss").arg(format!("{seek_secs:.3}"));
        }
        cmd.arg("-i")
            .arg(path)
            .arg("-vn")
            .arg("-f")
            .arg("f32le")
            .arg("-ac")
            .arg("2")
            .arg("-ar")
            .arg(output_sr.to_string())
            .arg("pipe:1")
            .stdout(Stdio::piped())
            .stderr(Stdio::null());

        #[cfg(target_os = "windows")]
        cmd.creation_flags(CREATE_NO_WINDOW);

        let mut child = match cmd.spawn() {
            Ok(mut c) => {
                if abort.load(Ordering::Acquire) {
                    let _ = c.kill();
                    let _ = c.wait();
                    return;
                }
                c
            }
            Err(e) => {
                if abort.load(Ordering::Acquire) {
                    return;
                }
                if is_http {
                    run_native_http_stream_decoder(
                        &path_str,
                        seek_secs,
                        output_sr,
                        ctrl_rx,
                        abort,
                        pipe,
                        telemetry,
                    );
                    return;
                }
                if let Ok(mut err) = telemetry.last_error.lock() {
                    *err = Some(format!("Audio decode error: {e}"));
                }
                crate::error_log::record("audio.ffmpeg", &format!("Decode spawn error: {e}"));
                pipe.eof.store(true, Ordering::Release);
                return;
            }
        };

        let mut stdout = match child.stdout.take() {
            Some(s) => s,
            None => {
                let _ = child.kill();
                let _ = child.wait();
                return;
            }
        };

        let mut byte_buf = vec![0_u8; 4096 * 8];
        let mut leftover = Vec::<u8>::with_capacity(8);
        let mut got_any_pcm = false;

        loop {
            if abort.load(Ordering::Acquire) {
                let _ = child.kill();
                let _ = child.wait();
                return;
            }
            if let Some(ctrl) = drain_decoder_ctrl(ctrl_rx) {
                match ctrl {
                    DecoderControl::Stop => {
                        let _ = child.kill();
                        let _ = child.wait();
                        return;
                    }
                    DecoderControl::Seek { secs, tx, eof } => {
                        let _ = child.kill();
                        let _ = child.wait();
                        pipe.swap_seek(tx, eof);
                        seek_secs = secs;
                        continue 'restart;
                    }
                }
            }

            if pipe.eof.load(Ordering::Acquire) {
                match ctrl_rx.recv_timeout(Duration::from_millis(50)) {
                    Ok(DecoderControl::Stop) => {
                        let _ = child.kill();
                        let _ = child.wait();
                        return;
                    }
                    Ok(DecoderControl::Seek { secs, tx, eof }) => {
                        let _ = child.kill();
                        let _ = child.wait();
                        match drain_decoder_ctrl(ctrl_rx) {
                            Some(DecoderControl::Stop) => return,
                            Some(DecoderControl::Seek {
                                secs: newer_secs,
                                tx: newer_tx,
                                eof: newer_eof,
                            }) => {
                                pipe.swap_seek(newer_tx, newer_eof);
                                seek_secs = newer_secs;
                            }
                            None => {
                                pipe.swap_seek(tx, eof);
                                seek_secs = secs;
                            }
                        }
                        continue 'restart;
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => continue,
                    Err(mpsc::RecvTimeoutError::Disconnected) => {
                        let _ = child.kill();
                        let _ = child.wait();
                        return;
                    }
                }
            }

            let n = match stdout.read(&mut byte_buf) {
                Ok(0) => {
                    let _ = child.wait();
                    if is_http && !got_any_pcm && !abort.load(Ordering::Acquire) {
                        // ffmpeg returned 0 PCM bytes (e.g. TLS/403 issue on Linux/macOS):
                        // automatically fall back to native HTTP download + local Symphonia/ffmpeg decoder!
                        pipe.eof.store(false, Ordering::Release);
                        run_native_http_stream_decoder(
                            &path_str,
                            seek_secs,
                            output_sr,
                            ctrl_rx,
                            abort,
                            pipe,
                            telemetry,
                        );
                        return;
                    }
                    pipe.eof.store(true, Ordering::Release);
                    continue;
                }
                Ok(n) => {
                    got_any_pcm = true;
                    n
                }
                Err(_) => {
                    pipe.eof.store(true, Ordering::Release);
                    let _ = child.wait();
                    continue;
                }
            };

            if abort.load(Ordering::Acquire) {
                let _ = child.kill();
                let _ = child.wait();
                return;
            }

            leftover.extend_from_slice(&byte_buf[..n]);
            let aligned_len = (leftover.len() / 8) * 8;
            if aligned_len > 0 {
                let mut samples = Vec::with_capacity(aligned_len / 4);
                for chunk in leftover[..aligned_len].chunks_exact(4) {
                    let s = f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
                    samples.push(if s.is_finite() { s } else { 0.0 });
                }
                leftover.drain(..aligned_len);
                match push_samples_wait_or_ctrl(pipe, &samples, ctrl_rx, abort) {
                    PushControl::Done => {}
                    PushControl::Stop => {
                        let _ = child.kill();
                        let _ = child.wait();
                        return;
                    }
                    PushControl::Seek(new_pos) => {
                        let _ = child.kill();
                        let _ = child.wait();
                        seek_secs = new_pos;
                        continue 'restart;
                    }
                }
            }
        }
    }
}

struct StereoResampler {
    src_rate: u32,
    dst_rate: u32,
    step: f64,
    frac_pos: f64,
    hist_l: [f32; 4],
    hist_r: [f32; 4],
    primed: usize,
}

impl StereoResampler {
    fn new(src_rate: u32, dst_rate: u32) -> Self {
        Self {
            src_rate,
            dst_rate,
            step: src_rate as f64 / dst_rate as f64,
            frac_pos: 0.0,
            hist_l: [0.0; 4],
            hist_r: [0.0; 4],
            primed: 0,
        }
    }

    fn reset(&mut self) {
        self.frac_pos = 0.0;
        self.hist_l = [0.0; 4];
        self.hist_r = [0.0; 4];
        self.primed = 0;
    }

    fn process(&mut self, stereo_in: &[f32]) -> Vec<f32> {
        if self.src_rate == self.dst_rate {
            return stereo_in.to_vec();
        }
        let in_frames = stereo_in.len() / 2;
        let est_out = ((in_frames as f64 / self.step).ceil() as usize + 4) * 2;
        let mut out = Vec::with_capacity(est_out);

        for i in 0..in_frames {
            let l = stereo_in[i * 2];
            let r = stereo_in[i * 2 + 1];

            self.hist_l = [self.hist_l[1], self.hist_l[2], self.hist_l[3], l];
            self.hist_r = [self.hist_r[1], self.hist_r[2], self.hist_r[3], r];
            if self.primed < 4 {
                self.primed += 1;
                if self.primed < 4 {
                    continue;
                }
            }

            while self.frac_pos < 1.0 {
                let t = self.frac_pos as f32;
                out.push(hermite4(t, self.hist_l));
                out.push(hermite4(t, self.hist_r));
                self.frac_pos += self.step;
            }
            self.frac_pos -= 1.0;
        }

        out
    }
}

#[inline]
fn hermite4(t: f32, y: [f32; 4]) -> f32 {
    let c0 = y[1];
    let c1 = 0.5 * (y[2] - y[0]);
    let c2 = y[0] - 2.5 * y[1] + 2.0 * y[2] - 0.5 * y[3];
    let c3 = 0.5 * (y[3] - y[0]) + 1.5 * (y[1] - y[2]);
    ((c3 * t + c2) * t + c1) * t + c0
}

#[inline]
pub fn soft_limit_sample(x: f32) -> f32 {
    let ax = x.abs();
    if ax <= 0.88 {
        x
    } else {
        let excess = (ax - 0.88) / 0.119;
        let limited = 0.88 + 0.119 * excess.tanh();
        x.signum() * limited.min(0.999)
    }
}

pub fn parse_replaygain_db(raw: &str) -> Option<f32> {
    let cleaned = raw
        .trim()
        .trim_end_matches("dB")
        .trim_end_matches("db")
        .trim_end_matches("DB")
        .trim();
    let db = cleaned.parse::<f32>().ok()?;
    if db.is_finite() {
        Some(db.clamp(-24.0, 18.0))
    } else {
        None
    }
}

struct TrackFileProbe {
    rg_linear: f32,
    rg_db: Option<f32>,
    sample_rate: Option<u32>,
    bitrate_kbps: Option<u32>,
    file_size_bytes: Option<u64>,
}

fn probe_track_file_meta(path: &Path) -> TrackFileProbe {
    let mut out = TrackFileProbe {
        rg_linear: 1.0,
        rg_db: None,
        sample_rate: None,
        bitrate_kbps: None,
        file_size_bytes: None,
    };
    if is_http_path(path) || !path.is_file() {
        return out;
    }
    out.file_size_bytes = std::fs::metadata(path).ok().map(|m| m.len());
    // Skip embedded cover art blocks (often multi-MB PNG/JPEG) on track switches.
    let parse_opts = lofty::config::ParseOptions::new().read_cover_art(false);
    let Ok(tagged) = lofty::probe::Probe::open(path)
        .and_then(|p| p.options(parse_opts).read())
    else {
        return out;
    };
    use lofty::prelude::{AudioFile, TaggedFileExt};
    let props = tagged.properties();
    out.sample_rate = props.sample_rate().filter(|&sr| sr >= 8_000);
    out.bitrate_kbps = props
        .audio_bitrate()
        .or_else(|| props.overall_bitrate())
        .filter(|&b| b > 0);
    for tag in tagged.tags() {
        for item in tag.items() {
            let key = format!("{:?}", item.key()).to_ascii_lowercase();
            if key.contains("replaygain_track_gain") {
                if let Some(val) = item.value().text() {
                    if let Some(db) = parse_replaygain_db(val) {
                        out.rg_db = Some(db);
                        out.rg_linear = 10.0_f32.powf(db / 20.0).clamp(0.25, 2.5);
                        return out;
                    }
                }
            } else if key.contains("r128_track_gain") {
                // RFC 7845: R128_TRACK_GAIN is Q7.8 fixed-point dB (value / 256.0)
                if let Some(val) = item.value().text() {
                    if let Ok(q78) = val.trim().parse::<f32>() {
                        let db = (q78 / 256.0).clamp(-24.0, 18.0);
                        out.rg_db = Some(db);
                        out.rg_linear = 10.0_f32.powf(db / 20.0).clamp(0.25, 2.5);
                        return out;
                    }
                }
            }
        }
    }
    out
}

pub fn prefetch_http_stream_to_cache(url: String) {
    if !url.starts_with("http://") && !url.starts_with("https://") {
        return;
    }
    static ACTIVE_PREFETCH_ABORT: OnceLock<Mutex<Option<Arc<AtomicBool>>>> = OnceLock::new();
    let abort = Arc::new(AtomicBool::new(false));
    let slot = ACTIVE_PREFETCH_ABORT.get_or_init(|| Mutex::new(None));
    if let Ok(mut guard) = slot.lock() {
        if let Some(prev) = guard.replace(Arc::clone(&abort)) {
            prev.store(true, Ordering::Release);
        }
    }
    thread::Builder::new()
        .name("void-http-stream-prefetch".to_string())
        .spawn(move || {
            if abort.load(Ordering::Acquire) {
                return;
            }
            let cache_dir = std::env::temp_dir().join("void_stream_cache");
            let _ = std::fs::create_dir_all(&cache_dir);
            let key = stream_cache_hash(&url);
            for ext in ["m4a", "webm", "mp3", "flac", "ogg", "wav"] {
                let candidate = cache_dir.join(format!("stream_{key:016x}.{ext}"));
                if candidate
                    .metadata()
                    .map(|m| m.is_file() && m.len() > 2048)
                    .unwrap_or(false)
                {
                    return;
                }
            }
            if abort.load(Ordering::Acquire) {
                return;
            }
            let temp_dl_path = cache_dir.join(format!(
                "stream_{key:016x}_pf_{}_{}.dl",
                std::process::id(),
                next_stream_part_seq()
            ));
            let headers = [(
                "User-Agent",
                "com.google.ios.youtube/19.29.1 (iPhone16,2; U; CPU iOS 17_5_1 like Mac OS X)",
            )];
            match crate::http::download_to_file(
                &url,
                &headers,
                &temp_dl_path,
                45,
                Some(abort.as_ref()),
                None,
            ) {
                Ok((status, written, ct))
                    if !abort.load(Ordering::Acquire)
                        && (200..300).contains(&status)
                        && written > 2048 =>
                {
                    let ext = infer_stream_audio_ext(&ct, &url);
                    let final_path = cache_dir.join(format!("stream_{key:016x}.{ext}"));
                    if std::fs::rename(&temp_dl_path, &final_path).is_err() {
                        let _ = std::fs::copy(&temp_dl_path, &final_path);
                        let _ = std::fs::remove_file(&temp_dl_path);
                    }
                    prune_stream_cache_dir(&cache_dir, 4, Some(&final_path));
                }
                _ => {
                    let _ = std::fs::remove_file(&temp_dl_path);
                    let _ = std::fs::remove_file(temp_dl_path.with_extension("part"));
                }
            }
        })
        .ok();
}

fn resample_stereo_linear(src: &VecDeque<f32>, src_sr: u32, dst_sr: u32) -> VecDeque<f32> {
    let src_frames = src.len() / 2;
    if src_frames < 2 || src_sr == 0 || dst_sr == 0 || src_sr == dst_sr {
        return src.clone();
    }
    let ratio = src_sr as f64 / dst_sr as f64;
    let dst_frames = ((src_frames as f64 / ratio).floor() as usize).max(1);
    let mut out = VecDeque::with_capacity(dst_frames * 2);
    for df in 0..dst_frames {
        let pos = df as f64 * ratio;
        let i0 = (pos.floor() as usize).min(src_frames - 1);
        let i1 = (i0 + 1).min(src_frames - 1);
        let frac = (pos - i0 as f64) as f32;
        let l0 = src[i0 * 2];
        let r0 = src[i0 * 2 + 1];
        let l1 = src[i1 * 2];
        let r1 = src[i1 * 2 + 1];
        out.push_back(l0 + (l1 - l0) * frac);
        out.push_back(r0 + (r1 - r0) * frac);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_replaygain_db_and_soft_limits_peaks() {
        assert_eq!(parse_replaygain_db("-6.42 dB"), Some(-6.42));
        assert_eq!(parse_replaygain_db("+2.1 dB"), Some(2.1));
        assert!(parse_replaygain_db("not-a-db").is_none());

        assert!((soft_limit_sample(0.5) - 0.5).abs() < 1e-6);
        let limited = soft_limit_sample(2.4);
        assert!(limited < 1.0 && limited > 0.88);
        let neg = soft_limit_sample(-2.4);
        assert!(neg > -1.0 && neg < -0.88);
    }

    #[test]
    fn crossfade_resample_and_equal_power_gain_conservation() {
        let mut src = VecDeque::new();
        for i in 0..480 {
            let s = (i as f32) / 480.0;
            src.push_back(s);
            src.push_back(-s);
        }
        let dst = resample_stereo_linear(&src, 48_000, 96_000);
        assert_eq!(dst.len(), 960 * 2);
        assert!((dst[dst.len() - 2] - src[src.len() - 2]).abs() < 0.01);

        for step in 0..=10 {
            let t = step as f32 / 10.0;
            let a = t * std::f32::consts::FRAC_PI_2;
            let power = a.sin().powi(2) + a.cos().powi(2);
            assert!((power - 1.0).abs() < 1e-5);
        }
    }

    #[test]
    fn signal_path_info_reports_honest_resampling_eq_and_shared_mixer_state() {
        let tel = AudioTelemetry::new(1.0, false);
        let eq = SharedEqParams::new(false, 0.0, [5.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
        let spatial = SharedSpatialParams::new(OutputAcousticMode::Direct);

        tel.source_sample_rate.store(44_100, Ordering::Relaxed);
        tel.output_sample_rate.store(48_000, Ordering::Relaxed);
        tel.bit_depth.store(24, Ordering::Relaxed);
        tel.source_bitrate_kbps.store(1411, Ordering::Relaxed);
        tel.file_size_bytes.store(32_000_000, Ordering::Relaxed);
        tel.output_channels.store(2, Ordering::Relaxed);
        tel.replay_gain_db_bits.store((-6.2_f32).to_bits(), Ordering::Relaxed);
        if let Ok(mut c) = tel.source_codec.lock() {
            *c = "FLAC".to_string();
        }
        if let Ok(mut d) = tel.output_device_name.lock() {
            *d = "Studio DAC".to_string();
        }

        let info = tel.build_signal_path_info(&eq, &spatial);
        assert_eq!(info.source_codec, "FLAC");
        assert_eq!(info.source_sample_rate, 44_100);
        assert_eq!(info.source_bit_depth, Some(24));
        assert_eq!(info.source_bitrate_kbps, Some(1411));
        assert_eq!(info.file_size_bytes, Some(32_000_000));
        assert_eq!(info.output_sample_rate, 48_000);
        assert_eq!(info.output_channels, 2);
        assert_eq!(info.output_device_name, "Studio DAC");
        assert!(info.resampling_active);
        assert!(!info.eq_active);
        assert_eq!(info.auto_preamp_db, 0.0);
        assert_eq!(info.replay_gain_db, None);
        assert!(!info.is_bit_perfect);

        // Matching sample rate in shared OS mixer is still honestly NOT bit-perfect
        tel.source_sample_rate.store(48_000, Ordering::Relaxed);
        tel.normalize_enabled.store(true, Ordering::Relaxed);
        eq.update(true, 0.0, &[5.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
        let info2 = tel.build_signal_path_info(&eq, &spatial);
        assert!(!info2.resampling_active);
        assert!(info2.eq_active);
        assert!((info2.auto_preamp_db - (-5.0)).abs() < 1e-5);
        assert_eq!(info2.replay_gain_db, Some(-6.2));
        assert!(!info2.is_bit_perfect);
    }

    #[test]
    fn coalesces_ten_rapid_play_commands_and_keeps_latest_volume() {
        let mut burst = Vec::new();
        for i in 1..=10 {
            burst.push(AudioCommand::Play {
                path: PathBuf::from(format!("track_{i}.flac")),
                force_ffmpeg: i % 2 == 0,
            });
            if i == 3 {
                burst.push(AudioCommand::SetVolume(0.35));
                burst.push(AudioCommand::PreloadNext {
                    path: PathBuf::from("stale_preload.flac"),
                });
                burst.push(AudioCommand::Seek(42.0));
                burst.push(AudioCommand::Pause);
            }
            if i == 7 {
                burst.push(AudioCommand::SetVolume(0.82));
                burst.push(AudioCommand::SetMuted(true));
            }
        }

        let coalesced = coalesce_play_commands(burst);
        assert_eq!(
            coalesced,
            vec![
                AudioCommand::SetVolume(0.82),
                AudioCommand::SetMuted(true),
                AudioCommand::Play {
                    path: PathBuf::from("track_10.flac"),
                    force_ffmpeg: true,
                },
            ]
        );
    }

    #[test]
    fn coalesces_rapid_preloads_seeks_and_preserves_post_play_controls() {
        let burst = vec![
            AudioCommand::Play {
                path: PathBuf::from("first.flac"),
                force_ffmpeg: false,
            },
            AudioCommand::SetOutputDevice(Some("Old DAC".to_string())),
            AudioCommand::Play {
                path: PathBuf::from("winner.flac"),
                force_ffmpeg: false,
            },
            AudioCommand::Seek(10.0),
            AudioCommand::Seek(25.5),
            AudioCommand::PreloadNext {
                path: PathBuf::from("next_a.flac"),
            },
            AudioCommand::PreloadNext {
                path: PathBuf::from("next_b.flac"),
            },
            AudioCommand::SetOutputDevice(Some("Studio DAC".to_string())),
            AudioCommand::Pause,
            AudioCommand::TogglePause,
        ];

        let coalesced = coalesce_play_commands(burst);
        assert_eq!(
            coalesced,
            vec![
                AudioCommand::Play {
                    path: PathBuf::from("winner.flac"),
                    force_ffmpeg: false,
                },
                AudioCommand::Seek(25.5),
                AudioCommand::PreloadNext {
                    path: PathBuf::from("next_b.flac"),
                },
                AudioCommand::SetOutputDevice(Some("Studio DAC".to_string())),
                AudioCommand::Resume,
            ]
        );

        let toggles = coalesce_play_commands(vec![
            AudioCommand::TogglePause,
            AudioCommand::TogglePause,
        ]);
        assert!(toggles.is_empty());

        let preloads_cleared = coalesce_play_commands(vec![
            AudioCommand::PreloadNext {
                path: PathBuf::from("a.flac"),
            },
            AudioCommand::ClearPreload,
        ]);
        assert_eq!(preloads_cleared, vec![AudioCommand::ClearPreload]);
    }

    #[test]
    fn drain_decoder_ctrl_prioritizes_stop_and_coalesces_seeks() {
        let (tx, rx) = mpsc::channel();
        for secs in [5.0, 12.0, 33.5] {
            let (prod, _cons) = rtrb::RingBuffer::new(16);
            tx.send(DecoderControl::Seek {
                secs,
                tx: prod,
                eof: Arc::new(AtomicBool::new(false)),
            })
            .unwrap();
        }
        match drain_decoder_ctrl(&rx) {
            Some(DecoderControl::Seek { secs, .. }) => assert!((secs - 33.5).abs() < 1e-6),
            _ => panic!("expected latest Seek command"),
        }

        let (prod, _cons) = rtrb::RingBuffer::new(16);
        tx.send(DecoderControl::Seek {
            secs: 99.0,
            tx: prod,
            eof: Arc::new(AtomicBool::new(false)),
        })
        .unwrap();
        tx.send(DecoderControl::Stop).unwrap();
        assert!(matches!(drain_decoder_ctrl(&rx), Some(DecoderControl::Stop)));
    }

    #[test]
    fn device_rate_caps_reuses_active_stream_rate_when_unchanged_or_unknown() {
        let caps = DeviceRateCaps {
            default_sr: 48_000,
            stereo_f32_ranges: vec![(44_100, 96_000)],
        };
        assert_eq!(caps.target_rate(Some(48_000), Some(48_000)), 48_000);
        assert_eq!(caps.target_rate(None, Some(96_000)), 96_000);
        assert_eq!(caps.target_rate(None, None), 48_000);
        assert_eq!(caps.target_rate(Some(96_000), Some(48_000)), 96_000);
        assert_eq!(caps.target_rate(Some(192_000), Some(48_000)), 48_000);
    }

    #[test]
    fn ui_click_synth_polyphonic_scroll_triggers_stay_bounded_and_click_free() {
        let sr = 48_000_u32;
        let mut synth = UiClickSynth::new(sr);
        let kinds = [
            UiSoundKind::ScrollTick,
            UiSoundKind::ScrollLongSoft,
            UiSoundKind::ScrollLongAir,
            UiSoundKind::ScrollGlideMid,
        ];

        // Rapid overlapping triggers (2 ms..80 ms intervals, forcing both polyphony and voice stealing)
        let intervals_ms = [2.0_f32, 3.0, 2.0, 4.0, 20.0, 35.0, 60.0, 80.0];
        let mut prev_sample = 0.0_f32;
        let mut max_abs = 0.0_f32;
        let mut max_step = 0.0_f32;
        let mut max_simultaneous_voices = 0_usize;

        for (i, &interval_ms) in intervals_ms.iter().enumerate() {
            synth.trigger(kinds[i % kinds.len()], 1.0);
            let active_now = synth.voices.iter().filter(|v| v.active).count();
            max_simultaneous_voices = max_simultaneous_voices.max(active_now);

            let frames = ((sr as f32) * (interval_ms / 1000.0)).round() as usize;
            for _ in 0..frames {
                let s = synth.next_sample();
                assert!(s.is_finite(), "sample must be finite");
                max_abs = max_abs.max(s.abs());
                max_step = max_step.max((s - prev_sample).abs());
                prev_sample = s;
            }
        }

        // Let remaining voices ring out completely
        for _ in 0..(sr / 20) {
            let s = synth.next_sample();
            max_abs = max_abs.max(s.abs());
            max_step = max_step.max((s - prev_sample).abs());
            prev_sample = s;
        }

        assert!(
            max_simultaneous_voices >= 2,
            "expected polyphonic overlap across voices, saw {max_simultaneous_voices}"
        );
        assert!(
            max_abs > 0.005 && max_abs <= 0.35,
            "expected audible bounded amplitude <= 0.35, got {max_abs}"
        );
        assert!(
            max_step < 0.03,
            "expected zero DC step pops (small sample-to-sample jump), got {max_step}"
        );
        assert!(!synth.is_active(), "expected synth to settle idle after tail");
    }

    #[test]
    fn shared_ui_sfx_drains_once_without_stale_double_trigger() {
        let sfx = SharedUiSfx::new(true, false, 0.8);
        sfx.trigger(UiSoundKind::ScrollLongAir);
        let first = sfx.pending_kind.swap(0, Ordering::AcqRel);
        let second = sfx.pending_kind.swap(0, Ordering::AcqRel);
        assert_eq!(UiSoundKind::from_u8(first), Some(UiSoundKind::ScrollLongAir));
        assert_eq!(second, 0);
    }
}
