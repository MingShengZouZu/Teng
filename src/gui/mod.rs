pub mod commands;
pub mod recorder;

use base64::Engine;
use serde::{Deserialize, Serialize};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use teng::{audio, smtc};

pub(crate) struct AppState {
    pub recording: AtomicBool,
    pub stop_flag: Mutex<Option<Arc<AtomicBool>>>,
    pub continuous_stop: AtomicBool,
}

impl Default for AppState {
    fn default() -> Self {
        Self {
            recording: AtomicBool::new(false),
            stop_flag: Mutex::new(None),
            continuous_stop: AtomicBool::new(false),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct ProbePayload {
    pub system_audio: Option<audio::SystemAudioFormat>,
    pub processes: Vec<process_entry::ProcessInfo>,
    pub smtc: Option<SmtcUiSnapshot>,
    pub default_out_dir: String,
    pub recording: bool,
}

mod process_entry {
    pub use teng::process::ProcessInfo;
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct SmtcUiSnapshot {
    app_id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub playback_status: String,
    pub duration_secs: Option<f64>,
    pub position_secs: Option<f64>,
    pub cover_data_url: Option<String>,
    pub cover_source: String,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct RecordRequest {
    pub process_name: String,
    pub out_dir: String,
    bits: u16,
    #[serde(default)]
    pub save_lrc_file: bool,
    #[serde(default)]
    pub embed_lyrics: bool,
    #[serde(default)]
    pub merge_translation: bool,
    pub keep_wav: bool,
    pub continuous: bool,
    /// When true and current track is mid-song (>0.8s), use media keys (NEXT -> PREV round-trip
    /// for current track, or continuous NEXT cruise when `target_title` is specified).
    #[serde(default = "default_true")]
    send_next_key: bool,
    /// Optional target song title keyword. When set, gate stays locked until SMTC matches it.
    #[serde(default)]
    pub target_title: Option<String>,
}

fn default_true() -> bool {
    true
}

pub(crate) fn smtc_matches_target(s: &smtc::SmtcSnapshot, query: &str) -> bool {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return true;
    }
    s.title.to_lowercase().contains(&q) || s.track_key().to_lowercase().contains(&q)
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct MeterEvent {
    peak_linear: f32,
    pub peak_dbfs: f64,
    pub elapsed_secs: f64,
    pub discontinuities: u64,
    phase: String,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct TrackDoneEvent {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub sample_rate: u32,
    bits: u16,
    duration_secs: f64,
    duration_diff_secs: Option<f64>,
    duration_ok: Option<bool>,
    pub discontinuities: u64,
    clipped_samples: u64,
    pub peak_dbfs: f64,
    flac_size_mb: f64,
    pub flac_path: String,
    pub out_dir: String,
    pub cover_source: String,
    lyrics_source: Option<String>,
    encoder_used: String,
    bandwidth_verdict: Option<String>,
}

pub(crate) fn bytes_to_data_url(bytes: &[u8]) -> String {
    let mime = if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        "image/png"
    } else {
        "image/jpeg"
    };
    let b64 = base64::engine::general_purpose::STANDARD.encode(bytes);
    format!("data:{mime};base64,{b64}")
}

pub(crate) fn build_smtc_ui(process_hint: Option<&str>, include_cover: bool) -> Option<SmtcUiSnapshot> {
    let snap = smtc::find_matching_session(process_hint, include_cover)
        .ok()
        .flatten()?;

    let (cover_source, cover_data_url) = if include_cover {
        if let Some(ref bytes) = snap.thumbnail_bytes {
            (
                format!("SMTC ({} KB)", bytes.len() / 1024),
                Some(bytes_to_data_url(bytes)),
            )
        } else {
            ("无封面".to_string(), None)
        }
    } else {
        (String::new(), None)
    };

    Some(SmtcUiSnapshot {
        app_id: snap.app_id,
        title: snap.title,
        artist: snap.artist,
        album: snap.album,
        playback_status: snap.playback_status,
        duration_secs: snap.duration_secs,
        position_secs: snap.position_secs,
        cover_data_url,
        cover_source,
    })
}

