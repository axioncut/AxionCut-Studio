//! Sample-accurate 48 kHz / 32-bit float Multi-Track Bus Mixer with
//! J-Cut / L-Cut offset resolution and automatic 5 ms Equal-Power Cut Crossfades.

use crate::INTERNAL_SAMPLE_RATE;
use crate::resampler::{AudioError, resample_stereo_f32};
use aethercut_ir::{
    ProjectDocument, TICKS_PER_SEC, Tick, ticks_to_samples_floor,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::f32::consts::FRAC_PI_2;

/// Decoded source audio asset in stereo interleaved `f32` at its native sample rate.
#[derive(Debug, Clone)]
pub struct SourceAudio {
    pub sample_rate: u32,
    pub stereo_f32: Vec<f32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AudioMixReport {
    pub total_frames: usize,
    pub sample_rate: u32,
    pub peak_linear: f32,
    pub peak_dbfs: f32,
    pub clipped_samples: usize,
}

pub fn db_to_linear(db: f32) -> f32 {
    10.0_f32.powf(db / 20.0)
}

/// Render the entire timeline audio mix at `48_000 Hz` stereo interleaved `f32`.
///
/// Honors:
/// - Independent J-cut (`audio_in_offset_ticks`) and L-cut (`audio_out_offset_ticks`) extents
/// - Per-clip `gain_db` (keyframed) + AudioBus `gain_db` & `muted`
/// - Automatic Equal-Power micro-crossfades (`fade_in_ticks`, `fade_out_ticks`, default 5 ms)
///   at every clip boundary to eliminate audible clicks/pops on hard cuts
/// - Clock-drift & sample-rate conversion via `rubato` Sinc resampling
pub fn render_timeline_audio(
    doc: &ProjectDocument,
    sources: &HashMap<String, SourceAudio>,
) -> Result<(Vec<f32>, AudioMixReport), AudioError> {
    let total_ticks = doc.total_duration_ticks();
    let total_frames = ticks_to_samples_floor(total_ticks, INTERNAL_SAMPLE_RATE)
        .unwrap_or(0)
        .max(0) as usize;

    let mut master = vec![0.0f32; total_frames * 2];
    let mut resampled_cache: HashMap<(String, i64), Vec<f32>> = HashMap::new();

    for track in &doc.tracks {
        if track.muted {
            continue;
        }
        for clip in &track.clips {
            if clip.audio.muted {
                continue;
            }
            let bus_settings = doc.audio_buses.get(&clip.audio.bus);
            if bus_settings.is_some_and(|b| b.muted) {
                continue;
            }
            let bus_gain = bus_settings.map_or(1.0, |b| db_to_linear(b.gain_db));

            let Some(src) = sources.get(&clip.asset_id) else {
                continue;
            };

            let drift_key = (clip.audio.drift_ppm * 100.0).round() as i64;
            let cache_key = (clip.asset_id.clone(), drift_key);
            if !resampled_cache.contains_key(&cache_key) {
                let res = resample_stereo_f32(
                    &src.stereo_f32,
                    src.sample_rate,
                    INTERNAL_SAMPLE_RATE,
                    clip.audio.drift_ppm,
                )?;
                resampled_cache.insert(cache_key.clone(), res);
            }
            let src_48k = &resampled_cache[&cache_key];
            let src_total_frames = src_48k.len() / 2;

            // Resolve J-Cut / L-Cut audio window on timeline & source media
            let audio_tl_start: Tick = clip.audio_start().max(0);
            let audio_tl_end: Tick = clip.audio_end().max(audio_tl_start);
            let audio_dur = audio_tl_end - audio_tl_start;
            if audio_dur <= 0 {
                continue;
            }

            let src_start_tick = (clip.source_in + clip.audio.audio_in_offset_ticks).max(0);
            let dst_start_frame = ticks_to_samples_floor(audio_tl_start, INTERNAL_SAMPLE_RATE)
                .unwrap_or(0)
                .max(0) as usize;
            let dst_len_frames = ticks_to_samples_floor(audio_dur, INTERNAL_SAMPLE_RATE)
                .unwrap_or(0)
                .max(0) as usize;
            let src_start_frame = ticks_to_samples_floor(src_start_tick, INTERNAL_SAMPLE_RATE)
                .unwrap_or(0)
                .max(0) as usize;

            let fade_in_frames = ticks_to_samples_floor(clip.audio.fade_in_ticks.max(0), INTERNAL_SAMPLE_RATE)
                .unwrap_or(0) as usize;
            let fade_out_frames = ticks_to_samples_floor(clip.audio.fade_out_ticks.max(0), INTERNAL_SAMPLE_RATE)
                .unwrap_or(0) as usize;

            for i in 0..dst_len_frames {
                let dst_f = dst_start_frame + i;
                let src_f = src_start_frame + i;
                if dst_f >= total_frames || src_f >= src_total_frames {
                    break;
                }

                // Equal-power fade-in / fade-out envelope (prevents hard cut clicks!)
                let mut env = 1.0f32;
                if fade_in_frames > 0 && i < fade_in_frames {
                    let t = (i as f32) / (fade_in_frames as f32);
                    env *= (t * FRAC_PI_2).sin();
                }
                let dist_end = dst_len_frames.saturating_sub(1 + i);
                if fade_out_frames > 0 && dist_end < fade_out_frames {
                    let t = (dist_end as f32) / (fade_out_frames as f32);
                    env *= (t * FRAC_PI_2).sin();
                }

                // Evaluate keyframed clip gain every sample (fast for Static)
                let local_tick = ((i as i128 * TICKS_PER_SEC as i128)
                    / INTERNAL_SAMPLE_RATE as i128) as Tick;
                let clip_gain = db_to_linear(clip.audio.gain_db.evaluate(local_tick));
                let g = env * clip_gain * bus_gain;

                master[dst_f * 2] += src_48k[src_f * 2] * g;
                master[dst_f * 2 + 1] += src_48k[src_f * 2 + 1] * g;
            }
        }
    }

    // Measure peak & clip statistics
    let mut peak = 0.0f32;
    let mut clipped = 0usize;
    for s in &mut master {
        let a = s.abs();
        if a > peak {
            peak = a;
        }
        if a > 1.0 {
            clipped += 1;
            *s = s.clamp(-1.0, 1.0);
        }
    }
    let peak_dbfs = if peak > 1e-9 {
        20.0 * peak.log10()
    } else {
        -120.0
    };

    let report = AudioMixReport {
        total_frames,
        sample_rate: INTERNAL_SAMPLE_RATE,
        peak_linear: peak,
        peak_dbfs,
        clipped_samples: clipped,
    };

    Ok((master, report))
}

#[cfg(test)]
mod tests {
    use super::*;
    use aethercut_ir::{
        AssetKind, AssetRecord, CanvasSpec, Clip, ClipAudioSpec, ColorBranch, IrOp, IrStore,
        IrTransaction, TICKS_PER_MS, TrackKind,
    };

    #[test]
    fn equal_power_cut_crossfade_prevents_clicks_and_j_cut_prerolls_audio() {
        let doc = ProjectDocument::new("AudioTest", CanvasSpec::default());
        let mut store = IrStore::new(doc);

        let rev = store
            .apply_transaction(IrTransaction {
                base_revision_id: 0,
                reason: "setup j-cut audio test".into(),
                ops: vec![
                    IrOp::AddTrack {
                        id: "v1".into(),
                        name: "Video".into(),
                        kind: TrackKind::Video,
                    },
                    IrOp::UpsertAsset {
                        asset: AssetRecord {
                            id: "a1".into(),
                            path: "test.wav".into(),
                            sha256: "abc".into(),
                            kind: AssetKind::Audio,
                            color_branch: ColorBranch::Camera,
                            duration_ticks: 4 * TICKS_PER_SEC,
                            width: None,
                            height: None,
                            fps: None,
                            is_vfr: false,
                            audio_sample_rate: Some(44_100),
                            audio_channels: Some(2),
                        },
                    },
                    IrOp::PlaceClip {
                        track_id: "v1".into(),
                        clip: Clip {
                            id: "c1".into(),
                            asset_id: "a1".into(),
                            timeline_start: TICKS_PER_SEC, // video starts at 1.0s
                            duration: TICKS_PER_SEC,       // ends at 2.0s
                            source_in: TICKS_PER_SEC,
                            speed: Default::default(),
                            transform: Default::default(),
                            blend_mode: Default::default(),
                            fx_graph: Default::default(),
                            audio: ClipAudioSpec::default(), // 5ms fade-in/out
                            transition_in: None,
                            transition_out: None,
                            trigger_anchor: None,
                        },
                    },
                    // J-cut: audio pre-rolls 300ms earlier -> starts at 0.7s!
                    IrOp::ApplyJCut {
                        clip_id: "c1".into(),
                        pre_roll_ticks: 300 * TICKS_PER_MS,
                    },
                ],
            })
            .unwrap();

        // Constant DC-like 0.5 signal at 44.1 kHz (tests BOTH rubato resampling & click-free fade-in!)
        let mut src_44k = Vec::with_capacity(44_100 * 4 * 2);
        for _ in 0..(44_100 * 4) {
            src_44k.push(0.5f32);
            src_44k.push(0.5f32);
        }
        let mut sources = HashMap::new();
        sources.insert(
            "a1".into(),
            SourceAudio {
                sample_rate: 44_100,
                stereo_f32: src_44k,
            },
        );

        let (mix, report) = render_timeline_audio(&rev, &sources).unwrap();
        assert_eq!(report.clipped_samples, 0);

        // At 0.5s (before J-cut at 0.7s) -> must be silent
        assert!(mix[24_000 * 2].abs() < 1e-5);
        // At 0.8s (during J-cut pre-roll, before video starts at 1.0s!) -> must be audible (~0.5)
        assert!(mix[38_400 * 2] > 0.45, "J-cut audio not active at 0.8s!");
        // Click check: sample-to-sample jump across fade-in start at 0.7s (sample 33_600) must be smooth (< 0.02)
        let start_idx = 33_600;
        let max_jump = (start_idx..start_idx + 240)
            .map(|i| (mix[(i + 1) * 2] - mix[i * 2]).abs())
            .fold(0.0f32, f32::max);
        assert!(max_jump < 0.02, "audible click detected at cut boundary: jump={max_jump}");
    }
}
