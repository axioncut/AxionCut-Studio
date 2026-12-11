//! Pro AI Automatic Audio Mastering Engine (v5.10):
//! - STFT Spectral & Dynamic AI Audio Analyzer (`rustfft`, EBU Tech 3342 LRA, Goertzel 50/60 Hz hum, SNR, Phase Correlation, RTA)
//! - Deterministic AI Mastering Planner + Reference-EQ Matching (YouTube, Podcast, Broadcast EBU R128, Reels, Cinema, Music)
//! - Zero-VRAM STFT Wiener Spectral Denoiser (perfect-reconstruction sqrt-Hann 50% OLA)
//! - Program Auto-Leveler / Vocal Rider (noise-floor gated)
//! - Multi-band Parametric Mastering EQ + Auto De-Hum Notch Cascade
//! - Phase-Coherent 3-Band Linkwitz-Riley LR4 Multiband Soft-Knee RMS Compressor
//! - Adaptive Split-Band De-Esser, Mid/Side Stereo Imager + Bass-Mono Maker, Analog Tape Warmth
//! - Voice-Carve Dynamic Sidechain EQ (1–4 kHz vocal pocket on Music bus with lookahead & hold)
//! - Exact 2-Pass EBU R128 + 4x Catmull-Rom Oversampled O(N) Lookahead True-Peak Brickwall Limiter

use crate::broadcast::{Biquad, measure_ebu_r128_lufs, measure_true_peak_dbtp};
use aethercut_ir::{MasterBusDsp, MasterEqBand};
use rustfft::{FftPlanner, num_complex::Complex};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::f64::consts::{FRAC_1_SQRT_2, PI};

const SR: f64 = 48_000.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MasteringProfile {
    Youtube,
    Podcast,
    BroadcastEbu,
    Reels,
    Cinema,
    Music,
}

impl MasteringProfile {
    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "youtube" | "yt" | "web" => Self::Youtube,
            "broadcast" | "broadcast_ebu" | "ebu" | "tv" | "radio" => Self::BroadcastEbu,
            "reels" | "shorts" | "tiktok" | "social" => Self::Reels,
            "cinema" | "film" | "trailer" => Self::Cinema,
            "music" | "song" | "soundtrack" => Self::Music,
            _ => Self::Podcast,
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::Youtube => "youtube",
            Self::Podcast => "podcast",
            Self::BroadcastEbu => "broadcast_ebu",
            Self::Reels => "reels",
            Self::Cinema => "cinema",
            Self::Music => "music",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Youtube => "YouTube / Web (-14 LUFS)",
            Self::Podcast => "Podcast / Stimme (-16 LUFS)",
            Self::BroadcastEbu => "Broadcast EBU R128 (-23 LUFS)",
            Self::Reels => "Reels / Shorts (-13 LUFS)",
            Self::Cinema => "Cinema / Doku (-18 LUFS)",
            Self::Music => "Musik / Soundtrack (-14 LUFS)",
        }
    }

    pub fn default_target_lufs(self) -> f32 {
        match self {
            Self::Youtube => -14.0,
            Self::Podcast => -16.0,
            Self::BroadcastEbu => -23.0,
            Self::Reels => -13.0,
            Self::Cinema => -18.0,
            Self::Music => -14.0,
        }
    }

    pub fn target_lra_lu(self) -> f32 {
        match self {
            Self::Youtube => 7.0,
            Self::Podcast => 6.0,
            Self::BroadcastEbu => 9.0,
            Self::Reels => 5.5,
            Self::Cinema => 12.0,
            Self::Music => 8.0,
        }
    }

    /// Desired tonal balance offsets (dB relative to mid-band 400..2500 Hz):
    /// `[mud_120_320, box_400_750, pres_2500_5000, sib_5500_9000, air_10k_16k]`
    fn target_band_deltas_db(self) -> [f32; 5] {
        match self {
            Self::Podcast => [1.5, 0.0, -4.5, -10.0, -15.0],
            Self::Youtube => [1.0, -0.5, -3.5, -9.5, -13.5],
            Self::BroadcastEbu => [0.5, -0.5, -4.5, -10.5, -15.5],
            Self::Reels => [1.5, -1.0, -3.0, -9.0, -13.0],
            Self::Cinema => [2.5, 0.0, -4.5, -10.0, -14.0],
            Self::Music => [3.5, 0.0, -3.0, -7.5, -11.5],
        }
    }
}

/// Detailed spectral & dynamic diagnosis of a 48 kHz stereo audio signal.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AudioAnalysisReport {
    pub integrated_lufs: f32,
    pub short_term_max_lufs: f32,
    pub momentary_max_lufs: f32,
    pub lra_lu: f32,
    pub true_peak_dbtp: f32,
    pub rms_dbfs: f32,
    pub crest_factor_db: f32,
    pub noise_floor_dbfs: f32,
    pub snr_db: f32,
    pub phase_correlation: f32,
    pub hum_detected_hz: f32,
    pub hum_prominence_db: f32,
    pub sub_db_rel: f32,
    pub mud_db_rel: f32,
    pub box_db_rel: f32,
    pub presence_db_rel: f32,
    pub sibilance_db_rel: f32,
    pub air_db_rel: f32,
    /// 32 log-spaced RTA spectrum bins (30 Hz..18 kHz) in dBFS (`-80.0..=0.0`).
    pub rta_bins_db: Vec<f32>,
    /// 6-band coarse spectral profile for Reference-EQ matching (`[60, 200, 550, 1500, 3500, 10000]` Hz).
    pub ref_bands_db: Vec<f32>,
}

/// Human-readable AI mastering finding & applied action.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AiMasterDiagnostic {
    pub severity: String, // "ok" | "info" | "fix"
    pub category: String,
    pub finding: String,
    pub action: String,
}

/// Complete AI Mastering Plan generated from an audio analysis report.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AiMasterPlan {
    pub profile: String,
    pub profile_label: String,
    pub master_dsp: MasterBusDsp,
    pub diagnostics: Vec<AiMasterDiagnostic>,
}

/// Processing metrics returned after running `process_master_chain`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MasterProcessReport {
    pub pre_lufs: f64,
    pub post_lufs: f64,
    pub pre_true_peak_dbtp: f64,
    pub post_true_peak_dbtp: f64,
    pub applied_gain_db: f64,
    pub limiter_max_gr_db: f64,
    pub limiter_avg_gr_db: f64,
    pub compliant: bool,
}

/// Measure EBU Tech 3342 Loudness Range (LRA, in LU), max Short-Term (3 s), and max Momentary (400 ms).
pub fn measure_loudness_dynamics(stereo_48k: &[f32]) -> (f32, f32, f32) {
    let n_frames = stereo_48k.len() / 2;
    if n_frames == 0 {
        return (0.0, -70.0, -70.0);
    }
    let mut s1 = [Biquad::itu_k_stage1_48k(); 2];
    let mut s2 = [Biquad::itu_k_stage2_48k(); 2];

    let mut energy = Vec::with_capacity(n_frames);
    for frame in stereo_48k.as_chunks::<2>().0 {
        let l = s2[0].process(s1[0].process(frame[0] as f64));
        let r = s2[1].process(s1[1].process(frame[1] as f64));
        energy.push(l * l + r * r);
    }

    // Prefix sums for O(N) sliding window loudness blocks
    let mut prefix = Vec::with_capacity(n_frames + 1);
    prefix.push(0.0f64);
    let mut acc = 0.0f64;
    for &e in &energy {
        acc += e;
        prefix.push(acc);
    }

    let hop = 4_800usize; // 100 ms
    let mom_len = 19_200usize.min(n_frames); // 400 ms
    let st_len = 144_000usize.min(n_frames); // 3000 ms

    let mut mom_max = -70.0f64;
    let mut pos = 0usize;
    while pos + mom_len <= n_frames {
        let mean = (prefix[pos + mom_len] - prefix[pos]) / mom_len as f64;
        if mean > 1e-12 {
            let lufs = -0.691 + 10.0 * mean.log10();
            if lufs > mom_max {
                mom_max = lufs;
            }
        }
        pos += hop;
    }

    let mut st_powers = Vec::new();
    let mut st_max = -70.0f64;
    pos = 0;
    while pos + st_len <= n_frames {
        let mean = (prefix[pos + st_len] - prefix[pos]) / st_len as f64;
        if mean > 1e-12 {
            let lufs = -0.691 + 10.0 * mean.log10();
            if lufs > st_max {
                st_max = lufs;
            }
            if lufs > -70.0 {
                st_powers.push(mean);
            }
        }
        pos += hop;
    }

    if st_powers.len() < 3 {
        return (0.0, st_max as f32, mom_max as f32);
    }

    // EBU Tech 3342 relative gate: -20 LU below ungated mean
    let mean_abs = st_powers.iter().sum::<f64>() / st_powers.len() as f64;
    let rel_gate_lufs = (-0.691 + 10.0 * mean_abs.log10()) - 20.0;
    let mut gated_lufs: Vec<f64> = st_powers
        .into_iter()
        .map(|p| -0.691 + 10.0 * p.log10())
        .filter(|&l| l >= rel_gate_lufs)
        .collect();
    if gated_lufs.len() < 2 {
        return (0.0, st_max as f32, mom_max as f32);
    }
    gated_lufs.sort_by(|a, b| a.total_cmp(b));
    let n = gated_lufs.len();
    let p10 = gated_lufs[((n - 1) as f64 * 0.10).round() as usize];
    let p95 = gated_lufs[((n - 1) as f64 * 0.95).round() as usize];
    let lra = (p95 - p10).max(0.0) as f32;
    (lra, st_max as f32, mom_max as f32)
}

