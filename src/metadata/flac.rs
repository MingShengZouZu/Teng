use super::TagVerifyResult;
use anyhow::{anyhow, Context, Result};
use flacenc::bitsink::ByteSink;
use flacenc::component::BitRepr;
use flacenc::error::Verify;
use lofty::config::WriteOptions;
use lofty::file::{AudioFile, TaggedFileExt};
use lofty::picture::{MimeType, Picture, PictureType};
use lofty::probe::Probe;
use lofty::tag::{Accessor, ItemKey, Tag};
use std::path::Path;

pub fn find_flac_binary() -> Option<std::path::PathBuf> {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let same_dir = dir.join("flac.exe");
            if same_dir.exists() {
                return Some(same_dir);
            }
            let bin_dir = dir.join("bin").join("flac.exe");
            if bin_dir.exists() {
                return Some(bin_dir);
            }
        }
    }
    let cwd_bin = std::path::PathBuf::from("bin").join("flac.exe");
    if cwd_bin.exists() {
        return Some(cwd_bin);
    }
    // Fallback to PATH lookup
    if std::process::Command::new("flac")
        .arg("--version")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
    {
        return Some(std::path::PathBuf::from("flac"));
    }
    None
}

fn to_short_path_ascii(dir: &Path) -> Option<String> {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::GetShortPathNameW;

    let wide: Vec<u16> = dir.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    let mut buf = vec![0u16; 512];
    let len = unsafe { GetShortPathNameW(PCWSTR(wide.as_ptr()), Some(&mut buf)) };
    if len == 0 || (len as usize) >= buf.len() {
        return None;
    }
    let s = String::from_utf16_lossy(&buf[..len as usize]);
    if s.is_ascii() {
        Some(s)
    } else {
        None
    }
}

