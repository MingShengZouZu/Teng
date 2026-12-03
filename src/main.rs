use teng::{audio, metadata, process, smtc};

use anyhow::Result;
use clap::{Parser, Subcommand};
use serde::Serialize;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Parser, Debug)]
#[command(
    name = "teng",
    version,
    about = "誊 (Teng) - 逐进程无损音频录制与归档工具"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand, Debug)]
enum Commands {
    /// Inspect system default audio format, active SMTC sessions, and music processes.
    Probe {
        /// Continuously poll SMTC every 500ms for N seconds to observe track-switch lag.
        #[arg(long)]
        watch_secs: Option<u64>,
    },
    /// Run a full v0 single-track capture + SMTC + API metadata + FLAC tagging + seam report.
    Record {
        /// Target process name (e.g. foobar2000.exe, vlc.exe, chrome.exe).
        #[arg(short, long)]
        process: Option<String>,

        /// Target PID (overrides --process if provided).
        #[arg(long)]
        pid: Option<u32>,

        /// Fixed capture duration in seconds (omit to use --auto-track or default 15s).
        #[arg(short, long)]
        duration: Option<u64>,

        /// Automatically stop when SMTC track changes or continuous silence exceeds threshold.
        #[arg(long, default_value_t = false)]
        auto_track: bool,

        /// Silence duration (secs) to auto-stop in --auto-track mode after sound starts.
        #[arg(long, default_value_t = 3.0)]
        silence_stop_secs: f64,

        /// Capture sample rate (defaults to Windows default render device mix sample rate).
        #[arg(long)]
        sample_rate: Option<u32>,

        /// Output FLAC bit depth (24 or 16; default 24 to preserve full 32-bit float dynamic range).
        #[arg(long, default_value_t = 24)]
        bits: u16,

        /// Output directory for wav, flac, cover, and seam report json.
        #[arg(short, long, default_value = "out")]
        out_dir: PathBuf,

        /// Also query public LRCLIB metadata API for optional synchronized lyrics.
        #[arg(long, default_value_t = true)]
        fetch_api: bool,

        /// Embed LRC lyrics into FLAC tags (default false to align with official releases).
        #[arg(long, default_value_t = false)]
        embed_lyrics: bool,

        /// Trim leading and trailing silence before encoding FLAC.
        #[arg(long, default_value_t = true)]
        trim_silence: bool,
    },
    /// Encode an existing captured WAV into FLAC (supports 192kHz/24-bit) and embed tags/cover/lyrics.
    Pack {
        /// Path to existing WAV file.
        #[arg(short, long)]
        wav: PathBuf,

        /// Output FLAC path (defaults to same path with .flac extension).
        #[arg(short, long)]
        out: Option<PathBuf>,

        /// Output bit depth (24 or 16; default 24).
        #[arg(long, default_value_t = 24)]
        bits: u16,

        /// Override track title (otherwise read from current SMTC session).
        #[arg(long)]
        title: Option<String>,

        /// Override artist (otherwise read from current SMTC session).
        #[arg(long)]
        artist: Option<String>,

        /// Override album (otherwise read from current SMTC session).
        #[arg(long)]
        album: Option<String>,

        /// Process hint for SMTC cover/metadata lookup.
        #[arg(long)]
        process: Option<String>,

        /// Embed LRC lyrics into FLAC tags (default false to align with official releases).
        #[arg(long, default_value_t = false)]
        embed_lyrics: bool,
    },
}

#[derive(Debug, Clone, Serialize)]
struct SmtcEvent {
    offset_secs: f64,
    track_key: String,
    playback_status: String,
    duration_secs: Option<f64>,
    position_secs: Option<f64>,
    has_thumbnail: bool,
}

#[derive(Debug, Serialize)]
struct SeamReport {
    target_process_name: String,
    target_pid: u32,
    wall_started_at: String,
    wall_ended_at: String,
    system_default_audio: Option<audio::SystemAudioFormat>,
    capture_stats: audio::CaptureStats,
    sample_rate_aligned: Option<bool>,
    smtc_initial: Option<smtc::SmtcSnapshot>,
    smtc_events: Vec<SmtcEvent>,
    window_titles_fallback: Vec<String>,
    api_meta: Option<metadata::ApiTrackMeta>,
    duration_diff_vs_smtc_secs: Option<f64>,
    duration_diff_vs_api_secs: Option<f64>,
    duration_check_pass_2s: Option<bool>,
    cover_source: String,
    tag_verify: Option<metadata::TagVerifyResult>,
    wav_path: String,
    flac_path: String,
}