/// Exact Goertzel narrowband magnitude (dB) at frequency `freq_hz` on mono samples.
fn goertzel_power_db(mono: &[f32], freq_hz: f64) -> f64 {
    let n = mono.len();
    if n < 64 {
        return -120.0;
    }
    let w = 2.0 * PI * freq_hz / SR;
    let coeff = 2.0 * w.cos();
    let mut s1 = 0.0f64;
    let mut s2 = 0.0f64;
    for (i, &x) in mono.iter().enumerate() {
        // Hann window prevents broadband spectral leakage into 50/60 Hz probe
        let win = 0.5 * (1.0 - (2.0 * PI * i as f64 / (n - 1) as f64).cos());
        let s0 = (x as f64) * win + coeff * s1 - s2;
        s2 = s1;
        s1 = s0;
    }
    let power = (s1 * s1 + s2 * s2 - coeff * s1 * s2).max(1e-24) / (n as f64 * n as f64);
    10.0 * power.log10()
}

/// Detect 50 Hz or 60 Hz mains hum using Goertzel narrowband prominence over flanking frequencies.
fn detect_mains_hum(stereo_48k: &[f32]) -> (f32, f32) {
    let n_frames = (stereo_48k.len() / 2).min(48_000 * 6); // up to 6s probe
    if n_frames < 4800 {
        return (0.0, 0.0);
    }
    let mut mono = Vec::with_capacity(n_frames);
    for i in 0..n_frames {
        mono.push(0.5 * (stereo_48k[i * 2] + stereo_48k[i * 2 + 1]));
    }

    let check_freq = |f0: f64| -> f64 {
        let p_f0 = goertzel_power_db(&mono, f0);
        let p_lo = goertzel_power_db(&mono, f0 - 6.5);
        let p_hi = goertzel_power_db(&mono, f0 + 6.5);
        let prom_f0 = p_f0 - 0.5 * (p_lo + p_hi);
        let p_h2 = goertzel_power_db(&mono, f0 * 2.0);
        let p_h2_ref =
            0.5 * (goertzel_power_db(&mono, f0 * 2.0 - 7.5) + goertzel_power_db(&mono, f0 * 2.0 + 7.5));
        let prom_h2 = (p_h2 - p_h2_ref).max(0.0);
        // Must have meaningful absolute energy (> -65 dB) and strong narrowband spike
        if p_f0 > -65.0 {
            prom_f0 + 0.35 * prom_h2
        } else {
            0.0
        }
    };

    let p50 = check_freq(50.0);
    let p60 = check_freq(60.0);
    if p50 >= p60 && p50 > 10.5 {
        (50.0, p50 as f32)
    } else if p60 > p50 && p60 > 10.5 {
        (60.0, p60 as f32)
    } else {
        (0.0, p50.max(p60).max(0.0) as f32)
    }
}

/// Perform full spectral, dynamic, noise, hum & stereo phase analysis on 48 kHz stereo PCM.
pub fn analyze_master_audio(stereo_48k: &[f32]) -> AudioAnalysisReport {
    let n_frames = stereo_48k.len() / 2;
    if n_frames < 128 {
        return AudioAnalysisReport {
            integrated_lufs: -70.0,
            short_term_max_lufs: -70.0,
            momentary_max_lufs: -70.0,
            lra_lu: 0.0,
            true_peak_dbtp: -120.0,
            rms_dbfs: -120.0,
            crest_factor_db: 0.0,
            noise_floor_dbfs: -90.0,
            snr_db: 60.0,
            phase_correlation: 1.0,
            hum_detected_hz: 0.0,
            hum_prominence_db: 0.0,
            sub_db_rel: 0.0,
            mud_db_rel: 0.0,
            box_db_rel: 0.0,
            presence_db_rel: 0.0,
            sibilance_db_rel: 0.0,
            air_db_rel: 0.0,
            rta_bins_db: vec![-80.0; 32],
            ref_bands_db: vec![-60.0; 6],
        };
    }

    let integrated_lufs = measure_ebu_r128_lufs(stereo_48k) as f32;
    let true_peak_dbtp = measure_true_peak_dbtp(stereo_48k) as f32;
    let (lra_lu, short_term_max_lufs, momentary_max_lufs) = measure_loudness_dynamics(stereo_48k);

    // Broadband RMS & stereo phase correlation
    let mut sum_l2 = 0.0f64;
    let mut sum_r2 = 0.0f64;
    let mut sum_lr = 0.0f64;
    let mut peak_lin = 0.0f64;
    for frame in stereo_48k.as_chunks::<2>().0 {
        let l = frame[0] as f64;
        let r = frame[1] as f64;
        sum_l2 += l * l;
        sum_r2 += r * r;
        sum_lr += l * r;
        peak_lin = peak_lin.max(l.abs()).max(r.abs());
    }
    let rms = (0.5 * (sum_l2 + sum_r2) / n_frames as f64).sqrt();
    let rms_dbfs = if rms > 1e-9 {
        (20.0 * rms.log10()) as f32
    } else {
        -120.0
    };
    let peak_dbfs = if peak_lin > 1e-9 {
        (20.0 * peak_lin.log10()) as f32
    } else {
        -120.0
    };
    let crest_factor_db = (peak_dbfs - rms_dbfs).clamp(0.0, 40.0);
    let denom = (sum_l2 * sum_r2).sqrt();
    let phase_correlation = if denom > 1e-12 {
        (sum_lr / denom).clamp(-1.0, 1.0) as f32
    } else {
        1.0
    };

    // STFT analysis (2048-pt Hann, 50% overlap; subsample stride for very long timelines > 60s)
    let fft_len = 2048usize;
    let hop = 1024usize;
    let mut planner = FftPlanner::<f32>::new();
    let fft = planner.plan_fft_forward(fft_len);
    let hann: Vec<f32> = (0..fft_len)
        .map(|i| 0.5 * (1.0 - (2.0 * PI * i as f64 / (fft_len - 1) as f64).cos()) as f32)
        .collect();
    let win_norm = 1.0 / (fft_len as f32 * 0.5);

    let total_hops = n_frames.saturating_sub(fft_len) / hop + 1;
    let stride = (total_hops / 600).max(1); // cap at ~600 STFT frames for instant <25ms analysis

    let n_bins = fft_len / 2 + 1;
    let mut frame_energies_db: Vec<f32> = Vec::with_capacity(total_hops / stride + 1);
    let mut frame_mags: Vec<(f32, Vec<f32>)> = Vec::with_capacity(total_hops / stride + 1);
    let mut buf = vec![Complex::new(0.0f32, 0.0f32); fft_len];

    for h in (0..total_hops).step_by(stride) {
        let start = h * hop;
        if start + fft_len > n_frames {
            break;
        }
        let mut sq = 0.0f64;
        for i in 0..fft_len {
            let idx = (start + i) * 2;
            let m = 0.5 * (stereo_48k[idx] + stereo_48k[idx + 1]);
            sq += (m as f64) * (m as f64);
            buf[i] = Complex::new(m * hann[i], 0.0);
        }
        let frame_rms = (sq / fft_len as f64).sqrt();
        let frame_db = if frame_rms > 1e-7 {
            (20.0 * frame_rms.log10()) as f32
        } else {
            -120.0
        };
        if frame_db > -95.0 {
            frame_energies_db.push(frame_db);
        }
        fft.process(&mut buf);
        let mut pow = Vec::with_capacity(n_bins);
        for c in buf.iter().take(n_bins) {
            let re = c.re * win_norm;
            let im = c.im * win_norm;
            pow.push(re * re + im * im);
        }
        frame_mags.push((frame_db, pow));
    }

    // Estimate Noise Floor (15th percentile of non-silent frames) & Active Signal (85th percentile)
    let (noise_floor_dbfs, active_thresh_db, snr_db) = if frame_energies_db.len() >= 6 {
        frame_energies_db.sort_by(|a, b| a.total_cmp(b));
        let n = frame_energies_db.len();
        let nf = frame_energies_db[((n - 1) as f32 * 0.15) as usize];
        let sig = frame_energies_db[((n - 1) as f32 * 0.85) as usize];
        let act = (sig - 18.0).max(-52.0);
        (nf, act, (sig - nf).clamp(0.0, 80.0))
    } else {
        (-85.0, -50.0, 50.0)
    };

    // Average power spectrum over active frames
    let mut avg_pow = vec![0.0f64; n_bins];
    let mut active_cnt = 0usize;
    for (db, pow) in &frame_mags {
        if *db >= active_thresh_db {
            for (dst, &p) in avg_pow.iter_mut().zip(pow.iter()) {
                *dst += p as f64;
            }
            active_cnt += 1;
        }
    }
    if active_cnt == 0 {
        for (_, pow) in &frame_mags {
            for (dst, &p) in avg_pow.iter_mut().zip(pow.iter()) {
                *dst += p as f64;
            }
            active_cnt += 1;
        }
    }
    if active_cnt > 0 {
        let inv = 1.0 / active_cnt as f64;
        for p in &mut avg_pow {
            *p *= inv;
        }
    }

    let bin_hz = SR / fft_len as f64;
    let band_db = |lo_hz: f64, hi_hz: f64| -> f32 {
        let b0 = ((lo_hz / bin_hz).floor() as usize).clamp(1, n_bins - 1);
        let b1 = ((hi_hz / bin_hz).ceil() as usize).clamp(b0 + 1, n_bins);
        let sum: f64 = avg_pow[b0..b1].iter().sum();
        let mean = sum / (b1 - b0) as f64;
        if mean > 1e-16 {
            (10.0 * mean.log10()) as f32
        } else {
            -120.0
        }
    };

    let mid_ref = band_db(400.0, 2500.0);
    let sub_db_rel = (band_db(20.0, 75.0) - mid_ref).clamp(-40.0, 24.0);
    let mud_db_rel = (band_db(120.0, 320.0) - mid_ref).clamp(-30.0, 24.0);
    let box_db_rel = (band_db(400.0, 750.0) - mid_ref).clamp(-24.0, 24.0);
    let presence_db_rel = (band_db(2500.0, 5000.0) - mid_ref).clamp(-30.0, 24.0);
    let sibilance_db_rel = (band_db(5500.0, 9000.0) - mid_ref).clamp(-36.0, 24.0);
    let air_db_rel = (band_db(10_000.0, 16_000.0) - mid_ref).clamp(-45.0, 24.0);

    // 32 log-spaced RTA bins (30 Hz..18 kHz)
    let mut rta_bins_db = Vec::with_capacity(32);
    let f_min = 30.0f64;
    let f_max = 18_000.0f64;
    for k in 0..32 {
        let t0 = k as f64 / 32.0;
        let t1 = (k + 1) as f64 / 32.0;
        let lo = f_min * (f_max / f_min).powf(t0);
        let hi = f_min * (f_max / f_min).powf(t1);
        rta_bins_db.push(band_db(lo, hi).clamp(-80.0, 0.0));
    }

    // 6 reference matching bands
    let ref_bands_db = vec![
        band_db(40.0, 100.0),
        band_db(120.0, 320.0),
        band_db(350.0, 800.0),
        band_db(800.0, 2200.0),
        band_db(2400.0, 5500.0),
        band_db(7000.0, 15_000.0),
    ];

    let (hum_detected_hz, hum_prominence_db) = detect_mains_hum(stereo_48k);

    AudioAnalysisReport {
        integrated_lufs,
        short_term_max_lufs,
        momentary_max_lufs,
        lra_lu,
        true_peak_dbtp,
        rms_dbfs,
        crest_factor_db,
        noise_floor_dbfs,
        snr_db,
        phase_correlation,
        hum_detected_hz,
        hum_prominence_db,
        sub_db_rel,
        mud_db_rel,
        box_db_rel,
        presence_db_rel,
        sibilance_db_rel,
        air_db_rel,
        rta_bins_db,
        ref_bands_db,
    }
}

