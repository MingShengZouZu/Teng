mod cover;
mod flac;
mod lyrics;
mod wav;

pub use cover::fetch_lrclib_meta;
pub use flac::{find_flac_binary, write_and_verify_flac_tags, write_flac_pcm};
pub use lyrics::{
    fetch_lyrics_cascade, merge_lrc_with_translation, parse_lrc_timestamp_key,
    unescape_lrc_entities,
};
pub use wav::{read_wav_f32, write_wav_f32};

use serde::Serialize;

#[derive(Debug, Clone, Default, Serialize)]
pub struct ApiTrackMeta {
    pub source: String,
    pub song_id: Option<u64>,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub duration_secs: Option<f64>,
    pub cover_url: Option<String>,
    pub has_lyrics: bool,
    pub rejected_reason: Option<String>,
    #[serde(skip_serializing)]
    pub lyrics: Option<String>,
    #[serde(skip_serializing)]
    pub cover_bytes: Option<Vec<u8>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TagVerifyResult {
    pub title_readback: Option<String>,
    pub artist_readback: Option<String>,
    pub album_readback: Option<String>,
    pub picture_count: usize,
    pub has_lyrics_tag: bool,
    pub duration_readback_secs: f64,
}

pub fn normalize_text(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .filter(|c| {
            !c.is_whitespace() && !matches!(c, '-' | '_' | '/' | '·' | '(' | ')' | '（' | '）')
        })
        .collect()
}

pub fn artist_matches(expected: &str, candidate: &str) -> bool {
    let e = normalize_text(expected);
    let c = normalize_text(candidate);
    if e.is_empty() || c.is_empty() {
        return true;
    }
    c.contains(&e) || e.contains(&c)
}

/// Open-source metadata lookup via public LRCLIB (only when `want_lyrics` is true).
pub fn fetch_public_meta(
    title: &str,
    artist: &str,
    album: &str,
    expected_duration_secs: Option<f64>,
    want_lyrics: bool,
) -> Option<ApiTrackMeta> {
    if !want_lyrics {
        return None;
    }
    fetch_lrclib_meta(title, artist, album, expected_duration_secs).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_and_artist_matching() {
        assert_eq!(normalize_text("Bach (J.S.)"), "bachj.s.");
        assert!(artist_matches("Bach", "J.S. Bach"));
        assert!(!artist_matches("Bach", "Mozart"));
    }
}
