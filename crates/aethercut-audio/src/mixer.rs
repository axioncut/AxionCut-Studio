//! Sample-accurate 48 kHz / 32-bit float Multi-Track Bus Mixer with
//! J-Cut / L-Cut offset resolution and automatic 5 ms Equal-Power Cut Crossfades.

use crate::INTERNAL_SAMPLE_RATE;
use crate::broadcast::{apply_sidechain_ducking, process_clip_dsp};
use crate::mastering::{apply_voice_carve_eq, process_master_chain};
use crate::resampler::{AudioError, resample_stereo_f32};
use aethercut_ir::{
    AudioBusId, ProjectDocument, TICKS_PER_SEC, Tick, ticks_to_samples_floor,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, SQRT_2};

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
/// - Per-clip non-destructive DSP chain (`ClipAudioDsp`: HPF, 3-Band EQ, Compressor, Noise Gate, De-Esser)
/// - Constant-power stereo panning (`pan` in `-1.0..=+1.0`)
/// - Per-clip `gain_db` (keyframed) + AudioBus `gain_db`, `muted`, and live `sidechain_duck`
/// - Automatic Equal-Power micro-crossfades (`fade_in_ticks`, `fade_out_ticks`, default 5 ms)
///   at every clip boundary to eliminate audible clicks/pops on hard cuts
/// - Clock-drift & sample-rate conversion via `rubato` Sinc resampling
pub fn render_timeline_audio(
    doc: &ProjectDocument,
    sources: &HashMap<String, SourceAudio>,
) -> Result<(Vec<f32>, AudioMixReport), AudioError> {
    render_timeline_audio_with_options(doc, sources, false)
}