/// Synthesize an optimal, conservative, musical Pro `MasterBusDsp` chain and human-readable
/// diagnostics from the audio analysis, active buses, mastering profile, and optional reference EQ.
pub fn plan_ai_mastering(
    analysis: &AudioAnalysisReport,
    profile: MasteringProfile,
    target_lufs_override: Option<f32>,
    has_voice_bus: bool,
    has_music_bus: bool,
    reference_bands_db: Option<&[f32]>,
) -> AiMasterPlan {
    let target_lufs = target_lufs_override
        .unwrap_or_else(|| profile.default_target_lufs())
        .clamp(-24.0, -10.0);
    let ceiling_dbtp = -1.0f32;
    let mut diagnostics = Vec::new();

    // 1. Sub-sonic HPF (cleans rumble without thinning music)
    let hpf_hz = if profile == MasteringProfile::Music {
        26.0
    } else if has_voice_bus && !has_music_bus {
        65.0
    } else {
        32.0
    };
    if analysis.sub_db_rel > 2.0 {
        diagnostics.push(AiMasterDiagnostic {
            severity: "fix".into(),
            category: "Sub-Bass / Rumpeln".into(),
            finding: format!("Starker Tiefbass-Anteil ({:+.1} dB unter 75 Hz)", analysis.sub_db_rel),
            action: format!("24 dB/Okt. Sub-HPF bei {:.0} Hz gesetzt", hpf_hz),
        });
    } else {
        diagnostics.push(AiMasterDiagnostic {
            severity: "ok".into(),
            category: "Sub-Bass".into(),
            finding: "Kein kritisches Tiefbass-Rumpeln".into(),
            action: format!("Sanfter Schutz-HPF bei {:.0} Hz", hpf_hz),
        });
    }

    // 2. Mains Hum (50/60 Hz) Auto-Notch
    let dehum_hz = if analysis.hum_detected_hz >= 45.0 {
        diagnostics.push(AiMasterDiagnostic {
            severity: "fix".into(),
            category: "Netzbrummen".into(),
            finding: format!(
                "{:.0} Hz Netzbrummen erkannt (+{:.1} dB Spitze)",
                analysis.hum_detected_hz, analysis.hum_prominence_db
            ),
            action: format!(
                "Präzisions-Notch-Kaskade ({:.0}/{:.0}/{:.0} Hz) aktiviert",
                analysis.hum_detected_hz,
                analysis.hum_detected_hz * 2.0,
                analysis.hum_detected_hz * 3.0
            ),
        });
        analysis.hum_detected_hz
    } else {
        0.0
    };

    // 3. Adaptive STFT Spectral Wiener Denoise (activates only when real noise floor is elevated)
    let denoise_strength = if analysis.noise_floor_dbfs > -54.0 && analysis.snr_db < 34.0 {
        let s = ((34.0 - analysis.snr_db) / 24.0).clamp(0.18, 0.72);
        diagnostics.push(AiMasterDiagnostic {
            severity: "fix".into(),
            category: "Rauschen (SNR)".into(),
            finding: format!(
                "Grundrauschen {:.1} dBFS (SNR {:.1} dB)",
                analysis.noise_floor_dbfs, analysis.snr_db
            ),
            action: format!("STFT Wiener-Spektral-Denoiser {:.0}% aktiviert", s * 100.0),
        });
        (s * 100.0).round() / 100.0
    } else {
        diagnostics.push(AiMasterDiagnostic {
            severity: "ok".into(),
            category: "Rauschen (SNR)".into(),
            finding: format!("Sauberes Grundrauschen (SNR {:.1} dB)", analysis.snr_db),
            action: "Kein spektrales Denoising nötig (volle Transparenz)".into(),
        });
        0.0
    };

    // 4. Parametric Target-EQ / Reference-EQ Matching
    let mut eq_bands: Vec<MasterEqBand> = Vec::new();
    if let Some(ref_b) = reference_bands_db
        && ref_b.len() == 6
        && analysis.ref_bands_db.len() == 6
    {
        // Reference-EQ matching normalized to mid band index 3 (800..2200 Hz)
        let freqs = [70.0f32, 210.0, 550.0, 1400.0, 3500.0, 10_000.0];
        let kinds = ["low_shelf", "peak", "peak", "peak", "peak", "high_shelf"];
        let qs = [0.7f32, 1.1, 1.2, 1.0, 1.0, 0.7];
        let cur_mid = analysis.ref_bands_db[3];
        let ref_mid = ref_b[3];
        for i in 0..6 {
            if i == 3 {
                continue;
            }
            let diff = (ref_b[i] - ref_mid) - (analysis.ref_bands_db[i] - cur_mid);
            let gain = (diff * 0.55).clamp(-4.5, 4.5);
            if gain.abs() >= 0.4 {
                eq_bands.push(MasterEqBand {
                    freq_hz: freqs[i],
                    gain_db: (gain * 10.0).round() / 10.0,
                    q: qs[i],
                    kind: kinds[i].into(),
                });
            }
        }
        diagnostics.push(AiMasterDiagnostic {
            severity: "fix".into(),
            category: "Referenz-EQ-Matching".into(),
            finding: "Spektralprofil mit Referenz-Clip abgeglichen".into(),
            action: format!("{} parametrische Match-EQ-Bänder berechnet", eq_bands.len()),
        });
    } else {
        let targets = profile.target_band_deltas_db();
        // Mud (210 Hz)
        let mud_err = targets[0] - analysis.mud_db_rel;
        let mud_gain = (mud_err * 0.45).clamp(-4.0, 2.5);
        if mud_gain.abs() >= 0.5 {
            eq_bands.push(MasterEqBand {
                freq_hz: 210.0,
                gain_db: (mud_gain * 10.0).round() / 10.0,
                q: 1.15,
                kind: "peak".into(),
            });
            diagnostics.push(AiMasterDiagnostic {
                severity: if mud_gain < -1.0 { "fix" } else { "info" }.into(),
                category: "Tiefmitten / Wärme".into(),
                finding: format!("210 Hz Balance {:+.1} dB", analysis.mud_db_rel),
                action: format!("Master-EQ 210 Hz {:+.1} dB", mud_gain),
            });
        }
        // Boxiness (550 Hz)
        let box_err = targets[1] - analysis.box_db_rel;
        let box_gain = (box_err * 0.35).clamp(-3.0, 1.5);
        if box_gain <= -0.6 {
            eq_bands.push(MasterEqBand {
                freq_hz: 550.0,
                gain_db: (box_gain * 10.0).round() / 10.0,
                q: 1.4,
                kind: "peak".into(),
            });
        }
        // Presence (3400 Hz)
        let pres_err = targets[2] - analysis.presence_db_rel;
        let pres_gain = (pres_err * 0.45).clamp(-3.0, 3.8);
        if pres_gain.abs() >= 0.5 {
            eq_bands.push(MasterEqBand {
                freq_hz: 3400.0,
                gain_db: (pres_gain * 10.0).round() / 10.0,
                q: 1.0,
                kind: "peak".into(),
            });
            diagnostics.push(AiMasterDiagnostic {
                severity: if pres_gain.abs() >= 1.2 { "fix" } else { "info" }.into(),
                category: "Präsenz / Sprachklarheit".into(),
                finding: format!("3.4 kHz Präsenz {:+.1} dB", analysis.presence_db_rel),
                action: format!("Präsenz-EQ {:+.1} dB für klare Kontur", pres_gain),
            });
        }
        // Air / Sheen (10.5 kHz high-shelf)
        let air_err = targets[4] - analysis.air_db_rel;
        let air_gain = (air_err * 0.35).clamp(-2.5, 3.0);
        if air_gain.abs() >= 0.5 {
            eq_bands.push(MasterEqBand {
                freq_hz: 10_500.0,
                gain_db: (air_gain * 10.0).round() / 10.0,
                q: 0.7,
                kind: "high_shelf".into(),
            });
        }
    }

    // 5. Auto-Leveler / Vocal Rider + 3-Band LR4 Multiband Compressor
    let target_lra = profile.target_lra_lu();
    let lra_excess = (analysis.lra_lu - target_lra).max(0.0);
    let auto_leveler_strength = if lra_excess > 1.0 || (has_voice_bus && analysis.crest_factor_db > 13.0) {
        let s = (0.25 + lra_excess * 0.08).clamp(0.25, 0.75);
        diagnostics.push(AiMasterDiagnostic {
            severity: "fix".into(),
            category: "Lautheits-Konstanz (LRA)".into(),
            finding: format!(
                "LRA {:.1} LU · Crest {:.1} dB (Ziel ≤ {:.1} LU)",
                analysis.lra_lu, analysis.crest_factor_db, target_lra
            ),
            action: format!("Auto-Leveler / Vocal Rider ({:.0}%) gleicht Pegelsprünge aus", s * 100.0),
        });
        (s * 100.0).round() / 100.0
    } else {
        0.15
    };

    let multiband_amount = {
        let base = match profile {
            MasteringProfile::Reels => 0.55,
            MasteringProfile::Youtube | MasteringProfile::Podcast => 0.42,
            MasteringProfile::BroadcastEbu => 0.38,
            MasteringProfile::Music => 0.35,
            MasteringProfile::Cinema => 0.25,
        };
        let boost = (lra_excess * 0.04 + (analysis.crest_factor_db - 14.0).max(0.0) * 0.025).clamp(0.0, 0.30);
        ((base + boost).clamp(0.20, 0.80) * 100.0).round() / 100.0
    };
    diagnostics.push(AiMasterDiagnostic {
        severity: "info".into(),
        category: "Multiband-Dynamik (LR4)".into(),
        finding: format!("3-Band-Kontrolle für {}", profile.label()),
        action: format!(
            "Phasen-kohärenter 3-Band-Kompressor ({:.0}%) aktiv",
            multiband_amount * 100.0
        ),
    });

    // 6. Adaptive De-Esser
    let target_sib = profile.target_band_deltas_db()[3];
    let sib_excess = analysis.sibilance_db_rel - target_sib;
    let deesser_strength = if sib_excess > 1.5 || has_voice_bus {
        let s = (0.22 + sib_excess.max(0.0) * 0.08).clamp(0.20, 0.75);
        if sib_excess > 2.0 {
            diagnostics.push(AiMasterDiagnostic {
                severity: "fix".into(),
                category: "Zischlaute (Sibilance)".into(),
                finding: format!("Erhöhte 6.5 kHz Energie ({:+.1} dB)", analysis.sibilance_db_rel),
                action: format!("Split-Band De-Esser auf {:.0}% gestellt", s * 100.0),
            });
        }
        (s * 100.0).round() / 100.0
    } else {
        0.0
    };

    // 7. Mid/Side Stereo Imaging & Bass-Mono Maker
    let bass_mono_hz = if analysis.phase_correlation < 0.92 { 120.0 } else { 90.0 };
    let stereo_width = if analysis.phase_correlation < 0.15 {
        diagnostics.push(AiMasterDiagnostic {
            severity: "fix".into(),
            category: "Stereo-Phase".into(),
            finding: format!("Kritische Phasenkorrelation ({:+.2})", analysis.phase_correlation),
            action: "Stereo-Breite auf 0.82 verengt + Bass-Mono 120 Hz".into(),
        });
        0.82
    } else if profile == MasteringProfile::Music || profile == MasteringProfile::Cinema {
        1.08
    } else {
        1.0
    };

    // 8. Analog Tape Warmth (musical micro-transient rounding before limiter)
    let warmth = match profile {
        MasteringProfile::Cinema | MasteringProfile::Podcast => 0.28,
        MasteringProfile::Music => 0.24,
        MasteringProfile::Youtube | MasteringProfile::Reels => 0.22,
        MasteringProfile::BroadcastEbu => 0.12,
    };

    // 9. Voice-Carve Dynamic Sidechain EQ when both Voice & Music buses are active
    let voice_carve_db = if has_voice_bus && has_music_bus {
        diagnostics.push(AiMasterDiagnostic {
            severity: "fix".into(),
            category: "Voice-over-Music Klarheit".into(),
            finding: "VOICE- & MUSIC-Bus gleichzeitig aktiv".into(),
            action: "Dynamischer Voice-Carve Sidechain-EQ (-3.8 dB @ 2.4 kHz) auf Musik-Bus".into(),
        });
        -3.8
    } else {
        0.0
    };

    // 10. Loudness target diagnostic
    let lufs_delta = target_lufs - analysis.integrated_lufs;
    diagnostics.push(AiMasterDiagnostic {
        severity: if lufs_delta.abs() > 1.5 || analysis.true_peak_dbtp > ceiling_dbtp {
            "fix"
        } else {
            "ok"
        }
        .into(),
        category: "Lautheit & True Peak".into(),
        finding: format!(
            "Ist {:.1} LUFS / {:.1} dBTP → Ziel {:.1} LUFS / ≤ {:.1} dBTP",
            analysis.integrated_lufs, analysis.true_peak_dbtp, target_lufs, ceiling_dbtp
        ),
        action: "2-Pass EBU R128 + 4×-Oversampled Lookahead True-Peak-Limiter aktiv".into(),
    });

    AiMasterPlan {
        profile: profile.id().into(),
        profile_label: profile.label().into(),
        master_dsp: MasterBusDsp {
            enabled: true,
            profile: profile.id().into(),
            target_lufs,
            ceiling_dbtp,
            hpf_hz,
            dehum_hz,
            denoise_strength,
            auto_leveler_strength,
            eq_bands,
            multiband_enabled: true,
            multiband_amount,
            deesser_strength,
            stereo_width,
            bass_mono_hz,
            warmth,
            voice_carve_db,
            limiter_enabled: true,
        },
        diagnostics,
    }
}

