use super::fetch_lrclib_meta;

pub fn unescape_lrc_entities(s: &str) -> String {
    s.replace("&apos;", "'")
        .replace("&#39;", "'")
        .replace("&quot;", "\"")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
}

/// Extract timestamp prefix `[mm:ss.xx]` -> normalized centisecond key (mm*6000 + ss*100 + cs).
pub fn parse_lrc_timestamp_key(line: &str) -> Option<(String, u32, &str)> {
    let trimmed = line.trim();
    if !trimmed.starts_with('[') {
        return None;
    }
    let close = trimmed.find(']')?;
    let inner = &trimmed[1..close];
    let (mm_s, rest) = inner.split_once(':')?;
    let mm: u32 = mm_s.parse().ok()?;
    let (ss_s, frac_s) = rest.split_once('.').unwrap_or((rest, "0"));
    let ss: u32 = ss_s.parse().ok()?;
    let cs: u32 = match frac_s.len() {
        0 => 0,
        1 => frac_s.parse::<u32>().ok()? * 10,
        2 => frac_s.parse::<u32>().ok()?,
        _ => frac_s[..2].parse::<u32>().ok()?,
    };
    let text = trimmed[close + 1..].trim();
    Some((trimmed[..=close].to_string(), mm * 6000 + ss * 100 + cs, text))
}

/// Merge original LRC with translation LRC by matching timestamps (within ±150ms).
pub fn merge_lrc_with_translation(orig: &str, trans: &str) -> String {
    let mut trans_entries: Vec<(u32, String)> = Vec::new();
    for line in trans.lines() {
        if let Some((_, key, text)) = parse_lrc_timestamp_key(line) {
            let t = text.trim();
            if !t.is_empty() && t != "//" {
                trans_entries.push((key, t.to_string()));
            }
        }
    }
    if trans_entries.is_empty() {
        return orig.to_string();
    }

    let mut out = String::with_capacity(orig.len() + trans.len());
    for line in orig.lines() {
        out.push_str(line);
        out.push('\n');
        if let Some((stamp, key, text)) = parse_lrc_timestamp_key(line) {
            if !text.is_empty() {
                if let Some((_, t_text)) = trans_entries
                    .iter()
                    .find(|(tk, _)| tk.abs_diff(key) <= 15)
                {
                    if t_text != text {
                        out.push_str(&stamp);
                        out.push_str(t_text);
                        out.push('\n');
                    }
                }
            }
        }
    }
    out
}

/// Open-source public LRC lookup via LRCLIB (strict duration guard ±3s).
pub fn fetch_lyrics_cascade(
    title: &str,
    artist: &str,
    album: &str,
    expected_duration_secs: Option<f64>,
    _merge_translation: bool,
) -> Option<(String, String)> {
    if let Ok(meta) = fetch_lrclib_meta(title, artist, album, expected_duration_secs) {
        if let Some(lrc) = meta.lyrics {
            return Some(("LRC · LRCLIB".to_string(), lrc));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unescape_html_entities_in_lrc() {
        assert_eq!(
            unescape_lrc_entities("Don&apos;t &amp; &quot;Cry&quot; &#39;Now&#39;"),
            "Don't & \"Cry\" 'Now'"
        );
    }

    #[test]
    fn parse_lrc_timestamp_handles_two_and_three_digits() {
        let (ts2, cs2, body2) = parse_lrc_timestamp_key("[01:02.34]hello").unwrap();
        assert_eq!(ts2, "[01:02.34]");
        assert_eq!(cs2, 6234);
        assert_eq!(body2, "hello");

        let (_, cs3, body3) = parse_lrc_timestamp_key("[00:10.500]world").unwrap();
        assert_eq!(cs3, 1050);
        assert_eq!(body3, "world");

        assert!(parse_lrc_timestamp_key("[ti:Title]").is_none());
    }

    #[test]
    fn merge_lrc_aligns_bilingual_lines() {
        let orig = "[00:05.00]Hello world\n[00:10.00]Second line\n";
        let trans = "[00:05.05]你好世界\n[00:10.00]第二行\n";
        let merged = merge_lrc_with_translation(orig, trans);
        assert!(merged.contains("[00:05.00]Hello world\n[00:05.00]你好世界\n"));
        assert!(merged.contains("[00:10.00]Second line\n[00:10.00]第二行\n"));
    }
}
