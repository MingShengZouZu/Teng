use super::recorder::run_recording_loop;
use super::{build_smtc_ui, AppState, ProbePayload, RecordRequest, SmtcUiSnapshot};
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use tauri::{Emitter, State};
use teng::{audio, process};

#[tauri::command]
pub async fn probe_state(
    process_hint: Option<String>,
    state: State<'_, Arc<AppState>>,
) -> Result<ProbePayload, String> {
    let recording = state.recording.load(Ordering::Relaxed);
    tauri::async_runtime::spawn_blocking(move || {
        let system_audio = audio::query_default_render_format().ok();
        let processes = process::list_music_like_processes().unwrap_or_default();
        let smtc = build_smtc_ui(process_hint.as_deref(), true);

        // Default output folder strictly next to teng.exe (no files created elsewhere in Windows)
        let default_out_dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.join("output")))
            .unwrap_or_else(|| PathBuf::from("output"))
            .display()
            .to_string();

        ProbePayload {
            system_audio,
            processes,
            smtc,
            default_out_dir,
            recording,
        }
    })
    .await
    .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn poll_now_playing(process_hint: Option<String>) -> Option<SmtcUiSnapshot> {
    tauri::async_runtime::spawn_blocking(move || build_smtc_ui(process_hint.as_deref(), true))
        .await
        .ok()
        .flatten()
}

#[tauri::command]
pub fn open_folder(path: String) -> Result<(), String> {
    let p = PathBuf::from(&path);
    let _ = std::fs::create_dir_all(&p);
    std::process::Command::new("explorer")
        .arg(&p)
        .spawn()
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
pub fn stop_recording(state: State<'_, Arc<AppState>>) -> Result<(), String> {
    state.continuous_stop.store(true, Ordering::Relaxed);
    if let Ok(guard) = state.stop_flag.lock() {
        if let Some(ref flag) = *guard {
            flag.store(true, Ordering::Relaxed);
        }
    }
    Ok(())
}

fn collect_matching_pids(process_hint: Option<&str>) -> Vec<u32> {
    let hint_low = process_hint
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let procs = process::list_music_like_processes().unwrap_or_default();
    if hint_low.is_empty() {
        return procs.into_iter().map(|p| p.pid).collect();
    }
    procs
        .into_iter()
        .filter(|p| p.name.to_ascii_lowercase() == hint_low)
        .map(|p| p.pid)
        .collect()
}

#[tauri::command]
pub async fn check_audio_health(
    process_hint: Option<String>,
) -> Result<audio::AudioHealthReport, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let pids = collect_matching_pids(process_hint.as_deref());
        audio::query_audio_health(&pids).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn fix_process_volume(process_hint: Option<String>) -> Result<usize, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let pids = collect_matching_pids(process_hint.as_deref());
        audio::set_process_mixer_volume_full(&pids).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn open_sound_settings() -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    std::process::Command::new("control")
        .args(["mmsys.cpl", "sounds"])
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| format!("无法打开声音设置：{e}"))?;
    Ok(())
}

#[tauri::command]
pub fn play_file(path: String) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let p = PathBuf::from(&path);
    if !p.exists() {
        return Err(format!("文件不存在：{path}"));
    }
    std::process::Command::new("cmd")
        .args(["/C", "start", "", &path])
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| format!("无法打开试听：{e}"))?;
    Ok(())
}

#[tauri::command]
pub fn start_recording(
    req: RecordRequest,
    app: tauri::AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<(), String> {
    if state.recording.swap(true, Ordering::SeqCst) {
        return Err("已在誊录中".to_string());
    }
    state.continuous_stop.store(false, Ordering::Relaxed);

    let state_arc = state.inner().clone();
    std::thread::spawn(move || {
        let _ = run_recording_loop(req, app.clone(), state_arc.clone());
        state_arc.recording.store(false, Ordering::SeqCst);
        let _ = app.emit("teng://recording_stopped", ());
    });

    Ok(())
}