/// Same as `render_timeline_audio`, with optional `bypass_master` flag for pre-master AI analysis
/// and loudness-matched A/B comparison playback.
pub fn render_timeline_audio_with_options(
    doc: &ProjectDocument,
    sources: &HashMap<String, SourceAudio>,
    bypass_master: bool,
) -> Result<(Vec<f32>, AudioMixReport), AudioError> {
    let total_ticks = doc.total_duration_ticks();
    let total_frames = ticks_to_samples_floor(total_ticks, INTERNAL_SAMPLE_RATE)
        .unwrap_or(0)
        .max(0) as usize;

    let mut bus_buffers: HashMap<AudioBusId, Vec<f32>> = HashMap::new();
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

            let raw_speed = clip.speed.evaluate(0);
            let speed = if raw_speed.is_finite() && raw_speed > 0.0 {
                raw_speed.clamp(0.1, 16.0)
            } else {
                1.0
            };
            let is_unity_speed = (speed - 1.0).abs() < 1e-4;
            let max_src_out_frames = if is_unity_speed {
                src_total_frames.saturating_sub(src_start_frame)
            } else {
                let avail = src_total_frames.saturating_sub(src_start_frame) as f64;
                (avail / speed).floor().max(0.0) as usize
            };

            let actual_frames = dst_len_frames
                .min(total_frames.saturating_sub(dst_start_frame))
                .min(max_src_out_frames);
            if actual_frames == 0 {
                continue;
            }

            let fade_in_frames = ticks_to_samples_floor(clip.audio.fade_in_ticks.max(0), INTERNAL_SAMPLE_RATE)
                .unwrap_or(0) as usize;
            let fade_out_frames = ticks_to_samples_floor(clip.audio.fade_out_ticks.max(0), INTERNAL_SAMPLE_RATE)
                .unwrap_or(0) as usize;

            // Constant-power stereo pan law (pan = 0.0 -> l = 1.0, r = 1.0)
            let pan = clip.audio.pan.clamp(-1.0, 1.0);
            let angle = (pan + 1.0) * FRAC_PI_4;
            let pan_l = angle.cos() * SQRT_2;
            let pan_r = angle.sin() * SQRT_2;

            // Build time-mapped stereo segment when speed != 1.0 or per-clip DSP is active
            let mapped_buf: Option<Vec<f32>> = if !is_unity_speed || !clip.audio.dsp.is_bypassed() {
                let mut seg = if is_unity_speed {
                    src_48k[src_start_frame * 2..(src_start_frame + actual_frames) * 2].to_vec()
                } else {
                    let mut v = Vec::with_capacity(actual_frames * 2);
                    let max_idx = src_total_frames.saturating_sub(1);
                    for i in 0..actual_frames {
                        let pos = src_start_frame as f64 + (i as f64) * speed;
                        let i0 = (pos.floor() as usize).min(max_idx);
                        let i1 = (i0 + 1).min(max_idx);
                        let frac = (pos - i0 as f64) as f32;
                        let l = src_48k[i0 * 2] * (1.0 - frac) + src_48k[i1 * 2] * frac;
                        let r = src_48k[i0 * 2 + 1] * (1.0 - frac) + src_48k[i1 * 2 + 1] * frac;
                        v.push(l);
                        v.push(r);
                    }
                    v
                };
                if !clip.audio.dsp.is_bypassed() {
                    process_clip_dsp(&mut seg, &clip.audio.dsp);
                }
                Some(seg)
            } else {
                None
            };

            let bus_buf = bus_buffers
                .entry(clip.audio.bus)
                .or_insert_with(|| vec![0.0f32; total_frames * 2]);

            for i in 0..actual_frames {
                let dst_f = dst_start_frame + i;

                // Equal-power fade-in / fade-out envelope (uses actual_frames to avoid click on truncated tail!)
                let mut env = 1.0f32;
                if fade_in_frames > 0 && i < fade_in_frames {
                    let t = (i as f32) / (fade_in_frames as f32);
                    env *= (t * FRAC_PI_2).sin();
                }
                let dist_end = actual_frames.saturating_sub(1 + i);
                if fade_out_frames > 0 && dist_end < fade_out_frames {
                    let t = (dist_end as f32) / (fade_out_frames as f32);
                    env *= (t * FRAC_PI_2).sin();
                }

                // Evaluate keyframed clip gain relative to clip.timeline_start (keeps J-cut keyframes aligned!)
                let abs_tick = audio_tl_start
                    + ((i as i128 * TICKS_PER_SEC as i128) / INTERNAL_SAMPLE_RATE as i128) as Tick;
                let local_tick = abs_tick - clip.timeline_start;
                let clip_gain = db_to_linear(clip.audio.gain_db.evaluate(local_tick));
                let g = env * clip_gain;

                let (sl, sr) = if let Some(ref seg) = mapped_buf {
                    (seg[i * 2], seg[i * 2 + 1])
                } else {
                    let src_f = src_start_frame + i;
                    (src_48k[src_f * 2], src_48k[src_f * 2 + 1])
                };

                bus_buf[dst_f * 2] += sl * g * pan_l;
                bus_buf[dst_f * 2 + 1] += sr * g * pan_r;
            }
        }
    }

    // Apply live bus-level Sidechain Auto-Ducking (e.g. Music ducks when Voice speaks)
    let duck_jobs: Vec<(AudioBusId, AudioBusId, f32, usize)> = doc
        .audio_buses
        .iter()
        .filter_map(|(&bus_id, settings)| {
            let duck = settings.sidechain_duck.as_ref()?;
            if duck.enabled
                && duck.source_bus != bus_id
                && bus_buffers.contains_key(&bus_id)
                && bus_buffers.contains_key(&duck.source_bus)
            {
                Some((
                    bus_id,
                    duck.source_bus,
                    duck.depth_db,
                    duck.lookahead_ms as usize,
                ))
            } else {
                None
            }
        })
        .collect();

    for (target_bus, source_bus, depth_db, lookahead_ms) in duck_jobs {
        if let Some(src_copy) = bus_buffers.get(&source_bus).cloned()
            && let Some(target_buf) = bus_buffers.get_mut(&target_bus) {
                apply_sidechain_ducking(&src_copy, target_buf, depth_db, lookahead_ms);
            }
    }

    // Apply Voice-Carve Dynamic Sidechain EQ (1–4 kHz pocket on Music bus when Voice speaks)
    if !bypass_master
        && doc.master_audio.enabled
        && doc.master_audio.voice_carve_db < -0.05
        && bus_buffers.contains_key(&AudioBusId::Voice)
        && bus_buffers.contains_key(&AudioBusId::Music)
        && let Some(voice_copy) = bus_buffers.get(&AudioBusId::Voice).cloned()
        && let Some(music_buf) = bus_buffers.get_mut(&AudioBusId::Music)
    {
        apply_voice_carve_eq(&voice_copy, music_buf, doc.master_audio.voice_carve_db, 80);
    }

    // Sum active buses with per-bus gain into master stereo mix
    let mut master = vec![0.0f32; total_frames * 2];
    for (bus_id, bus_buf) in &bus_buffers {
        let bus_settings = doc.audio_buses.get(bus_id);
        if bus_settings.is_some_and(|b| b.muted) {
            continue;
        }
        let bus_gain = bus_settings.map_or(1.0, |b| db_to_linear(b.gain_db));
        for (m, &s) in master.iter_mut().zip(bus_buf.iter()) {
            *m += s * bus_gain;
        }
    }

    // Apply non-destructive Pro Master Bus DSP Chain (identical for live preview & MP4 export!)
    if !bypass_master && doc.master_audio.enabled {
        let _ = process_master_chain(&mut master, &doc.master_audio);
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
                        clip: Box::new(Clip {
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
                        }),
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

    #[test]
    fn clip_dsp_pan_and_silence_detection_work_end_to_end() {
        use crate::broadcast::detect_silence_regions;
        use aethercut_ir::ClipAudioDsp;
        use std::f64::consts::PI;

        let doc = ProjectDocument::new("AudioEditorTest", CanvasSpec::default());
        let mut store = IrStore::new(doc);

        let audio_spec = ClipAudioSpec {
            pan: -1.0, // hard left!
            dsp: ClipAudioDsp {
                hpf_hz: 200.0,
                eq_low_db: -6.0,
                eq_high_db: 4.0,
                comp_enabled: true,
                comp_threshold_db: -18.0,
                comp_ratio: 4.0,
                ..Default::default()
            },
            ..Default::default()
        };

        let rev = store
            .apply_transaction(IrTransaction {
                base_revision_id: 0,
                reason: "setup pan+dsp clip".into(),
                ops: vec![
                    IrOp::AddTrack {
                        id: "a1".into(),
                        name: "Audio 1".into(),
                        kind: TrackKind::Audio,
                    },
                    IrOp::UpsertAsset {
                        asset: AssetRecord {
                            id: "sig".into(),
                            path: "sig.wav".into(),
                            sha256: "sig".into(),
                            kind: AssetKind::Audio,
                            color_branch: ColorBranch::Camera,
                            duration_ticks: 3 * TICKS_PER_SEC,
                            width: None,
                            height: None,
                            fps: None,
                            is_vfr: false,
                            audio_sample_rate: Some(48_000),
                            audio_channels: Some(2),
                        },
                    },
                    IrOp::PlaceClip {
                        track_id: "a1".into(),
                        clip: Box::new(Clip {
                            id: "c_dsp".into(),
                            asset_id: "sig".into(),
                            timeline_start: 0,
                            duration: 3 * TICKS_PER_SEC,
                            source_in: 0,
                            speed: Default::default(),
                            transform: Default::default(),
                            blend_mode: Default::default(),
                            fx_graph: Default::default(),
                            audio: audio_spec,
                            transition_in: None,
                            transition_out: None,
                            trigger_anchor: None,
                        }),
                    },
                ],
            })
            .unwrap();

        // 3s signal: 0..1s tone, 1..2s silence, 2..3s tone
        let sr = 48_000usize;
        let mut pcm = vec![0.0f32; sr * 3 * 2];
        for i in 0..(sr * 3) {
            let t = i as f64 / sr as f64;
            let amp = if (1.0..2.0).contains(&t) { 0.0001 } else { 0.35 };
            let v = (amp * (2.0 * PI * 440.0 * t).sin()) as f32;
            pcm[i * 2] = v;
            pcm[i * 2 + 1] = v;
        }

        let silences = detect_silence_regions(&pcm, -36.0, 400);
        assert_eq!(silences.len(), 1, "expected 1 middle silence region");
        assert!((silences[0].start_ms - 1000).abs() <= 40);
        assert!((silences[0].end_ms - 2000).abs() <= 40);

        let mut sources = HashMap::new();
        sources.insert(
            "sig".into(),
            SourceAudio {
                sample_rate: 48_000,
                stereo_f32: pcm,
            },
        );
        let (mix, _) = render_timeline_audio(&rev, &sources).unwrap();
        // Hard-left pan check during active tone [0.2s..0.8s]
        let l_energy: f32 = (9_600..38_400).map(|i| mix[i * 2].abs()).sum();
        let r_energy: f32 = (9_600..38_400).map(|i| mix[i * 2 + 1].abs()).sum();
        assert!(l_energy > 100.0 && r_energy < 1e-3, "expected hard-left pan: L={l_energy}, R={r_energy}");
    }
}