/// Zero-VRAM STFT Wiener Spectral Denoiser (1024-pt sqrt-Hann 50% overlap-add, perfect unity reconstruction).
/// Suppresses steady broadband noise (fans, HVAC, mic hiss, room rumble) *even during speech* without pumping!
pub fn spectral_denoise_stereo_48k(stereo_48k: &mut [f32], strength: f32) {
    let strength = strength.clamp(0.0, 1.0);
    let n_frames = stereo_48k.len() / 2;
    let fft_len = 1024usize;
    let hop = fft_len / 2;
    if strength < 0.01 || n_frames < fft_len * 2 {
        return;
    }

    let mut planner = FftPlanner::<f32>::new();
    let fft_fwd = planner.plan_fft_forward(fft_len);
    let fft_inv = planner.plan_fft_inverse(fft_len);

    // sqrt-Hann window: w[n]^2 + w[n + hop]^2 == 1.0 exactly (zero OLA amplitude ripple!)
    let win: Vec<f32> = (0..fft_len)
        .map(|i| (0.5 * (1.0 - (2.0 * PI * i as f64 / fft_len as f64).cos())).sqrt() as f32)
        .collect();
    let inv_scale = 1.0 / fft_len as f32;
    let n_bins = fft_len / 2 + 1;

    // Pass 1: Estimate per-bin noise floor magnitude from lowest 12th percentile across mono frames
    let n_hops = (n_frames - fft_len) / hop + 1;
    let sample_stride = (n_hops / 200).max(1);
    let mut bin_samples: Vec<Vec<f32>> = vec![Vec::with_capacity(n_hops / sample_stride + 1); n_bins];
    let mut buf = vec![Complex::new(0.0f32, 0.0f32); fft_len];

    for h in (0..n_hops).step_by(sample_stride) {
        let start = h * hop;
        let mut frame_energy = 0.0f32;
        for i in 0..fft_len {
            let idx = (start + i) * 2;
            let m = 0.5 * (stereo_48k[idx] + stereo_48k[idx + 1]);
            frame_energy += m * m;
            buf[i] = Complex::new(m * win[i], 0.0);
        }
        if frame_energy < 1e-11 {
            continue;
        }
        fft_fwd.process(&mut buf);
        for (k, c) in buf.iter().take(n_bins).enumerate() {
            bin_samples[k].push(c.norm_sqr());
        }
    }

    let mut noise_psd = vec![0.0f32; n_bins];
    for k in 0..n_bins {
        let v = &mut bin_samples[k];
        if v.len() >= 4 {
            v.sort_by(|a, b| a.total_cmp(b));
            noise_psd[k] = v[((v.len() - 1) as f32 * 0.12) as usize];
        }
    }

    // Pass 2: Linked stereo Wiener filtering with temporal decision-directed gain smoothing
    let oversub = 1.15 + 1.85 * strength;
    let gain_floor = (1.0 - 0.85 * strength).max(0.12);
    let mut prev_gain = vec![1.0f32; n_bins];
    let mut out = vec![0.0f32; stereo_48k.len()];
    let mut norm = vec![0.0f32; n_frames];
    let mut buf_l = vec![Complex::new(0.0f32, 0.0f32); fft_len];
    let mut buf_r = vec![Complex::new(0.0f32, 0.0f32); fft_len];

    let total_steps = n_frames.div_ceil(hop);
    for h in 0..total_steps {
        let start = h * hop;
        for i in 0..fft_len {
            let f = start + i;
            if f < n_frames {
                buf_l[i] = Complex::new(stereo_48k[f * 2] * win[i], 0.0);
                buf_r[i] = Complex::new(stereo_48k[f * 2 + 1] * win[i], 0.0);
            } else {
                buf_l[i] = Complex::new(0.0, 0.0);
                buf_r[i] = Complex::new(0.0, 0.0);
            }
        }
        fft_fwd.process(&mut buf_l);
        fft_fwd.process(&mut buf_r);

        for k in 0..n_bins {
            let sig_psd = 0.5 * (buf_l[k].norm_sqr() + buf_r[k].norm_sqr());
            let n_p = noise_psd[k] * oversub;
            let inst_gain = if sig_psd > 1e-18 {
                ((sig_psd - n_p) / sig_psd).clamp(gain_floor, 1.0)
            } else {
                gain_floor
            };
            // Smooth gain in time to eliminate musical-noise chirps
            let g = 0.65 * prev_gain[k] + 0.35 * inst_gain;
            prev_gain[k] = g;

            buf_l[k] *= g;
            buf_r[k] *= g;
            if k > 0 && k < n_bins - 1 {
                let mir = fft_len - k;
                buf_l[mir] *= g;
                buf_r[mir] *= g;
            }
        }

        fft_inv.process(&mut buf_l);
        fft_inv.process(&mut buf_r);

        for i in 0..fft_len {
            let f = start + i;
            if f < n_frames {
                let w = win[i];
                out[f * 2] += buf_l[i].re * inv_scale * w;
                out[f * 2 + 1] += buf_r[i].re * inv_scale * w;
                norm[f] += w * w;
            }
        }
    }

    for i in 0..n_frames {
        let n = norm[i].max(1e-6);
        stereo_48k[i * 2] = out[i * 2] / n;
        stereo_48k[i * 2 + 1] = out[i * 2 + 1] / n;
    }
}

