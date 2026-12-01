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
    decoder_eof: AtomicBool,
}

impl SharedPcmQueue {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            samples: Mutex::new(VecDeque::with_capacity(48_000 * 4)),
            decoder_eof: AtomicBool::new(false),
        })
    }

    fn clear(&self) {
        self.decoder_eof.store(false, Ordering::Release);
        if let Ok(mut q) = self.samples.lock() {
            q.clear();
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
    let mut last_track_req: Option<(PathBuf, bool)> = None;

    while let Ok(cmd) = cmd_rx.recv() {
        match cmd {
            AudioCommand::Play { path, force_ffmpeg } => {
                telemetry.is_playing.store(false, Ordering::SeqCst);
                telemetry.is_finished.store(false, Ordering::SeqCst);
                if let Some(dec) = active_decoder.take() {
                    dec.stop_nonblocking();
                }
                pcm_queue.clear();
                spectrum_tap.clear();
                telemetry.reset_clock(0.0);
                telemetry.duration_micros.store(0, Ordering::Relaxed);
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
                    );
                },
                err_fn,
                None,
            )
            .ok()?,
        cpal::SampleFormat::I16 => device
            .build_output_stream(
                config,
                move |data: &mut [i16], info: &cpal::OutputCallbackInfo| {
                    let hw_lat = info
                        .timestamp()
                        .playback
                        .duration_since(&info.timestamp().callback)
                        .map(|d| d.as_secs_f64())
                        .unwrap_or(0.025);
                    let mut temp = vec![0.0_f32; data.len()];
                    fill_audio_buffer_f32(
                        &mut temp,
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
                    );
                    for (dst, &src) in data.iter_mut().zip(temp.iter()) {
                        *dst = (src.clamp(-1.0, 1.0) * i16::MAX as f32) as i16;
                    }
                },
                err_fn,
                None,
            )
            .ok()?,
        cpal::SampleFormat::U16 => device
            .build_output_stream(
                config,
                move |data: &mut [u16], info: &cpal::OutputCallbackInfo| {
                    let hw_lat = info
                        .timestamp()
                        .playback
                        .duration_since(&info.timestamp().callback)
                        .map(|d| d.as_secs_f64())
                        .unwrap_or(0.025);
                    let mut temp = vec![0.0_f32; data.len()];
                    fill_audio_buffer_f32(
                        &mut temp,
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
                    );
                    for (dst, &src) in data.iter_mut().zip(temp.iter()) {
                        *dst = ((src.clamp(-1.0, 1.0) * 0.5 + 0.5) * u16::MAX as f32) as u16;
                    }
                },
                err_fn,
                None,
            )
            .ok()?,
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
    let gain = if muted || raw_vol <= 0.0001 {
        0.0
    } else {
        raw_vol.powf(1.65)
    };
    let viz_gain = if muted { 0.0 } else { 0.35 + 0.65 * raw_vol };

    let total_frames = out.len() / out_channels;
    let mut consumed_frames = 0_u64;
    let mut sum_sq = 0.0_f32;
    let mut mono_tap_buf = Vec::with_capacity(total_frames);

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
                let (l, r) = spatial_dsp.process_frame(eq_l, eq_r, acoustic_mode);
                consumed_frames += 1;
                let mono = (l + r) * 0.5;
                sum_sq += mono * mono;
                mono_tap_buf.push(mono * viz_gain);

                if out_channels == 1 {
                    out[base] = (mono * gain + sfx_s).clamp(-1.0, 1.0);
                } else {
                    out[base] = (l * gain + sfx_s).clamp(-1.0, 1.0);
                    out[base + 1] = (r * gain + sfx_s).clamp(-1.0, 1.0);
                    for ch in 2..out_channels {
                        out[base + ch] = 0.0;
                    }
                }
            } else {
                for ch in 0..out_channels {
                    out[base + ch] = if ch < 2 { sfx_s } else { 0.0 };
                }
                if pcm_queue.decoder_eof.load(Ordering::Acquire) && q.is_empty() {
                    telemetry.is_playing.store(false, Ordering::Release);
                    telemetry.is_finished.store(true, Ordering::Release);
                    break;
                }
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

fn run_decoder_worker(
    path: PathBuf,
    force_ffmpeg: bool,
    output_sr: u32,
    ctrl_rx: mpsc::Receiver<DecoderControl>,
    abort: Arc<AtomicBool>,
    pcm_queue: Arc<SharedPcmQueue>,
    telemetry: Arc<AudioTelemetry>,
) {
    if !force_ffmpeg {
        match run_symphonia_decoder(&path, output_sr, &ctrl_rx, &abort, &pcm_queue, &telemetry) {
            Ok(()) => return,
            Err(fallback_seek_secs) => {
                if abort.load(Ordering::Acquire) {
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

    run_ffmpeg_audio_decoder(&path, 0.0, output_sr, &ctrl_rx, &abort, &pcm_queue, &telemetry);
}

fn run_symphonia_decoder(
    path: &Path,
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

    if let (Some(n_frames), Some(tb)) = (codec_params.n_frames, codec_params.time_base) {
        let dur_time = tb.calc_time(n_frames);
        let dur_secs = dur_time.seconds as f64 + dur_time.frac;
        if dur_secs > 0.0 {
            telemetry
                .duration_micros
                .store((dur_secs * 1_000_000.0) as u64, Ordering::Relaxed);
        }
    }

    telemetry.source_sample_rate.store(src_sr, Ordering::Relaxed);
    telemetry.bit_depth.store(bits, Ordering::Relaxed);
    telemetry.channels.store(ch_count, Ordering::Relaxed);

    if let Ok(mut sig) = telemetry.signal_label.lock() {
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
        *sig = format!(
            "Symphonia • {:.1} kHz / {} • {}ch → WASAPI {:.1} kHz ({})",
            src_sr as f32 / 1000.0,
            bit_str,
            ch_count,
            output_sr as f32 / 1000.0,
            mode_str
        );
    }

    let mut decoder = symphonia::default::get_codecs()
        .make(&codec_params, &DecoderOptions::default())
        .map_err(|_| 0.0)?;

    let mut resampler = StereoResampler::new(src_sr, output_sr);
    let max_buffered_samples = (output_sr as usize) * 2 * 2;

    loop {
        if abort.load(Ordering::Acquire) {
            return Ok(());
        }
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
                    pcm_queue.decoder_eof.store(false, Ordering::Release);
                }
            }
        }

        if pcm_queue.buffered_samples() >= max_buffered_samples
            || pcm_queue.decoder_eof.load(Ordering::Acquire)
        {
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
                pcm_queue.decoder_eof.store(true, Ordering::Release);
                continue;
            }
            Err(SymphoniaError::ResetRequired) => {
                decoder.reset();
                continue;
            }
            Err(_) => {
                pcm_queue.decoder_eof.store(true, Ordering::Release);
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
                if let Ok(mut q) = pcm_queue.samples.lock() {
                    q.extend(out_stereo);
                }
            }
            Err(SymphoniaError::DecodeError(_)) => continue,
            Err(_) => return Err(telemetry.position_secs()),
        }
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

    telemetry
        .source_sample_rate
        .store(output_sr, Ordering::Relaxed);
    if let Ok(mut sig) = telemetry.signal_label.lock() {
        *sig = if is_http {
            format!(
                "Stream PCM • 32-bit float • 2ch → {:.1} kHz",
                output_sr as f32 / 1000.0
            )
        } else {
            format!(
                "Universal PCM • 32-bit float • 2ch → WASAPI {:.1} kHz",
                output_sr as f32 / 1000.0
            )
        };
    }

    let mut seek_secs = initial_seek_secs;

    'restart: loop {
        pcm_queue.decoder_eof.store(false, Ordering::Release);
        let mut cmd = Command::new("ffmpeg");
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
