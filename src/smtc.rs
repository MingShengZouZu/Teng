use anyhow::Result;
use serde::Serialize;
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession, GlobalSystemMediaTransportControlsSessionManager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus,
};
use windows::Storage::Streams::{Buffer, InputStreamOptions};

#[derive(Debug, Clone, Serialize)]
pub struct SmtcSnapshot {
    pub app_id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub playback_status: String,
    pub duration_secs: Option<f64>,
    pub position_secs: Option<f64>,
    pub has_thumbnail: bool,
    #[serde(skip_serializing)]
    pub thumbnail_bytes: Option<Vec<u8>>,
}

impl SmtcSnapshot {
    pub fn track_key(&self) -> String {
        format!("{} - {}", self.artist.trim(), self.title.trim())
    }
}

fn status_to_str(status: GlobalSystemMediaTransportControlsSessionPlaybackStatus) -> &'static str {
    match status {
        GlobalSystemMediaTransportControlsSessionPlaybackStatus::Closed => "Closed",
        GlobalSystemMediaTransportControlsSessionPlaybackStatus::Opened => "Opened",
        GlobalSystemMediaTransportControlsSessionPlaybackStatus::Changing => "Changing",
        GlobalSystemMediaTransportControlsSessionPlaybackStatus::Stopped => "Stopped",
        GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing => "Playing",
        GlobalSystemMediaTransportControlsSessionPlaybackStatus::Paused => "Paused",
        _ => "Unknown",
    }
}

fn read_session(
    session: &GlobalSystemMediaTransportControlsSession,
    fetch_thumbnail: bool,
) -> Result<SmtcSnapshot> {
    let app_id = session.SourceAppUserModelId()?.to_string();

    let playback_status = session
        .GetPlaybackInfo()
        .and_then(|info| info.PlaybackStatus())
        .map(status_to_str)
        .unwrap_or("Unknown")
        .to_string();

    let (duration_secs, position_secs) = match session.GetTimelineProperties() {
        Ok(tl) => {
            let end_100ns = tl.EndTime().map(|t| t.Duration).unwrap_or(0);
            let start_100ns = tl.StartTime().map(|t| t.Duration).unwrap_or(0);
            let mut pos_100ns = tl.Position().map(|t| t.Duration).unwrap_or(0);
            let last_upd_100ns = tl.LastUpdatedTime().map(|dt| dt.UniversalTime).unwrap_or(0);

            // Windows FILETIME epoch offset (1601-01-01 -> 1970-01-01) in 100ns ticks
            const FILETIME_UNIX_EPOCH_100NS: i64 = 116_444_736_000_000_000;
            let has_valid_ts = last_upd_100ns > FILETIME_UNIX_EPOCH_100NS;

            // WinRT GSMTC Position() is only an anchor timestamped at LastUpdatedTime().
            // While Playing, extrapolate effective position = Position + (UtcNow - LastUpdatedTime).
            if playback_status == "Playing" && has_valid_ts {
                if let Ok(dur_since_unix) = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
                    let now_100ns = FILETIME_UNIX_EPOCH_100NS
                        .saturating_add((dur_since_unix.as_nanos() / 100) as i64);
                    if now_100ns > last_upd_100ns {
                        let delta = now_100ns - last_upd_100ns;
                        // Sanity bound: extrapolate only up to 4 hours
                        if delta < 4 * 3600 * 10_000_000 {
                            pos_100ns = pos_100ns.saturating_add(delta);
                            if end_100ns > start_100ns && pos_100ns > end_100ns {
                                pos_100ns = end_100ns;
                            }
                        }
                    }
                }
            }

            let dur = if end_100ns > start_100ns {
                Some((end_100ns - start_100ns) as f64 / 10_000_000.0)
            } else {
                None
            };
            let pos = if end_100ns == 0 && pos_100ns == 0 && !has_valid_ts {
                None
            } else if pos_100ns >= 0 {
                Some(pos_100ns as f64 / 10_000_000.0)
            } else {
                None
            };
            (dur, pos)
        }
        Err(_) => (None, None),
    };

    let (title, artist, album, has_thumbnail, thumbnail_bytes) =
        match session.TryGetMediaPropertiesAsync().and_then(|op| op.get()) {
            Ok(props) => {
                let title = props.Title().map(|s| s.to_string()).unwrap_or_default();
                let artist = props.Artist().map(|s| s.to_string()).unwrap_or_default();
                let album = props.AlbumTitle().map(|s| s.to_string()).unwrap_or_default();
                let thumb_ref = props.Thumbnail().ok();
                let has_thumb = thumb_ref.is_some();
                let thumb_bytes = if fetch_thumbnail {
                    thumb_ref.and_then(|r| read_thumbnail_bytes(&r).ok())
                } else {
                    None
                };
                (title, artist, album, has_thumb, thumb_bytes)
            }
            Err(_) => (String::new(), String::new(), String::new(), false, None),
        };

    Ok(SmtcSnapshot {
        app_id,
        title,
        artist,
        album,
        playback_status,
        duration_secs,
        position_secs,
        has_thumbnail,
        thumbnail_bytes,
    })
}

