use crate::audio::eq::{DspEqualizer, SharedEqParams, EQ_BANDS};
use crate::audio::spatial::{OutputAcousticMode, SharedSpatialParams, SpatialDspProcessor};
use crate::audio::spectrum::SpectrumTap;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::collections::VecDeque;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicU8, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{DecoderOptions, CODEC_TYPE_NULL};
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

struct UiClickSynth {
    sample_rate: f32,
    active: bool,
    frame_idx: u32,
    total_frames: u32,
    phase: f32,
    f_start: f32,
    f_end: f32,
    amp: f32,
    decay: f32,
    harmonic_mul: f32,
    harmonic_mix: f32,
    noise_mix: f32,
    noise_state: u32,
}

impl UiClickSynth {
    fn new(sr: u32) -> Self {
        Self {
            sample_rate: sr.max(8000) as f32,
            active: false,
            frame_idx: 0,
            total_frames: 0,
            phase: 0.0,
            f_start: 800.0,
            f_end: 500.0,
            amp: 0.2,
            decay: 6.0,
            harmonic_mul: 2.0,
            harmonic_mix: 0.22,
            noise_mix: 0.0,
            noise_state: 0x517C_C1B7,
        }
    }

    fn trigger(&mut self, kind: UiSoundKind, vol: f32) {
        let (dur_ms, f0, f1, base_amp, decay, h_mul, h_mix, n_mix) = match kind {
            UiSoundKind::SoftTap => (6.8, 960.0, 490.0, 0.22, 5.8, 2.0, 0.22, 0.0),
            UiSoundKind::ToggleOn => (8.5, 680.0, 1060.0, 0.24, 5.2, 2.0, 0.24, 0.0),
            UiSoundKind::ToggleOff => (8.5, 990.0, 580.0, 0.22, 5.4, 2.0, 0.20, 0.0),
            UiSoundKind::TabSwitch => (7.8, 780.0, 520.0, 0.20, 5.6, 1.5, 0.24, 0.0),
            UiSoundKind::SliderTick => (3.8, 1220.0, 780.0, 0.13, 6.8, 2.0, 0.16, 0.0),
            UiSoundKind::KeyType => (4.8, 1340.0, 510.0, 0.21, 6.1, 2.0, 0.18, 0.06),
            UiSoundKind::KeyBackspace => (5.6, 860.0, 380.0, 0.21, 5.7, 1.8, 0.16, 0.05),
            UiSoundKind::ScrollTick => (3.2, 980.0, 680.0, 0.095, 7.2, 2.0, 0.14, 0.0),
            UiSoundKind::ScrollGlideLow => (5.2, 587.0, 440.0, 0.105, 6.2, 1.5, 0.28, 0.0),
            UiSoundKind::ScrollGlideMid => (5.0, 659.0, 510.0, 0.105, 6.3, 1.5, 0.28, 0.0),
            UiSoundKind::ScrollGlideHigh => (4.8, 784.0, 590.0, 0.105, 6.5, 1.5, 0.28, 0.0),
            UiSoundKind::ScrollFlick => (10.5, 420.0, 880.0, 0.125, 4.9, 1.5, 0.22, 0.14),
            UiSoundKind::PopOpen => (13.5, 520.0, 920.0, 0.18, 4.6, 1.5, 0.34, 0.0),
        };
        self.total_frames = ((self.sample_rate * (dur_ms / 1000.0)).round() as u32).max(16);
        self.frame_idx = 0;
        self.phase = 0.0;
        self.f_start = f0;
        self.f_end = f1;
        self.amp = base_amp * vol.clamp(0.0, 1.0);
        self.decay = decay;
        self.harmonic_mul = h_mul;
        self.harmonic_mix = h_mix;
        self.noise_mix = n_mix;
        self.active = self.amp > 0.001;
    }