fn encode_flac_via_external(
    flac_bin: &Path,
    path: &Path,
    samples_i32: &[i32],
    sample_rate: u32,
    channels: u16,
    bits_per_sample: u16,
) -> Result<()> {
    use std::io::Write;
    use std::process::{Command, Stdio};

    let bytes_per_sample = (bits_per_sample / 8) as usize;
    let total_input_bytes = (samples_i32.len() as u64) * (bytes_per_sample as u64);

    // Keep all intermediate files strictly next to the output file (never touch Windows %TEMP%).
    let parent_dir = path.parent().unwrap_or_else(|| Path::new("."));
    let _ = std::fs::create_dir_all(parent_dir);
    let tmp_name = format!(
        ".teng_tmp_{}_{}.flac",
        std::process::id(),
        chrono::Local::now().timestamp_millis()
    );
    let tmp_flac_real = parent_dir.join(&tmp_name);

    // Prefer ASCII 8.3 short path for flac.exe CLI so it can seek and write full MD5 + SEEKTABLE
    // directly inside the target output folder.
    let cli_out_path = if parent_dir.to_str().map(|s| s.is_ascii()).unwrap_or(false) {
        Some(tmp_flac_real.to_string_lossy().to_string())
    } else {
        to_short_path_ascii(parent_dir).map(|short_dir| format!("{short_dir}\\{tmp_name}"))
    };

    if let Some(out_arg) = cli_out_path {
        let mut child = Command::new(flac_bin)
            .args([
                "--silent",
                "--force",
                "--force-raw-format",
                "--endian=little",
                "--sign=signed",
                &format!("--channels={channels}"),
                &format!("--bps={bits_per_sample}"),
                &format!("--sample-rate={sample_rate}"),
                &format!("--input-size={total_input_bytes}"),
                "--seekpoint=10s",
                "-5",
                "-o",
                &out_arg,
                "-",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .with_context(|| format!("failed to spawn {}", flac_bin.display()))?;

        let mut stdin = child.stdin.take().ok_or_else(|| anyhow!("missing stdin"))?;
        let mut chunk_buf = Vec::with_capacity(65536 * bytes_per_sample);
        for chunk in samples_i32.chunks(65536) {
            chunk_buf.clear();
            if bits_per_sample == 24 {
                for &s in chunk {
                    let b = s.to_le_bytes();
                    chunk_buf.extend_from_slice(&b[0..3]);
                }
            } else {
                for &s in chunk {
                    let b = (s as i16).to_le_bytes();
                    chunk_buf.extend_from_slice(&b);
                }
            }
            stdin.write_all(&chunk_buf)?;
        }
        drop(stdin);

        let output = child.wait_with_output()?;
        if !output.status.success() || !tmp_flac_real.exists() {
            let _ = std::fs::remove_file(&tmp_flac_real);
            let err_msg = String::from_utf8_lossy(&output.stderr);
            anyhow::bail!(
                "external flac encoder failed (exit={:?}): {err_msg}",
                output.status.code()
            );
        }

        if path.exists() {
            let _ = std::fs::remove_file(path);
        }
        std::fs::rename(&tmp_flac_real, path)?;
        return Ok(());
    }

    // Fallback when 8.3 short names are disabled on a non-ASCII drive: pipe via stdout directly
    // to target file (still zero files outside the target folder).
    let mut child = Command::new(flac_bin)
        .args([
            "--silent",
            "--force-raw-format",
            "--endian=little",
            "--sign=signed",
            &format!("--channels={channels}"),
            &format!("--bps={bits_per_sample}"),
            &format!("--sample-rate={sample_rate}"),
            &format!("--input-size={total_input_bytes}"),
            "--seekpoint=10s",
            "-5",
            "-c",
            "-",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("failed to spawn {}", flac_bin.display()))?;

    let mut stdin = child.stdin.take().ok_or_else(|| anyhow!("missing stdin"))?;
    let mut stdout = child.stdout.take().ok_or_else(|| anyhow!("missing stdout"))?;
    let out_path = path.to_path_buf();
    let reader_handle = std::thread::spawn(move || -> Result<u64> {
        let mut out_file = std::fs::File::create(&out_path)?;
        Ok(std::io::copy(&mut stdout, &mut out_file)?)
    });

    let mut chunk_buf = Vec::with_capacity(65536 * bytes_per_sample);
    for chunk in samples_i32.chunks(65536) {
        chunk_buf.clear();
        if bits_per_sample == 24 {
            for &s in chunk {
                let b = s.to_le_bytes();
                chunk_buf.extend_from_slice(&b[0..3]);
            }
        } else {
            for &s in chunk {
                let b = (s as i16).to_le_bytes();
                chunk_buf.extend_from_slice(&b);
            }
        }
        stdin.write_all(&chunk_buf)?;
    }
    drop(stdin);

    let output = child.wait_with_output()?;
    let bytes_written = reader_handle
        .join()
        .map_err(|_| anyhow!("flac stdout reader thread panicked"))??;
    if !output.status.success() || bytes_written < 42 {
        let err_msg = String::from_utf8_lossy(&output.stderr);
        anyhow::bail!(
            "external flac encoder failed (exit={:?}, bytes={bytes_written}): {err_msg}",
            output.status.code()
        );
    }
    Ok(())
}

/// Extensible FLAC encoder: prefers official Xiph `flac.exe` (streaming low-memory, fastest),
/// falls back to built-in pure-Rust `flacenc` (supports up to 192kHz+ / 24-bit).
pub fn write_flac_pcm(
    path: &Path,
    samples_i32: &[i32],
    sample_rate: u32,
    channels: u16,
    bits_per_sample: u16,
) -> Result<String> {
    if let Some(flac_bin) = find_flac_binary() {
        encode_flac_via_external(
            &flac_bin,
            path,
            samples_i32,
            sample_rate,
            channels,
            bits_per_sample,
        )?;
        return Ok(format!("external-flac ({})", flac_bin.display()));
    }

    if sample_rate > 96_000 {
        anyhow::bail!(
            "当前采样率 {sample_rate} Hz 超过内置纯 Rust flacenc 上限 (96000 Hz)，且未检测到外部 flac.exe；请将 Xiph 官方 flac.exe 放到程序同目录或系统 PATH，或将 Windows 输出采样率调至 ≤96 kHz"
        );
    }

    let config = flacenc::config::Encoder::default()
        .into_verified()
        .map_err(|(_, e)| anyhow!("flacenc config verify failed: {e:?}"))?;
    let source = flacenc::source::MemSource::from_samples(
        samples_i32,
        channels as usize,
        bits_per_sample as usize,
        sample_rate as usize,
    );
    let flac_stream = flacenc::encode_with_fixed_block_size(&config, source, config.block_size)
        .map_err(|e| anyhow!("flacenc encode failed: {e:?}"))?;

    let mut sink = ByteSink::new();
    flac_stream
        .write(&mut sink)
        .map_err(|e| anyhow!("flacenc write failed: {e:?}"))?;
    let mut raw = sink.into_inner();
    // flacenc emits STREAMINFO as the sole (last=true) metadata block.
    // Clear STREAMINFO's last-block bit and append a small trailing PADDING block so lofty
    // and standard FLAC parsers see subsequent VorbisComments & PICTURE blocks cleanly.
    if raw.len() >= 42 && &raw[0..4] == b"fLaC" && (raw[4] & 0x7F) == 0 && (raw[4] & 0x80) != 0 {
        raw[4] &= 0x7F;
        let padding_block: [u8; 8] = [0x81, 0x00, 0x00, 0x04, 0x00, 0x00, 0x00, 0x00];
        raw.splice(42..42, padding_block);
    }
    std::fs::write(path, &raw)?;
    Ok("builtin-flacenc".to_string())
}

fn detect_mime(bytes: &[u8]) -> MimeType {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        MimeType::Png
    } else {
        MimeType::Jpeg
    }
}

pub fn write_and_verify_flac_tags(
    flac_path: &Path,
    title: &str,
    artist: &str,
    album: &str,
    lyrics: Option<&str>,
    cover_bytes: Option<&[u8]>,
) -> Result<TagVerifyResult> {
    let mut tagged_file = Probe::open(flac_path)
        .context("Probe::open failed")?
        .read()
        .context("lofty read failed")?;

    let tag_type = tagged_file.primary_tag_type();
    if tagged_file.tag(tag_type).is_none() {
        tagged_file.insert_tag(Tag::new(tag_type));
    }
    let tag = tagged_file
        .tag_mut(tag_type)
        .ok_or_else(|| anyhow!("failed to get mutable tag"))?;

    if !title.is_empty() {
        tag.set_title(title.to_string());
    }
    if !artist.is_empty() {
        tag.set_artist(artist.to_string());
    }
    if !album.is_empty() {
        tag.set_album(album.to_string());
    }
    if let Some(lrc) = lyrics {
        if !lrc.trim().is_empty() {
            tag.insert_text(ItemKey::Lyrics, lrc.to_string());
        }
    }
    if let Some(img) = cover_bytes {
        if !img.is_empty() {
            let pic = Picture::new_unchecked(
                PictureType::CoverFront,
                Some(detect_mime(img)),
                None,
                img.to_vec(),
            );
            tag.push_picture(pic);
        }
    }

    // Use AudioFile::save_to_path on tagged_file so FLAC VorbisComments + PICTURE blocks are persisted
    tagged_file
        .save_to_path(flac_path, WriteOptions::default())
        .context("lofty tagged_file.save_to_path failed")?;

    // Read back for verification
    let verified = Probe::open(flac_path)?.read()?;
    let props_dur = verified.properties().duration().as_secs_f64();
    let rtag = verified.primary_tag();
    let title_readback = rtag.and_then(|t| t.title().map(|s| s.to_string()));
    let artist_readback = rtag.and_then(|t| t.artist().map(|s| s.to_string()));
    let album_readback = rtag.and_then(|t| t.album().map(|s| s.to_string()));
    let picture_count = rtag.map(|t| t.pictures().len()).unwrap_or(0);
    let has_lyrics_tag = rtag
        .and_then(|t| t.get_string(&ItemKey::Lyrics))
        .map(|s| !s.is_empty())
        .unwrap_or(false);

    Ok(TagVerifyResult {
        title_readback,
        artist_readback,
        album_readback,
        picture_count,
        has_lyrics_tag,
        duration_readback_secs: props_dur,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_flacenc_encodes_96khz_24bit_and_verifies_tags() {
        let sr = 96_000u32;
        let frames = 9_600usize; // 0.1s stereo
        let mut samples = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let v = (((i as f64 / sr as f64) * 440.0 * std::f64::consts::TAU).sin() * 2_000_000.0)
                as i32;
            samples.push(v);
            samples.push(v);
        }

        let path = std::env::temp_dir().join(format!(
            "teng_test_96k24b_{}.flac",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&path);

        let config = flacenc::config::Encoder::default().into_verified().unwrap();
        let source = flacenc::source::MemSource::from_samples(&samples, 2, 24, sr as usize);
        let stream = flacenc::encode_with_fixed_block_size(&config, source, config.block_size)
            .expect("96kHz 24-bit flacenc encode");
        let mut sink = ByteSink::new();
        stream.write(&mut sink).unwrap();
        let mut raw = sink.into_inner();
        if raw.len() >= 42 && &raw[0..4] == b"fLaC" && (raw[4] & 0x7F) == 0 && (raw[4] & 0x80) != 0 {
            raw[4] &= 0x7F;
            let padding_block: [u8; 8] = [0x81, 0x00, 0x00, 0x04, 0x00, 0x00, 0x00, 0x00];
            raw.splice(42..42, padding_block);
        }
        std::fs::write(&path, &raw).unwrap();

        let verify = write_and_verify_flac_tags(
            &path,
            "Test 96k",
            "Tester",
            "Album",
            Some("[00:00.00]Hello"),
            None,
        )
        .expect("write_and_verify_flac_tags");

        assert_eq!(verify.title_readback.as_deref(), Some("Test 96k"));
        assert!(verify.has_lyrics_tag);
        assert!((verify.duration_readback_secs - 0.1).abs() < 0.02);

        let _ = std::fs::remove_file(&path);
    }
}
