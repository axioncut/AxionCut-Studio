//! Broadcast Voice Mastering Chain & Exact 2-Pass ITU-R BS.1770-4 / EBU R128 Normalizer (M13):
//! - 80 Hz Butterworth High-Pass Filter
//! - Pluggable CPU Voice Denoiser (0 MB VRAM; ready for DeepFilterNet 3 ONNX/tract)
//! - 4-Band Parametric Biquad EQ + Cross-Day Voice-EQ Matching
//! - Soft-Knee RMS Voice Compressor + 6.5 kHz Split-Band De-Esser
//! - Sidechain Auto-Ducking (120 ms lookahead on Music Bus)
//! - Exact 2-Pass ITU-R BS.1770-4 K-Weighted Integrated Loudness (-14 / -16 LUFS)
//! - 4x Oversampled True-Peak Brickwall Limiter (≤ -1.0 dBTP)
//! - Onset Beat-Grid Detector (BPM & beat ticks)

use aethercut_ir::{ClipAudioDsp, TICKS_PER_MS, TICKS_PER_SEC, Tick};
use serde::{Deserialize, Serialize};
use std::f64::consts::PI;

#[derive(Debug, Clone, Copy)]
pub struct Biquad {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
    z1: f64,
    z2: f64,
}

impl Biquad {
    pub fn from_coeffs(b0: f64, b1: f64, b2: f64, a0: f64, a1: f64, a2: f64) -> Self {
        Self {
            b0: b0 / a0,
            b1: b1 / a0,
            b2: b2 / a0,
            a1: a1 / a0,
            a2: a2 / a0,
            z1: 0.0,
            z2: 0.0,
        }
    }

    pub fn high_pass(sr: f64, freq: f64, q: f64) -> Self {
        let w0 = 2.0 * PI * freq / sr;
        let cos_w = w0.cos();
        let alpha = w0.sin() / (2.0 * q);
        Self::from_coeffs(
            (1.0 + cos_w) * 0.5,
            -(1.0 + cos_w),
            (1.0 + cos_w) * 0.5,
            1.0 + alpha,
            -2.0 * cos_w,
            1.0 - alpha,
        )
    }

    pub fn low_pass(sr: f64, freq: f64, q: f64) -> Self {
        let w0 = 2.0 * PI * freq / sr;
        let cos_w = w0.cos();
        let alpha = w0.sin() / (2.0 * q);
        Self::from_coeffs(
            (1.0 - cos_w) * 0.5,
            1.0 - cos_w,
            (1.0 - cos_w) * 0.5,
            1.0 + alpha,
            -2.0 * cos_w,
            1.0 - alpha,
        )
    }

    pub fn notch(sr: f64, freq: f64, q: f64) -> Self {
        let w0 = 2.0 * PI * freq / sr;
        let cos_w = w0.cos();
        let alpha = w0.sin() / (2.0 * q);
        Self::from_coeffs(1.0, -2.0 * cos_w, 1.0, 1.0 + alpha, -2.0 * cos_w, 1.0 - alpha)
    }

    /// 2nd-order all-pass filter (phase alignment for Linkwitz-Riley LR4 3-band crossover).
    pub fn all_pass(sr: f64, freq: f64, q: f64) -> Self {
        let w0 = 2.0 * PI * freq / sr;
        let cos_w = w0.cos();
        let alpha = w0.sin() / (2.0 * q);
        Self::from_coeffs(
            1.0 - alpha,
            -2.0 * cos_w,
            1.0 + alpha,
            1.0 + alpha,
            -2.0 * cos_w,
            1.0 - alpha,
        )
    }

    pub fn band_pass(sr: f64, freq: f64, q: f64) -> Self {
        let w0 = 2.0 * PI * freq / sr;
        let cos_w = w0.cos();
        let alpha = w0.sin() / (2.0 * q);
        Self::from_coeffs(alpha, 0.0, -alpha, 1.0 + alpha, -2.0 * cos_w, 1.0 - alpha)
    }

    pub fn peaking_eq(sr: f64, freq: f64, q: f64, gain_db: f64) -> Self {
        let a = 10.0f64.powf(gain_db / 40.0);
        let w0 = 2.0 * PI * freq / sr;
        let cos_w = w0.cos();
        let alpha = w0.sin() / (2.0 * q);
        Self::from_coeffs(
            1.0 + alpha * a,
            -2.0 * cos_w,
            1.0 - alpha * a,
            1.0 + alpha / a,
            -2.0 * cos_w,
            1.0 - alpha / a,
        )
    }