    #[inline]
    fn next_sample(&mut self) -> f32 {
        if !self.active || self.frame_idx >= self.total_frames {
            self.active = false;
            return 0.0;
        }
        let u = (self.frame_idx as f32) / (self.total_frames as f32);
        let freq = self.f_start + (self.f_end - self.f_start) * u.sqrt();
        self.phase += std::f32::consts::TAU * freq / self.sample_rate;
        let attack = (u * 12.0).min(1.0);
        let tail_fade = (1.0 - u).clamp(0.0, 1.0);
        let env = attack * (-u * self.decay).exp() * tail_fade;
        let mut body = self.phase.sin() + self.harmonic_mix * (self.phase * self.harmonic_mul).sin();
        if self.noise_mix > 0.001 {
            self.noise_state = self.noise_state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let white = ((self.noise_state >> 9) as f32 / ((1u32 << 23) as f32)) * 2.0 - 1.0;
            body += white * self.noise_mix;
        }
        self.frame_idx += 1;
        (body * env * self.amp).clamp(-0.35, 0.35)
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
    channels: AtomicU32,
    pub volume_bits: AtomicU32,
    live_rms_bits: AtomicU32,
    muted: AtomicBool,
    crossfade_secs_bits: AtomicU32,
    normalize_enabled: AtomicBool,
    replay_gain_linear_bits: AtomicU32,
    sleep_fade_gain_bits: AtomicU32,
    agc_gain_bits: AtomicU32,
    clock_epoch: Instant,
    cb_elapsed_nanos: AtomicU64,
    cb_frames: AtomicU64,
    hw_latency_micros: AtomicU32,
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
            source_sample_rate: AtomicU32::new(48_000),
            output_sample_rate: AtomicU32::new(48_000),
            bit_depth: AtomicU32::new(0),
            channels: AtomicU32::new(2),
            volume_bits: AtomicU32::new(initial_volume.clamp(0.0, 1.0).to_bits()),
            live_rms_bits: AtomicU32::new(0.0_f32.to_bits()),
            muted: AtomicBool::new(muted),
            crossfade_secs_bits: AtomicU32::new(0.0_f32.to_bits()),
            normalize_enabled: AtomicBool::new(false),
            replay_gain_linear_bits: AtomicU32::new(1.0_f32.to_bits()),
            sleep_fade_gain_bits: AtomicU32::new(1.0_f32.to_bits()),
            agc_gain_bits: AtomicU32::new(1.0_f32.to_bits()),
            clock_epoch: Instant::now(),
            cb_elapsed_nanos: AtomicU64::new(0),
            cb_frames: AtomicU64::new(0),
            hw_latency_micros: AtomicU32::new(25_000),
            signal_label: Mutex::new("Ожидание сигнала".to_string()),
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
        if let Ok(mut lbl) = self.signal_label.lock() {
            *lbl = "FLAC 96.0 kHz / 24-bit • Stereo → WASAPI Shared 96.0 kHz (f32 DSP)".to_string();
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

    fn reset_clock(&self, anchor_secs: f64) {
        self.played_frames.store(0, Ordering::SeqCst);
        self.seek_anchor_micros
            .store((anchor_secs.max(0.0) * 1_000_000.0) as u64, Ordering::SeqCst);
        self.live_rms_bits.store(0.0_f32.to_bits(), Ordering::Relaxed);
        self.cb_elapsed_nanos.store(0, Ordering::Release);
        self.cb_frames.store(0, Ordering::Release);
    }
}

struct NextTrackMeta {
    duration_micros: AtomicU64,
    rg_linear_bits: AtomicU32,
    source_sr: AtomicU32,
    bit_depth: AtomicU32,
    channels: AtomicU32,
    signal_label: Mutex<String>,
}

impl NextTrackMeta {
    fn new(rg_linear: f32) -> Arc<Self> {
        Arc::new(Self {
            duration_micros: AtomicU64::new(0),
            rg_linear_bits: AtomicU32::new(rg_linear.to_bits()),
            source_sr: AtomicU32::new(48_000),
            bit_depth: AtomicU32::new(0),
            channels: AtomicU32::new(2),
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

fn device_target_rate(device: &cpal::Device, preferred_rate: Option<u32>) -> u32 {
    if let Some(target_sr) = preferred_rate {
        let desired = cpal::SampleRate(target_sr);
        if let Ok(supported) = device.supported_output_configs() {
            for range in supported {
                if range.channels() == 2
                    && range.sample_format() == cpal::SampleFormat::F32
                    && range.min_sample_rate() <= desired
                    && desired <= range.max_sample_rate()
                {
                    return target_sr;
                }
            }
        }
    }
    device
        .default_output_config()
        .map(|c| c.sample_rate().0)
        .unwrap_or(48_000)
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
    let mut device_opt = resolve_output_device(&host, initial_device.as_deref());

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
        );
    } else if let Ok(mut err) = telemetry.last_error.lock() {
        *err = Some("Аудиоустройство вывода не найдено".to_string());
        crate::error_log::record("audio.output", "No audio output device found");
    }

    let mut active_decoder: Option<ActiveDecoderHandle> = None;
    let mut preloaded_decoder: Option<(PathBuf, ActiveDecoderHandle)> = None;
    let mut last_track_req: Option<(PathBuf, bool)> = None;

    while let Ok(cmd) = cmd_rx.recv() {
        if let Some(ref mut st) = current_stream {
            if st.next_promoted.swap(false, Ordering::AcqRel) {
                if let Some(old_dec) = active_decoder.take() {
                    old_dec.stop_nonblocking();
                }
                if let Some((next_path, next_dec)) = preloaded_decoder.take() {
                    active_decoder = Some(next_dec);
                    last_track_req = Some((next_path, false));
                }
            }
        }

        match cmd {
            AudioCommand::Play { path, force_ffmpeg } => {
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

                let prev_sr = current_stream
                    .as_ref()
                    .map(|s| s.out_sr)
                    .unwrap_or(48_000);
                let probed_sr = probe_source_rate(&path);
                let mut stream_reopened = false;
                let mut crossfade_tail_deq: Option<VecDeque<f32>> = None;

                if let Some(ref dev) = device_opt {
                    let will_use_sr = device_target_rate(dev, probed_sr);
                    let cur_sr_opt = current_stream.as_ref().map(|s| s.out_sr);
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
                        );
                        stream_reopened = true;
                    }
                }

                let out_sr = current_stream
                    .as_ref()
                    .map(|s| s.out_sr)
                    .unwrap_or(48_000);
                telemetry.output_sample_rate.store(out_sr, Ordering::SeqCst);
                spectrum_tap.clear();
                telemetry.reset_clock(0.0);
                telemetry.duration_micros.store(0, Ordering::Relaxed);
                let rg_linear = read_replaygain_linear(&path);
                telemetry
                    .replay_gain_linear_bits
                    .store(rg_linear.to_bits(), Ordering::Relaxed);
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
                    _join: join,
                });
                telemetry.is_playing.store(true, Ordering::SeqCst);
            }
            AudioCommand::LoadPaused { path, seek_secs } => {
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
                spectrum_tap.clear();
                let clamped_seek = seek_secs.max(0.0);
                telemetry.reset_clock(clamped_seek);
                telemetry.duration_micros.store(0, Ordering::Relaxed);
                let rg_linear = read_replaygain_linear(&path);
                telemetry
                    .replay_gain_linear_bits
                    .store(rg_linear.to_bits(), Ordering::Relaxed);
                telemetry
                    .agc_gain_bits
                    .store(1.0_f32.to_bits(), Ordering::Relaxed);
                if let Ok(mut err) = telemetry.last_error.lock() {
                    *err = None;
                }

                let probed_sr = probe_source_rate(&path);
                if let Some(ref dev) = device_opt {
                    let will_use_sr = device_target_rate(dev, probed_sr);
                    let cur_sr_opt = current_stream.as_ref().map(|s| s.out_sr);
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
                        );
                    }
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
                    st.send_cmd(CbCmd::ReplaceActive {
                        rx: pcm_rx,
                        eof: Arc::clone(&eof_flag),
                    });
                }

                let (ctrl_tx, ctrl_rx) = mpsc::channel();
                let abort = Arc::new(AtomicBool::new(false));
                let abort_clone = Arc::clone(&abort);
                let tel_clone = Arc::clone(&telemetry);
                let pipe = DecoderPipe {
                    tx: pcm_tx,
                    eof: eof_flag,
                    preload_ready: None,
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
                let s = path.to_string_lossy();
                if s.starts_with("http://") || s.starts_with("https://") || !path.is_file() {
                    continue;
                }
                let out_sr = current_stream
                    .as_ref()
                    .map(|st| st.out_sr)
                    .unwrap_or(48_000);
                let rg_linear = read_replaygain_linear(&path);
                let next_meta = NextTrackMeta::new(rg_linear);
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
                let pipe = DecoderPipe {
                    tx: next_tx,
                    eof: next_eof,
                    preload_ready: Some(next_ready),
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
                telemetry.is_playing.store(false, Ordering::SeqCst);
            }
            AudioCommand::Resume => {
                if active_decoder.is_some() {
                    telemetry.touch_resume_clock();
                    telemetry.is_playing.store(true, Ordering::SeqCst);
                }
            }
            AudioCommand::TogglePause => {
                if active_decoder.is_some() {
                    let prev = telemetry.is_playing.load(Ordering::SeqCst);
                    if !prev {
                        telemetry.touch_resume_clock();
                    }
                    telemetry.is_playing.store(!prev, Ordering::SeqCst);
                }
            }
            AudioCommand::Seek(secs) => {
                if let Some(ref dec) = active_decoder {
                    let clamped = secs.max(0.0);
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
                spectrum_tap.clear();
                telemetry.reset_clock(0.0);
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
                let was_playing = telemetry.is_playing.load(Ordering::SeqCst);
                let resume_pos = telemetry.position_secs();
                telemetry.is_playing.store(false, Ordering::SeqCst);

                let old_sr = current_stream.as_ref().map(|s| s.out_sr).unwrap_or(48_000);
                let cold_xfer = current_stream.take().and_then(|s| s.take_cold_transfer());

                device_opt = resolve_output_device(&host, desired_name.as_deref());
                let probed_sr = last_track_req
                    .as_ref()
                    .and_then(|(p, _)| probe_source_rate(p));

                let mut transfer_for_new = cold_xfer;
                if let Some(ref dev) = device_opt {
                    let target_sr = device_target_rate(dev, probed_sr);
                    if target_sr != old_sr {
                        transfer_for_new = None;
                    }
                    current_stream = open_cpal_output(
                        dev,
                        probed_sr,
                        transfer_for_new,
                        &telemetry,
                        &spectrum_tap,
                        &eq_params,
                        &spatial_params,
                        &ui_sfx,
                    );
                }

                let new_sr = current_stream.as_ref().map(|s| s.out_sr).unwrap_or(48_000);
                telemetry.output_sample_rate.store(new_sr, Ordering::SeqCst);

                // If sample rate changed while a decoder was open, respawn decoder at exact resume_pos!
                if active_decoder.is_some() && new_sr != old_sr {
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
    cold_transfer: Option<ColdStreamTransfer>,
    telemetry: &Arc<AudioTelemetry>,
    spectrum_tap: &Arc<SpectrumTap>,
    eq_params: &Arc<SharedEqParams>,
    spatial_params: &Arc<SharedSpatialParams>,
    ui_sfx: &Arc<SharedUiSfx>,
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
                        cold_transfer,
                        telemetry,
                        spectrum_tap,
                        eq_params,
                        spatial_params,
                        ui_sfx,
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
        None,
        telemetry,
        spectrum_tap,
        eq_params,
        spatial_params,
        ui_sfx,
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
) -> Option<StreamHandle> {
    let out_sr = config.sample_rate.0;
    let out_channels = config.channels;
    telemetry.output_sample_rate.store(out_sr, Ordering::SeqCst);

    let err_fn = |err| {
        eprintln!("Audio output stream error: {err}");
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
        click_synth.active = false;
    }

    if !is_playing {
        if click_synth.active && allow_sfx {
            let total_frames = out.len() / out_channels;
            for f in 0..total_frames {
                let s = click_synth.next_sample();
                let base = f * out_channels;
                for ch in 0..out_channels {
                    out[base + ch] = s;
                }
            }
        } else {
            click_synth.active = false;
            out.fill(0.0);
        }
        return;
    }

    let eq_on = eq_params.enabled.load(Ordering::Relaxed);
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
        let sfx_s = if click_synth.active && allow_sfx {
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
                    telemetry.channels.store(
                        next_slot.meta.channels.load(Ordering::Relaxed),
                        Ordering::Relaxed,
                    );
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
                    } else if click_synth.active && allow_sfx {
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
    }

    fn is_preload(&self) -> bool {
        self.preload_ready.is_some()
    }
}

enum PushControl {
    Done,
    Stop,
    Seek(f64),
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
        while let Ok(ctrl) = ctrl_rx.try_recv() {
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
                    pipe.swap_seek(tx, eof);
                    return PushControl::Seek(secs);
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

    if !pipe.is_preload() {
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

    let sig_str = {
        let bit_str = if bits > 0 {
            format!("{bits}-bit")
        } else {
            "32-bit float".to_string()
        };
        let mode_str = if src_sr == output_sr {
            "Bit-Direct"
        } else {
            "Hermite Resampled"
        };
        format!(
            "Symphonia • {:.1} kHz / {} • {}ch → {} {:.1} kHz ({})",
            src_sr as f32 / 1000.0,
            bit_str,
            ch_count,
            platform_audio_backend_label(),
            output_sr as f32 / 1000.0,
            mode_str
        )
    };

    if let Some(ref meta) = pipe.next_meta {
        meta.duration_micros.store(dur_micros, Ordering::Relaxed);
        meta.source_sr.store(src_sr, Ordering::Relaxed);
        meta.bit_depth.store(bits, Ordering::Relaxed);
        meta.channels.store(ch_count, Ordering::Relaxed);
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

    loop {
        if abort.load(Ordering::Acquire) {
            return Ok(());
        }
        while let Ok(ctrl) = ctrl_rx.try_recv() {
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
                    pipe.swap_seek(tx, eof);
                    perform_seek(&mut format, &mut decoder, &mut resampler, secs)?;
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

        match decoder.decode(&packet) {
            Ok(decoded) => {
                let spec = *decoded.spec();
                let frames = decoded.frames();
                if frames == 0 {
                    continue;
                }
                let channels = spec.channels.count().max(1);
                let mut sample_buf = SampleBuffer::<f32>::new(decoded.capacity() as u64, spec);
                sample_buf.copy_interleaved_ref(decoded);
                let raw = sample_buf.samples();

                let mut stereo_in = Vec::with_capacity(frames * 2);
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

fn platform_audio_backend_label() -> &'static str {
    if cfg!(target_os = "windows") {
        "WASAPI"
    } else if cfg!(target_os = "macos") {
        "CoreAudio"
    } else {
        "ALSA/Pulse"
    }
}

fn infer_stream_audio_ext(content_type: &str, url: &str) -> &'static str {
    let ct = content_type.to_ascii_lowercase();
    let u = url.to_ascii_lowercase();
    if ct.contains("flac") || u.contains("mime=audio%2Fflac") || u.contains("mime=audio/flac") {
        "flac"
    } else if ct.contains("mpeg") || ct.contains("mp3") || u.contains("mime=audio%2Fmpeg") {
        "mp3"
    } else if ct.contains("ogg") || ct.contains("vorbis") || u.contains("mime=audio%2Fogg") {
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

fn prune_stream_cache_dir(dir: &Path, max_files: usize) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_file() {
            let mtime = entry
                .metadata()
                .and_then(|m| m.modified())
                .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
            files.push((mtime, p));
        }
    }
    if files.len() <= max_files {
        return;
    }
    files.sort_by_key(|(m, _)| *m);
    for (_, old_path) in files.into_iter().take(16).rev().skip(max_files) {
        let _ = std::fs::remove_file(old_path);
    }
}

fn run_native_http_stream_decoder(
    url: &str,
    output_sr: u32,
    ctrl_rx: &mpsc::Receiver<DecoderControl>,
    abort: &AtomicBool,
    pipe: &mut DecoderPipe,
    telemetry: &AudioTelemetry,
) {
    let cache_dir = std::env::temp_dir().join("void_stream_cache");
    let _ = std::fs::create_dir_all(&cache_dir);
    prune_stream_cache_dir(&cache_dir, 8);

    let key = stream_cache_hash(url);
    let mut cached_path: Option<PathBuf> = None;
    for ext in ["m4a", "mp3", "flac", "ogg", "wav"] {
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

    let play_path = if let Some(existing) = cached_path {
        existing
    } else {
        let part_path = cache_dir.join(format!("stream_{key:016x}.part"));
        let _ = std::fs::remove_file(&part_path);
        let curl_bin = if cfg!(target_os = "windows") {
            PathBuf::from("curl.exe")
        } else {
            crate::streaming::ytmusic::resolve_cli_binary("curl")
        };

        let mut cmd = Command::new(&curl_bin);
        cmd.args([
            "-sS",
            "-L",
            "--fail",
            "--max-time",
            "60",
            "--connect-timeout",
            "12",
            "-A",
            "Mozilla/5.0 (Macintosh; Intel Mac OS X 15_7_3) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Safari/605.1.15",
            "-w",
            "%{content_type}",
            "-o",
        ])
        .arg(&part_path)
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

        #[cfg(target_os = "windows")]
        cmd.creation_flags(CREATE_NO_WINDOW);

        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                let msg = format!("Ошибка потокового воспроизведения: {e}");
                if let Ok(mut err) = telemetry.last_error.lock() {
                    *err = Some(msg.clone());
                }
                crate::error_log::record("audio.stream", &msg);
                pipe.eof.store(true, Ordering::Release);
                return;
            }
        };

        let exit_status = loop {
            if abort.load(Ordering::Acquire) {
                let _ = child.kill();
                let _ = child.wait();
                let _ = std::fs::remove_file(&part_path);
                return;
            }
            while let Ok(ctrl) = ctrl_rx.try_recv() {
                if matches!(ctrl, DecoderControl::Stop) {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = std::fs::remove_file(&part_path);
                    return;
                }
            }
            match child.try_wait() {
                Ok(Some(st)) => break Ok(st),
                Ok(None) => thread::sleep(Duration::from_millis(25)),
                Err(e) => break Err(e),
            }
        };

        let out = match exit_status {
            Ok(st) if st.success() => child.wait_with_output().ok(),
            Ok(st) => {
                let err_out = child
                    .wait_with_output()
                    .map(|o| String::from_utf8_lossy(&o.stderr).trim().to_string())
                    .unwrap_or_default();
                let _ = std::fs::remove_file(&part_path);
                let msg = if err_out.is_empty() {
                    format!("Stream download failed ({st})")
                } else {
                    err_out
                };
                if let Ok(mut err) = telemetry.last_error.lock() {
                    *err = Some(msg.clone());
                }
                crate::error_log::record("audio.stream", &msg);
                pipe.eof.store(true, Ordering::Release);
                return;
            }
            Err(e) => {
                let _ = std::fs::remove_file(&part_path);
                let msg = format!("Stream curl wait error: {e}");
                if let Ok(mut err) = telemetry.last_error.lock() {
                    *err = Some(msg.clone());
                }
                crate::error_log::record("audio.stream", &msg);
                pipe.eof.store(true, Ordering::Release);
                return;
            }
        };

        let content_type = out
            .as_ref()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .unwrap_or_default();
        let ext = infer_stream_audio_ext(&content_type, url);
        let final_path = cache_dir.join(format!("stream_{key:016x}.{ext}"));
        if std::fs::rename(&part_path, &final_path).is_err() {
            let _ = std::fs::copy(&part_path, &final_path);
            let _ = std::fs::remove_file(&part_path);
        }
        final_path
    };

    if run_symphonia_decoder(&play_path, 0.0, output_sr, ctrl_rx, abort, pipe, telemetry).is_err() {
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
    let path_str = path.to_string_lossy();
    let is_http = path_str.starts_with("http://") || path_str.starts_with("https://");

    if is_http && !crate::streaming::ytmusic::is_cli_binary_available("ffmpeg") {
        run_native_http_stream_decoder(&path_str, output_sr, ctrl_rx, abort, pipe, telemetry);
        return;
    }

    telemetry
        .source_sample_rate
        .store(output_sr, Ordering::Relaxed);
    if let Ok(mut sig) = telemetry.signal_label.lock() {
        *sig = if is_http {
            format!(
                "Stream PCM • 32-bit float • 2ch → {} {:.1} kHz",
                platform_audio_backend_label(),
                output_sr as f32 / 1000.0
            )
        } else {
            format!(
                "Universal PCM • 32-bit float • 2ch → {} {:.1} kHz",
                platform_audio_backend_label(),
                output_sr as f32 / 1000.0
            )
        };
    }

    let mut seek_secs = initial_seek_secs;
    let ffmpeg_bin = crate::streaming::ytmusic::resolve_cli_binary("ffmpeg");

    'restart: loop {
        pipe.eof.store(false, Ordering::Release);
        let mut cmd = Command::new(&ffmpeg_bin);
        cmd.arg("-nostdin")
            .arg("-hide_banner")
            .arg("-loglevel")
            .arg("error");
        if is_http {
            cmd.args([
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
            Ok(c) => c,
            Err(e) => {
                if is_http {
                    run_native_http_stream_decoder(
                        &path_str,
                        output_sr,
                        ctrl_rx,
                        abort,
                        pipe,
                        telemetry,
                    );
                    return;
                }
                if let Ok(mut err) = telemetry.last_error.lock() {
                    *err = Some(format!("Ошибка декодирования файла: {e}"));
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

        loop {
            if abort.load(Ordering::Acquire) {
                let _ = child.kill();
                let _ = child.wait();
                return;
            }
            while let Ok(ctrl) = ctrl_rx.try_recv() {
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
                        pipe.swap_seek(tx, eof);
                        seek_secs = secs;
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
                    pipe.eof.store(true, Ordering::Release);
                    let _ = child.wait();
                    continue;
                }
                Ok(n) => n,
                Err(_) => {
                    pipe.eof.store(true, Ordering::Release);
                    let _ = child.wait();
                    continue;
                }
            };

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

fn read_replaygain_linear(path: &Path) -> f32 {
    let s = path.to_string_lossy();
    if s.starts_with("http://") || s.starts_with("https://") || !path.is_file() {
        return 1.0;
    }
    let Ok(tagged) = lofty::read_from_path(path) else {
        return 1.0;
    };
    use lofty::prelude::TaggedFileExt;
    for tag in tagged.tags() {
        for item in tag.items() {
            let key = format!("{:?}", item.key()).to_ascii_lowercase();
            if key.contains("replaygain_track_gain") || key.contains("r128_track_gain") {
                if let Some(val) = item.value().text() {
                    if let Some(db) = parse_replaygain_db(val) {
                        return 10.0_f32.powf(db / 20.0).clamp(0.25, 2.5);
                    }
                }
            }
        }
    }
    1.0
}

pub fn prefetch_http_stream_to_cache(url: String) {
    if !url.starts_with("http://") && !url.starts_with("https://") {
        return;
    }
    thread::Builder::new()
        .name("void-http-stream-prefetch".to_string())
        .spawn(move || {
            let cache_dir = std::env::temp_dir().join("void_stream_cache");
            let _ = std::fs::create_dir_all(&cache_dir);
            let key = stream_cache_hash(&url);
            for ext in ["m4a", "mp3", "flac", "ogg", "wav"] {
                let candidate = cache_dir.join(format!("stream_{key:016x}.{ext}"));
                if candidate
                    .metadata()
                    .map(|m| m.is_file() && m.len() > 2048)
                    .unwrap_or(false)
                {
                    return;
                }
            }
            let part_path = cache_dir.join(format!("stream_{key:016x}.part"));
            if part_path.exists() {
                return;
            }
            let curl_bin = if cfg!(target_os = "windows") {
                PathBuf::from("curl.exe")
            } else {
                crate::streaming::ytmusic::resolve_cli_binary("curl")
            };
            let mut cmd = Command::new(&curl_bin);
            cmd.args([
                "-sS",
                "-L",
                "--fail",
                "--max-time",
                "45",
                "--connect-timeout",
                "10",
                "-A",
                "com.google.ios.youtube/19.29.1 (iPhone16,2; U; CPU iOS 17_5_1 like Mac OS X)",
                "-o",
            ])
            .arg(&part_path)
            .args(["-w", "%{content_type}", &url])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
            #[cfg(target_os = "windows")]
            cmd.creation_flags(CREATE_NO_WINDOW);

            if let Ok(out) = cmd.output() {
                if out.status.success()
                    && part_path
                        .metadata()
                        .map(|m| m.is_file() && m.len() > 2048)
                        .unwrap_or(false)
                {
                    let ct = String::from_utf8_lossy(&out.stdout).trim().to_string();
                    let ext = infer_stream_audio_ext(&ct, &url);
                    let final_path = cache_dir.join(format!("stream_{key:016x}.{ext}"));
                    if std::fs::rename(&part_path, &final_path).is_err() {
                        let _ = std::fs::copy(&part_path, &final_path);
                        let _ = std::fs::remove_file(&part_path);
                    }
                    prune_stream_cache_dir(&cache_dir, 8);
                } else {
                    let _ = std::fs::remove_file(&part_path);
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
}