/// Noise-floor-gated Program Auto-Leveler / Vocal Rider.
/// Gently rides macro loudness variations toward the median active RMS level without pumping pauses.
pub fn apply_auto_leveler(stereo_48k: &mut [f32], strength: f32) {
    let strength = strength.clamp(0.0, 1.0);
    let n_frames = stereo_48k.len() / 2;
    let block = 4_800usize; // 100 ms blocks
    if strength < 0.01 || n_frames < block * 4 {
        return;
    }

    let n_blocks = n_frames / block;
    let mut block_rms = Vec::with_capacity(n_blocks);
    let mut active_dbs = Vec::new();
    for b in 0..n_blocks {
        let mut sq = 0.0f64;
        for i in 0..block {
            let idx = (b * block + i) * 2;
            let l = stereo_48k[idx] as f64;
            let r = stereo_48k[idx + 1] as f64;
            sq += 0.5 * (l * l + r * r);
        }
        let rms = (sq / block as f64).sqrt();
        let db = if rms > 1e-7 {
            (20.0 * rms.log10()) as f32
        } else {
            -120.0
        };
        block_rms.push(db);
        if db > -46.0 {
            active_dbs.push(db);
        }
    }

    if active_dbs.len() < 3 {
        return;
    }
    active_dbs.sort_by(|a, b| a.total_cmp(b));
    let target_db = active_dbs[active_dbs.len() / 2];
    let gate_db = (target_db - 18.0).max(-48.0);
    let max_ride_db = 4.5 * strength;

    let mut cur_gain_db = 0.0f32;
    let smooth = (-1.0f32 / (0.380 * 48_000.0)).exp();

    for (b, &blk_db) in block_rms.iter().enumerate() {
        let desired_db = if blk_db >= gate_db {
            ((target_db - blk_db) * (0.55 * strength)).clamp(-max_ride_db, max_ride_db)
        } else {
            0.0 // Never pull up silent pauses / room tone!
        };
        let start = b * block;
        let end = ((b + 1) * block).min(n_frames);
        for i in start..end {
            cur_gain_db = smooth * cur_gain_db + (1.0 - smooth) * desired_db;
            let g = 10.0f32.powf(cur_gain_db / 20.0);
            stereo_48k[i * 2] *= g;
            stereo_48k[i * 2 + 1] *= g;
        }
    }
}

/// True Soft-Knee RMS Compressor band state (6 dB quadratic knee).
struct SoftKneeRmsBand {
    rms_sq: f64,
    gain_db: f64,
    thresh_db: f64,
    ratio: f64,
    knee_db: f64,
    att_coeff: f64,
    rel_coeff: f64,
    makeup_lin: f64,
}

impl SoftKneeRmsBand {
    fn new(thresh_db: f64, ratio: f64, knee_db: f64, att_ms: f64, rel_ms: f64, makeup_db: f64) -> Self {
        Self {
            rms_sq: 0.0,
            gain_db: 0.0,
            thresh_db,
            ratio: ratio.max(1.0),
            knee_db: knee_db.max(0.5),
            att_coeff: (-1.0 / (att_ms * 0.001 * SR)).exp(),
            rel_coeff: (-1.0 / (rel_ms * 0.001 * SR)).exp(),
            makeup_lin: 10.0f64.powf(makeup_db / 20.0),
        }
    }