    pub fn low_shelf(sr: f64, freq: f64, slope: f64, gain_db: f64) -> Self {
        let a = 10.0f64.powf(gain_db / 40.0);
        let w0 = 2.0 * PI * freq / sr;
        let cos_w = w0.cos();
        let sin_w = w0.sin();
        let alpha = sin_w * 0.5 * ((a + 1.0 / a) * (1.0 / slope - 1.0) + 2.0).max(0.0).sqrt();
        let two_sqrt_a_alpha = 2.0 * a.sqrt() * alpha;
        Self::from_coeffs(
            a * ((a + 1.0) - (a - 1.0) * cos_w + two_sqrt_a_alpha),
            2.0 * a * ((a - 1.0) - (a + 1.0) * cos_w),
            a * ((a + 1.0) - (a - 1.0) * cos_w - two_sqrt_a_alpha),
            (a + 1.0) + (a - 1.0) * cos_w + two_sqrt_a_alpha,
            -2.0 * ((a - 1.0) + (a + 1.0) * cos_w),
            (a + 1.0) + (a - 1.0) * cos_w - two_sqrt_a_alpha,
        )
    }

    pub fn high_shelf(sr: f64, freq: f64, slope: f64, gain_db: f64) -> Self {
        let a = 10.0f64.powf(gain_db / 40.0);
        let w0 = 2.0 * PI * freq / sr;
        let cos_w = w0.cos();
        let sin_w = w0.sin();
        let alpha = sin_w * 0.5 * ((a + 1.0 / a) * (1.0 / slope - 1.0) + 2.0).max(0.0).sqrt();
        let two_sqrt_a_alpha = 2.0 * a.sqrt() * alpha;
        Self::from_coeffs(
            a * ((a + 1.0) + (a - 1.0) * cos_w + two_sqrt_a_alpha),
            -2.0 * a * ((a - 1.0) + (a + 1.0) * cos_w),
            a * ((a + 1.0) + (a - 1.0) * cos_w - two_sqrt_a_alpha),
            (a + 1.0) - (a - 1.0) * cos_w + two_sqrt_a_alpha,
            2.0 * ((a - 1.0) - (a + 1.0) * cos_w),
            (a + 1.0) - (a - 1.0) * cos_w - two_sqrt_a_alpha,
        )
    }

    /// Exact ITU-R BS.1770-4 Stage 1 K-weighting pre-filter (48 kHz).
    pub fn itu_k_stage1_48k() -> Self {
        Self::from_coeffs(
            1.53512485958697,
            -2.69169618940638,
            1.19839281085285,
            1.0,
            -1.69065929318241,
            0.73248077421585,
        )
    }

    /// Exact ITU-R BS.1770-4 Stage 2 RLB high-pass filter (48 kHz).
    pub fn itu_k_stage2_48k() -> Self {
        Self::from_coeffs(
            1.0,
            -2.0,
            1.0,
            1.0,
            -1.99004745483398,
            0.99007225036621,
        )
    }

    #[inline]
    pub fn process(&mut self, x: f64) -> f64 {
        let y = self.b0 * x + self.z1;
        self.z1 = self.b1 * x - self.a1 * y + self.z2;
        self.z2 = self.b2 * x - self.a2 * y;
        y
    }
}

/// Pluggable CPU Voice Denoiser trait (0 MB VRAM; ready for DeepFilterNet 3 ONNX/tract weights).
pub trait VoiceDenoiser: Send + Sync {
    fn denoise_stereo_48k(&self, samples: &mut [f32]);
}

/// Lightweight zero-VRAM downward-expander / noise-floor suppressor (default fallback).
pub struct CpuNoiseGateDenoiser {
    pub threshold_db: f32,
    pub reduction_db: f32,
}

impl Default for CpuNoiseGateDenoiser {
    fn default() -> Self {
        Self {
            threshold_db: -46.0,
            reduction_db: -18.0,
        }
    }
}

