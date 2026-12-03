use super::spectrum::analyze_band_energy;
use super::{
    CaptureConfig, CaptureOutput, CaptureStats, LiveMeter, WAVE_FORMAT_IEEE_FLOAT,
};
use anyhow::{anyhow, Context, Result};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;
use windows::core::{implement, IUnknown, Interface, HRESULT, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
use windows::Win32::Media::Audio::{
    ActivateAudioInterfaceAsync, IActivateAudioInterfaceAsyncOperation,
    IActivateAudioInterfaceCompletionHandler, IActivateAudioInterfaceCompletionHandler_Impl,
    IAudioCaptureClient, IAudioClient, AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY,
    AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
    AUDCLNT_STREAMFLAGS_EVENTCALLBACK, AUDCLNT_STREAMFLAGS_LOOPBACK,
    AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, AUDIOCLIENT_ACTIVATION_PARAMS,
    AUDIOCLIENT_ACTIVATION_PARAMS_0, AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
    AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS, PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE,
    VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK, WAVEFORMATEX,
};
use windows::Win32::System::Com::{
    CoInitializeEx, CoUninitialize, BLOB, COINIT_MULTITHREADED,
};
use windows::Win32::System::Threading::{CreateEventW, SetEvent, WaitForSingleObject};
use windows::Win32::System::Variant::VT_BLOB;

#[implement(IActivateAudioInterfaceCompletionHandler)]
struct ActivationHandler {
    event: windows::Win32::Foundation::HANDLE,
    result_client: std::sync::Mutex<Option<Result<IAudioClient>>>,
}

impl IActivateAudioInterfaceCompletionHandler_Impl for ActivationHandler_Impl {
    fn ActivateCompleted(
        &self,
        activateoperation: Option<&IActivateAudioInterfaceAsyncOperation>,
    ) -> windows::core::Result<()> {
        let res = (|| -> Result<IAudioClient> {
            let op = activateoperation.ok_or_else(|| anyhow!("missing activation operation"))?;
            let mut hr = HRESULT(0);
            let mut iface: Option<IUnknown> = None;
            unsafe {
                op.GetActivateResult(&mut hr, &mut iface)?;
            }
            hr.ok().context("ActivateAudioInterfaceAsync failed")?;
            let unk = iface.ok_or_else(|| anyhow!("null activated interface"))?;
            let client: IAudioClient = unk.cast()?;
            Ok(client)
        })();
        if let Ok(mut guard) = self.result_client.lock() {
            *guard = Some(res);
        }
        unsafe {
            let _ = SetEvent(self.event);
        }
        Ok(())
    }
}

fn activate_process_loopback_client(target_pid: u32) -> Result<IAudioClient> {
    unsafe {
        let done_event = CreateEventW(None, false, false, PCWSTR::null())?;
        let handler = ActivationHandler {
            event: done_event,
            result_client: std::sync::Mutex::new(None),
        };
        let handler_com: IActivateAudioInterfaceCompletionHandler = handler.into();

        let mut activation_params = AUDIOCLIENT_ACTIVATION_PARAMS {
            ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
            Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 {
                ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS {
                    TargetProcessId: target_pid,
                    ProcessLoopbackMode: PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE,
                },
            },
        };

        #[repr(C)]
        struct RawBlobPropVariant {
            vt: u16,
            w_reserved1: u16,
            w_reserved2: u16,
            w_reserved3: u16,
            blob: BLOB,
        }

        let prop = RawBlobPropVariant {
            vt: VT_BLOB.0,
            w_reserved1: 0,
            w_reserved2: 0,
            w_reserved3: 0,
            blob: BLOB {
                cbSize: std::mem::size_of::<AUDIOCLIENT_ACTIVATION_PARAMS>() as u32,
                pBlobData: &mut activation_params as *mut _ as *mut u8,
            },
        };

        let _op = ActivateAudioInterfaceAsync(
            VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
            &IAudioClient::IID,
            Some(&prop as *const RawBlobPropVariant as *const windows_core::PROPVARIANT),
            &handler_com,
        )?;

        let wait = WaitForSingleObject(done_event, 10_000);
        let _ = CloseHandle(done_event);
        if wait != WAIT_OBJECT_0 {
            return Err(anyhow!("ActivateAudioInterfaceAsync timed out"));
        }

        let impl_ref: &ActivationHandler = windows::core::AsImpl::as_impl(&handler_com);
        let res = impl_ref
            .result_client
            .lock()
            .unwrap()
            .take()
            .ok_or_else(|| anyhow!("activation handler did not store result"))??;
        Ok(res)
    }
}


/// Capture per-process native 32-bit IEEE Float PCM using WASAPI Process Loopback.
pub fn capture_process_audio(
    cfg: &CaptureConfig,
    stop_flag: Arc<AtomicBool>,
) -> Result<CaptureOutput> {
    capture_process_audio_with_meter(cfg, stop_flag, None)
}

/// Capture per-process native 32-bit IEEE Float PCM with optional real-time level meter.
pub fn capture_process_audio_with_meter(
    cfg: &CaptureConfig,
    stop_flag: Arc<AtomicBool>,
    meter: Option<Arc<LiveMeter>>,
) -> Result<CaptureOutput> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    struct ComGuard;
    impl Drop for ComGuard {
        fn drop(&mut self) {
            unsafe {
                CoUninitialize();
            }
        }
    }
    let _guard = ComGuard;

    let audio_client = activate_process_loopback_client(cfg.target_pid)?;

    // Native 32-bit IEEE Float matches Windows audio engine's internal pipeline (zero 16-bit truncation).
    let bits_per_sample: u16 = 32;
    let block_align = cfg.channels * (bits_per_sample / 8);
    let avg_bytes_per_sec = cfg.sample_rate * (block_align as u32);
    let wave_format = WAVEFORMATEX {
        wFormatTag: WAVE_FORMAT_IEEE_FLOAT,
        nChannels: cfg.channels,
        nSamplesPerSec: cfg.sample_rate,
        nAvgBytesPerSec: avg_bytes_per_sec,
        nBlockAlign: block_align,
        wBitsPerSample: bits_per_sample,
        cbSize: 0,
    };

    let sample_ready_event = unsafe { CreateEventW(None, false, false, PCWSTR::null())? };
    let flags = AUDCLNT_STREAMFLAGS_LOOPBACK
        | AUDCLNT_STREAMFLAGS_EVENTCALLBACK
        | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
        | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;

    unsafe {
        audio_client
            .Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                flags,
                2_000_000,
                0,
                &wave_format,
                None,
            )
            .context("IAudioClient::Initialize (32-bit float) failed")?;
        audio_client.SetEventHandle(sample_ready_event)?;
    }

    let capture_client: IAudioCaptureClient = unsafe { audio_client.GetService()? };

    let wall_started_at = chrono::Local::now();
    let start_instant = Instant::now();
    unsafe {
        audio_client.Start()?;
    }

    let mut samples: Vec<f32> =
        Vec::with_capacity((cfg.sample_rate as usize) * (cfg.channels as usize) * 60);
    // 0.6s ring pre-roll buffer used while waiting for 00:00 gate so SMTC latency never clips the intro
    let preroll_cap = ((cfg.sample_rate as usize) * (cfg.channels as usize) * 6) / 10;
    let mut preroll: std::collections::VecDeque<f32> = std::collections::VecDeque::with_capacity(preroll_cap);
    let mut gate_has_opened = cfg
        .gate_open
        .as_ref()
        .map(|g| g.load(Ordering::Relaxed))
        .unwrap_or(true);
    let mut total_frames: u64 = 0;
    let mut silent_packet_count: u64 = 0;
    let mut discontinuity_count: u64 = 0;
    let mut peak_abs: f32 = 0.0;
    let mut clipped_samples: u64 = 0;
    let mut first_sound_frame: Option<u64> = None;
    let mut last_sound_frame: Option<u64> = None;
    let silence_threshold_f32: f32 = 0.00025; // ~ -72 dBFS

    let mut continuous_silence_frames: u64 = 0;

    loop {
        if stop_flag.load(Ordering::Relaxed) {
            break;
        }
        if let Some(max_dur) = cfg.max_duration {
            if start_instant.elapsed() >= max_dur {
                break;
            }
        }

        unsafe {
            let _ = WaitForSingleObject(sample_ready_event, 100);
        }

        loop {
            let packet_len = unsafe { capture_client.GetNextPacketSize()? };
            if packet_len == 0 {
                break;
            }

            let mut data_ptr: *mut u8 = std::ptr::null_mut();
            let mut num_frames: u32 = 0;
            let mut buf_flags: u32 = 0;

            unsafe {
                capture_client.GetBuffer(
                    &mut data_ptr,
                    &mut num_frames,
                    &mut buf_flags,
                    None,
                    None,
                )?;
            }

            if (buf_flags & AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY.0 as u32) != 0 {
                discontinuity_count += 1;
            }

            let num_samples = (num_frames as usize) * (cfg.channels as usize);
            let is_silent_flag = (buf_flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32) != 0;

            // Check if 00:00 gate just opened; if so, flush or discard pre-roll buffer cleanly
            if !gate_has_opened {
                if let Some(ref g) = cfg.gate_open {
                    if g.load(Ordering::Relaxed) {
                        gate_has_opened = true;
                        let should_discard = cfg
                            .discard_preroll
                            .as_ref()
                            .map(|d| d.load(Ordering::Relaxed))
                            .unwrap_or(false);
                        if should_discard {
                            preroll.clear();
                        } else {
                            // Strip any earlier track audio before a >= 20ms silence valley (< -50 dBFS)
                            let ch = cfg.channels as usize;
                            let valley_frames = ((cfg.sample_rate as usize) / 50).max(1);
                            let total_pre_frames = preroll.len() / ch;
                            let mut cut_frame = 0usize;
                            let mut quiet_run = 0usize;
                            let mut saw_loud_after = false;
                            for f in (0..total_pre_frames).rev() {
                                let mut fpeak = 0.0f32;
                                for c in 0..ch {
                                    let a = preroll[f * ch + c].abs();
                                    if a > fpeak {
                                        fpeak = a;
                                    }
                                }
                                if fpeak > 0.003 {
                                    saw_loud_after = true;
                                    quiet_run = 0;
                                } else if saw_loud_after {
                                    quiet_run += 1;
                                    if quiet_run >= valley_frames {
                                        cut_frame = f + quiet_run;
                                        break;
                                    }
                                }
                            }
                            if cut_frame > 0 {
                                preroll.drain(..(cut_frame * ch).min(preroll.len()));
                            }

                            let pre_frames = (preroll.len() / ch) as u64;
                            for s in preroll.drain(..) {
                                let a = s.abs();
                                if a > peak_abs {
                                    peak_abs = a;
                                }
                                if a >= 0.9999 {
                                    clipped_samples += 1;
                                }
                                if a > silence_threshold_f32 && first_sound_frame.is_none() {
                                    first_sound_frame =
                                        Some((samples.len() / ch) as u64);
                                }
                                samples.push(s);
                            }
                            if first_sound_frame.is_some() {
                                last_sound_frame = Some(pre_frames);
                            }
                            total_frames = pre_frames;
                        }
                    }
                }
            }

            let mut packet_has_sound = false;
            let mut packet_peak: f32 = 0.0;
            if !gate_has_opened {
                // Still waiting for 00:00 gate: maintain ring pre-roll buffer only
                if is_silent_flag || data_ptr.is_null() {
                    for _ in 0..num_samples {
                        if preroll.len() >= preroll_cap {
                            preroll.pop_front();
                        }
                        preroll.push_back(0.0);
                    }
                } else {
                    let slice =
                        unsafe { std::slice::from_raw_parts(data_ptr as *const f32, num_samples) };
                    for &s in slice {
                        let a = s.abs();
                        if a > packet_peak {
                            packet_peak = a;
                        }
                        if preroll.len() >= preroll_cap {
                            preroll.pop_front();
                        }
                        preroll.push_back(s);
                    }
                }
                if let Some(ref m) = meter {
                    m.peak_bits.store(packet_peak.to_bits(), Ordering::Relaxed);
                    m.frames.store(0, Ordering::Relaxed);
                }
                unsafe {
                    capture_client.ReleaseBuffer(num_frames)?;
                }
                continue;
            }

            if is_silent_flag || data_ptr.is_null() {
                silent_packet_count += 1;
                samples.resize(samples.len() + num_samples, 0.0f32);
            } else {
                let slice =
                    unsafe { std::slice::from_raw_parts(data_ptr as *const f32, num_samples) };
                for &s in slice {
                    let a = s.abs();
                    if a > packet_peak {
                        packet_peak = a;
                    }
                    if a > peak_abs {
                        peak_abs = a;
                    }
                    if a >= 0.9999 {
                        clipped_samples += 1;
                    }
                    if a > silence_threshold_f32 {
                        packet_has_sound = true;
                    }
                }
                samples.extend_from_slice(slice);
            }

            if let Some(ref m) = meter {
                m.peak_bits.store(packet_peak.to_bits(), Ordering::Relaxed);
                m.frames.store(total_frames + num_frames as u64, Ordering::Relaxed);
                m.discontinuities.store(discontinuity_count, Ordering::Relaxed);
            }

            if packet_has_sound {
                if first_sound_frame.is_none() {
                    first_sound_frame = Some(total_frames);
                }
                last_sound_frame = Some(total_frames + num_frames as u64);
                continuous_silence_frames = 0;
            } else if first_sound_frame.is_some() {
                continuous_silence_frames += num_frames as u64;
            }

            total_frames += num_frames as u64;

            unsafe {
                capture_client.ReleaseBuffer(num_frames)?;
            }

            if let Some(stop_silence) = cfg.silence_stop_secs {
                if first_sound_frame.is_some()
                    && (continuous_silence_frames as f64 / cfg.sample_rate as f64) >= stop_silence
                {
                    stop_flag.store(true, Ordering::Relaxed);
                    break;
                }
            }
        }
    }

    unsafe {
        let _ = audio_client.Stop();
        let _ = CloseHandle(sample_ready_event);
    }
    let wall_ended_at = chrono::Local::now();

    let sr = cfg.sample_rate as f64;
    let raw_duration_secs = total_frames as f64 / sr;

    let (final_samples, leading_silence_secs, trailing_silence_secs, trimmed_duration_secs) =
        if cfg.trim_silence {
            if let (Some(first), Some(last)) = (first_sound_frame, last_sound_frame) {
                let start_idx = (first as usize) * (cfg.channels as usize);
                let end_idx = ((last as usize) * (cfg.channels as usize)).min(samples.len());
                let trimmed = samples[start_idx..end_idx].to_vec();
                let lead = first as f64 / sr;
                let trail = total_frames.saturating_sub(last) as f64 / sr;
                let dur = (last.saturating_sub(first)) as f64 / sr;
                (trimmed, lead, trail, dur)
            } else {
                (samples, raw_duration_secs, 0.0, 0.0)
            }
        } else {
            let lead = first_sound_frame
                .map(|f| f as f64 / sr)
                .unwrap_or(raw_duration_secs);
            let trail = last_sound_frame
                .map(|l| total_frames.saturating_sub(l) as f64 / sr)
                .unwrap_or(0.0);
            (samples, lead, trail, raw_duration_secs)
        };

    // Compute RMS and effective bit depth (check low 8 bits of 24-bit quantization)
    let mut sum_sq = 0.0f64;
    let mut low8_nonzero = 0u64;
    let mut nonzero_samples = 0u64;
    for &s in &final_samples {
        let sf = s as f64;
        sum_sq += sf * sf;
        if s.abs() > silence_threshold_f32 {
            nonzero_samples += 1;
            let q24 = (sf.clamp(-1.0, 1.0) * 8_388_607.0).round() as i32;
            if (q24 & 0xFF) != 0 {
                low8_nonzero += 1;
            }
        }
    }

    let rms = if !final_samples.is_empty() {
        (sum_sq / final_samples.len() as f64).sqrt()
    } else {
        0.0
    };
    let rms_dbfs = if rms > 1e-6 {
        20.0 * rms.log10()
    } else {
        -120.0
    };
    let peak_dbfs = if peak_abs > 1e-6 {
        20.0 * (peak_abs as f64).log10()
    } else {
        -120.0
    };

    let low8_nonzero_ratio = if nonzero_samples > 0 {
        low8_nonzero as f64 / nonzero_samples as f64
    } else {
        0.0
    };
    let effective_bit_depth_hint = if nonzero_samples == 0 {
        "无有效信号".to_string()
    } else if low8_nonzero_ratio < 0.05 {
        "纯 16-bit 精度 (低 8 位几乎全零，未受数字音量缩放或重采样污染)".to_string()
    } else {
        "24-bit 浮点动态精度 (真 24-bit 源，或经过了浮点音量/重采样处理)".to_string()
    };

    let band_energy = analyze_band_energy(&final_samples, cfg.sample_rate, cfg.channels);

    Ok(CaptureOutput {
        samples_f32: final_samples,
        stats: CaptureStats {
            sample_rate: cfg.sample_rate,
            channels: cfg.channels,
            capture_format: "32-bit IEEE Float (Native WASAPI Engine)".to_string(),
            output_bits_per_sample: cfg.output_bits,
            total_frames,
            raw_duration_secs,
            trimmed_duration_secs,
            leading_silence_secs,
            trailing_silence_secs,
            silent_packet_count,
            discontinuity_count,
            peak_dbfs,
            rms_dbfs,
            clipped_samples,
            low8_nonzero_ratio: (low8_nonzero_ratio * 1000.0).round() / 1000.0,
            effective_bit_depth_hint,
            band_energy,
            first_sound_offset_secs: first_sound_frame.map(|f| f as f64 / sr),
            last_sound_offset_secs: last_sound_frame.map(|l| l as f64 / sr),
        },
        wall_started_at,
        wall_ended_at,
    })
}

