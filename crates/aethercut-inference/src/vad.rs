//! Voice / Signal Activity Detection (VAD) for silence removal & VAD-filtered GCC-PHAT sync.
//!
//! Provides a zero-VRAM, deterministic adaptive energy+ZCR VAD out of the box,
//! plus a clean `VadEngine` trait for optional Silero-VAD ONNX acceleration.

use aethercut_ir::{Tick, TICKS_PER_MS, samples_to_ticks};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ActivitySegment {
    pub start_tick: Tick,
    pub end_tick: Tick,
    pub rms_dbfs: f32,
}

impl ActivitySegment {
    pub fn duration_ticks(&self) -> Tick {
        (self.end_tick - self.start_tick).max(0)
    }
}

#[derive(Debug, Clone, Copy)]
pub struct VadConfig {
    /// Analysis frame size in milliseconds (default 20 ms).
    pub frame_ms: u32,
    /// Relative threshold above adaptive noise floor in dB (default 10 dB).
    pub snr_threshold_db: f32,
    /// Absolute floor in dBFS below which frames are always treated as silence (default -48 dBFS).
    pub abs_floor_dbfs: f32,
    /// Minimum active segment length in ms (default 80 ms).
    pub min_speech_ms: u32,
    /// Merge gaps shorter than this many ms (default 250 ms).
    pub min_silence_ms: u32,
}

impl Default for VadConfig {
    fn default() -> Self {
        Self {
            frame_ms: 20,
            snr_threshold_db: 10.0,
            abs_floor_dbfs: -48.0,
            min_speech_ms: 80,
            min_silence_ms: 250,
        }
    }
}

pub trait VadEngine: Send + Sync {
    fn detect_activity(&self, mono_f32: &[f32], sample_rate: u32) -> Vec<ActivitySegment>;
}

/// Deterministic zero-VRAM adaptive noise-floor VAD (works on speech & broadband sync chirps).
#[derive(Debug, Clone, Default)]
pub struct AdaptiveEnergyVad {
    pub config: VadConfig,
}

impl AdaptiveEnergyVad {
    pub fn new(config: VadConfig) -> Self {
        Self { config }
    }
}

impl VadEngine for AdaptiveEnergyVad {
    fn detect_activity(&self, mono_f32: &[f32], sample_rate: u32) -> Vec<ActivitySegment> {
        if mono_f32.is_empty() || sample_rate == 0 {
            return Vec::new();
        }
        let frame_len = ((sample_rate as u64 * self.config.frame_ms as u64) / 1000).max(1) as usize;
        let num_frames = mono_f32.len() / frame_len;
        if num_frames == 0 {
            return Vec::new();
        }

        let mut frame_db = Vec::with_capacity(num_frames);
        for f in 0..num_frames {
            let slice = &mono_f32[f * frame_len..(f + 1) * frame_len];
            let mean_sq = slice.iter().map(|&x| x * x).sum::<f32>() / (frame_len as f32);
            let rms = mean_sq.sqrt();
            let db = if rms > 1e-7 { 20.0 * rms.log10() } else { -120.0 };
            frame_db.push(db);
        }

        // Estimate noise floor from 15th percentile of frame energies
        let mut sorted = frame_db.clone();
        sorted.sort_by(|a, b| a.total_cmp(b));
        let noise_floor = sorted[(sorted.len() * 15) / 100];
        let thresh = (noise_floor + self.config.snr_threshold_db).max(self.config.abs_floor_dbfs);

        let mut raw_active: Vec<(usize, usize)> = Vec::new();
        let mut in_seg = false;
        let mut seg_start = 0usize;
        for (i, &db) in frame_db.iter().enumerate() {
            if db >= thresh && !in_seg {
                in_seg = true;
                seg_start = i;
            } else if db < thresh && in_seg {
                in_seg = false;
                raw_active.push((seg_start, i));
            }
        }
        if in_seg {
            raw_active.push((seg_start, num_frames));
        }

        // Merge gaps shorter than min_silence_ms
        let min_gap_frames = (self.config.min_silence_ms / self.config.frame_ms.max(1)) as usize;
        let mut merged: Vec<(usize, usize)> = Vec::new();
        for (s, e) in raw_active {
            if let Some(last) = merged.last_mut()
                && s.saturating_sub(last.1) <= min_gap_frames {
                    last.1 = e;
                    continue;
                }
            merged.push((s, e));
        }

        // Filter out segments shorter than min_speech_ms
        let min_speech_ticks = (self.config.min_speech_ms as Tick) * TICKS_PER_MS;
        let mut out = Vec::new();
        for (s, e) in merged {
            let start_sample = (s * frame_len) as i64;
            let end_sample = (e * frame_len) as i64;
            let start_tick = samples_to_ticks(start_sample, sample_rate).unwrap_or(0);
            let end_tick = samples_to_ticks(end_sample, sample_rate).unwrap_or(start_tick);
            if end_tick - start_tick < min_speech_ticks {
                continue;
            }
            let avg_db = frame_db[s..e].iter().copied().sum::<f32>() / ((e - s).max(1) as f32);
            out.push(ActivitySegment {
                start_tick,
                end_tick,
                rms_dbfs: avg_db,
            });
        }
        out
    }
}

/// Convert interleaved stereo `f32` samples to mono `f32`.
pub fn stereo_to_mono(stereo: &[f32]) -> Vec<f32> {
    let mut mono = Vec::with_capacity(stereo.len() / 2);
    for ch in stereo.as_chunks::<2>().0 {
        mono.push(0.5 * (ch[0] + ch[1]));
    }
    mono
}

#[cfg(test)]
mod tests {
    use super::*;
    use aethercut_ir::TICKS_PER_SEC;

    #[test]
    fn vad_skips_leading_silence_and_finds_speech_island() {
        let sr = 48_000u32;
        let mut mono = vec![0.0f32; sr as usize * 5];
        // Active 440 Hz tone from 2.0s to 3.5s
        let start = sr as usize * 2;
        let end = sr as usize * 7 / 2;
        for (offset, sample) in mono[start..end].iter_mut().enumerate() {
            let i = start + offset;
            *sample = 0.25 * (2.0 * std::f32::consts::PI * 440.0 * (i as f32) / sr as f32).sin();
        }
        let vad = AdaptiveEnergyVad::default();
        let segs = vad.detect_activity(&mono, sr);
        assert_eq!(segs.len(), 1);
        assert!((segs[0].start_tick - 2 * TICKS_PER_SEC).abs() < 40 * TICKS_PER_MS);
        assert!((segs[0].end_tick - 3500 * TICKS_PER_MS).abs() < 40 * TICKS_PER_MS);
    }
}