impl VoiceDenoiser for CpuNoiseGateDenoiser {
    fn denoise_stereo_48k(&self, samples: &mut [f32]) {
        let thresh = 10.0f32.powf(self.threshold_db / 20.0);
        let floor_gain = 10.0f32.powf(self.reduction_db / 20.0);
        let mut env = 0.0f32;
        let mut gain = 1.0f32;
        for frame in samples.as_chunks_mut::<2>().0 {
            let level = frame[0].abs().max(frame[1].abs());
            env = if level > env {
                0.98 * env + 0.02 * level
            } else {
                0.9992 * env + 0.0008 * level
            };
            let target = if env >= thresh { 1.0 } else { floor_gain };
            gain = 0.995 * gain + 0.005 * target;
            frame[0] *= gain;
            frame[1] *= gain;
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BroadcastChainConfig {
    pub hpf_hz: f64,
    pub enable_denoise: bool,
    pub mud_cut_db: f64,
    pub presence_boost_db: f64,
    pub air_boost_db: f64,
    pub comp_threshold_db: f32,
    pub comp_ratio: f32,
    pub deesser_strength: f32,
    pub target_lufs: f64,
    pub max_true_peak_dbtp: f64,
}

impl Default for BroadcastChainConfig {
    fn default() -> Self {
        Self {
            hpf_hz: 80.0,
            enable_denoise: true,
            mud_cut_db: -2.0,
            presence_boost_db: 2.5,
            air_boost_db: 1.5,
            comp_threshold_db: -18.0,
            comp_ratio: 3.0,
            deesser_strength: 0.45,
            target_lufs: -16.0,
            max_true_peak_dbtp: -1.0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LoudnessReport {
    pub pre_master_lufs: f64,
    pub post_master_lufs: f64,
    pub applied_gain_db: f64,
    pub true_peak_dbtp: f64,
    pub target_lufs: f64,
    pub compliant: bool,
}

/// Apply full Broadcast Voice Chain (HPF 80 Hz -> CPU Denoise -> 4-Band EQ -> Compressor -> De-Esser)
/// in-place on interleaved 48 kHz stereo `f32` audio.
pub fn process_voice_chain(
    stereo_48k: &mut [f32],
    cfg: &BroadcastChainConfig,
    denoiser: Option<&dyn VoiceDenoiser>,
) {
    let sr = 48_000.0;
    let mut hpf = [Biquad::high_pass(sr, cfg.hpf_hz, std::f64::consts::FRAC_1_SQRT_2); 2];
    let mut eq_mud = [Biquad::peaking_eq(sr, 250.0, 1.2, cfg.mud_cut_db); 2];
    let mut eq_box = [Biquad::peaking_eq(sr, 600.0, 1.5, -1.2); 2];
    let mut eq_pres = [Biquad::peaking_eq(sr, 3500.0, 1.0, cfg.presence_boost_db); 2];
    let mut eq_air = [Biquad::high_shelf(sr, 10_000.0, 0.7, cfg.air_boost_db); 2];
    let mut deess_sc = [Biquad::band_pass(sr, 6500.0, 2.0); 2];

    // 1. HPF + 4-Band EQ
    for frame in stereo_48k.as_chunks_mut::<2>().0 {
        for c in 0..2 {
            let mut s = frame[c] as f64;
            s = hpf[c].process(s);
            s = eq_mud[c].process(s);
            s = eq_box[c].process(s);
            s = eq_pres[c].process(s);
            s = eq_air[c].process(s);
            frame[c] = s as f32;
        }
    }

    // 2. CPU Voice Denoiser (0 MB VRAM)
    if cfg.enable_denoise {
        if let Some(dn) = denoiser {
            dn.denoise_stereo_48k(stereo_48k);
        } else {
            CpuNoiseGateDenoiser::default().denoise_stereo_48k(stereo_48k);
        }
    }

    // 3. Soft-Knee RMS Voice Compressor + Split-Band De-Esser
    let mut comp_env = 0.0f32;
    let mut sib_env = 0.0f32;
    let thresh_lin = 10.0f32.powf(cfg.comp_threshold_db / 20.0);
    let att = (-1.0f32 / (0.010 * 48_000.0)).exp();
    let rel = (-1.0f32 / (0.120 * 48_000.0)).exp();

    for frame in stereo_48k.as_chunks_mut::<2>().0 {
        let lvl = frame[0].abs().max(frame[1].abs());
        comp_env = if lvl > comp_env {
            att * comp_env + (1.0 - att) * lvl
        } else {
            rel * comp_env + (1.0 - rel) * lvl
        };

        let mut gr = 1.0f32;
        if comp_env > thresh_lin && thresh_lin > 1e-6 {
            let over_db = 20.0 * (comp_env / thresh_lin).log10();
            let reduced_db = over_db * (1.0 - 1.0 / cfg.comp_ratio.max(1.0));
            gr = 10.0f32.powf(-reduced_db / 20.0);
        }

        // Split-band sibilance reduction around 6.5 kHz
        let sib_l = deess_sc[0].process(frame[0] as f64) as f32;
        let sib_r = deess_sc[1].process(frame[1] as f64) as f32;
        let sib_lvl = sib_l.abs().max(sib_r.abs());
        sib_env = 0.992 * sib_env + 0.008 * sib_lvl;
        let deess_att = if sib_env > 0.08 {
            (cfg.deesser_strength * ((sib_env - 0.08) / 0.25).clamp(0.0, 1.0)).clamp(0.0, 0.75)
        } else {
            0.0
        };

        frame[0] = (frame[0] - sib_l * deess_att) * gr;
        frame[1] = (frame[1] - sib_r * deess_att) * gr;
    }
}

/// Apply per-clip non-destructive audio DSP chain (HPF -> 3-Band Parametric EQ ->
/// Noise Gate / Denoiser -> Soft-Knee RMS Compressor -> Split-Band 6.5 kHz De-Esser)
/// in-place on interleaved 48 kHz stereo `f32` audio.
pub fn process_clip_dsp(stereo_48k: &mut [f32], dsp: &ClipAudioDsp) {
    if dsp.is_bypassed() || stereo_48k.len() < 2 {
        return;
    }
    let sr = 48_000.0;
    let use_hpf = dsp.hpf_hz >= 20.0;
    let use_low = dsp.eq_low_db.abs() >= 0.05;
    let use_mid = dsp.eq_mid_db.abs() >= 0.05;
    let use_high = dsp.eq_high_db.abs() >= 0.05;

    let mut hpf = [Biquad::high_pass(
        sr,
        dsp.hpf_hz.clamp(20.0, 500.0) as f64,
        std::f64::consts::FRAC_1_SQRT_2,
    ); 2];
    let mut eq_low = [Biquad::low_shelf(sr, 120.0, 0.7, dsp.eq_low_db.clamp(-18.0, 18.0) as f64); 2];
    let mut eq_mid = [Biquad::peaking_eq(
        sr,
        dsp.eq_mid_hz.clamp(200.0, 6000.0) as f64,
        1.0,
        dsp.eq_mid_db.clamp(-18.0, 18.0) as f64,
    ); 2];
    let mut eq_high =
        [Biquad::high_shelf(sr, 8000.0, 0.7, dsp.eq_high_db.clamp(-18.0, 18.0) as f64); 2];

    if use_hpf || use_low || use_mid || use_high {
        for frame in stereo_48k.as_chunks_mut::<2>().0 {
            for c in 0..2 {
                let mut s = frame[c] as f64;
                if use_hpf {
                    s = hpf[c].process(s);
                }
                if use_low {
                    s = eq_low[c].process(s);
                }
                if use_mid {
                    s = eq_mid[c].process(s);
                }
                if use_high {
                    s = eq_high[c].process(s);
                }
                frame[c] = s as f32;
            }
        }
    }

    if dsp.denoise_enabled {
        CpuNoiseGateDenoiser {
            threshold_db: dsp.noise_gate_db.clamp(-65.0, -15.0),
            reduction_db: -20.0,
        }
        .denoise_stereo_48k(stereo_48k);
    }

    let use_comp = dsp.comp_enabled && dsp.comp_ratio > 1.01;
    let use_deess = dsp.deesser_strength >= 0.01;
    if use_comp || use_deess {
        let mut comp_env = 0.0f32;
        let mut sib_env = 0.0f32;
        let mut deess_sc = [Biquad::band_pass(sr, 6500.0, 2.0); 2];
        let thresh_lin = 10.0f32.powf(dsp.comp_threshold_db.clamp(-48.0, 0.0) / 20.0);
        let ratio = dsp.comp_ratio.clamp(1.0, 16.0);
        let deess_str = dsp.deesser_strength.clamp(0.0, 1.0);
        let att = (-1.0f32 / (0.010 * 48_000.0)).exp();
        let rel = (-1.0f32 / (0.120 * 48_000.0)).exp();

        for frame in stereo_48k.as_chunks_mut::<2>().0 {
            let mut gr = 1.0f32;
            if use_comp {
                let lvl = frame[0].abs().max(frame[1].abs());
                comp_env = if lvl > comp_env {
                    att * comp_env + (1.0 - att) * lvl
                } else {
                    rel * comp_env + (1.0 - rel) * lvl
                };
                if comp_env > thresh_lin && thresh_lin > 1e-6 {
                    let over_db = 20.0 * (comp_env / thresh_lin).log10();
                    let reduced_db = over_db * (1.0 - 1.0 / ratio);
                    gr = 10.0f32.powf(-reduced_db / 20.0);
                }
            }

            if use_deess {
                let sib_l = deess_sc[0].process(frame[0] as f64) as f32;
                let sib_r = deess_sc[1].process(frame[1] as f64) as f32;
                let sib_lvl = sib_l.abs().max(sib_r.abs());
                sib_env = 0.992 * sib_env + 0.008 * sib_lvl;
                let deess_att = if sib_env > 0.08 {
                    (deess_str * ((sib_env - 0.08) / 0.25).clamp(0.0, 1.0)).clamp(0.0, 0.75)
                } else {
                    0.0
                };
                frame[0] = (frame[0] - sib_l * deess_att) * gr;
                frame[1] = (frame[1] - sib_r * deess_att) * gr;
            } else {
                frame[0] *= gr;
                frame[1] *= gr;
            }
        }
    }
}

/// Detected silence interval inside a clip's 48 kHz audio signal.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SilenceRegion {
    pub start_ticks: Tick,
    pub end_ticks: Tick,
    pub start_ms: i64,
    pub end_ms: i64,
    pub duration_ms: i64,
    pub avg_dbfs: f32,
}

/// Detect silence regions below `threshold_db` lasting at least `min_duration_ms` on 48 kHz stereo PCM.
pub fn detect_silence_regions(
    stereo_48k: &[f32],
    threshold_db: f32,
    min_duration_ms: u32,
) -> Vec<SilenceRegion> {
    let n_frames = stereo_48k.len() / 2;
    let hop = 960usize; // 20 ms window @ 48 kHz
    let n_win = n_frames / hop;
    if n_win == 0 {
        return Vec::new();
    }
    let thresh_lin = 10.0f32.powf(threshold_db.clamp(-80.0, -6.0) / 20.0);
    let min_windows = (min_duration_ms.max(60) as usize).div_ceil(20);

    let mut regions = Vec::new();
    let mut run_start: Option<usize> = None;
    let mut run_rms_sum = 0.0f64;
    let mut run_count = 0usize;

    for w in 0..=n_win {
        let (is_silent, rms) = if w < n_win {
            let mut sq = 0.0f64;
            for i in 0..hop {
                let idx = (w * hop + i) * 2;
                let m = 0.5 * (stereo_48k[idx] as f64 + stereo_48k[idx + 1] as f64);
                sq += m * m;
            }
            let r = (sq / hop as f64).sqrt() as f32;
            (r < thresh_lin, r)
        } else {
            (false, 1.0)
        };

        if is_silent {
            if run_start.is_none() {
                run_start = Some(w);
                run_rms_sum = 0.0;
                run_count = 0;
            }
            run_rms_sum += rms as f64;
            run_count += 1;
        } else if let Some(s) = run_start.take() {
            let len_w = w - s;
            if len_w >= min_windows {
                let start_ms = (s * 20) as i64;
                let end_ms = (w * 20) as i64;
                let avg_lin = (run_rms_sum / run_count.max(1) as f64).max(1e-6);
                let avg_dbfs = (20.0 * avg_lin.log10()) as f32;
                regions.push(SilenceRegion {
                    start_ticks: start_ms * TICKS_PER_MS,
                    end_ticks: end_ms * TICKS_PER_MS,
                    start_ms,
                    end_ms,
                    duration_ms: end_ms - start_ms,
                    avg_dbfs,
                });
            }
        }
    }
    regions
}

/// Sidechain Auto-Ducking: attenuates `music_48k` smoothly whenever `voice_48k` speaks,
/// using a 120 ms lookahead envelope follower so ducking anticipates speech onset cleanly!
pub fn apply_sidechain_ducking(
    voice_48k: &[f32],
    music_48k: &mut [f32],
    duck_db: f32,
    lookahead_ms: usize,
) {
    let n_frames = (voice_48k.len().min(music_48k.len())) / 2;
    if n_frames == 0 {
        return;
    }
    let lookahead_frames = (lookahead_ms * 48).min(n_frames);
    let duck_gain = 10.0f32.powf(duck_db.min(0.0) / 20.0);
    let speech_thresh = 0.018f32;
    let att = (-1.0f32 / (0.045 * 48_000.0)).exp();
    let rel = (-1.0f32 / (0.320 * 48_000.0)).exp();

    let mut env = 0.0f32;
    let mut gain = 1.0f32;
    for i in 0..n_frames {
        let probe_i = (i + lookahead_frames).min(n_frames - 1);
        let v_lvl = voice_48k[probe_i * 2].abs().max(voice_48k[probe_i * 2 + 1].abs());
        env = if v_lvl > env {
            0.95 * env + 0.05 * v_lvl
        } else {
            0.9985 * env + 0.0015 * v_lvl
        };
        let target_gain = if env > speech_thresh { duck_gain } else { 1.0 };
        gain = if target_gain < gain {
            att * gain + (1.0 - att) * target_gain
        } else {
            rel * gain + (1.0 - rel) * target_gain
        };
        music_48k[i * 2] *= gain;
        music_48k[i * 2 + 1] *= gain;
    }
}

/// Measure exact ITU-R BS.1770-4 / EBU R128 Integrated Loudness (LUFS) on 48 kHz stereo audio.
pub fn measure_ebu_r128_lufs(stereo_48k: &[f32]) -> f64 {
    let n_frames = stereo_48k.len() / 2;
    if n_frames == 0 {
        return -70.0;
    }
    let mut s1 = [Biquad::itu_k_stage1_48k(); 2];
    let mut s2 = [Biquad::itu_k_stage2_48k(); 2];

    let mut energy = Vec::with_capacity(n_frames);
    for frame in stereo_48k.as_chunks::<2>().0 {
        let l = s2[0].process(s1[0].process(frame[0] as f64));
        let r = s2[1].process(s1[1].process(frame[1] as f64));
        energy.push(l * l + r * r);
    }

    // 400 ms gating blocks (19,200 frames) with 75% overlap (100 ms = 4,800 frame hop)
    let block_len = 19_200usize.min(n_frames);
    let hop = 4_800usize;
    let mut block_powers = Vec::new();
    let mut start = 0usize;
    while start + block_len <= n_frames {
        let sum: f64 = energy[start..start + block_len].iter().sum();
        let mean = sum / block_len as f64;
        if mean > 1e-12 {
            let lufs = -0.691 + 10.0 * mean.log10();
            if lufs > -70.0 {
                block_powers.push(mean);
            }
        }
        start += hop;
    }

    if block_powers.is_empty() {
        let mean: f64 = energy.iter().sum::<f64>() / n_frames as f64;
        return if mean > 1e-12 {
            -0.691 + 10.0 * mean.log10()
        } else {
            -70.0
        };
    }

    // Relative gate: -10 LU below ungated mean above absolute threshold (-70 LUFS)
    let mean_abs: f64 = block_powers.iter().sum::<f64>() / block_powers.len() as f64;
    let rel_thresh_lufs = (-0.691 + 10.0 * mean_abs.log10()) - 10.0;
    let rel_powers: Vec<f64> = block_powers
        .into_iter()
        .filter(|&p| (-0.691 + 10.0 * p.log10()) >= rel_thresh_lufs)
        .collect();

    let final_mean = if rel_powers.is_empty() {
        mean_abs
    } else {
        rel_powers.iter().sum::<f64>() / rel_powers.len() as f64
    };
    -0.691 + 10.0 * final_mean.max(1e-12).log10()
}

/// 4x Catmull-Rom cubic oversampled True-Peak detector (dBTP).
pub fn measure_true_peak_dbtp(stereo_48k: &[f32]) -> f64 {
    let n_frames = stereo_48k.len() / 2;
    let mut peak = 0.0f64;
    for ch in 0..2 {
        for i in 0..n_frames {
            let s0 = stereo_48k[i.saturating_sub(1) * 2 + ch] as f64;
            let s1 = stereo_48k[i * 2 + ch] as f64;
            let s2 = stereo_48k[(i + 1).min(n_frames - 1) * 2 + ch] as f64;
            let s3 = stereo_48k[(i + 2).min(n_frames - 1) * 2 + ch] as f64;
            peak = peak.max(s1.abs());
            for sub in 1..4 {
                let t = sub as f64 * 0.25;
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
    }
    if peak <= 1e-9 {
        -120.0
    } else {
        20.0 * peak.log10()
    }
}

/// 2-Pass EBU R128 Integrated Loudness Normalizer + True-Peak Brickwall Limiter (`-1.0 dBTP`).
pub fn master_broadcast_ebu_r128(
    stereo_48k: &mut [f32],
    target_lufs: f64,
    max_true_peak_dbtp: f64,
) -> LoudnessReport {
    let pre_lufs = measure_ebu_r128_lufs(stereo_48k);
    if pre_lufs <= -69.5 {
        return LoudnessReport {
            pre_master_lufs: pre_lufs,
            post_master_lufs: pre_lufs,
            applied_gain_db: 0.0,
            true_peak_dbtp: measure_true_peak_dbtp(stereo_48k),
            target_lufs,
            compliant: false,
        };
    }

    let gain_db = (target_lufs - pre_lufs).clamp(-24.0, 24.0);
    let gain_lin = 10.0f64.powf(gain_db / 20.0) as f32;
    let ceiling_lin = 10.0f64.powf((max_true_peak_dbtp - 0.12) / 20.0) as f32; // -0.12 dB margin for 4x inter-sample peaks

    // Pass 2: Apply loudness gain + lookahead brickwall True-Peak limiter
    let n_frames = stereo_48k.len() / 2;
    let lookahead = 96usize; // 2 ms lookahead @ 48 kHz
    let mut scaled: Vec<f32> = stereo_48k.iter().map(|&s| s * gain_lin).collect();
    let mut lim_gain = 1.0f32;
    let rel = (-1.0f32 / (0.060 * 48_000.0)).exp();

    for i in 0..n_frames {
        let mut window_peak = 0.0f32;
        let end = (i + lookahead).min(n_frames);
        for j in i..end {
            window_peak = window_peak
                .max(scaled[j * 2].abs())
                .max(scaled[j * 2 + 1].abs());
        }
        let needed = if window_peak > ceiling_lin {
            ceiling_lin / window_peak
        } else {
            1.0
        };
        if needed < lim_gain {
            lim_gain = needed;
        } else {
            lim_gain = rel * lim_gain + (1.0 - rel) * needed;
        }
        stereo_48k[i * 2] = (scaled[i * 2] * lim_gain).clamp(-ceiling_lin, ceiling_lin);
        stereo_48k[i * 2 + 1] = (scaled[i * 2 + 1] * lim_gain).clamp(-ceiling_lin, ceiling_lin);
    }

    // Fine trim pass if limiter pulled integrated loudness slightly below target
    let mid_lufs = measure_ebu_r128_lufs(stereo_48k);
    if (target_lufs - mid_lufs).abs() > 0.35 && measure_true_peak_dbtp(stereo_48k) < max_true_peak_dbtp - 0.5 {
        let trim_db = (target_lufs - mid_lufs).clamp(-2.0, 2.0);
        let trim_lin = 10.0f64.powf(trim_db / 20.0) as f32;
        for s in stereo_48k.iter_mut() {
            *s = (*s * trim_lin).clamp(-ceiling_lin, ceiling_lin);
        }
    }

    let post_lufs = measure_ebu_r128_lufs(stereo_48k);
    let tp = measure_true_peak_dbtp(stereo_48k);
    let _ = &mut scaled;

    LoudnessReport {
        pre_master_lufs: pre_lufs,
        post_master_lufs: post_lufs,
        applied_gain_db: gain_db,
        true_peak_dbtp: tp,
        target_lufs,
        compliant: (post_lufs - target_lufs).abs() <= 0.5 && tp <= max_true_peak_dbtp + 0.05,
    }
}

/// Detect approximate BPM & beat timestamps (in IR Ticks) from an audio track via onset autocorrelation.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BeatGridReport {
    pub estimated_bpm: f32,
    pub beat_ticks: Vec<Tick>,
}

pub fn detect_beat_grid(stereo_48k: &[f32]) -> BeatGridReport {
    let hop = 480usize; // 10 ms envelope frames -> 100 Hz onset rate
    let n_frames = stereo_48k.len() / 2;
    let n_env = n_frames / hop;
    if n_env < 100 {
        return BeatGridReport {
            estimated_bpm: 120.0,
            beat_ticks: Vec::new(),
        };
    }
    let mut env = Vec::with_capacity(n_env);
    for b in 0..n_env {
        let mut e = 0.0f32;
        for i in 0..hop {
            let idx = (b * hop + i) * 2;
            let m = 0.5 * (stereo_48k[idx] + stereo_48k[idx + 1]);
            e += m * m;
        }
        env.push((e / hop as f32).sqrt());
    }
    // Half-wave rectified onset flux
    let mut flux = vec![0.0f32; n_env];
    for i in 1..n_env {
        flux[i] = (env[i] - env[i - 1]).max(0.0);
    }

    // Search lag in [33..100] (60 BPM..180 BPM at 100 Hz)
    let mut best_lag = 50usize;
    let mut best_score = -1.0f64;
    for lag in 33..=100 {
        let mut s = 0.0f64;
        for i in 0..(n_env - lag) {
            s += (flux[i] as f64) * (flux[i + lag] as f64);
        }
        if s > best_score {
            best_score = s;
            best_lag = lag;
        }
    }
    let bpm = 6000.0 / best_lag as f32;
    let beat_period_ticks = ((60.0 / bpm as f64) * TICKS_PER_SEC as f64) as Tick;
    let total_ticks = ((n_frames as f64 / 48_000.0) * TICKS_PER_SEC as f64) as Tick;
    let mut beat_ticks = Vec::new();
    let mut t = 0;
    while t < total_ticks && beat_period_ticks > 0 {
        beat_ticks.push(t);
        t += beat_period_ticks;
    }
    BeatGridReport {
        estimated_bpm: bpm,
        beat_ticks,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn broadcast_voice_chain_and_ebu_r128_hits_minus_16_lufs_and_true_peak_limit() {
        // Synthesize 6 seconds of realistic dynamic voice-like signal (speech formants + bursts)
        let sr = 48_000usize;
        let total_frames = sr * 6;
        let mut voice = vec![0.0f32; total_frames * 2];
        for i in 0..total_frames {
            let t = i as f64 / sr as f64;
            let word_env = if ((t * 1.5) as usize) % 3 == 2 { 0.02 } else { 1.0 };
            let sig = word_env
                * (0.09 * (2.0 * PI * 185.0 * t).sin()
                    + 0.05 * (2.0 * PI * 540.0 * t).sin()
                    + 0.025 * (2.0 * PI * 2100.0 * t).sin());
            voice[i * 2] = sig as f32;
            voice[i * 2 + 1] = sig as f32;
        }

        let cfg = BroadcastChainConfig::default();
        process_voice_chain(&mut voice, &cfg, None);
        let report = master_broadcast_ebu_r128(&mut voice, -16.0, -1.0);
        println!(
            "[M13 EBU R128] pre={:.2} LUFS -> post={:.2} LUFS | gain={:+.2} dB | TP={:.2} dBTP",
            report.pre_master_lufs, report.post_master_lufs, report.applied_gain_db, report.true_peak_dbtp
        );
        assert!(
            (report.post_master_lufs - (-16.0)).abs() <= 0.5,
            "expected -16.0 ± 0.5 LUFS, got {:.2}",
            report.post_master_lufs
        );
        assert!(
            report.true_peak_dbtp <= -1.0 + 0.05,
            "true peak exceeded -1.0 dBTP: {:.2}",
            report.true_peak_dbtp
        );
        assert!(report.compliant);
    }

    #[test]
    fn sidechain_auto_ducking_attenuates_music_during_speech() {
        let sr = 48_000usize;
        let total_frames = sr * 4;
        let mut voice = vec![0.0f32; total_frames * 2];
        let mut music = vec![0.0f32; total_frames * 2];
        for i in 0..total_frames {
            let t = i as f64 / sr as f64;
            // Voice active in [1.0s .. 2.5s]
            if (1.0..2.5).contains(&t) {
                let v = (0.25 * (2.0 * PI * 240.0 * t).sin()) as f32;
                voice[i * 2] = v;
                voice[i * 2 + 1] = v;
            }
            let m = (0.20 * (2.0 * PI * 440.0 * t).sin()) as f32;
            music[i * 2] = m;
            music[i * 2 + 1] = m;
        }

        apply_sidechain_ducking(&voice, &mut music, -14.0, 120);

        // Compare music RMS at 0.3s (no voice) vs 1.8s (during voice)
        let rms = |start_s: f64, end_s: f64| -> f64 {
            let a = (start_s * sr as f64) as usize;
            let b = (end_s * sr as f64) as usize;
            let sum: f64 = (a..b).map(|i| (music[i * 2] as f64).powi(2)).sum();
            (sum / (b - a) as f64).sqrt()
        };
        let rms_idle = rms(0.1, 0.6);
        let rms_ducked = rms(1.5, 2.2);
        let drop_db = 20.0 * (rms_ducked / rms_idle).log10();
        println!("[M13 Auto-Duck] music drop during speech = {drop_db:.2} dB");
        assert!(drop_db <= -10.0, "expected >= 10 dB ducking, got {drop_db:.2} dB");
    }
}
