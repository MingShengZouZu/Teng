use super::ApiTrackMeta;
use anyhow::{anyhow, Result};

/// Open-source public lyric & duration lookup via LRCLIB (https://lrclib.net).
pub fn fetch_lrclib_meta(
    title: &str,
    artist: &str,
    album: &str,
    expected_duration_secs: Option<f64>,
) -> Result<ApiTrackMeta> {
    let agent = ureq::AgentBuilder::new()
        .timeout(std::time::Duration::from_secs(8))
        .user_agent("teng/1.0 (open-source-audio-recorder)")
        .build();

    let mut req = agent
        .get("https://lrclib.net/api/get")
        .query("track_name", title.trim())
        .query("artist_name", artist.trim());
    if !album.trim().is_empty() {
        req = req.query("album_name", album.trim());
    }
    if let Some(d) = expected_duration_secs {
        req = req.query("duration", &format!("{}", d.round() as u64));
    }

    let resp: serde_json::Value = req.call()?.into_json()?;
    let synced = resp
        .get("syncedLyrics")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty());
    let plain = resp
        .get("plainLyrics")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty());
    let lyrics = synced.or(plain).map(|s| s.to_string());

    let cand_dur = resp.get("duration").and_then(|v| v.as_f64());
    if let (Some(exp), Some(cd)) = (expected_duration_secs, cand_dur) {
        if (cd - exp).abs() > 3.0 {
            return Err(anyhow!(
                "lrclib duration mismatch: candidate={cd:.2}s vs expected={exp:.2}s"
            ));
        }
    }

    Ok(ApiTrackMeta {
        source: "lrclib".to_string(),
        song_id: resp.get("id").and_then(|v| v.as_u64()),
        title: resp
            .get("trackName")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string()),
        artist: resp
            .get("artistName")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string()),
        album: resp
            .get("albumName")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string()),
        duration_secs: cand_dur,
        cover_url: None,
        has_lyrics: lyrics.is_some(),
        rejected_reason: None,
        lyrics,
        cover_bytes: None,
    })
}
