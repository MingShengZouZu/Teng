use super::{
    smtc_matches_target, AppState, MeterEvent, RecordRequest, TrackDoneEvent,
};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::Emitter;
use teng::naming::{allocate_unique_track_dir, sanitize_filename};
use teng::{audio, metadata, process, smtc};

pub(crate) fn run_recording_loop(
    req: RecordRequest,
    app: tauri::AppHandle,
    state: Arc<AppState>,
) -> anyhow::Result<()> {
    let target_proc = match process::resolve_target_process(&req.process_name) {
        Ok(p) => p,
        Err(e) => {
            let _ = app.emit("teng://error", format!("定位进程失败：{e}"));
            return Err(e);
        }
    };

    let output_bits = if req.bits == 16 { 16 } else { 24 };
    let out_dir = PathBuf::from(&req.out_dir);
    std::fs::create_dir_all(&out_dir)?;

    // Parse optional multi-song cruise queue (comma / Chinese-comma separated)
    let target_queue: Vec<String> = req
        .target_title
        .as_deref()
        .unwrap_or("")
        .split(|c| c == ',' || c == '，' || c == ';' || c == '；')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();
    let mut queue_idx: usize = 0;

    let mut is_first_track = true;
    loop {
        if state.continuous_stop.load(Ordering::Relaxed) {
            break;
        }

        let sys_fmt = audio::query_default_render_format().ok();
        let sample_rate = sys_fmt.as_ref().map(|f| f.sample_rate).unwrap_or(48000);
        let channels = 2u16;

        let smtc_initial = smtc::find_matching_session(Some(&target_proc.name), true)
            .ok()
            .flatten();

        // 00:00 gate & target-track lock logic:
        let initial_pos_opt = smtc_initial.as_ref().and_then(|s| s.position_secs);
        let initial_pos = initial_pos_opt.unwrap_or(0.0);
        let initial_playing = smtc_initial
            .as_ref()
            .map(|s| s.playback_status == "Playing")
            .unwrap_or(false);

        let target_query = target_queue.get(queue_idx).cloned();

        let init_matches_target = match (&target_query, &smtc_initial) {
            (Some(q), Some(s)) => smtc_matches_target(s, q),
            (Some(_), None) => false,
            (None, _) => true,
        };

        let near_zero = match initial_pos_opt {
            Some(pos) => pos <= 0.8,
            None => !initial_playing,
        };

        let start_open = if target_query.is_some() {
            init_matches_target && near_zero
        } else if !is_first_track {
            true
        } else {
            near_zero
        };
        let gate_open = Arc::new(AtomicBool::new(start_open));
        let discard_preroll = Arc::new(AtomicBool::new(false));

        #[derive(Clone)]
        enum GateMode {
            ManualWait,
            RoundTripCurrent { target_key: String },
            CruiseTarget { query: String, auto_skip: bool },
        }

        let init_key = smtc_initial
            .as_ref()
            .map(|s| s.track_key())
            .unwrap_or_default();

        let gate_mode = if start_open {
            GateMode::ManualWait
        } else if let Some(q) = target_query.clone() {
            if init_matches_target && req.send_next_key && !init_key.is_empty() {
                GateMode::RoundTripCurrent {
                    target_key: init_key.clone(),
                }
            } else {
                GateMode::CruiseTarget {
                    query: q,
                    auto_skip: req.send_next_key,
                }
            }
        } else if req.send_next_key && !init_key.is_empty() {
            GateMode::RoundTripCurrent {
                target_key: init_key.clone(),
            }
        } else {
            GateMode::ManualWait
        };

        if is_first_track && !start_open {
            match &gate_mode {
                GateMode::RoundTripCurrent { .. } => {
                    let _ = app.emit(
                        "teng://status",
                        "已锁定当前音频，正在通过系统媒体键回到 00:00 起录...",
                    );
                }
                GateMode::CruiseTarget { query, auto_skip } => {
                    if *auto_skip {
                        let _ = app.emit(
                            "teng://status",
                            format!("已开启队列定位：正在自动切换匹配「{query}」..."),
                        );
                    } else {
                        let _ = app.emit(
                            "teng://status",
                            format!("门控已锁定目标「{query}」，请手动切换至该音频自动开录"),
                        );
                    }
                }
                GateMode::ManualWait => {
                    let _ = app.emit(
                        "teng://status",
                        format!(
                            "当前进度 {:.0}s，已开启 00:00 门控与预录缓冲：请在播放端重播或切换，归零后自动开录",
                            initial_pos
                        ),
                    );
                }
            }
        }
        is_first_track = false;

        let stop_flag = Arc::new(AtomicBool::new(false));
        if let Ok(mut guard) = state.stop_flag.lock() {
            *guard = Some(stop_flag.clone());
        }

        let meter = Arc::new(audio::LiveMeter::default());

        // Spawn watcher thread: manages 00:00 gate opening, round-trip/cruise media keys, SMTC track end, and live meter
        let w_stop = stop_flag.clone();
        let w_gate = gate_open.clone();
        let w_discard = discard_preroll.clone();
        let w_meter = meter.clone();
        let w_app = app.clone();
        let w_hint = target_proc.name.clone();

        let captured_smtc: Arc<Mutex<Option<smtc::SmtcSnapshot>>> =
            Arc::new(Mutex::new(smtc_initial.clone()));
        let w_cap_smtc = captured_smtc.clone();

        let watcher = std::thread::spawn(move || {
            let mut last_key = init_key;
            let mut saw_playing_after_gate = false;
            let mut max_seen_pos: f64 = 0.0;
            let mut tick = 0u32;

            // Round-trip & cruise state
            let mut rt_sent_next = false;
            let mut rt_saw_away = false;
            let mut rt_sent_prev_at: Option<Instant> = None;
            let mut rt_prev_attempts: u32 = 0;

            let mut cruise_skips: u32 = 0;
            let mut cruise_last_skip: Option<Instant> = None;
            const MAX_CRUISE_SKIPS: u32 = 50;

            while !w_stop.load(Ordering::Relaxed) {
                let is_open = w_gate.load(Ordering::Relaxed);
                let peak = f32::from_bits(w_meter.peak_bits.load(Ordering::Relaxed));
                let frames = w_meter.frames.load(Ordering::Relaxed);
                let disc = w_meter.discontinuities.load(Ordering::Relaxed);
                let peak_db = if peak > 1e-6 {
                    20.0 * (peak as f64).log10()
                } else {
                    -120.0
                };
                let phase = if !is_open {
                    match &gate_mode {
                        GateMode::RoundTripCurrent { .. } => {
                            if rt_saw_away {
                                "正在切回本曲 00:00（预录缓冲待命）...".to_string()
                            } else {
                                "正在通过媒体键归零至 00:00（预录缓冲待命）...".to_string()
                            }
                        }
                        GateMode::CruiseTarget { query, auto_skip } => {
                            if *auto_skip {
                                format!("队列定位「{query}」(已切换 {cruise_skips}/{MAX_CRUISE_SKIPS} 次)...")
                            } else {
                                format!("门控锁定「{query}」，等待切换至目标音频...")
                            }
                        }
                        GateMode::ManualWait => {
                            "等待归零至 00:00 或切换 (预录缓冲待命)...".to_string()
                        }
                    }
                } else if saw_playing_after_gate {
                    "正在誊录音频流".to_string()
                } else {
                    "门控已就绪，等待播放开始...".to_string()
                };
                let _ = w_app.emit(
                    "teng://meter",
                    MeterEvent {
                        peak_linear: peak,
                        peak_dbfs: peak_db,
                        elapsed_secs: frames as f64 / sample_rate as f64,
                        discontinuities: disc,
                        phase,
                    },
                );

                // Poll SMTC every ~200ms (every 2 ticks of 100ms)
                if tick % 2 == 0 {
                    if let Ok(Some(s)) = smtc::find_matching_session(Some(&w_hint), false) {
                        let key = s.track_key();
                        let pos = s.position_secs.unwrap_or(0.0);

                        if !is_open {
                            let mut should_open = false;
                            let mut open_msg = "已捕获 00:00 起点，无缝转入正式誊录！".to_string();

                            match &gate_mode {
                                GateMode::RoundTripCurrent { target_key } => {
                                    // Wait 2 ticks (~200ms) so WASAPI + ring pre-roll is live before sending NEXT
                                    if !rt_sent_next && tick >= 2 {
                                        smtc::send_media_next_track();
                                        rt_sent_next = true;
                                    } else if rt_sent_next {
                                        let key_valid = !key.trim_matches('-').trim().is_empty();
                                        if key_valid && key != *target_key {
                                            // Multi-song playlist moved to next track: bounce back with PREV
                                            rt_saw_away = true;
                                            let can_send_prev = rt_prev_attempts == 0
                                                || (rt_prev_attempts < 2
                                                    && rt_sent_prev_at
                                                        .map(|t| t.elapsed() >= Duration::from_millis(1600))
                                                        .unwrap_or(false));
                                            if can_send_prev {
                                                smtc::send_media_prev_track();
                                                rt_sent_prev_at = Some(Instant::now());
                                                rt_prev_attempts += 1;
                                            }
                                        } else if key == *target_key {
                                            if rt_saw_away {
                                                // Returned to target track at 00:00!
                                                should_open = true;
                                                open_msg = "已切回本曲 00:00，无缝转入正式誊录！".to_string();
                                            } else if s.playback_status == "Playing"
                                                && s.position_secs.map(|p| p <= 1.5).unwrap_or(false)
                                            {
                                                // Single-song playlist restarted at 00:00!
                                                should_open = true;
                                            }
                                        }
                                    }
                                }
                                GateMode::CruiseTarget { query, auto_skip } => {
                                    if smtc_matches_target(&s, query) {
                                        should_open = true;
                                        open_msg = format!("已精准命中「{}」，无缝从 00:00 开录！", s.title);
                                    } else if *auto_skip {
                                        if cruise_skips >= MAX_CRUISE_SKIPS {
                                            let _ = w_app.emit(
                                                "teng://error",
                                                format!("已连续切换 {MAX_CRUISE_SKIPS} 次仍未匹配到「{query}」，已停止"),
                                            );
                                            w_stop.store(true, Ordering::Relaxed);
                                            break;
                                        }
                                        let ready_next = cruise_last_skip
                                            .map(|t| t.elapsed() >= Duration::from_millis(850))
                                            .unwrap_or(tick >= 2);
                                        if ready_next {
                                            smtc::send_media_next_track();
                                            cruise_skips += 1;
                                            cruise_last_skip = Some(Instant::now());
                                        }
                                    }
                                }
                                GateMode::ManualWait => {
                                    let track_switched = !last_key.is_empty()
                                        && key != last_key
                                        && !key.trim_matches('-').trim().is_empty();
                                    let reset_to_zero = s.playback_status == "Playing"
                                        && s.position_secs.map(|p| p <= 1.5).unwrap_or(false);
                                    should_open = track_switched || reset_to_zero;
                                }
                            }

                            if should_open {
                                // Discard pre-roll when opening after a media-key track switch so
                                // audio from the previous track cannot bleed into the new track's intro.
                                let discard = matches!(gate_mode, GateMode::RoundTripCurrent { .. })
                                    || (matches!(gate_mode, GateMode::CruiseTarget { .. }) && cruise_skips > 0);
                                if discard {
                                    w_discard.store(true, Ordering::Relaxed);
                                }
                                w_gate.store(true, Ordering::Relaxed);
                                // Fetch full snapshot WITH thumbnail when the gate opens
                                let full_snap = smtc::find_matching_session(Some(&w_hint), true)
                                    .ok()
                                    .flatten()
                                    .unwrap_or_else(|| s.clone());
                                if let Ok(mut g) = w_cap_smtc.lock() {
                                    let prev_thumb = g
                                        .as_ref()
                                        .filter(|prev| prev.track_key() == full_snap.track_key())
                                        .and_then(|prev| prev.thumbnail_bytes.clone());
                                    let mut merged = full_snap;
                                    if merged.thumbnail_bytes.is_none() {
                                        merged.thumbnail_bytes = prev_thumb;
                                    }
                                    *g = Some(merged);
                                }
                                if !key.trim_matches('-').trim().is_empty() {
                                    last_key = key;
                                }
                                if s.playback_status == "Playing" {
                                    saw_playing_after_gate = true;
                                    max_seen_pos = pos;
                                }
                                let _ = w_app.emit("teng://status", open_msg);
                            }
                        } else {
                            // Gate is open: track normal playback & end conditions
                            if s.playback_status == "Playing" {
                                saw_playing_after_gate = true;
                                if pos > max_seen_pos {
                                    max_seen_pos = pos;
                                }
                                // Always keep duration_secs & album in sync for the same track
                                // (players like QQ Music often update EndTime 200-500ms AFTER Title)
                                if let Ok(mut g) = w_cap_smtc.lock() {
                                    if let Some(ref mut cur) = *g {
                                        if cur.track_key() == s.track_key() {
                                            if s.duration_secs.is_some() {
                                                cur.duration_secs = s.duration_secs;
                                            }
                                            if cur.album.is_empty() && !s.album.is_empty() {
                                                cur.album = s.album.clone();
                                            }
                                        }
                                    }
                                }
                                let need_meta_or_thumb = w_cap_smtc
                                    .lock()
                                    .ok()
                                    .map(|g| {
                                        g.as_ref().and_then(|x| x.duration_secs).is_none()
                                            || g.as_ref().map(|x| x.title.is_empty()).unwrap_or(true)
                                            || (s.has_thumbnail
                                                && g.as_ref()
                                                    .and_then(|x| x.thumbnail_bytes.as_ref())
                                                    .is_none())
                                    })
                                    .unwrap_or(false);
                                if need_meta_or_thumb {
                                    let refreshed =
                                        smtc::find_matching_session(Some(&w_hint), s.has_thumbnail)
                                            .ok()
                                            .flatten()
                                            .unwrap_or_else(|| s.clone());
                                    if let Ok(mut g) = w_cap_smtc.lock() {
                                        let prev_thumb = g
                                            .as_ref()
                                            .filter(|prev| prev.track_key() == refreshed.track_key())
                                            .and_then(|prev| prev.thumbnail_bytes.clone());
                                        let mut merged = refreshed;
                                        if merged.thumbnail_bytes.is_none() {
                                            merged.thumbnail_bytes = prev_thumb;
                                        }
                                        *g = Some(merged);
                                    }
                                }
                            }

                            let wrapped = saw_playing_after_gate
                                && max_seen_pos > 15.0
                                && s.playback_status == "Playing"
                                && pos < 3.0;

                            let track_changed = saw_playing_after_gate
                                && !last_key.is_empty()
                                && key != last_key
                                && !key.trim_matches('-').trim().is_empty();

                            if track_changed
                                || (saw_playing_after_gate && s.playback_status == "Stopped")
                                || wrapped
                            {
                                w_stop.store(true, Ordering::Relaxed);
                                break;
                            }
                            if !key.trim_matches('-').trim().is_empty() {
                                last_key = key;
                            }
                        }
                    }
                }
                tick = tick.wrapping_add(1);
                std::thread::sleep(Duration::from_millis(100));
            }
        });

        let cap = match audio::capture_process_audio_with_meter(
            &audio::CaptureConfig {
                target_pid: target_proc.pid,
                sample_rate,
                channels,
                output_bits,
                max_duration: Some(Duration::from_secs(900)),
                silence_stop_secs: Some(5.0),
                trim_silence: true,
                gate_open: Some(gate_open),
                discard_preroll: Some(discard_preroll),
            },
            stop_flag.clone(),
            Some(meter),
        ) {
            Ok(c) => c,
            Err(e) => {
                stop_flag.store(true, Ordering::Relaxed);
                let _ = watcher.join();
                let _ = app.emit("teng://error", format!("音频捕获失败：{e}"));
                return Err(e);
            }
        };

        stop_flag.store(true, Ordering::Relaxed);
        let _ = watcher.join();

        // Skip empty / silent captures (< 1s effective sound)
        if cap.stats.trimmed_duration_secs < 1.0 || cap.samples_f32.is_empty() {
            if state.continuous_stop.load(Ordering::Relaxed) || !req.continuous {
                let _ = app.emit("teng://status", "未检测到有效音频信号，已停止。");
                break;
            }
            continue;
        }

        let _ = app.emit(
            "teng://meter",
            MeterEvent {
                peak_linear: 0.0,
                peak_dbfs: -120.0,
                elapsed_secs: cap.stats.trimmed_duration_secs,
                discontinuities: cap.stats.discontinuity_count,
                phase: "正在编码 FLAC 并写入官方封面与标签...".to_string(),
            },
        );

        let snap = captured_smtc.lock().unwrap().clone().or(smtc_initial);
        let title = snap
            .as_ref()
            .map(|s| s.title.clone())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("Track_{}", chrono::Local::now().format("%H%M%S")));
        let artist = snap.as_ref().map(|s| s.artist.clone()).unwrap_or_default();
        let album = snap.as_ref().map(|s| s.album.clone()).unwrap_or_default();
        let smtc_dur = snap.as_ref().and_then(|s| s.duration_secs);

        let base_name = sanitize_filename(&if artist.is_empty() {
            title.clone()
        } else {
            format!("{artist} - {title}")
        });
        let track_dir = allocate_unique_track_dir(&out_dir, &base_name)?;
        let wav_path = track_dir.join(format!("{base_name}.wav"));
        let flac_path = track_dir.join(format!("{base_name}.flac"));

        if req.keep_wav {
            let _ = metadata::write_wav_f32(&wav_path, &cap.samples_f32, sample_rate, channels);
        }

        let samples_i32 = audio::quantize_f32_to_i32(&cap.samples_f32, output_bits);
        let encoder_used = match metadata::write_flac_pcm(
            &flac_path,
            &samples_i32,
            sample_rate,
            channels,
            output_bits,
        ) {
            Ok(enc) => enc,
            Err(e) => {
                // Safety fallback: never discard a finished lossless capture when FLAC encoding fails
                if !wav_path.exists() {
                    let _ = metadata::write_wav_f32(&wav_path, &cap.samples_f32, sample_rate, channels);
                }
                let _ = app.emit(
                    "teng://error",
                    format!("FLAC 编码失败：{e}（已自动保存无损母带 WAV 至 {}）", wav_path.display()),
                );
                return Err(e);
            }
        };

        let want_lyrics = req.save_lrc_file || req.embed_lyrics;
        let fetched_lyrics = if want_lyrics {
            metadata::fetch_lyrics_cascade(
                &title,
                &artist,
                &album,
                smtc_dur,
                req.merge_translation,
            )
        } else {
            None
        };

        let lyrics_source = fetched_lyrics.as_ref().map(|(src, _)| src.clone());
        let lyrics_text = fetched_lyrics.as_ref().map(|(_, txt)| txt.as_str());

        if req.save_lrc_file {
            if let Some(lrc) = lyrics_text {
                let lrc_path = track_dir.join(format!("{base_name}.lrc"));
                let _ = std::fs::write(&lrc_path, lrc.as_bytes());
            }
        }

        let (cover_source, cover_bytes) =
            if let Some(ref bytes) = snap.as_ref().and_then(|s| s.thumbnail_bytes.clone()) {
                (
                    format!("SMTC ({} KB)", bytes.len() / 1024),
                    Some(bytes.clone()),
                )
            } else {
                ("无封面".to_string(), None)
            };

        let embed_lrc = if req.embed_lyrics { lyrics_text } else { None };

        let _ = metadata::write_and_verify_flac_tags(
            &flac_path,
            &title,
            &artist,
            &album,
            embed_lrc,
            cover_bytes.as_deref(),
        );

        let flac_size_mb = std::fs::metadata(&flac_path)
            .map(|m| m.len() as f64 / 1024.0 / 1024.0)
            .unwrap_or(0.0);
        let diff = smtc_dur.map(|d| cap.stats.trimmed_duration_secs - d);
        let dur_ok = diff.map(|d| d.abs() <= 2.0);

        let _ = app.emit(
            "teng://track_done",
            TrackDoneEvent {
                title,
                artist,
                album,
                sample_rate,
                bits: output_bits,
                duration_secs: cap.stats.trimmed_duration_secs,
                duration_diff_secs: diff,
                duration_ok: dur_ok,
                discontinuities: cap.stats.discontinuity_count,
                clipped_samples: cap.stats.clipped_samples,
                peak_dbfs: cap.stats.peak_dbfs,
                flac_size_mb,
                flac_path: flac_path.display().to_string(),
                out_dir: track_dir.display().to_string(),
                cover_source,
                lyrics_source,
                encoder_used,
                bandwidth_verdict: cap
                    .stats
                    .band_energy
                    .as_ref()
                    .map(|b| b.bandwidth_verdict.clone()),
            },
        );

        if state.continuous_stop.load(Ordering::Relaxed) {
            break;
        }

        if !target_queue.is_empty() {
            queue_idx += 1;
            if queue_idx >= target_queue.len() {
                if target_queue.len() > 1 {
                    let _ = app.emit(
                        "teng://status",
                        format!("指定队列（共 {} 段）已全部录制完成！", target_queue.len()),
                    );
                }
                break;
            } else {
                let next_q = &target_queue[queue_idx];
                let _ = app.emit(
                    "teng://status",
                    format!(
                        "已完成 {}/{} 段，继续定位下一目标「{next_q}」...",
                        queue_idx,
                        target_queue.len()
                    ),
                );
                std::thread::sleep(Duration::from_millis(350));
                continue;
            }
        }

        if !req.continuous {
            break;
        }
        // Small gap before starting next track in continuous playlist mode
        let _ = Instant::now();
        std::thread::sleep(Duration::from_millis(300));
    }

    Ok(())
}