    #[inline]
    fn process_stereo(&mut self, l: f64, r: f64) -> (f64, f64) {
        let p = 0.5 * (l * l + r * r);
        let rms_alpha = 0.996; // ~5 ms RMS detector
        self.rms_sq = rms_alpha * self.rms_sq + (1.0 - rms_alpha) * p;
        let lvl_db = if self.rms_sq > 1e-14 {
            10.0 * self.rms_sq.log10()
        } else {
            -140.0
        };

        let half_k = self.knee_db * 0.5;
        let diff = lvl_db - self.thresh_db;
        let target_gr_db = if diff <= -half_k {
            0.0
        } else if diff >= half_k {
            -diff * (1.0 - 1.0 / self.ratio)
        } else {
            let x = diff + half_k;
            -(1.0 - 1.0 / self.ratio) * (x * x) / (2.0 * self.knee_db)
        };

        let coeff = if target_gr_db < self.gain_db {
            self.att_coeff
        } else {
            self.rel_coeff
        };
        self.gain_db = coeff * self.gain_db + (1.0 - coeff) * target_gr_db;
        let g = 10.0f64.powf(self.gain_db / 20.0) * self.makeup_lin;
        (l * g, r * g)
    }
}

/// Phase-Coherent 3-Band Linkwitz-Riley LR4 Multiband Compressor (200 Hz & 3500 Hz crossovers).
fn apply_lr4_multiband_comp(stereo_48k: &mut [f32], amount: f32) {
    let amt = amount.clamp(0.0, 1.0) as f64;
    if amt < 0.01 {
        return;
    }

    let q = FRAC_1_SQRT_2;
    let mut lp200_1 = [Biquad::low_pass(SR, 200.0, q); 2];
    let mut lp200_2 = [Biquad::low_pass(SR, 200.0, q); 2];
    let mut hp200_1 = [Biquad::high_pass(SR, 200.0, q); 2];
    let mut hp200_2 = [Biquad::high_pass(SR, 200.0, q); 2];
    // Phase-align Low band with Mid/High across the 3500 Hz crossover
    let mut ap3500_low = [Biquad::all_pass(SR, 3500.0, q); 2];

    let mut lp3500_1 = [Biquad::low_pass(SR, 3500.0, q); 2];
    let mut lp3500_2 = [Biquad::low_pass(SR, 3500.0, q); 2];
    let mut hp3500_1 = [Biquad::high_pass(SR, 3500.0, q); 2];
    let mut hp3500_2 = [Biquad::high_pass(SR, 3500.0, q); 2];

    let mut comp_low = SoftKneeRmsBand::new(
        -22.0 - 5.0 * amt,
        1.5 + 1.8 * amt,
        6.0,
        24.0,
        180.0,
        0.5 * amt,
    );
    let mut comp_mid = SoftKneeRmsBand::new(
        -20.0 - 6.0 * amt,
        1.6 + 2.0 * amt,
        6.0,
        12.0,
        110.0,
        0.8 * amt,
    );
    let mut comp_high = SoftKneeRmsBand::new(
        -24.0 - 5.0 * amt,
        1.5 + 2.0 * amt,
        6.0,
        6.0,
        75.0,
        0.5 * amt,
    );

    for frame in stereo_48k.as_chunks_mut::<2>().0 {
        let mut lo = [0.0f64; 2];
        let mut mid = [0.0f64; 2];
        let mut hi = [0.0f64; 2];
        for c in 0..2 {
            let x = frame[c] as f64;
            let l_raw = lp200_2[c].process(lp200_1[c].process(x));
            lo[c] = ap3500_low[c].process(l_raw);
            let mh = hp200_2[c].process(hp200_1[c].process(x));
            mid[c] = lp3500_2[c].process(lp3500_1[c].process(mh));
            hi[c] = hp3500_2[c].process(hp3500_1[c].process(mh));
        }

        let (lo_l, lo_r) = comp_low.process_stereo(lo[0], lo[1]);
        let (mid_l, mid_r) = comp_mid.process_stereo(mid[0], mid[1]);
        let (hi_l, hi_r) = comp_high.process_stereo(hi[0], hi[1]);

        frame[0] = (lo_l + mid_l + hi_l) as f32;
        frame[1] = (lo_r + mid_r + hi_r) as f32;
    }
}

/// Dynamic Voice-Carve Sidechain EQ: dips the `music_48k` 1–4 kHz speech-intelligibility band
/// whenever `voice_48k` speaks, using lookahead + syllable hold time so music stays rich & warm!
pub fn apply_voice_carve_eq(
    voice_48k: &[f32],
    music_48k: &mut [f32],
    carve_db: f32,
    lookahead_ms: usize,
) {
    let n_frames = (voice_48k.len().min(music_48k.len())) / 2;
    if n_frames == 0 || carve_db >= -0.05 {
        return;
    }
    let lookahead = (lookahead_ms * 48).min(n_frames);
    let hold_frames = 180 * 48; // 180 ms syllable hold prevents pumping between words
    let carve_gain = 10.0f32.powf(carve_db.clamp(-12.0, 0.0) / 20.0);
    let speech_thresh = 0.015f32;
    let att = (-1.0f32 / (0.030 * 48_000.0)).exp();
    let rel = (-1.0f32 / (0.240 * 48_000.0)).exp();

    let mut bp = [Biquad::band_pass(SR, 2400.0, 0.75); 2];
    let mut env = 0.0f32;
    let mut hold_left = 0usize;
    let mut gain = 1.0f32;

    for i in 0..n_frames {
        let probe = (i + lookahead).min(n_frames - 1);
        let v_lvl = voice_48k[probe * 2].abs().max(voice_48k[probe * 2 + 1].abs());
        env = if v_lvl > env {
            0.94 * env + 0.06 * v_lvl
        } else {
            0.9985 * env + 0.0015 * v_lvl
        };
        if env > speech_thresh {
            hold_left = hold_frames;
        } else {
            hold_left = hold_left.saturating_sub(1);
        }
        let target = if hold_left > 0 { carve_gain } else { 1.0 };
        gain = if target < gain {
            att * gain + (1.0 - att) * target
        } else {
            rel * gain + (1.0 - rel) * target
        };

        let cut = 1.0 - gain;
        let ml = music_48k[i * 2];
        let mr = music_48k[i * 2 + 1];
        let bpl = bp[0].process(ml as f64) as f32;
        let bpr = bp[1].process(mr as f64) as f32;
        music_48k[i * 2] = ml - bpl * cut;
        music_48k[i * 2 + 1] = mr - bpr * cut;
    }
}

/// 4x Catmull-Rom cubic oversampled instantaneous True-Peak at frame `i` across stereo L/R.
#[inline]
fn frame_true_peak_4x(stereo_48k: &[f32], n_frames: usize, i: usize) -> f32 {
    let mut peak = 0.0f32;
    let i_m1 = i.saturating_sub(1);
    let i_p1 = (i + 1).min(n_frames - 1);
    let i_p2 = (i + 2).min(n_frames - 1);
    for ch in 0..2 {
        let s0 = stereo_48k[i_m1 * 2 + ch];
        let s1 = stereo_48k[i * 2 + ch];
        let s2 = stereo_48k[i_p1 * 2 + ch];
        let s3 = stereo_48k[i_p2 * 2 + ch];
        peak = peak.max(s1.abs());
        // Sub-sample instants t = 0.25, 0.50, 0.75
        for sub in 1..4 {
            let t = sub as f32 * 0.25;
            let t2 = t * t;
            let t3 = t2 * t;
            let interp = 0.5
                * ((2.0 * s1)
                    + (-s0 + s2) * t
                    + (2.0 * s0 - 5.0 * s1 + 4.0 * s2 - s3) * t2
                    + (-s0 + 3.0 * s1 - 3.0 * s2 + s3) * t3);
            peak = peak.max(interp.abs());
        }
    }
    peak
}