fn sanitize_filename(s: &str) -> String {
    let cleaned: String = s
        .chars()
        .map(|c| match c {
            '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            _ => c,
        })
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        "capture".to_string()
    } else {
        trimmed.to_string()
    }
}

fn cmd_probe(watch_secs: Option<u64>) -> Result<()> {
    println!("=== 1. Windows 默认音频输出格式 (Shared Mode MixFormat) ===");
    match audio::query_default_render_format() {
        Ok(fmt) => println!(
            "  采样率: {} Hz | 声道: {} | 位深: {} bit | FormatTag: {}",
            fmt.sample_rate, fmt.channels, fmt.bits_per_sample, fmt.format_tag
        ),
        Err(e) => println!("  查询失败: {e}"),
    }

    println!("\n=== 2. 可用桌面音频进程与窗口标题 ===");
    let procs = process::list_music_like_processes()?;
    if procs.is_empty() {
        println!("  (未发现带可见窗口的桌面音频进程)");
    } else {
        for p in &procs {
            println!(
                "  PID={:<6} PPID={:<6} {:<24} Titles={:?}",
                p.pid, p.parent_pid, p.name, p.window_titles
            );
        }
    }

    println!("\n=== 3. 当前 Windows SMTC / GSMTC 媒体会话 ===");
    let sessions = smtc::list_smtc_sessions(false)?;
    if sessions.is_empty() {
        println!("  (当前无活跃 SMTC 媒体会话；请先在目标应用中播放音频)");
    } else {
        for (i, s) in sessions.iter().enumerate() {
            println!(
                "  [{i}] App={} | Status={} | Title={:?} | Artist={:?} | Album={:?} | Pos={:?}s / Dur={:?}s | Thumb={}",
                s.app_id,
                s.playback_status,
                s.title,
                s.artist,
                s.album,
                s.position_secs.map(|v| (v * 10.0).round() / 10.0),
                s.duration_secs.map(|v| (v * 10.0).round() / 10.0),
                s.has_thumbnail
            );
        }
    }

    if let Some(secs) = watch_secs {
        println!("\n=== 4. SMTC 实时监听 ({secs}s, 每 300ms 轮询) ===");
        let start = Instant::now();
        let mut last_key = String::new();
        while start.elapsed() < Duration::from_secs(secs) {
            if let Ok(Some(s)) = smtc::find_matching_session(None, false) {
                let key = format!(
                    "{} | {} | thumb={}",
                    s.playback_status,
                    s.track_key(),
                    s.has_thumbnail
                );
                if key != last_key {
                    println!(
                        "  [+{:6.2}s] App={} | {} | Pos={:?}s / Dur={:?}s",
                        start.elapsed().as_secs_f64(),
                        s.app_id,
                        key,
                        s.position_secs.map(|v| (v * 10.0).round() / 10.0),
                        s.duration_secs.map(|v| (v * 10.0).round() / 10.0),
                    );
                    last_key = key;
                }
            }
            std::thread::sleep(Duration::from_millis(300));
        }
    }

    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn cmd_record(
    process_name: Option<String>,
    pid_opt: Option<u32>,
    duration_opt: Option<u64>,
    auto_track: bool,
    silence_stop_secs: f64,
    sample_rate_opt: Option<u32>,
    output_bits: u16,
    out_dir: PathBuf,
    fetch_api: bool,
    embed_lyrics: bool,
    trim_silence: bool,
) -> Result<()> {
    let output_bits = if output_bits == 16 { 16 } else { 24 };
    let sys_fmt = audio::query_default_render_format().ok();

    let (target_pid, target_name, window_titles) = if let Some(pid) = pid_opt {
        let all = process::list_processes()?;
        let found = all.into_iter().find(|p| p.pid == pid);
        let name = found
            .as_ref()
            .map(|p| p.name.clone())
            .unwrap_or_else(|| format!("pid-{pid}"));
        let titles = found.map(|p| p.window_titles).unwrap_or_default();
        (pid, name, titles)
    } else if let Some(ref pname) = process_name {
        let p = process::resolve_target_process(pname)?;
        (p.pid, p.name, p.window_titles)
    } else {
        anyhow::bail!("请指定 --process <进程名> 或 --pid <PID>");
    };

    let sample_rate = sample_rate_opt
        .or_else(|| sys_fmt.as_ref().map(|f| f.sample_rate))
        .unwrap_or(44100);
    let channels = 2u16;

    println!("=== v0 点火配置 ===");
    println!("  目标进程: {target_name} (PID={target_pid}, 含子进程树)");
    if let Some(ref f) = sys_fmt {
        println!(
            "  系统默认音频: {} Hz / {} ch / {} bit (采样率对齐={})",
            f.sample_rate,
            f.channels,
            f.bits_per_sample,
            f.sample_rate == sample_rate
        );
    }
    println!("  捕获格式: {sample_rate} Hz / {channels} ch / 32-bit IEEE Float -> {output_bits}-bit FLAC");

    // Capture initial SMTC snapshot (including thumbnail)
    let smtc_initial = smtc::find_matching_session(Some(&target_name), true)?;
    if let Some(ref s) = smtc_initial {
        println!(
            "  SMTC 初始识别: {:?} - {:?} | Status={} | Dur={:?}s | Thumb={}",
            s.artist, s.title, s.playback_status, s.duration_secs, s.has_thumbnail
        );
    } else {
        println!("  SMTC 初始识别: (无匹配会话，将记录窗口标题兜底: {:?})", window_titles);
    }

    let stop_flag = Arc::new(AtomicBool::new(false));
    let events: Arc<Mutex<Vec<SmtcEvent>>> = Arc::new(Mutex::new(Vec::new()));

    // Spawn SMTC watcher thread
    let watcher_stop = stop_flag.clone();
    let watcher_events = events.clone();
    let watcher_hint = target_name.clone();
    let initial_key = smtc_initial.as_ref().map(|s| s.track_key());
    let watcher_start = Instant::now();

    let watcher_handle = std::thread::spawn(move || {
        let mut last_key = initial_key.clone().unwrap_or_default();
        let mut last_status = String::new();
        let mut saw_playing = false;
        let mut max_seen_pos: f64 = 0.0;
        while !watcher_stop.load(Ordering::Relaxed) {
            if let Ok(Some(s)) = smtc::find_matching_session(Some(&watcher_hint), false) {
                let key = s.track_key();
                let pos = s.position_secs.unwrap_or(0.0);
                if s.playback_status == "Playing" {
                    saw_playing = true;
                    if pos > max_seen_pos {
                        max_seen_pos = pos;
                    }
                }

                // Detect repeat-one wrap-around (position jumps back near 0 after >15s playback)
                let wrapped_around = auto_track
                    && saw_playing
                    && max_seen_pos > 15.0
                    && s.playback_status == "Playing"
                    && pos < 3.0;

                if key != last_key || s.playback_status != last_status || wrapped_around {
                    let offset = watcher_start.elapsed().as_secs_f64();
                    println!(
                        "  [SMTC +{offset:6.2}s] {} | {} | pos={:?}s",
                        s.playback_status,
                        key,
                        s.position_secs.map(|v| (v * 10.0).round() / 10.0)
                    );
                    if let Ok(mut guard) = watcher_events.lock() {
                        guard.push(SmtcEvent {
                            offset_secs: offset,
                            track_key: key.clone(),
                            playback_status: s.playback_status.clone(),
                            duration_secs: s.duration_secs,
                            position_secs: s.position_secs,
                            has_thumbnail: s.has_thumbnail,
                        });
                    }
                    // 1) Track title/artist changed
                    if auto_track
                        && !last_key.is_empty()
                        && key != last_key
                        && !key.trim_matches('-').trim().is_empty()
                    {
                        println!("  [auto-track] 检测到 SMTC 音频切换，停止本段录制。");
                        watcher_stop.store(true, Ordering::Relaxed);
                        break;
                    }
                    // 2) Track finished (Playing -> Stopped)
                    if auto_track && saw_playing && s.playback_status == "Stopped" {
                        println!("  [auto-track] 检测到本首播放结束 (Stopped)，精准截断停止。");
                        watcher_stop.store(true, Ordering::Relaxed);
                        break;
                    }
                    // 3) Single-track repeat wrap-around
                    if wrapped_around {
                        println!("  [auto-track] 检测到循环回绕，精准截断停止。");
                        watcher_stop.store(true, Ordering::Relaxed);
                        break;
                    }
                    last_key = key;
                    last_status = s.playback_status;
                }
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    });

    let max_duration = if let Some(d) = duration_opt {
        Some(Duration::from_secs(d))
    } else if auto_track {
        Some(Duration::from_secs(600)) // safety cap 10 min
    } else {
        Some(Duration::from_secs(15))
    };

    println!(
        "\n>>> 开始逐进程 WASAPI Process Loopback 捕获 (max={:?}, auto_track={})...",
        max_duration, auto_track
    );
    let cap = audio::capture_process_audio(
        &audio::CaptureConfig {
            target_pid,
            sample_rate,
            channels,
            output_bits,
            max_duration,
            silence_stop_secs: if auto_track {
                Some(silence_stop_secs)
            } else {
                None
            },
            trim_silence,
            gate_open: None,
            discard_preroll: None,
        },
        stop_flag.clone(),
    )?;

    stop_flag.store(true, Ordering::Relaxed);
    let _ = watcher_handle.join();

    // Refresh SMTC thumbnail once more if initial had none
    let smtc_final = if smtc_initial
        .as_ref()
        .and_then(|s| s.thumbnail_bytes.as_ref())
        .is_some()
    {
        smtc_initial.clone()
    } else {
        smtc::find_matching_session(Some(&target_name), true)
            .ok()
            .flatten()
            .or(smtc_initial.clone())
    };

    let title = smtc_final
        .as_ref()
        .map(|s| s.title.clone())
        .filter(|s| !s.is_empty())
        .or_else(|| window_titles.first().cloned())
        .unwrap_or_else(|| "UnknownTitle".to_string());
    let artist = smtc_final
        .as_ref()
        .map(|s| s.artist.clone())
        .unwrap_or_default();
    let album = smtc_final
        .as_ref()
        .map(|s| s.album.clone())
        .unwrap_or_default();

    let recorded_events = events.lock().unwrap().clone();
    let smtc_dur = smtc_final
        .as_ref()
        .and_then(|s| s.duration_secs)
        .or_else(|| recorded_events.iter().rev().find_map(|e| e.duration_secs));

    // Optional public metadata lookup via LRCLIB
    let api_meta = if fetch_api && title != "UnknownTitle" {
        println!(">>> 旁路查询官方封面/元数据 (title={title:?}, artist={artist:?}, embed_lyrics={embed_lyrics})...");
        let m = metadata::fetch_public_meta(&title, &artist, &album, smtc_dur, embed_lyrics);
        if let Some(ref meta) = m {
            if let Some(ref reason) = meta.rejected_reason {
                println!("  旁路校验拦截: {reason}");
            } else {
                println!(
                    "  旁路命中 [{}]: {:?} - {:?} | dur={:?}s | cover={} | lyrics={}",
                    meta.source,
                    meta.artist,
                    meta.title,
                    meta.duration_secs,
                    meta.cover_bytes.is_some(),
                    meta.has_lyrics
                );
            }
        } else {
            println!("  旁路未命中，使用 SMTC 原生数据");
        }
        m
    } else {
        None
    };

    std::fs::create_dir_all(&out_dir)?;
    let base_name = sanitize_filename(&if artist.is_empty() {
        title.clone()
    } else {
        format!("{artist} - {title}")
    });
    let wav_path = out_dir.join(format!("{base_name}.wav"));
    let flac_path = out_dir.join(format!("{base_name}.flac"));
    let report_path = out_dir.join(format!("{base_name}.report.json"));

    metadata::write_wav_f32(&wav_path, &cap.samples_f32, sample_rate, channels)?;
    let samples_i32 = audio::quantize_f32_to_i32(&cap.samples_f32, output_bits);
    let encoder_used = metadata::write_flac_pcm(&flac_path, &samples_i32, sample_rate, channels, output_bits)?;
    println!("  FLAC 编码器: {encoder_used}");

    let (cover_source, cover_bytes) = if let Some(ref bytes) = smtc_final
        .as_ref()
        .and_then(|s| s.thumbnail_bytes.clone())
    {
        (format!("smtc-thumbnail ({} B)", bytes.len()), Some(bytes.clone()))
    } else {
        ("none".to_string(), None)
    };

    let final_album = if !album.is_empty() {
        album.clone()
    } else {
        api_meta
            .as_ref()
            .filter(|m| m.rejected_reason.is_none())
            .and_then(|m| m.album.clone())
            .unwrap_or_default()
    };
    let final_lyrics = if embed_lyrics {
        api_meta
            .as_ref()
            .filter(|m| m.rejected_reason.is_none())
            .and_then(|m| m.lyrics.as_deref())
    } else {
        None
    };

    let tag_verify = if !cap.samples_f32.is_empty() {
        Some(metadata::write_and_verify_flac_tags(
            &flac_path,
            &title,
            &artist,
            &final_album,
            final_lyrics,
            cover_bytes.as_deref(),
        )?)
    } else {
        None
    };

    let effective_dur = cap.stats.trimmed_duration_secs;
    let diff_smtc = smtc_dur.map(|d| effective_dur - d);
    let api_dur = api_meta
        .as_ref()
        .filter(|m| m.rejected_reason.is_none())
        .and_then(|m| m.duration_secs);
    let diff_api = api_dur.map(|d| effective_dur - d);
    let check_pass = diff_smtc.or(diff_api).map(|d| d.abs() <= 2.0);

    let report = SeamReport {
        target_process_name: target_name,
        target_pid,
        wall_started_at: cap.wall_started_at.to_rfc3339(),
        wall_ended_at: cap.wall_ended_at.to_rfc3339(),
        sample_rate_aligned: sys_fmt.as_ref().map(|f| f.sample_rate == sample_rate),
        system_default_audio: sys_fmt,
        capture_stats: cap.stats.clone(),
        smtc_initial: smtc_final,
        smtc_events: recorded_events,
        window_titles_fallback: window_titles,
        api_meta,
        duration_diff_vs_smtc_secs: diff_smtc,
        duration_diff_vs_api_secs: diff_api,
        duration_check_pass_2s: check_pass,
        cover_source: cover_source.clone(),
        tag_verify: tag_verify.clone(),
        wav_path: wav_path.display().to_string(),
        flac_path: flac_path.display().to_string(),
    };

    std::fs::write(&report_path, serde_json::to_string_pretty(&report)?)?;

    println!("\n================ v0 接缝偏差体检报告 ================");
    println!(
        "  [1. 音频捕获] 原始时长={:.2}s | 去静音有效时长={:.2}s (前静音 {:.2}s, 后静音 {:.2}s)",
        cap.stats.raw_duration_secs,
        cap.stats.trimmed_duration_secs,
        cap.stats.leading_silence_secs,
        cap.stats.trailing_silence_secs
    );
    println!(
        "  [   质量指标] {} -> {}-bit FLAC | 采样率={} Hz (与系统对齐={:?})",
        cap.stats.capture_format,
        cap.stats.output_bits_per_sample,
        cap.stats.sample_rate,
        report.sample_rate_aligned
    );
    println!(
        "  [   动态削波] 峰值={:.1} dBFS | RMS={:.1} dBFS | 削波样本={} | 不连续包={} | 静音包={}",
        cap.stats.peak_dbfs,
        cap.stats.rms_dbfs,
        cap.stats.clipped_samples,
        cap.stats.discontinuity_count,
        cap.stats.silent_packet_count
    );
    println!(
        "  [   有效位深] 低8位非零比={:.1}% -> {}",
        cap.stats.low8_nonzero_ratio * 100.0,
        cap.stats.effective_bit_depth_hint
    );
    if let Some(ref be) = cap.stats.band_energy {
        println!(
            "  [   频谱诊断] 0-16k:{:.1}dB | 16-20k:{:.1}dB | 20-22k:{:.1}dB | 22-24k:{:?}dB -> {}",
            be.band_0_16k_db,
            be.band_16_20k_db,
            be.band_20_22k_db,
            be.band_22_24k_db,
            be.bandwidth_verdict
        );
    }
    println!(
        "  [2. 时长对账] SMTC时长差={:?}s | API时长差={:?}s | ±2s校验={:?}",
        diff_smtc.map(|v| (v * 100.0).round() / 100.0),
        diff_api.map(|v| (v * 100.0).round() / 100.0),
        check_pass
    );
    println!(
        "  [3. 标签回读] 封面来源={} | 回读结果={:?}",
        cover_source, tag_verify
    );
    println!("  [4. 产出文件]");
    println!("    WAV   : {}", wav_path.display());
    println!("    FLAC  : {}", flac_path.display());
    println!("    Report: {}", report_path.display());
    println!("=====================================================");

    Ok(())
}

fn cmd_pack(
    wav_path: PathBuf,
    out_opt: Option<PathBuf>,
    bits: u16,
    title_opt: Option<String>,
    artist_opt: Option<String>,
    album_opt: Option<String>,
    process_hint: Option<String>,
    embed_lyrics: bool,
) -> Result<()> {
    let output_bits = if bits == 16 { 16 } else { 24 };
    println!(">>> 读取 WAV: {}", wav_path.display());
    let (samples_f32, sample_rate, channels) = metadata::read_wav_f32(&wav_path)?;
    let dur_secs = (samples_f32.len() / channels as usize) as f64 / sample_rate as f64;
    println!(
        "  WAV 参数: {sample_rate} Hz / {channels} ch | 时长={dur_secs:.2}s | 样本数={}",
        samples_f32.len()
    );

    let smtc_snap = smtc::find_matching_session(process_hint.as_deref(), true)
        .ok()
        .flatten();

    let title = title_opt
        .or_else(|| smtc_snap.as_ref().map(|s| s.title.clone()).filter(|s| !s.is_empty()))
        .unwrap_or_else(|| "UnknownTitle".to_string());
    let artist = artist_opt
        .or_else(|| smtc_snap.as_ref().map(|s| s.artist.clone()))
        .unwrap_or_default();
    let album = album_opt
        .or_else(|| smtc_snap.as_ref().map(|s| s.album.clone()))
        .unwrap_or_default();

    println!(">>> 旁路查询官方 500x500 封面/元数据 (title={title:?}, artist={artist:?}, embed_lyrics={embed_lyrics})...");
    let api_meta = metadata::fetch_public_meta(&title, &artist, &album, Some(dur_secs), embed_lyrics);
    if let Some(ref m) = api_meta {
        println!(
            "  旁路命中 [{}]: cover={} | lyrics={} | rejected={:?}",
            m.source,
            m.cover_bytes.is_some(),
            m.has_lyrics,
            m.rejected_reason
        );
    }

    let flac_path = out_opt.unwrap_or_else(|| wav_path.with_extension("flac"));
    println!(">>> 编码 {sample_rate} Hz / {output_bits}-bit 无损 FLAC...");
    let samples_i32 = audio::quantize_f32_to_i32(&samples_f32, output_bits);
    let encoder_used =
        metadata::write_flac_pcm(&flac_path, &samples_i32, sample_rate, channels, output_bits)?;
    let flac_size = std::fs::metadata(&flac_path)?.len();
    println!(
        "  编码完成 [{encoder_used}]: {} ({:.2} MB)",
        flac_path.display(),
        flac_size as f64 / 1024.0 / 1024.0
    );

    let (cover_source, cover_bytes) = if let Some(ref bytes) = smtc_snap
        .as_ref()
        .and_then(|s| s.thumbnail_bytes.clone())
    {
        (format!("smtc-thumbnail ({} B)", bytes.len()), Some(bytes.clone()))
    } else {
        ("none".to_string(), None)
    };

    let lyrics = if embed_lyrics {
        api_meta
            .as_ref()
            .filter(|m| m.rejected_reason.is_none())
            .and_then(|m| m.lyrics.as_deref())
    } else {
        None
    };

    let verify = metadata::write_and_verify_flac_tags(
        &flac_path,
        &title,
        &artist,
        &album,
        lyrics,
        cover_bytes.as_deref(),
    )?;
    println!("  封面来源: {cover_source}");
    println!("  标签回读: {verify:?}");
    Ok(())
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    match cli.command {
        Commands::Probe { watch_secs } => cmd_probe(watch_secs),
        Commands::Record {
            process,
            pid,
            duration,
            auto_track,
            silence_stop_secs,
            sample_rate,
            bits,
            out_dir,
            fetch_api,
            embed_lyrics,
            trim_silence,
        } => cmd_record(
            process,
            pid,
            duration,
            auto_track,
            silence_stop_secs,
            sample_rate,
            bits,
            out_dir,
            fetch_api,
            embed_lyrics,
            trim_silence,
        ),
        Commands::Pack {
            wav,
            out,
            bits,
            title,
            artist,
            album,
            process,
            embed_lyrics,
        } => cmd_pack(wav, out, bits, title, artist, album, process, embed_lyrics),
    }
}