fn read_thumbnail_bytes(
    thumb_ref: &windows::Storage::Streams::IRandomAccessStreamReference,
) -> Result<Vec<u8>> {
    let stream = thumb_ref.OpenReadAsync()?.get()?;
    let size = stream.Size()? as usize;
    if size == 0 || size > 20 * 1024 * 1024 {
        anyhow::bail!("unexpected thumbnail size: {size}");
    }
    let buffer = Buffer::Create(size as u32)?;
    let _ = stream
        .ReadAsync(&buffer, size as u32, InputStreamOptions::ReadAhead)?
        .get()?;
    let reader = windows::Storage::Streams::DataReader::FromBuffer(&buffer)?;
    let len = reader.UnconsumedBufferLength()? as usize;
    let mut bytes = vec![0u8; len];
    reader.ReadBytes(&mut bytes)?;
    Ok(bytes)
}

pub fn list_smtc_sessions(fetch_thumbnail: bool) -> Result<Vec<SmtcSnapshot>> {
    let manager = GlobalSystemMediaTransportControlsSessionManager::RequestAsync()?.get()?;
    let sessions = manager.GetSessions()?;
    let mut out = Vec::new();
    for i in 0..sessions.Size()? {
        if let Ok(session) = sessions.GetAt(i) {
            if let Ok(snap) = read_session(&session, fetch_thumbnail) {
                out.push(snap);
            }
        }
    }
    Ok(out)
}

pub fn find_matching_session(
    process_hint: Option<&str>,
    fetch_thumbnail: bool,
) -> Result<Option<SmtcSnapshot>> {
    let sessions = list_smtc_sessions(fetch_thumbnail)?;
    if sessions.is_empty() {
        return Ok(None);
    }

    if let Some(hint) = process_hint {
        let h = hint
            .trim()
            .to_ascii_lowercase()
            .trim_end_matches(".exe")
            .to_string();
        if let Some(found) = sessions
            .iter()
            .find(|s| s.app_id.to_ascii_lowercase().contains(&h))
        {
            return Ok(Some(found.clone()));
        }
    }

    // Prefer currently playing session
    if let Some(playing) = sessions.iter().find(|s| s.playback_status == "Playing") {
        return Ok(Some(playing.clone()));
    }

    Ok(sessions.into_iter().next())
}