/// Exact 2-Pass EBU R128 Loudness Alignment + O(N) 4x-Oversampled Lookahead True-Peak Brickwall Limiter
/// with dual-stage release (transparent transients + smooth program release).
pub fn master_true_peak_limiter(
    stereo_48k: &mut [f32],
    target_lufs: f64,
    ceiling_dbtp: f64,
) -> MasterProcessReport {
    let pre_lufs = measure_ebu_r128_lufs(stereo_48k);
    let pre_tp = measure_true_peak_dbtp(stereo_48k);
    let n_frames = stereo_48k.len() / 2;
    if n_frames == 0 || pre_lufs <= -69.5 {
        return MasterProcessReport {
            pre_lufs,
            post_lufs: pre_lufs,
            pre_true_peak_dbtp: pre_tp,
            post_true_peak_dbtp: pre_tp,
            applied_gain_db: 0.0,
            limiter_max_gr_db: 0.0,
            limiter_avg_gr_db: 0.0,
            compliant: false,
        };
    }

    let mut applied_gain_db = (target_lufs - pre_lufs).clamp(-24.0, 24.0);
    // Tiny -0.08 dB safety margin for Catmull-Rom / AAC encoding inter-sample headroom
    let ceiling_lin = 10.0f64.powf((ceiling_dbtp - 0.08) / 20.0) as f32;
    let orig = stereo_48k.to_vec();

    let mut max_gr_db = 0.0f64;
    let mut avg_gr_db = 0.0f64;

    // Up to 2 refinement iterations if heavy peak limiting pulled integrated LUFS slightly below target
    for iter in 0..2 {
        let gain_lin = 10.0f64.powf(applied_gain_db / 20.0) as f32;
        let mut scaled = vec![0.0f32; orig.len()];
        for (dst, &src) in scaled.iter_mut().zip(orig.iter()) {
            *dst = src * gain_lin;
        }

        // Precompute 4x oversampled true-peak per frame
        let mut tp_env = vec![0.0f32; n_frames];
        for (i, slot) in tp_env.iter_mut().enumerate() {
            *slot = frame_true_peak_4x(&scaled, n_frames, i);
        }

        // O(N) sliding window maximum over 5 ms lookahead (240 frames) using monotonic deque
        let lookahead = 240usize.min(n_frames);
        let mut dq: VecDeque<(usize, f32)> = VecDeque::with_capacity(lookahead + 1);
        let mut needed_gain = vec![1.0f32; n_frames];
        // Pre-fill initial window [0..lookahead)
        for (j, &p) in tp_env.iter().enumerate().take(lookahead) {
            while dq.back().is_some_and(|&(_, v)| v <= p) {
                dq.pop_back();
            }
            dq.push_back((j, p));
        }
        for (i, slot) in needed_gain.iter_mut().enumerate().take(n_frames) {
            let add_idx = i + lookahead;
            if add_idx < n_frames {
                let p = tp_env[add_idx];
                while dq.back().is_some_and(|&(_, v)| v <= p) {
                    dq.pop_back();
                }
                dq.push_back((add_idx, p));
            }
            while dq.front().is_some_and(|&(idx, _)| idx < i) {
                dq.pop_front();
            }
            let win_peak = dq.front().map_or(0.0, |&(_, v)| v);
            if win_peak > ceiling_lin {
                *slot = ceiling_lin / win_peak;
            }
        }

        // Smooth attack (backward minimum ramp over 2 ms) + dual-stage forward release
        let att_samples = 96usize.min(n_frames);
        let fast_rel = (-1.0f32 / (0.032 * 48_000.0)).exp();
        let slow_rel = (-1.0f32 / (0.160 * 48_000.0)).exp();

        let mut g_fast = 1.0f32;
        let mut g_slow = 1.0f32;
        let mut gr_sum = 0.0f64;
        let mut gr_max = 0.0f64;

        for i in 0..n_frames {
            let target_g = needed_gain[i];
            if target_g < g_fast {
                // Smooth linear-ish ramp down over lookahead window
                let step = (g_fast - target_g) / (att_samples.max(1) as f32 * 0.25).max(1.0);
                g_fast = (g_fast - step).min(target_g).max(0.01);
            } else {
                g_fast = fast_rel * g_fast + (1.0 - fast_rel) * target_g;
            }
            if target_g < g_slow {
                g_slow = target_g.min(g_slow);
            } else {
                g_slow = slow_rel * g_slow + (1.0 - slow_rel) * target_g;
            }
            // Blend fast transient catch with slow program release, never exceeding needed_gain
            let g = (0.65 * g_fast + 0.35 * g_slow).min(target_g);
            let gr_db = if g < 0.9999 {
                -20.0 * (g as f64).log10()
            } else {
                0.0
            };
            gr_sum += gr_db;
            if gr_db > gr_max {
                gr_max = gr_db;
            }

            stereo_48k[i * 2] = (scaled[i * 2] * g).clamp(-ceiling_lin, ceiling_lin);
            stereo_48k[i * 2 + 1] = (scaled[i * 2 + 1] * g).clamp(-ceiling_lin, ceiling_lin);
        }

        max_gr_db = gr_max;
        avg_gr_db = gr_sum / n_frames as f64;

        let cur_lufs = measure_ebu_r128_lufs(stereo_48k);
        let diff = target_lufs - cur_lufs;
        if iter == 0 && diff.abs() > 0.30 && gr_max < 9.0 {
            applied_gain_db = (applied_gain_db + diff.clamp(-4.0, 4.0)).clamp(-24.0, 24.0);
        } else {
            break;
        }
    }

    let post_lufs = measure_ebu_r128_lufs(stereo_48k);
    let post_tp = measure_true_peak_dbtp(stereo_48k);

    MasterProcessReport {
        pre_lufs,
        post_lufs,
        pre_true_peak_dbtp: pre_tp,
        post_true_peak_dbtp: post_tp,
        applied_gain_db,
        limiter_max_gr_db: max_gr_db,
        limiter_avg_gr_db: avg_gr_db,
        compliant: (post_lufs - target_lufs).abs() <= 0.5 && post_tp <= ceiling_dbtp + 0.05,
    }
}

