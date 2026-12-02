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
}

impl UiSoundKind {
    fn from_u8(v: u8) -> Option<Self> {
        match v {
            1 => Some(UiSoundKind::SoftTap),
            2 => Some(UiSoundKind::ToggleOn),
            3 => Some(UiSoundKind::ToggleOff),
            4 => Some(UiSoundKind::TabSwitch),
            5 => Some(UiSoundKind::SliderTick),
            6 => Some(UiSoundKind::KeyType),
            7 => Some(UiSoundKind::KeyBackspace),
            8 => Some(UiSoundKind::ScrollTick),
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
        }
    }

    fn trigger(&mut self, kind: UiSoundKind, vol: f32) {
        let (dur_ms, f0, f1, base_amp, decay) = match kind {
            UiSoundKind::SoftTap => (6.8, 960.0, 490.0, 0.22, 5.8),
            UiSoundKind::ToggleOn => (8.5, 680.0, 1060.0, 0.24, 5.2),
            UiSoundKind::ToggleOff => (8.5, 990.0, 580.0, 0.22, 5.4),
            UiSoundKind::TabSwitch => (7.4, 780.0, 520.0, 0.20, 5.6),
            UiSoundKind::SliderTick => (3.8, 1220.0, 780.0, 0.13, 6.8),
            UiSoundKind::KeyType => (4.8, 1340.0, 510.0, 0.21, 6.1),
            UiSoundKind::KeyBackspace => (5.6, 860.0, 380.0, 0.21, 5.7),
            UiSoundKind::ScrollTick => (2.9, 1080.0, 740.0, 0.10, 7.4),
        };
        self.total_frames = ((self.sample_rate * (dur_ms / 1000.0)).round() as u32).max(16);
        self.frame_idx = 0;
        self.phase = 0.0;
        self.f_start = f0;
        self.f_end = f1;
        self.amp = base_amp * vol.clamp(0.0, 1.0);
        self.decay = decay;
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
        // Zero-click smooth window: quick raised-sine attack * exponential damping * smooth tail fade
        let attack = (u * 12.0).min(1.0);
        let tail_fade = (1.0 - u).clamp(0.0, 1.0);
        let env = attack * (-u * self.decay).exp() * tail_fade;
        let body = self.phase.sin() + 0.22 * (self.phase * 2.0).sin();
        self.frame_idx += 1;
        body * env * self.amp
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

struct ClockSyncState {
    last_cb_instant: Option<Instant>,
    last_cb_frames: u64,
    hw_latency_secs: f64,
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
    volume_bits: AtomicU32,
    live_rms_bits: AtomicU32,
    muted: AtomicBool,
    crossfade_secs_bits: AtomicU32,
    normalize_enabled: AtomicBool,
    replay_gain_linear_bits: AtomicU32,
    sleep_fade_gain_bits: AtomicU32,
    agc_gain_bits: AtomicU32,
    clock_sync: Mutex<ClockSyncState>,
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
            clock_sync: Mutex::new(ClockSyncState {
                last_cb_instant: None,
                last_cb_frames: 0,
                hw_latency_secs: 0.025,
            }),
            signal_label: Mutex::new("Ожидание сигнала".to_string()),
            last_error: Mutex::new(None),
        })
    }

    pub fn is_playing(&self) -> bool {
        self.is_playing.load(Ordering::Relaxed)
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

    /// Sub-millisecond hardware-latency-compensated playback clock for exact LRC & Video sync.
    pub fn position_secs(&self) -> f64 {
        let anchor = self.seek_anchor_micros.load(Ordering::Relaxed) as f64 / 1_000_000.0;
        let out_sr = self.output_sample_rate.load(Ordering::Relaxed).max(1) as f64;
        let playing = self.is_playing.load(Ordering::Relaxed);

        if let Ok(sync) = self.clock_sync.try_lock() {
            if sync.last_cb_frames == 0 {
                return anchor;
            }
            let base_secs = sync.last_cb_frames as f64 / out_sr;
            let interp = if playing {
                sync.last_cb_instant
                    .map(|t| t.elapsed().as_secs_f64().min(0.12))
                    .unwrap_or(0.0)
            } else {
                0.0
            };
            let audible = (base_secs + interp - sync.hw_latency_secs).max(0.0);
            return anchor + audible;
        }

        let frames = self.played_frames.load(Ordering::Relaxed) as f64;
        anchor + (frames / out_sr - 0.025).max(0.0)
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
        if let Ok(mut sync) = self.clock_sync.lock() {
            sync.last_cb_instant = None;
            sync.last_cb_frames = 0;
        }
    }
}