fn find_raw_session(
    process_hint: Option<&str>,
) -> Result<Option<GlobalSystemMediaTransportControlsSession>> {
    let manager = GlobalSystemMediaTransportControlsSessionManager::RequestAsync()?.get()?;
    let sessions = manager.GetSessions()?;
    let count = sessions.Size()?;
    if count == 0 {
        return Ok(None);
    }

    if let Some(hint) = process_hint {
        let h = hint
            .trim()
            .to_ascii_lowercase()
            .trim_end_matches(".exe")
            .to_string();
        for i in 0..count {
            if let Ok(s) = sessions.GetAt(i) {
                if let Ok(app_id) = s.SourceAppUserModelId() {
                    if app_id.to_string().to_ascii_lowercase().contains(&h) {
                        return Ok(Some(s));
                    }
                }
            }
        }
    }

    // Fallback: prefer Playing session, else first session
    for i in 0..count {
        if let Ok(s) = sessions.GetAt(i) {
            if let Ok(info) = s.GetPlaybackInfo() {
                if info.PlaybackStatus().ok()
                    == Some(GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing)
                {
                    return Ok(Some(s));
                }
            }
        }
    }
    Ok(sessions.GetAt(0).ok())
}

#[derive(Debug, Clone)]
pub enum SeekZeroResult {
    /// Successfully paused and seeked to 00:00 (verified position < 0.8s).
    ReadyAtZero,
    /// Client accepted/ignored SMTC seek; reports remaining position in secs so UI can warn user.
    NeedsManualReset(f64),
    /// No active SMTC session found.
    NoSession,
}

/// Pause target media session and attempt to seek playback position back to 00:00 via WinRT SMTC.
pub fn try_pause_and_seek_zero(process_hint: Option<&str>) -> SeekZeroResult {
    let Ok(Some(session)) = find_raw_session(process_hint) else {
        return SeekZeroResult::NoSession;
    };

    // 1) Pause first so no intro audio is missed before capture starts
    if let Ok(op) = session.TryPauseAsync() {
        let _ = op.get();
    }
    std::thread::sleep(std::time::Duration::from_millis(120));

    // 2) Seek to 0 (in 100-nanosecond ticks)
    let mut seek_ok = false;
    if let Ok(op) = session.TryChangePlaybackPositionAsync(0) {
        if let Ok(ok) = op.get() {
            seek_ok = ok;
        }
    }
    std::thread::sleep(std::time::Duration::from_millis(180));

    // 3) Verify actual position from timeline
    let pos_secs = session
        .GetTimelineProperties()
        .ok()
        .and_then(|tl| tl.Position().ok())
        .map(|t| t.Duration as f64 / 10_000_000.0)
        .unwrap_or(0.0);

    if pos_secs <= 0.8 || seek_ok && pos_secs <= 1.2 {
        SeekZeroResult::ReadyAtZero
    } else {
        SeekZeroResult::NeedsManualReset(pos_secs)
    }
}

/// Trigger playback via WinRT SMTC after audio capture is already armed.
pub fn try_play(process_hint: Option<&str>) -> bool {
    let Ok(Some(session)) = find_raw_session(process_hint) else {
        return false;
    };
    session
        .TryPlayAsync()
        .ok()
        .and_then(|op| op.get().ok())
        .unwrap_or(false)
}

fn send_media_vk(vk: windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY) {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP,
    };
    let inputs = [
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: 0,
                    dwFlags: Default::default(),
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        },
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: 0,
                    dwFlags: KEYEVENTF_KEYUP,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        },
    ];
    unsafe {
        let _ = SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
    }
}

/// Send Windows global multimedia key `VK_MEDIA_NEXT_TRACK` via SendInput.
pub fn send_media_next_track() {
    use windows::Win32::UI::Input::KeyboardAndMouse::VK_MEDIA_NEXT_TRACK;
    send_media_vk(VK_MEDIA_NEXT_TRACK);
}

/// Send Windows global multimedia key `VK_MEDIA_PREV_TRACK` via SendInput.
pub fn send_media_prev_track() {
    use windows::Win32::UI::Input::KeyboardAndMouse::VK_MEDIA_PREV_TRACK;
    send_media_vk(VK_MEDIA_PREV_TRACK);
}
