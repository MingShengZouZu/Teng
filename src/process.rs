use anyhow::{anyhow, Result};
use serde::Serialize;
use std::collections::HashMap;
use windows::Win32::Foundation::{BOOL, CloseHandle, HWND, LPARAM};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible,
};

#[derive(Debug, Clone, Serialize)]
pub struct ProcessInfo {
    pub pid: u32,
    pub parent_pid: u32,
    pub name: String,
    pub window_titles: Vec<String>,
}

pub fn list_processes() -> Result<Vec<ProcessInfo>> {
    let mut entries = Vec::new();
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)?;
        let mut pe = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        if Process32FirstW(snap, &mut pe).is_ok() {
            loop {
                let len = pe
                    .szExeFile
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(pe.szExeFile.len());
                let name = String::from_utf16_lossy(&pe.szExeFile[..len]);
                entries.push(ProcessInfo {
                    pid: pe.th32ProcessID,
                    parent_pid: pe.th32ParentProcessID,
                    name,
                    window_titles: Vec::new(),
                });
                if Process32NextW(snap, &mut pe).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snap);
    }

    let titles_by_pid = collect_window_titles();
    for entry in &mut entries {
        if let Some(titles) = titles_by_pid.get(&entry.pid) {
            entry.window_titles = titles.clone();
        }
    }
    Ok(entries)
}

fn collect_window_titles() -> HashMap<u32, Vec<String>> {
    let mut map: HashMap<u32, Vec<String>> = HashMap::new();
    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        if !IsWindowVisible(hwnd).as_bool() {
            return BOOL(1);
        }
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return BOOL(1);
        }
        let mut buf = vec![0u16; (len + 1) as usize];
        let written = GetWindowTextW(hwnd, &mut buf);
        if written > 0 {
            let title = String::from_utf16_lossy(&buf[..written as usize]).trim().to_string();
            if !title.is_empty() {
                let mut pid = 0u32;
                GetWindowThreadProcessId(hwnd, Some(&mut pid));
                if pid != 0 {
                    let map = &mut *(lparam.0 as *mut HashMap<u32, Vec<String>>);
                    map.entry(pid).or_default().push(title);
                }
            }
        }
        BOOL(1)
    }

    unsafe {
        let _ = EnumWindows(Some(enum_proc), LPARAM(&mut map as *mut _ as isize));
    }
    map
}

/// Find the root-most process matching `name_query` (case-insensitive, `.exe` optional).
/// Process Loopback with INCLUDE_TARGET_PROCESS_TREE captures the root and all its children.
pub fn resolve_target_process(name_query: &str) -> Result<ProcessInfo> {
    let all = list_processes()?;
    let q = name_query.trim().to_ascii_lowercase();
    let q_exe = if q.ends_with(".exe") {
        q.clone()
    } else {
        format!("{q}.exe")
    };

    let matched: Vec<ProcessInfo> = all
        .into_iter()
        .filter(|p| {
            let n = p.name.to_ascii_lowercase();
            n == q || n == q_exe || n.contains(&q)
        })
        .collect();

    if matched.is_empty() {
        return Err(anyhow!("未找到匹配进程: {name_query}"));
    }

    let matched_pids: std::collections::HashSet<u32> = matched.iter().map(|p| p.pid).collect();

    // Prefer a process whose parent is NOT in the matched set (the root of the process tree),
    // and among those prefer one with a visible window title.
    let mut roots: Vec<ProcessInfo> = matched
        .iter()
        .filter(|p| !matched_pids.contains(&p.parent_pid))
        .cloned()
        .collect();

    if roots.is_empty() {
        roots = matched;
    }

    roots.sort_by_key(|p| (!p.window_titles.is_empty(), std::cmp::Reverse(p.pid)));
    roots.reverse();
    Ok(roots.into_iter().next().unwrap())
}

/// List active desktop applications with visible windows (suitable as per-process audio targets),
/// sorting common media/browser/audio applications first without hardcoding proprietary streaming clients.
pub fn list_music_like_processes() -> Result<Vec<ProcessInfo>> {
    let media_priority = [
        "foobar",
        "vlc",
        "potplayer",
        "musicbee",
        "aimp",
        "audacity",
        "music",
        "player",
        "audio",
        "chrome",
        "msedge",
        "firefox",
        "brave",
    ];
    let excluded = [
        "teng.exe",
        "explorer.exe",
        "textinputhost.exe",
        "applicationframehost.exe",
        "systemsettings.exe",
        "shellexperiencehost.exe",
        "searchhost.exe",
        "lockapp.exe",
    ];
    let all = list_processes()?;
    let mut seen = std::collections::HashSet::new();
    let mut list: Vec<ProcessInfo> = all
        .into_iter()
        .filter(|p| {
            let n = p.name.to_ascii_lowercase();
            if excluded.contains(&n.as_str()) {
                return false;
            }
            let is_media = media_priority.iter().any(|k| n.contains(k));
            let has_window = !p.window_titles.is_empty();
            (is_media || has_window) && seen.insert(n)
        })
        .collect();

    list.sort_by_key(|p| {
        let n = p.name.to_ascii_lowercase();
        let prio = if media_priority.iter().any(|k| n.contains(k)) { 0 } else { 1 };
        (prio, n)
    });
    Ok(list)
}