struct SharedPcmQueue {
    samples: Mutex<VecDeque<f32>>,
    fade_out_tail: Mutex<VecDeque<f32>>,
    fade_in_total_frames: AtomicU64,
    fade_in_done_frames: AtomicU64,
    decoder_eof: AtomicBool,
    next_samples: Mutex<VecDeque<f32>>,
    next_ready: AtomicBool,
    next_eof: AtomicBool,
    next_promoted: AtomicBool,
    next_target_active: AtomicBool,
    next_duration_micros: AtomicU64,
    next_rg_linear_bits: AtomicU32,
    next_source_sr: AtomicU32,
    next_bit_depth: AtomicU32,
    next_channels: AtomicU32,
    next_signal_label: Mutex<String>,
}

impl SharedPcmQueue {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            samples: Mutex::new(VecDeque::with_capacity(48_000 * 4)),
            fade_out_tail: Mutex::new(VecDeque::new()),
            fade_in_total_frames: AtomicU64::new(0),
            fade_in_done_frames: AtomicU64::new(0),
            decoder_eof: AtomicBool::new(false),
            next_samples: Mutex::new(VecDeque::with_capacity(48_000 * 4)),
            next_ready: AtomicBool::new(false),
            next_eof: AtomicBool::new(false),
            next_promoted: AtomicBool::new(false),
            next_target_active: AtomicBool::new(false),
            next_duration_micros: AtomicU64::new(0),
            next_rg_linear_bits: AtomicU32::new(1.0_f32.to_bits()),
            next_source_sr: AtomicU32::new(48_000),
            next_bit_depth: AtomicU32::new(0),
            next_channels: AtomicU32::new(2),
            next_signal_label: Mutex::new(String::new()),
        })
    }

    fn clear_next(&self) {
        self.next_ready.store(false, Ordering::Release);
        self.next_eof.store(false, Ordering::Release);
        self.next_promoted.store(false, Ordering::Release);
        self.next_target_active.store(false, Ordering::Release);
        self.next_duration_micros.store(0, Ordering::Release);
        if let Ok(mut nq) = self.next_samples.lock() {
            nq.clear();
        }
    }

    fn clear(&self) {
        self.decoder_eof.store(false, Ordering::Release);
        if let Ok(mut q) = self.samples.lock() {
            q.clear();
        }
    }

    fn clear_fade(&self) {
        self.fade_in_total_frames.store(0, Ordering::Release);
        self.fade_in_done_frames.store(0, Ordering::Release);
        if let Ok(mut tail) = self.fade_out_tail.lock() {
            tail.clear();
        }
    }

    fn buffered_samples(&self) -> usize {
        self.samples.lock().map(|q| q.len()).unwrap_or(0)
    }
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
    Seek(f64),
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

