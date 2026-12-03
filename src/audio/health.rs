use super::query_default_render_format;
use anyhow::Result;
use serde::Serialize;
use windows::core::Interface;
use windows::Win32::Media::Audio::{
    eConsole, eRender, IMMDeviceEnumerator, MMDeviceEnumerator,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_MULTITHREADED,
};

#[derive(Debug, Clone, Serialize)]
pub struct AudioHealthReport {
    pub sample_rate: u32,
    pub bits_per_sample: u16,
    pub channels: u16,
    /// `Some(true)` = Windows Audio Enhancements (APO/SysFx) disabled (clean);
    /// `Some(false)` = enabled (may color/compress audio); `None` = unknown.
    pub sys_fx_disabled: Option<bool>,
    /// Target process mixer volume in `[0.0, 1.0]` if an active audio session was found.
    pub process_volume: Option<f32>,
    pub process_muted: Option<bool>,
    /// Whether external Xiph `flac.exe` was detected next to `teng.exe` or in `PATH`.
    pub has_external_flac: bool,
}

fn query_endpoint_sysfx_disabled(endpoint: &windows::Win32::Media::Audio::IMMDevice) -> Option<bool> {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::System::Registry::{
        RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_LOCAL_MACHINE, KEY_READ,
        REG_DWORD, REG_VALUE_TYPE,
    };

    let id_str = unsafe {
        let pwstr = endpoint.GetId().ok()?;
        let s = pwstr.to_string().ok();
        CoTaskMemFree(Some(pwstr.0 as *const _));
        s?
    };

    // Endpoint ID format: "{0.0.0.00000000}.{GUID}" -> extract "{GUID}"
    let guid_part = id_str.rsplit('.').next()?;
    let subkey = format!(
        "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\MMDevices\\Audio\\Render\\{guid_part}\\FxProperties"
    );
    let subkey_w: Vec<u16> = std::ffi::OsStr::new(&subkey)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let val_name = "{1da5d803-d492-4edd-8c23-e0c0ffee7f0e},5";
    let val_w: Vec<u16> = std::ffi::OsStr::new(val_name)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(subkey_w.as_ptr()),
            0,
            KEY_READ,
            &mut hkey,
        )
        .is_err()
        {
            return None;
        }
        let mut data: u32 = 0;
        let mut data_len: u32 = std::mem::size_of::<u32>() as u32;
        let mut val_type = REG_VALUE_TYPE(0);
        let res = RegQueryValueExW(
            hkey,
            PCWSTR(val_w.as_ptr()),
            None,
            Some(&mut val_type),
            Some(&mut data as *mut u32 as *mut u8),
            Some(&mut data_len),
        );
        let _ = RegCloseKey(hkey);

        if res.is_ok() && val_type == REG_DWORD {
            Some(data != 0)
        } else {
            // Property absent means Windows default (enhancements enabled)
            Some(false)
        }
    }
}

/// Inspect Windows default output format, Audio Enhancements (APO/SysFx) state,
/// and the target process's Windows Volume Mixer level.
pub fn query_audio_health(target_pids: &[u32]) -> Result<AudioHealthReport> {
    use windows::Win32::Media::Audio::{
        IAudioSessionControl2, IAudioSessionManager2, ISimpleAudioVolume,
    };

    let fmt = query_default_render_format()?;

    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let endpoint = enumerator.GetDefaultAudioEndpoint(eRender, eConsole)?;
        let sys_fx_disabled = query_endpoint_sysfx_disabled(&endpoint);

        let mut process_volume: Option<f32> = None;
        let mut process_muted: Option<bool> = None;

        if !target_pids.is_empty() {
            if let Ok(mgr) = endpoint.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) {
                if let Ok(sessions) = mgr.GetSessionEnumerator() {
                    if let Ok(count) = sessions.GetCount() {
                        for i in 0..count {
                            if let Ok(ctrl) = sessions.GetSession(i) {
                                if let Ok(ctrl2) = ctrl.cast::<IAudioSessionControl2>() {
                                    if let Ok(pid) = ctrl2.GetProcessId() {
                                        if target_pids.contains(&pid) {
                                            if let Ok(vol) = ctrl.cast::<ISimpleAudioVolume>() {
                                                if let Ok(v) = vol.GetMasterVolume() {
                                                    process_volume = Some(v);
                                                }
                                                if let Ok(m) = vol.GetMute() {
                                                    process_muted = Some(m.as_bool());
                                                }
                                                break;
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        Ok(AudioHealthReport {
            sample_rate: fmt.sample_rate,
            bits_per_sample: fmt.bits_per_sample,
            channels: fmt.channels,
            sys_fx_disabled,
            process_volume,
            process_muted,
            has_external_flac: crate::metadata::find_flac_binary().is_some(),
        })
    }
}

/// Force all active Windows audio sessions belonging to `target_pids` to 100% volume and unmuted.
pub fn set_process_mixer_volume_full(target_pids: &[u32]) -> Result<usize> {
    use windows::Win32::Media::Audio::{
        IAudioSessionControl2, IAudioSessionManager2, ISimpleAudioVolume,
    };

    let mut updated = 0usize;

    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let endpoint = enumerator.GetDefaultAudioEndpoint(eRender, eConsole)?;
        let mgr: IAudioSessionManager2 = endpoint.Activate(CLSCTX_ALL, None)?;
        let sessions = mgr.GetSessionEnumerator()?;
        let count = sessions.GetCount()?;
        for i in 0..count {
            if let Ok(ctrl) = sessions.GetSession(i) {
                if let Ok(ctrl2) = ctrl.cast::<IAudioSessionControl2>() {
                    if let Ok(pid) = ctrl2.GetProcessId() {
                        if target_pids.contains(&pid) {
                            if let Ok(vol) = ctrl.cast::<ISimpleAudioVolume>() {
                                let _ = vol.SetMasterVolume(1.0, std::ptr::null());
                                let _ = vol.SetMute(false, std::ptr::null());
                                updated += 1;
                            }
                        }
                    }
                }
            }
        }
    }
    Ok(updated)
}
