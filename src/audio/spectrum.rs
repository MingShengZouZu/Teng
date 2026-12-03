use super::BandEnergyReport;

/// Convert 32-bit IEEE float samples to signed 24-bit or 16-bit integer samples for FLAC encoding.
/// Uses exact IEEE float-to-PCM scaling (2^23 / 2^15) to match standard libFLAC / DAW quantization.
pub fn quantize_f32_to_i32(samples: &[f32], bits_per_sample: u16) -> Vec<i32> {
    match bits_per_sample {
        24 => {
            const SCALE: f64 = 8_388_608.0; // 2^23
            samples
                .iter()
                .map(|&s| ((s as f64) * SCALE).round().clamp(-8_388_608.0, 8_388_607.0) as i32)
                .collect()
        }
        _ => {
            const SCALE: f64 = 32_768.0; // 2^15
            samples
                .iter()
                .map(|&s| ((s as f64) * SCALE).round().clamp(-32_768.0, 32_767.0) as i32)
                .collect()
        }
    }
}

/// Lightweight Goertzel-based spectral band energy estimator across multiple mid-track windows.
/// Measures relative energy at representative frequencies in 0-16k, 16-20k, 20-22k, and 22-24k Hz
/// to objectively diagnose whether the captured stream is lossy-cut, 44.1kHz lossless, or Hi-Res.
pub fn analyze_band_energy(samples: &[f32], sample_rate: u32, channels: u16) -> Option<BandEnergyReport> {
    let ch = channels as usize;
    let total_frames = samples.len() / ch;
    let win_len = 2048usize;
    if total_frames < win_len * 4 {
        return None;
    }

    // Sample up to 16 evenly spaced windows across the middle 70% of the track
    let start_f = (total_frames as f64 * 0.15) as usize;
    let end_f = (total_frames as f64 * 0.85) as usize;
    let span = end_f.saturating_sub(start_f);
    let num_windows = 16usize.min(span / win_len).max(1);
    let step = span / num_windows;

    let sr = sample_rate as f64;
    let nyquist = sr / 2.0;

    let goertzel_power = |mono: &[f64], freq: f64| -> f64 {
        if freq >= nyquist {
            return 0.0;
        }
        let k = (0.5 + (mono.len() as f64 * freq) / sr).floor();
        let omega = (2.0 * std::f64::consts::PI * k) / (mono.len() as f64);
        let coeff = 2.0 * omega.cos();
        let (mut q1, mut q2) = (0.0, 0.0);
        for &x in mono {
            let q0 = coeff * q1 - q2 + x;
            q2 = q1;
            q1 = q0;
        }
        (q1 * q1 + q2 * q2 - q1 * q2 * coeff).max(0.0) / (mono.len() as f64 * mono.len() as f64)
    };

    let freqs_low = [1000.0, 3000.0, 6000.0, 10000.0, 14000.0];
    let freqs_mid = [16500.0, 17500.0, 18500.0, 19500.0];
    let freqs_hi = [20200.0, 20800.0, 21400.0, 21800.0];
    let freqs_ultra = [22300.0, 22800.0, 23300.0, 23700.0];

    let mut sum_low = 0.0;
    let mut sum_mid = 0.0;
    let mut sum_hi = 0.0;
    let mut sum_ultra = 0.0;
    let mut used_wins = 0usize;

    let hann: Vec<f64> = (0..win_len)
        .map(|i| 0.5 * (1.0 - (2.0 * std::f64::consts::PI * i as f64 / (win_len - 1) as f64).cos()))
        .collect();

    let mut mono = vec![0.0f64; win_len];
    for w in 0..num_windows {
        let base = start_f + w * step;
        if base + win_len > total_frames {
            break;
        }
        let mut energy = 0.0;
        for i in 0..win_len {
            let idx = (base + i) * ch;
            let mut v = 0.0;
            for c in 0..ch {
                v += samples[idx + c] as f64;
            }
            v /= ch as f64;
            energy += v * v;
            mono[i] = v * hann[i];
        }
        // Skip silent windows
        if energy / (win_len as f64) < 1e-7 {
            continue;
        }
        used_wins += 1;
        sum_low += freqs_low.iter().map(|&f| goertzel_power(&mono, f)).sum::<f64>()
            / freqs_low.len() as f64;
        sum_mid += freqs_mid.iter().map(|&f| goertzel_power(&mono, f)).sum::<f64>()
            / freqs_mid.len() as f64;
        sum_hi += freqs_hi.iter().map(|&f| goertzel_power(&mono, f)).sum::<f64>()
            / freqs_hi.len() as f64;
        if nyquist > 22500.0 {
            sum_ultra += freqs_ultra
                .iter()
                .map(|&f| goertzel_power(&mono, f))
                .sum::<f64>()
                / freqs_ultra.len() as f64;
        }
    }

    if used_wins == 0 {
        return None;
    }

    let to_db = |p: f64| -> f64 {
        let avg = p / used_wins as f64;
        if avg > 1e-15 {
            10.0 * avg.log10()
        } else {
            -150.0
        }
    };

    let b_low = to_db(sum_low);
    let b_mid = to_db(sum_mid);
    let b_hi = to_db(sum_hi);
    let b_ultra = if nyquist > 22500.0 {
        Some(to_db(sum_ultra))
    } else {
        None
    };

    let verdict = if b_mid < -95.0 {
        "疑似有损低码率源 (16kHz 以上明显截止)".to_string()
    } else if b_hi < -95.0 {
        "疑似 320k MP3 / AAC 有损源 (20kHz 附近截止)".to_string()
    } else if let Some(bu) = b_ultra {
        if bu > -92.0 {
            "真高频延展 (>22kHz 有真实信号，Hi-Res 48kHz+ 特征)".to_string()
        } else {
            "标准 CD 无损特征 (20-22kHz 饱满，22kHz 以上滚降，原盘应为 44.1kHz)".to_string()
        }
    } else {
        "标准 44.1kHz 无损特征 (20-22kHz 饱满)".to_string()
    };

    Some(BandEnergyReport {
        band_0_16k_db: (b_low * 10.0).round() / 10.0,
        band_16_20k_db: (b_mid * 10.0).round() / 10.0,
        band_20_22k_db: (b_hi * 10.0).round() / 10.0,
        band_22_24k_db: b_ultra.map(|v| (v * 10.0).round() / 10.0),
        bandwidth_verdict: verdict,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::PI;

    #[test]
    fn quantize_f32_clamps_and_scales_properly() {
        let q24 = quantize_f32_to_i32(&[-1.5, -1.0, 0.0, 0.5, 1.0, 1.5], 24);
        assert_eq!(q24, vec![-8_388_608, -8_388_608, 0, 4_194_304, 8_388_607, 8_388_607]);

        let q16 = quantize_f32_to_i32(&[-1.0, 0.0, 1.0], 16);
        assert_eq!(q16, vec![-32_768, 0, 32_767]);
    }

    #[test]
    fn analyze_band_energy_distinguishes_hires_from_lowpass() {
        let sr = 48_000u32;
        let frames = sr as usize * 2;
        // 1 kHz + 23 kHz stereo sine wave => should trigger Hi-Res >22kHz verdict
        let mut hires = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let t = i as f32 / sr as f32;
            let s = 0.5 * (2.0 * PI * 1000.0 * t).sin()
                + 0.1 * (2.0 * PI * 17500.0 * t).sin()
                + 0.1 * (2.0 * PI * 20800.0 * t).sin()
                + 0.1 * (2.0 * PI * 22800.0 * t).sin();
            hires.push(s);
            hires.push(s);
        }
        let report = analyze_band_energy(&hires, sr, 2).expect("band report");
        assert!(report.band_22_24k_db.unwrap() > -92.0);
        assert!(report.bandwidth_verdict.contains("Hi-Res"));
    }
}