fn run_audio_supervisor(
    cmd_rx: mpsc::Receiver<AudioCommand>,
    telemetry: Arc<AudioTelemetry>,
    spectrum_tap: Arc<SpectrumTap>,
    eq_params: Arc<SharedEqParams>,
    spatial_params: Arc<SharedSpatialParams>,
    ui_sfx: Arc<SharedUiSfx>,
    initial_device: Option<String>,
) {
    let pcm_queue = SharedPcmQueue::new();
    let host = cpal::default_host();
    let mut device_opt = resolve_output_device(&host, initial_device.as_deref());

    let mut current_stream: Option<(cpal::Stream, u32, u16)> = None;
    if let Some(ref dev) = device_opt {
        current_stream = open_cpal_output(
            dev,
            None,
            &pcm_queue,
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
        if pcm_queue.next_promoted.swap(false, Ordering::AcqRel) {
            if let Some(old_dec) = active_decoder.take() {
                old_dec.stop_nonblocking();
            }
            if let Some((next_path, next_dec)) = preloaded_decoder.take() {
                active_decoder = Some(next_dec);
                last_track_req = Some((next_path, false));
            }
        }
        match cmd {
            AudioCommand::Play { path, force_ffmpeg } => {
                if let Some((_, pre)) = preloaded_decoder.take() {
                    pre.stop_nonblocking();
                }
                pcm_queue.clear_next();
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
                    .map(|(_, sr, _)| *sr)
                    .unwrap_or(48_000);
                if was_playing && crossfade_secs > 0.05 {
                    let max_tail_samples = ((crossfade_secs * prev_sr as f32) as usize) * 2;
                    let mut extracted = VecDeque::new();
                    if let Ok(mut q) = pcm_queue.samples.lock() {
                        let take_n = q.len().min(max_tail_samples);
                        for _ in 0..take_n {
                            if let Some(s) = q.pop_front() {
                                extracted.push_back(s);
                            }
                        }
                    }
                    let tail_frames = (extracted.len() / 2) as u64;
                    if tail_frames > 64 {
                        if let Ok(mut tail) = pcm_queue.fade_out_tail.lock() {
                            *tail = extracted;
                        }
                        pcm_queue
                            .fade_in_total_frames
                            .store(tail_frames, Ordering::Release);
                        pcm_queue.fade_in_done_frames.store(0, Ordering::Release);
                    } else {
                        pcm_queue.clear_fade();
                    }
                } else {
                    pcm_queue.clear_fade();
                }

                pcm_queue.clear();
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

                // Only reopen WASAPI stream if not open yet OR device genuinely supports switching to a new sample rate!
                let probed_sr = probe_source_rate(&path);
                if let Some(ref dev) = device_opt {
                    let will_use_sr = device_target_rate(dev, probed_sr);
                    let cur_sr_opt = current_stream.as_ref().map(|(_, sr, _)| *sr);
                    if current_stream.is_none() || cur_sr_opt != Some(will_use_sr) {
                        drop(current_stream.take());
                        current_stream = open_cpal_output(
                            dev,
                            probed_sr,
                            &pcm_queue,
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
                    .map(|(_, sr, _)| *sr)
                    .unwrap_or(48_000);
                telemetry.output_sample_rate.store(out_sr, Ordering::SeqCst);
                last_track_req = Some((path.clone(), force_ffmpeg));

                let (ctrl_tx, ctrl_rx) = mpsc::channel();
                let abort = Arc::new(AtomicBool::new(false));
                let abort_clone = Arc::clone(&abort);
                let q_clone = Arc::clone(&pcm_queue);
                let tel_clone = Arc::clone(&telemetry);
                let join = thread::Builder::new()
                    .name("void-hifi-decoder".to_string())
                    .spawn(move || {
                        run_decoder_worker(
                            path,
                            force_ffmpeg,
                            0.0,
                            false,
                            out_sr,
                            ctrl_rx,
                            abort_clone,
                            q_clone,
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
                pcm_queue.clear_next();
                telemetry.gapless_advanced.store(false, Ordering::Release);
                telemetry.is_playing.store(false, Ordering::SeqCst);
                telemetry.is_finished.store(false, Ordering::SeqCst);
                if let Some(dec) = active_decoder.take() {
                    dec.stop_nonblocking();
                }
                pcm_queue.clear_fade();
                pcm_queue.clear();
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
                    let cur_sr_opt = current_stream.as_ref().map(|(_, sr, _)| *sr);
                    if current_stream.is_none() || cur_sr_opt != Some(will_use_sr) {
                        drop(current_stream.take());
                        current_stream = open_cpal_output(
                            dev,
                            probed_sr,
                            &pcm_queue,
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
                    .map(|(_, sr, _)| *sr)
                    .unwrap_or(48_000);
                telemetry.output_sample_rate.store(out_sr, Ordering::SeqCst);
                last_track_req = Some((path.clone(), false));

                let (ctrl_tx, ctrl_rx) = mpsc::channel();
                let abort = Arc::new(AtomicBool::new(false));
                let abort_clone = Arc::clone(&abort);
                let q_clone = Arc::clone(&pcm_queue);
                let tel_clone = Arc::clone(&telemetry);
                let join = thread::Builder::new()
                    .name("void-hifi-decoder".to_string())
                    .spawn(move || {
                        run_decoder_worker(
                            path,
                            false,
                            clamped_seek,
                            false,
                            out_sr,
                            ctrl_rx,
                            abort_clone,
                            q_clone,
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
                pcm_queue.clear_next();
                let s = path.to_string_lossy();
                if s.starts_with("http://") || s.starts_with("https://") || !path.is_file() {
                    continue;
                }
                let out_sr = current_stream
                    .as_ref()
                    .map(|(_, sr, _)| *sr)
                    .unwrap_or(48_000);
                let rg_linear = read_replaygain_linear(&path);
                pcm_queue
                    .next_rg_linear_bits
                    .store(rg_linear.to_bits(), Ordering::Release);
                pcm_queue.next_target_active.store(true, Ordering::Release);

                let (ctrl_tx, ctrl_rx) = mpsc::channel();
                let abort = Arc::new(AtomicBool::new(false));
                let abort_clone = Arc::clone(&abort);
                let q_clone = Arc::clone(&pcm_queue);
                let tel_clone = Arc::clone(&telemetry);
                let path_clone = path.clone();
                let join = thread::Builder::new()
                    .name("void-gapless-preload".to_string())
                    .spawn(move || {
                        run_decoder_worker(
                            path_clone,
                            false,
                            0.0,
                            true,
                            out_sr,
                            ctrl_rx,
                            abort_clone,
                            q_clone,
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
                pcm_queue.clear_next();
            }
            AudioCommand::Pause => {
                telemetry.is_playing.store(false, Ordering::SeqCst);
            }
            AudioCommand::Resume => {
                if active_decoder.is_some() {
                    if let Ok(mut sync) = telemetry.clock_sync.lock() {
                        sync.last_cb_instant = Some(Instant::now());
                    }
                    telemetry.is_playing.store(true, Ordering::SeqCst);
                }
            }
            AudioCommand::TogglePause => {
                if active_decoder.is_some() {
                    let prev = telemetry.is_playing.load(Ordering::SeqCst);
                    if !prev {
                        if let Ok(mut sync) = telemetry.clock_sync.lock() {
                            sync.last_cb_instant = Some(Instant::now());
                        }
                    }
                    telemetry.is_playing.store(!prev, Ordering::SeqCst);
                }
            }
            AudioCommand::Seek(secs) => {
                if let Some(ref dec) = active_decoder {
                    let clamped = secs.max(0.0);
                    let was_playing = telemetry.is_playing.load(Ordering::SeqCst);
                    telemetry.is_playing.store(false, Ordering::SeqCst);
                    pcm_queue.clear();
                    spectrum_tap.clear();
                    telemetry.reset_clock(clamped);
                    let _ = dec.ctrl_tx.send(DecoderControl::Seek(clamped));
                    telemetry.is_playing.store(was_playing, Ordering::SeqCst);
                }
            }
            AudioCommand::Stop => {
                if let Some((_, pre)) = preloaded_decoder.take() {
                    pre.stop_nonblocking();
                }
                pcm_queue.clear_next();
                telemetry.gapless_advanced.store(false, Ordering::Release);
                telemetry.is_playing.store(false, Ordering::SeqCst);
                telemetry.is_finished.store(false, Ordering::SeqCst);
                if let Some(dec) = active_decoder.take() {
                    dec.stop_nonblocking();
                }
                pcm_queue.clear();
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

                let old_sr = current_stream.as_ref().map(|(_, sr, _)| *sr).unwrap_or(48_000);
                drop(current_stream.take());

                device_opt = resolve_output_device(&host, desired_name.as_deref());
                let probed_sr = last_track_req
                    .as_ref()
                    .and_then(|(p, _)| probe_source_rate(p));

                if let Some(ref dev) = device_opt {
                    current_stream = open_cpal_output(
                        dev,
                        probed_sr,
                        &pcm_queue,
                        &telemetry,
                        &spectrum_tap,
                        &eq_params,
                        &spatial_params,
                        &ui_sfx,
                    );
                }

                let new_sr = current_stream.as_ref().map(|(_, sr, _)| *sr).unwrap_or(48_000);
                telemetry.output_sample_rate.store(new_sr, Ordering::SeqCst);

                // If sample rate changed while a decoder was open, respawn decoder at exact resume_pos!
                if active_decoder.is_some() && new_sr != old_sr {
                    if let Some((ref track_p, force_ff)) = last_track_req {
                        if let Some(dec) = active_decoder.take() {
                            dec.stop_nonblocking();
                        }
                        pcm_queue.clear();
                        telemetry.reset_clock(resume_pos);
                        let (ctrl_tx, ctrl_rx) = mpsc::channel();
                        let _ = ctrl_tx.send(DecoderControl::Seek(resume_pos));
                        let abort = Arc::new(AtomicBool::new(false));
                        let abort_clone = Arc::clone(&abort);
                        let p_clone = track_p.clone();
                        let q_clone = Arc::clone(&pcm_queue);
                        let tel_clone = Arc::clone(&telemetry);
                        let join = thread::Builder::new()
                            .name("void-hifi-decoder".to_string())
                            .spawn(move || {
                                run_decoder_worker(
                                    p_clone,
                                    force_ff,
                                    0.0,
                                    false,
                                    new_sr,
                                    ctrl_rx,
                                    abort_clone,
                                    q_clone,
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
                    if let Ok(mut sync) = telemetry.clock_sync.lock() {
                        sync.last_cb_instant = Some(Instant::now());
                    }
                    telemetry.is_playing.store(true, Ordering::SeqCst);
                }
            }
        }
    }

    if let Some(dec) = active_decoder.take() {
        dec.stop_nonblocking();
    }
}

#[allow(clippy::too_many_arguments)]
fn open_cpal_output(
    device: &cpal::Device,
    preferred_rate: Option<u32>,
    pcm_queue: &Arc<SharedPcmQueue>,
    telemetry: &Arc<AudioTelemetry>,
    spectrum_tap: &Arc<SpectrumTap>,
    eq_params: &Arc<SharedEqParams>,
    spatial_params: &Arc<SharedSpatialParams>,
    ui_sfx: &Arc<SharedUiSfx>,
) -> Option<(cpal::Stream, u32, u16)> {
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
                        pcm_queue,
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
        pcm_queue,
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
    pcm_queue: &Arc<SharedPcmQueue>,
    telemetry: &Arc<AudioTelemetry>,
    spectrum_tap: &Arc<SpectrumTap>,
    eq_params: &Arc<SharedEqParams>,
    spatial_params: &Arc<SharedSpatialParams>,
    ui_sfx: &Arc<SharedUiSfx>,
) -> Option<(cpal::Stream, u32, u16)> {
    let out_sr = config.sample_rate.0;
    let out_channels = config.channels;
    telemetry.output_sample_rate.store(out_sr, Ordering::SeqCst);

    let err_fn = |err| {
        eprintln!("Audio output stream error: {err}");
    };

    let q = Arc::clone(pcm_queue);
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
                        &q,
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
                            &q,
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
                            &q,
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
    Some((stream, out_sr, out_channels))
}

#[allow(clippy::too_many_arguments)]
fn fill_audio_buffer_f32(
    out: &mut [f32],
    out_channels: usize,
    out_sr: u32,
    hw_latency_secs: f64,
    pcm_queue: &SharedPcmQueue,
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
    let sleep_gain = f32::from_bits(telemetry.sleep_fade_gain_bits.load(Ordering::Relaxed)).clamp(0.0, 1.0);
    let norm_on = telemetry.normalize_enabled.load(Ordering::Relaxed);
    let rg_gain = f32::from_bits(telemetry.replay_gain_linear_bits.load(Ordering::Relaxed)).clamp(0.25, 2.5);
    let mut agc_gain = f32::from_bits(telemetry.agc_gain_bits.load(Ordering::Relaxed)).clamp(0.5, 1.8);
    let gain = base_gain * sleep_gain * if norm_on { rg_gain * agc_gain } else { 1.0 };
    let viz_gain = if muted { 0.0 } else { 0.35 + 0.65 * raw_vol };

    let total_frames = out.len() / out_channels;
    let mut consumed_frames = 0_u64;
    let mut sum_sq = 0.0_f32;
    mono_tap_buf.clear();
    if mono_tap_buf.capacity() < total_frames {
        mono_tap_buf.reserve(total_frames - mono_tap_buf.capacity());
    }

    let fade_total = pcm_queue.fade_in_total_frames.load(Ordering::Acquire);
    let mut fade_done = pcm_queue.fade_in_done_frames.load(Ordering::Acquire);
    let mut fade_tail_guard = if fade_total > 0 {
        pcm_queue.fade_out_tail.try_lock().ok()
    } else {
        None
    };

    if let Ok(mut q) = pcm_queue.samples.try_lock() {
        for frame_idx in 0..total_frames {
            let base = frame_idx * out_channels;
            let sfx_s = if click_synth.active && allow_sfx {
                click_synth.next_sample()
            } else {
                0.0
            };
            if q.len() >= 2 {
                let raw_l = q.pop_front().unwrap_or(0.0);
                let raw_r = q.pop_front().unwrap_or(0.0);
                let (eq_l, eq_r) = if eq_on {
                    dsp_eq.process_frame(raw_l, raw_r)
                } else {
                    (raw_l, raw_r)
                };
                let (mut l, mut r) = spatial_dsp.process_frame(eq_l, eq_r, acoustic_mode);

                if let Some(ref mut tail) = fade_tail_guard {
                    if fade_total > 0 && tail.len() >= 2 {
                        let t = (fade_done as f32 / fade_total as f32).clamp(0.0, 1.0);
                        let tail_l = tail.pop_front().unwrap_or(0.0);
                        let tail_r = tail.pop_front().unwrap_or(0.0);
                        l = l * t + tail_l * (1.0 - t);
                        r = r * t + tail_r * (1.0 - t);
                        fade_done = fade_done.saturating_add(1);
                    }
                }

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
            } else {
                for ch in 0..out_channels {
                    out[base + ch] = if ch < 2 { sfx_s } else { 0.0 };
                }
                if pcm_queue.decoder_eof.load(Ordering::Acquire) && q.is_empty() {
                    let promoted = pcm_queue.next_ready.load(Ordering::Acquire)
                        && pcm_queue
                            .next_samples
                            .try_lock()
                            .map(|mut nq| {
                                if nq.len() >= 2 {
                                    std::mem::swap(&mut *q, &mut *nq);
                                    true
                                } else {
                                    false
                                }
                            })
                            .unwrap_or(false);
                    if promoted {
                        pcm_queue.decoder_eof.store(
                            pcm_queue.next_eof.swap(false, Ordering::AcqRel),
                            Ordering::Release,
                        );
                        pcm_queue.next_ready.store(false, Ordering::Release);
                        pcm_queue.next_target_active.store(false, Ordering::Release);
                        pcm_queue.next_promoted.store(true, Ordering::Release);
                        telemetry.reset_clock(0.0);
                        telemetry.duration_micros.store(
                            pcm_queue.next_duration_micros.load(Ordering::Relaxed),
                            Ordering::Relaxed,
                        );
                        telemetry.replay_gain_linear_bits.store(
                            pcm_queue.next_rg_linear_bits.load(Ordering::Relaxed),
                            Ordering::Relaxed,
                        );
                        telemetry
                            .agc_gain_bits
                            .store(1.0_f32.to_bits(), Ordering::Relaxed);
                        telemetry.source_sample_rate.store(
                            pcm_queue.next_source_sr.load(Ordering::Relaxed),
                            Ordering::Relaxed,
                        );
                        telemetry.bit_depth.store(
                            pcm_queue.next_bit_depth.load(Ordering::Relaxed),
                            Ordering::Relaxed,
                        );
                        telemetry.channels.store(
                            pcm_queue.next_channels.load(Ordering::Relaxed),
                            Ordering::Relaxed,
                        );
                        if let (Ok(mut sig), Ok(nsig)) = (
                            telemetry.signal_label.try_lock(),
                            pcm_queue.next_signal_label.try_lock(),
                        ) {
                            *sig = nsig.clone();
                        }
                        telemetry.gapless_advanced.store(true, Ordering::Release);
                        continue;
                    }
                    telemetry.is_playing.store(false, Ordering::Release);
                    telemetry.is_finished.store(true, Ordering::Release);
                    break;
                }
            }
        }
        if fade_total > 0 {
            pcm_queue.fade_in_done_frames.store(fade_done, Ordering::Release);
            if fade_done >= fade_total
                || fade_tail_guard.as_ref().is_some_and(|t| t.len() < 2)
            {
                pcm_queue.fade_in_total_frames.store(0, Ordering::Release);
                if let Some(ref mut t) = fade_tail_guard {
                    t.clear();
                }
            }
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
    } else {
        out.fill(0.0);
    }

    if consumed_frames > 0 {
        let new_total = telemetry
            .played_frames
            .fetch_add(consumed_frames, Ordering::Relaxed)
            + consumed_frames;
        let rms = (sum_sq / consumed_frames as f32).sqrt().clamp(0.0, 1.0);
        telemetry.live_rms_bits.store(rms.to_bits(), Ordering::Relaxed);

        if let Ok(mut sync) = telemetry.clock_sync.try_lock() {
            sync.last_cb_instant = Some(Instant::now());
            sync.last_cb_frames = new_total;
            sync.hw_latency_secs = hw_latency_secs.clamp(0.0, 0.35);
        }
        spectrum_tap.push_mono_slice(&mono_tap_buf);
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

#[allow(clippy::too_many_arguments)]
fn run_decoder_worker(
    path: PathBuf,
    force_ffmpeg: bool,
    initial_seek_secs: f64,
    preload_mode: bool,
    output_sr: u32,
    ctrl_rx: mpsc::Receiver<DecoderControl>,
    abort: Arc<AtomicBool>,
    pcm_queue: Arc<SharedPcmQueue>,
    telemetry: Arc<AudioTelemetry>,
) {
    if !force_ffmpeg {
        match run_symphonia_decoder(
            &path,
            initial_seek_secs,
            preload_mode,
            output_sr,
            &ctrl_rx,
            &abort,
            &pcm_queue,
            &telemetry,
        ) {
            Ok(()) => return,
            Err(fallback_seek_secs) => {
                if preload_mode || abort.load(Ordering::Acquire) {
                    return;
                }
                pcm_queue.clear();
                run_ffmpeg_audio_decoder(
                    &path,
                    fallback_seek_secs,
                    output_sr,
                    &ctrl_rx,
                    &abort,
                    &pcm_queue,
                    &telemetry,
                );
                return;
            }
        }
    }

    if !preload_mode {
        run_ffmpeg_audio_decoder(
            &path,
            initial_seek_secs,
            output_sr,
            &ctrl_rx,
            &abort,
            &pcm_queue,
            &telemetry,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn run_symphonia_decoder(
    path: &Path,
    initial_seek_secs: f64,
    preload_mode: bool,
    output_sr: u32,
    ctrl_rx: &mpsc::Receiver<DecoderControl>,
    abort: &AtomicBool,
    pcm_queue: &SharedPcmQueue,
    telemetry: &AudioTelemetry,
) -> Result<(), f64> {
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

    if preload_mode {
        pcm_queue
            .next_duration_micros
            .store(dur_micros, Ordering::Relaxed);
        pcm_queue.next_source_sr.store(src_sr, Ordering::Relaxed);
        pcm_queue.next_bit_depth.store(bits, Ordering::Relaxed);
        pcm_queue.next_channels.store(ch_count, Ordering::Relaxed);
        if let Ok(mut nsig) = pcm_queue.next_signal_label.lock() {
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
    let max_buffered_samples = (output_sr as usize) * 2 * 2;

    loop {
        if abort.load(Ordering::Acquire) {
            return Ok(());
        }
        let target_next = preload_mode && pcm_queue.next_target_active.load(Ordering::Acquire);
        while let Ok(ctrl) = ctrl_rx.try_recv() {
            match ctrl {
                DecoderControl::Stop => return Ok(()),
                DecoderControl::Seek(target_secs) => {
                    let whole = target_secs.floor() as u64;
                    let frac = (target_secs - whole as f64).clamp(0.0, 0.999_999);
                    let seek_res = format.seek(
                        SeekMode::Accurate,
                        SeekTo::Time {
                            time: Time::new(whole, frac),
                            track_id: Some(track_id),
                        },
                    );
                    if seek_res.is_err() {
                        return Err(target_secs);
                    }
                    decoder.reset();
                    resampler.reset();
                    if target_next {
                        pcm_queue.next_eof.store(false, Ordering::Release);
                    } else {
                        pcm_queue.decoder_eof.store(false, Ordering::Release);
                    }
                }
            }
        }

        let is_buf_full = if target_next {
            let n_len = pcm_queue.next_samples.lock().map(|q| q.len()).unwrap_or(0);
            n_len >= max_buffered_samples || pcm_queue.next_eof.load(Ordering::Acquire)
        } else {
            pcm_queue.buffered_samples() >= max_buffered_samples
                || pcm_queue.decoder_eof.load(Ordering::Acquire)
        };
        if is_buf_full {
            match ctrl_rx.recv_timeout(Duration::from_millis(14)) {
                Ok(DecoderControl::Stop) => return Ok(()),
                Ok(DecoderControl::Seek(target_secs)) => {
                    let whole = target_secs.floor() as u64;
                    let frac = (target_secs - whole as f64).clamp(0.0, 0.999_999);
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
                        return Err(target_secs);
                    }
                    decoder.reset();
                    resampler.reset();
                    pcm_queue.decoder_eof.store(false, Ordering::Release);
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
                if target_next {
                    pcm_queue.next_eof.store(true, Ordering::Release);
                    pcm_queue.next_ready.store(true, Ordering::Release);
                } else {
                    pcm_queue.decoder_eof.store(true, Ordering::Release);
                }
                continue;
            }
            Err(SymphoniaError::ResetRequired) => {
                decoder.reset();
                continue;
            }
            Err(_) => {
                if target_next {
                    pcm_queue.next_eof.store(true, Ordering::Release);
                    pcm_queue.next_ready.store(true, Ordering::Release);
                } else {
                    pcm_queue.decoder_eof.store(true, Ordering::Release);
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
                if abort.load(Ordering::Acquire) {
                    return Ok(());
                }
                if preload_mode && pcm_queue.next_target_active.load(Ordering::Acquire) {
                    if let Ok(mut nq) = pcm_queue.next_samples.lock() {
                        nq.extend(out_stereo);
                        if nq.len() >= 1024 {
                            pcm_queue.next_ready.store(true, Ordering::Release);
                        }
                    }
                } else if let Ok(mut q) = pcm_queue.samples.lock() {
                    q.extend(out_stereo);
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
    pcm_queue: &SharedPcmQueue,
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
                pcm_queue.decoder_eof.store(true, Ordering::Release);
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
                pcm_queue.decoder_eof.store(true, Ordering::Release);
                return;
            }
            Err(e) => {
                let _ = std::fs::remove_file(&part_path);
                let msg = format!("Stream curl wait error: {e}");
                if let Ok(mut err) = telemetry.last_error.lock() {
                    *err = Some(msg.clone());
                }
                crate::error_log::record("audio.stream", &msg);
                pcm_queue.decoder_eof.store(true, Ordering::Release);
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

    if run_symphonia_decoder(&play_path, 0.0, false, output_sr, ctrl_rx, abort, pcm_queue, telemetry).is_err() {
        let _ = std::fs::remove_file(&play_path);
        let msg = "Stream format not supported by built-in decoder (install ffmpeg for Opus/WebM)"
            .to_string();
        if let Ok(mut err) = telemetry.last_error.lock() {
            *err = Some(msg.clone());
        }
        crate::error_log::record("audio.stream", &msg);
        pcm_queue.decoder_eof.store(true, Ordering::Release);
    }
}

fn run_ffmpeg_audio_decoder(
    path: &Path,
    initial_seek_secs: f64,
    output_sr: u32,
    ctrl_rx: &mpsc::Receiver<DecoderControl>,
    abort: &AtomicBool,
    pcm_queue: &SharedPcmQueue,
    telemetry: &AudioTelemetry,
) {
    let path_str = path.to_string_lossy();
    let is_http = path_str.starts_with("http://") || path_str.starts_with("https://");

    if is_http && !crate::streaming::ytmusic::is_cli_binary_available("ffmpeg") {
        run_native_http_stream_decoder(&path_str, output_sr, ctrl_rx, abort, pcm_queue, telemetry);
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
        pcm_queue.decoder_eof.store(false, Ordering::Release);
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
                        pcm_queue,
                        telemetry,
                    );
                    return;
                }
                if let Ok(mut err) = telemetry.last_error.lock() {
                    *err = Some(format!("Ошибка декодирования файла: {e}"));
                }
                crate::error_log::record("audio.ffmpeg", &format!("Decode spawn error: {e}"));
                pcm_queue.decoder_eof.store(true, Ordering::Release);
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

        let max_buffered = (output_sr as usize) * 2 * 2;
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
                    DecoderControl::Seek(new_pos) => {
                        let _ = child.kill();
                        let _ = child.wait();
                        seek_secs = new_pos;
                        continue 'restart;
                    }
                }
            }

            if pcm_queue.buffered_samples() >= max_buffered
                || pcm_queue.decoder_eof.load(Ordering::Acquire)
            {
                match ctrl_rx.recv_timeout(Duration::from_millis(14)) {
                    Ok(DecoderControl::Stop) => {
                        let _ = child.kill();
                        let _ = child.wait();
                        return;
                    }
                    Ok(DecoderControl::Seek(new_pos)) => {
                        let _ = child.kill();
                        let _ = child.wait();
                        seek_secs = new_pos;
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
                    pcm_queue.decoder_eof.store(true, Ordering::Release);
                    let _ = child.wait();
                    continue;
                }
                Ok(n) => n,
                Err(_) => {
                    pcm_queue.decoder_eof.store(true, Ordering::Release);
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
                if abort.load(Ordering::Acquire) {
                    let _ = child.kill();
                    let _ = child.wait();
                    return;
                }
                if let Ok(mut q) = pcm_queue.samples.lock() {
                    q.extend(samples);
                }
                leftover.drain(..aligned_len);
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
}
