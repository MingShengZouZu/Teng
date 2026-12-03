mod capture;
mod health;
mod spectrum;

pub use capture::{capture_process_audio, capture_process_audio_with_meter};
pub use health::{query_audio_health, set_process_mixer_volume_full, AudioHealthReport};
pub use spectrum::{analyze_band_energy, quantize_f32_to_i32};

use anyhow::{anyhow, Result};
use serde::Serialize;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64};
use std::sync::Arc;
use std::time::Duration;
use windows::Win32::Media::Audio::{
    eConsole, eRender, IAudioClient, IMMDeviceEnumerator, MMDeviceEnumerator,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_ALL, COINIT_MULTITHREADED,
};

pub(crate) const WAVE_FORMAT_IEEE_FLOAT: u16 = 3;

#[derive(Debug, Clone, Serialize)]
pub struct SystemAudioFormat {
    pub sample_rate: u32,
    pub channels: u16,
    pub bits_per_sample: u16,
    pub format_tag: u16,
}

#[derive(Debug, Clone, Serialize)]
pub struct BandEnergyReport {
    pub band_0_16k_db: f64,
    pub band_16_20k_db: f64,
    pub band_20_22k_db: f64,
    pub band_22_24k_db: Option<f64>,
    pub bandwidth_verdict: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct CaptureStats {
    pub sample_rate: u32,
    pub channels: u16,
    pub capture_format: String,
    pub output_bits_per_sample: u16,
    pub total_frames: u64,
    pub raw_duration_secs: f64,
    pub trimmed_duration_secs: f64,
    pub leading_silence_secs: f64,
    pub trailing_silence_secs: f64,
    pub silent_packet_count: u64,
    pub discontinuity_count: u64,
    pub peak_dbfs: f64,
    pub rms_dbfs: f64,
    pub clipped_samples: u64,
    pub low8_nonzero_ratio: f64,
    pub effective_bit_depth_hint: String,
    pub band_energy: Option<BandEnergyReport>,
    pub first_sound_offset_secs: Option<f64>,
    pub last_sound_offset_secs: Option<f64>,
}

pub struct CaptureOutput {
    pub samples_f32: Vec<f32>,
    pub stats: CaptureStats,
    pub wall_started_at: chrono::DateTime<chrono::Local>,
    pub wall_ended_at: chrono::DateTime<chrono::Local>,
}

/// Query Windows default render endpoint's shared-mode mix format so we can align sample rate
/// and report whether resampling risk exists.
pub fn query_default_render_format() -> Result<SystemAudioFormat> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let device = enumerator.GetDefaultAudioEndpoint(eRender, eConsole)?;
        let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
        let mix_ptr = client.GetMixFormat()?;
        if mix_ptr.is_null() {
            return Err(anyhow!("GetMixFormat returned null"));
        }
        let wf = *mix_ptr;
        CoTaskMemFree(Some(mix_ptr as *const c_void));
        Ok(SystemAudioFormat {
            sample_rate: wf.nSamplesPerSec,
            channels: wf.nChannels,
            bits_per_sample: wf.wBitsPerSample,
            format_tag: wf.wFormatTag,
        })
    }
}

pub struct LiveMeter {
    /// Peak amplitude in range [0.0, 1.0] stored as f32 bits
    pub peak_bits: AtomicU32,
    /// Captured frames so far
    pub frames: AtomicU64,
    /// Discontinuity count so far
    pub discontinuities: AtomicU64,
}

impl Default for LiveMeter {
    fn default() -> Self {
        Self {
            peak_bits: AtomicU32::new(0.0f32.to_bits()),
            frames: AtomicU64::new(0),
            discontinuities: AtomicU64::new(0),
        }
    }
}

pub struct CaptureConfig {
    pub target_pid: u32,
    pub sample_rate: u32,
    pub channels: u16,
    pub output_bits: u16,
    pub max_duration: Option<Duration>,
    /// Stop automatically after `silence_stop_secs` of continuous silence once sound has started.
    pub silence_stop_secs: Option<f64>,
    pub trim_silence: bool,
    /// Optional 00:00 gate: while false, audio is kept in a ring pre-roll buffer.
    /// Once flipped to true, the pre-roll buffer is flushed seamlessly into the recording so zero intro is lost.
    pub gate_open: Option<Arc<AtomicBool>>,
    /// When set to true before `gate_open` opens (e.g., right after a media-key track switch),
    /// discard the pre-roll buffer so audio from the previous track cannot bleed into the intro.
    pub discard_preroll: Option<Arc<AtomicBool>>,
}

