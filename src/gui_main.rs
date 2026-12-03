#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod gui;

use gui::commands::{
    check_audio_health, fix_process_volume, open_folder, open_sound_settings, play_file,
    poll_now_playing, probe_state, start_recording, stop_recording,
};
use gui::AppState;
use std::sync::Arc;
use tauri::Manager;

fn main() {
    let app_state = Arc::new(AppState::default());

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .manage(app_state)
        .invoke_handler(tauri::generate_handler![
            probe_state,
            poll_now_playing,
            start_recording,
            stop_recording,
            open_folder,
            play_file,
            check_audio_health,
            fix_process_volume,
            open_sound_settings,
        ])
        .setup(|app| {
            let _ = app.get_webview_window("main");
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running 誊 (Teng) GUI");
}
