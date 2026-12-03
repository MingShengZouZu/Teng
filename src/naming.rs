use std::path::{Path, PathBuf};

/// Sanitize track/artist name for safe Windows filenames.
pub fn sanitize_filename(s: &str) -> String {
    let mut out: String = s
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            c if c.is_control() => '_',
            _ => c,
        })
        .collect();
    out = out.trim().trim_end_matches('.').to_string();
    if out.is_empty() {
        "untitled".to_string()
    } else {
        out
    }
}

/// Allocate a unique per-recording subfolder under `root`:
/// `<root>/<base_name>`, or `<root>/<base_name> (2)`, `<root>/<base_name> (3)`, ...
pub fn allocate_unique_track_dir(root: &Path, base_name: &str) -> std::io::Result<PathBuf> {
    let mut candidate = root.join(base_name);
    let mut idx = 2u32;
    while candidate.exists() {
        candidate = root.join(format!("{base_name} ({idx})"));
        idx += 1;
    }
    std::fs::create_dir_all(&candidate)?;
    Ok(candidate)
}

/// Split comma/semicolon-separated target track queries into an ordered queue.
pub fn parse_target_queue(raw: &str) -> Vec<String> {
    raw.split([',', '，', ';', '；', '\n'])
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_filename_strips_illegal_chars_and_trailing_dots() {
        assert_eq!(sanitize_filename("Bach: Goldberg? / *"), "Bach_ Goldberg_ _ _");
        assert_eq!(sanitize_filename("  hello...  "), "hello");
        assert_eq!(sanitize_filename("   "), "untitled");
    }

    #[test]
    fn allocate_unique_track_dir_increments_suffix() {
        let root = std::env::temp_dir().join(format!(
            "teng_test_naming_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();

        let d1 = allocate_unique_track_dir(&root, "Beethoven - Moonlight").unwrap();
        let d2 = allocate_unique_track_dir(&root, "Beethoven - Moonlight").unwrap();
        let d3 = allocate_unique_track_dir(&root, "Beethoven - Moonlight").unwrap();

        assert_eq!(d1.file_name().unwrap(), "Beethoven - Moonlight");
        assert_eq!(d2.file_name().unwrap(), "Beethoven - Moonlight (2)");
        assert_eq!(d3.file_name().unwrap(), "Beethoven - Moonlight (3)");

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn parse_target_queue_splits_mixed_delimiters() {
        let q = parse_target_queue("Nocturne，Prelude; Sonata,  Etude；\nCanon");
        assert_eq!(q, vec!["Nocturne", "Prelude", "Sonata", "Etude", "Canon"]);
    }
}