/// Apply the complete non-destructive Pro Master Bus DSP Chain in-place on 48 kHz stereo `f32` PCM.
/// When `dsp.enabled == false`, performs zero work (bit-exact bypass).
pub fn process_master_chain(
    stereo_48k: &mut [f32],
    dsp: &MasterBusDsp,
) -> Option<MasterProcessReport> {
    if !dsp.enabled || stereo_48k.len() < 4 {
        return None;
    }

    // 1. Sub-sonic 24 dB/oct Butterworth HPF + Auto 50/60 Hz De-Hum Notch Cascade
    let use_hpf = dsp.hpf_hz >= 20.0;
    let use_dehum = dsp.dehum_hz >= 45.0 && dsp.dehum_hz <= 65.0;
    if use_hpf || use_dehum {
        let mut hpf1 = [Biquad::high_pass(SR, dsp.hpf_hz.clamp(20.0, 200.0) as f64, FRAC_1_SQRT_2); 2];
        let mut hpf2 = [Biquad::high_pass(SR, dsp.hpf_hz.clamp(20.0, 200.0) as f64, FRAC_1_SQRT_2); 2];
        let f0 = dsp.dehum_hz.clamp(45.0, 65.0) as f64;
        let mut n1 = [Biquad::notch(SR, f0, 12.0); 2];
        let mut n2 = [Biquad::notch(SR, f0 * 2.0, 14.0); 2];
        let mut n3 = [Biquad::notch(SR, f0 * 3.0, 16.0); 2];
        for frame in stereo_48k.as_chunks_mut::<2>().0 {
            for c in 0..2 {
                let mut s = frame[c] as f64;
                if use_hpf {
                    s = hpf2[c].process(hpf1[c].process(s));
                }
                if use_dehum {
                    s = n3[c].process(n2[c].process(n1[c].process(s)));
                }
                frame[c] = s as f32;
            }
        }
    }

    // 2. STFT Wiener Spectral Denoiser (0 MB VRAM)
    if dsp.denoise_strength >= 0.01 {
        spectral_denoise_stereo_48k(stereo_48k, dsp.denoise_strength);
    }

    // 3. Program Auto-Leveler / Vocal Rider
    if dsp.auto_leveler_strength >= 0.01 {
        apply_auto_leveler(stereo_48k, dsp.auto_leveler_strength);
    }

    // 4. Multi-Band Parametric Mastering EQ
    if !dsp.eq_bands.is_empty() {
        let mut filters: Vec<[Biquad; 2]> = dsp
            .eq_bands
            .iter()
            .filter_map(|b| {
                let f = b.freq_hz.clamp(20.0, 20_000.0) as f64;
                let g = b.gain_db.clamp(-12.0, 12.0) as f64;
                let q = b.q.clamp(0.3, 16.0) as f64;
                match b.kind.as_str() {
                    "notch" => Some([Biquad::notch(SR, f, q); 2]),
                    "low_shelf" if g.abs() >= 0.05 => Some([Biquad::low_shelf(SR, f, q.min(1.5), g); 2]),
                    "high_shelf" if g.abs() >= 0.05 => Some([Biquad::high_shelf(SR, f, q.min(1.5), g); 2]),
                    _ if g.abs() >= 0.05 => Some([Biquad::peaking_eq(SR, f, q, g); 2]),
                    _ => None,
                }
            })
            .collect();

        if !filters.is_empty() {
            for frame in stereo_48k.as_chunks_mut::<2>().0 {
                for c in 0..2 {
                    let mut s = frame[c] as f64;
                    for flt in &mut filters {
                        s = flt[c].process(s);
                    }
                    frame[c] = s as f32;
                }
            }
        }
    }

    // 5. Phase-Coherent 3-Band Linkwitz-Riley LR4 Multiband Compressor
    if dsp.multiband_enabled && dsp.multiband_amount >= 0.01 {
        apply_lr4_multiband_comp(stereo_48k, dsp.multiband_amount);
    }

    // 6. Adaptive Split-Band 6.5 kHz De-Esser
    if dsp.deesser_strength >= 0.01 {
        let str_clamped = dsp.deesser_strength.clamp(0.0, 1.0);
        let mut deess_sc = [Biquad::band_pass(SR, 6500.0, 2.0); 2];
        let mut sib_env = 0.0f32;
        for frame in stereo_48k.as_chunks_mut::<2>().0 {
            let sib_l = deess_sc[0].process(frame[0] as f64) as f32;
            let sib_r = deess_sc[1].process(frame[1] as f64) as f32;
            let sib_lvl = sib_l.abs().max(sib_r.abs());
            sib_env = 0.992 * sib_env + 0.008 * sib_lvl;
            if sib_env > 0.06 {
                let att = (str_clamped * ((sib_env - 0.06) / 0.22).clamp(0.0, 1.0)).clamp(0.0, 0.72);
                frame[0] -= sib_l * att;
                frame[1] -= sib_r * att;
            }
        }
    }

    // 7. Mid/Side Stereo Imager + Bass-Mono Maker
    let use_width = (dsp.stereo_width - 1.0).abs() >= 0.01;
    let use_bass_mono = dsp.bass_mono_hz >= 40.0;
    if use_width || use_bass_mono {
        let width = dsp.stereo_width.clamp(0.0, 1.6) as f64;
        let mut side_hpf = Biquad::high_pass(SR, dsp.bass_mono_hz.clamp(40.0, 300.0) as f64, FRAC_1_SQRT_2);
        for frame in stereo_48k.as_chunks_mut::<2>().0 {
            let l = frame[0] as f64;
            let r = frame[1] as f64;
            let mid = 0.5 * (l + r);
            let mut side = 0.5 * (l - r);
            if use_bass_mono {
                side = side_hpf.process(side);
            }
            side *= width;
            frame[0] = (mid + side) as f32;
            frame[1] = (mid - side) as f32;
        }
    }

    // 8. Analog Tape Warmth / Musical Soft-Clipper (gain-compensated before limiter)
    if dsp.warmth >= 0.01 {
        let w = dsp.warmth.clamp(0.0, 1.0) as f64;
        let drive = 1.0 + 1.45 * w;
        let inv_drive = 1.0 / drive.tanh();
        let mix = 0.45 * w;
        for s in stereo_48k.iter_mut() {
            let x = *s as f64;
            let sat = (x * drive).tanh() * inv_drive;
            *s = (x * (1.0 - mix) + sat * mix) as f32;
        }
    }

    // 9. Exact 2-Pass EBU R128 + 4x-Oversampled Lookahead Brickwall True-Peak Limiter
    if dsp.limiter_enabled {
        Some(master_true_peak_limiter(
            stereo_48k,
            dsp.target_lufs as f64,
            dsp.ceiling_dbtp as f64,
        ))
    } else {
        let lufs = measure_ebu_r128_lufs(stereo_48k);
        let tp = measure_true_peak_dbtp(stereo_48k);
        Some(MasterProcessReport {
            pre_lufs: lufs,
            post_lufs: lufs,
            pre_true_peak_dbtp: tp,
            post_true_peak_dbtp: tp,
            applied_gain_db: 0.0,
            limiter_max_gr_db: 0.0,
            limiter_avg_gr_db: 0.0,
            compliant: tp <= dsp.ceiling_dbtp as f64 + 0.05,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synth_noisy_dynamic_voice_6s() -> Vec<f32> {
        let n = 48_000 * 6;
        let mut pcm = vec![0.0f32; n * 2];
        let mut lcg = 0x1234_5678u32;
        for i in 0..n {
            let t = i as f64 / SR;
            // Deterministic LCG white noise floor (-42 dBFS)
            lcg = lcg.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let noise = (((lcg >> 8) as f64 / 16_777_216.0) * 2.0 - 1.0) * 0.008;
            // 50 Hz mains hum
            let hum = 0.018 * (2.0 * PI * 50.0 * t).sin();
            // Dynamic voice bursts: quiet first 2s, loud spike at 3s, pause at 4..5s
            let env = if t < 2.0 {
                0.08
            } else if t < 3.8 {
                0.32
            } else if t < 4.8 {
                0.0
            } else {
                0.15
            };
            let voice = env
                * (0.65 * (2.0 * PI * 195.0 * t).sin()
                    + 0.35 * (2.0 * PI * 610.0 * t).sin()
                    + 0.15 * (2.0 * PI * 2400.0 * t).sin());
            let s = (voice + hum + noise) as f32;
            pcm[i * 2] = s;
            pcm[i * 2 + 1] = s;
        }
        pcm
    }

    #[test]
    fn ai_analyzer_detects_50hz_hum_noise_and_plans_pro_master_hitting_target_lufs() {
        let mut pcm = synth_noisy_dynamic_voice_6s();
        let pre = analyze_master_audio(&pcm);
        assert_eq!(
            pre.hum_detected_hz, 50.0,
            "expected 50 Hz mains hum detection, got {:.1} Hz (prom={:.1} dB)",
            pre.hum_detected_hz, pre.hum_prominence_db
        );
        assert!(pre.rta_bins_db.len() == 32);
        assert!(pre.snr_db < 34.0, "expected low SNR on noisy signal, got {:.1}", pre.snr_db);

        let plan = plan_ai_mastering(&pre, MasteringProfile::Youtube, None, true, true, None);
        assert!(plan.master_dsp.enabled);
        assert_eq!(plan.master_dsp.dehum_hz, 50.0);
        assert!(plan.master_dsp.denoise_strength > 0.1);
        assert!(plan.master_dsp.voice_carve_db < -1.0);
        assert!(!plan.diagnostics.is_empty());

        let rep = process_master_chain(&mut pcm, &plan.master_dsp).expect("master report");
        assert!(
            (rep.post_lufs - (-14.0)).abs() <= 0.5,
            "expected -14.0 ± 0.5 LUFS, got {:.2}",
            rep.post_lufs
        );
        assert!(
            rep.post_true_peak_dbtp <= -1.0 + 0.05,
            "true peak exceeded -1.0 dBTP: {:.2}",
            rep.post_true_peak_dbtp
        );
        assert!(rep.compliant);
    }

    #[test]
    fn spectral_denoiser_reduces_pause_noise_floor_while_preserving_speech() {
        let mut pcm = synth_noisy_dynamic_voice_6s();
        let pause_rms = |buf: &[f32]| -> f64 {
            let s0 = 48_000 * 4 + 4800;
            let s1 = 48_000 * 4 + 38_400;
            let sq: f64 = (s0..s1).map(|i| (buf[i * 2] as f64).powi(2)).sum();
            (sq / (s1 - s0) as f64).sqrt()
        };
        let speech_rms = |buf: &[f32]| -> f64 {
            let s0 = 48_000 * 2 + 4800;
            let s1 = 48_000 * 3 + 24_000;
            let sq: f64 = (s0..s1).map(|i| (buf[i * 2] as f64).powi(2)).sum();
            (sq / (s1 - s0) as f64).sqrt()
        };
        let before_noise = pause_rms(&pcm);
        let before_speech = speech_rms(&pcm);
        spectral_denoise_stereo_48k(&mut pcm, 0.7);
        let after_noise = pause_rms(&pcm);
        let after_speech = speech_rms(&pcm);

        assert!(
            after_noise < before_noise * 0.55,
            "expected >45% noise reduction in pause: before={before_noise:.5}, after={after_noise:.5}"
        );
        assert!(
            after_speech > before_speech * 0.70,
            "speech signal attenuated too much: before={before_speech:.5}, after={after_speech:.5}"
        );
    }

    #[test]
    fn voice_carve_dips_2400hz_music_during_speech_and_keeps_bass() {
        let n = 48_000 * 3;
        let mut voice = vec![0.0f32; n * 2];
        let mut music = vec![0.0f32; n * 2];
        for i in 0..n {
            let t = i as f64 / SR;
            if (1.0..2.0).contains(&t) {
                let v = (0.3 * (2.0 * PI * 300.0 * t).sin()) as f32;
                voice[i * 2] = v;
                voice[i * 2 + 1] = v;
            }
            // Music with 2.4 kHz presence component
            let m = (0.25 * (2.0 * PI * 2400.0 * t).sin()) as f32;
            music[i * 2] = m;
            music[i * 2 + 1] = m;
        }
        apply_voice_carve_eq(&voice, &mut music, -6.0, 80);

        let rms = |s0: usize, s1: usize| -> f64 {
            let sq: f64 = (s0..s1).map(|i| (music[i * 2] as f64).powi(2)).sum();
            (sq / (s1 - s0) as f64).sqrt()
        };
        let uncarved = rms(4800, 36_000);
        let carved = rms(48_000 + 12_000, 48_000 + 40_000);
        let drop_db = 20.0 * (carved / uncarved).log10();
        assert!(
            drop_db < -3.5,
            "expected >= 3.5 dB vocal-pocket dip at 2.4 kHz during speech, got {drop_db:.2} dB"
        );
    }

    #[test]
    fn master_bypass_leaves_audio_bit_exact() {
        let orig = synth_noisy_dynamic_voice_6s();
        let mut pcm = orig.clone();
        let dsp = MasterBusDsp::default(); // enabled == false
        assert!(process_master_chain(&mut pcm, &dsp).is_none());
        assert_eq!(pcm, orig);
    }
}
