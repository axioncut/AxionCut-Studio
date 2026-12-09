//! Retake Detection (repeated spoken sentences in tutorial recordings)
//! & Transcript-Driven Editing (`cut_by_transcript`, `remove_silences`, Micro-Punch-In).

use aethercut_inference::{ActivitySegment, Transcript, TranscriptSegment};
use aethercut_ir::{Animatable, Clip, ClipAudioSpec, IrOp, TICKS_PER_MS, Tick, Transform2D};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RetakeGroup {
    pub group_id: String,
    pub segment_ids: Vec<String>,
    pub recommended_keep_id: String,
    pub drop_segment_ids: Vec<String>,
    pub similarity_score: f32,
}

fn tokenize_normalized(text: &str) -> Vec<String> {
    text.split_whitespace()
        .map(|w| {
            w.to_lowercase()
                .chars()
                .filter(|c| c.is_alphanumeric())
                .collect::<String>()
        })
        .filter(|w| !w.is_empty() && !aethercut_inference::is_filler_word(w))
        .collect()
}

/// Computes normalized overlap + prefix similarity (catches aborted false starts cleanly!).
fn retake_similarity(a: &[String], b: &[String]) -> f32 {
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let set_a: HashSet<&str> = a.iter().map(|s| s.as_str()).collect();
    let set_b: HashSet<&str> = b.iter().map(|s| s.as_str()).collect();
    let inter = set_a.intersection(&set_b).count() as f32;
    let min_len = set_a.len().min(set_b.len()) as f32;
    let overlap_coeff = inter / min_len.max(1.0);

    // Prefix match catches "In diesem Kapitel zeige ich..." -> "In diesem Kapitel zeige ich euch die Architektur."
    let prefix_matches = a
        .iter()
        .zip(b.iter())
        .take_while(|(x, y)| x == y)
        .count() as f32;
    let prefix_ratio = prefix_matches / (a.len().min(b.len()).min(4) as f32).max(1.0);

    overlap_coeff.max(prefix_ratio * 0.9)
}

fn score_take_quality(seg: &TranscriptSegment, index_in_group: usize) -> f32 {
    let clean_words = seg.words.iter().filter(|w| !w.is_filler).count() as f32;
    let fillers = seg.words.iter().filter(|w| w.is_filler).count() as f32;
    // Favor complete sentences (more clean words), penalize fillers, slight recency bonus (speakers usually nail the last take)
    clean_words * 2.0 - fillers * 3.0 + (index_in_group as f32) * 0.75
}

/// Detect consecutive retake clusters in a raw talking-head transcript.
pub fn detect_retakes(transcript: &Transcript, similarity_threshold: f32) -> Vec<RetakeGroup> {
    let segs = &transcript.segments;
    if segs.len() < 2 {
        return Vec::new();
    }
    let tokens: Vec<Vec<String>> = segs.iter().map(|s| tokenize_normalized(&s.text)).collect();
    let mut groups: Vec<RetakeGroup> = Vec::new();

    let mut i = 0usize;
    while i + 1 < segs.len() {
        let mut cluster = vec![i];
        let mut max_sim = 0.0f32;
        let mut j = i + 1;
        while j < segs.len() {
            let sim = retake_similarity(&tokens[*cluster.last().unwrap()], &tokens[j]);
            if sim >= similarity_threshold {
                max_sim = max_sim.max(sim);
                cluster.push(j);
                j += 1;
            } else {
                break;
            }
        }
        if cluster.len() > 1 {
            let best_pos = cluster
                .iter()
                .enumerate()
                .max_by(|(idx_a, sa), (idx_b, sb)| {
                    score_take_quality(&segs[**sa], *idx_a)
                        .total_cmp(&score_take_quality(&segs[**sb], *idx_b))
                })
                .map(|(_, s_idx)| *s_idx)
                .unwrap();

            let keep_id = segs[best_pos].id.clone();
            let seg_ids: Vec<String> = cluster.iter().map(|&k| segs[k].id.clone()).collect();
            let drop_ids: Vec<String> = seg_ids
                .iter()
                .filter(|id| *id != &keep_id)
                .cloned()
                .collect();

            groups.push(RetakeGroup {
                group_id: format!("retake_{:03}", groups.len() + 1),
                segment_ids: seg_ids,
                recommended_keep_id: keep_id,
                drop_segment_ids: drop_ids,
                similarity_score: max_sim,
            });
            i = j;
        } else {
            i += 1;
        }
    }
    groups
}

/// Generate atomic `PlaceClip` IR operations keeping only selected transcript segments
/// (with optional alternating 108% Micro-Punch-In zoom across jump cuts!).
pub fn build_cut_by_transcript_ops(
    track_id: &str,
    asset_id: &str,
    transcript: &Transcript,
    drop_segment_ids: &HashSet<String>,
    pad_ms: i64,
    micro_punch_in: bool,
) -> Vec<IrOp> {
    let pad = pad_ms.max(0) * TICKS_PER_MS;
    let mut ops = Vec::new();
    let mut cursor: Tick = 0;
    let mut kept_idx = 0usize;

    for seg in &transcript.segments {
        if drop_segment_ids.contains(&seg.id) {
            continue;
        }
        let src_in = (seg.start_tick - pad).max(0);
        let src_end = seg.end_tick + pad;
        let dur = (src_end - src_in).max(TICKS_PER_MS);

        let mut transform = Transform2D::default();
        if micro_punch_in && kept_idx % 2 == 1 {
            // Subtle 108% punch-in centered near eye line (anchor y = 0.35)
            transform.scale = Animatable::Static([1.08, 1.08]);
            transform.anchor = [0.5, 0.35];
        }

        ops.push(IrOp::PlaceClip {
            track_id: track_id.to_string(),
            clip: Box::new(Clip {
                id: format!("cut_{asset_id}_{kept_idx:03}"),
                asset_id: asset_id.to_string(),
                timeline_start: cursor,
                duration: dur,
                source_in: src_in,
                speed: Default::default(),
                transform,
                blend_mode: Default::default(),
                fx_graph: Default::default(),
                audio: ClipAudioSpec::default(),
                transition_in: None,
                transition_out: None,
                trigger_anchor: None,
            }),
        });
        cursor += dur;
        kept_idx += 1;
    }
    ops
}

/// Generate silence-removed clip ops directly from VAD `ActivitySegment`s.
pub fn build_remove_silences_ops(
    track_id: &str,
    asset_id: &str,
    active: &[ActivitySegment],
    pad_ms: i64,
    micro_punch_in: bool,
) -> Vec<IrOp> {
    let pad = pad_ms.max(0) * TICKS_PER_MS;
    let mut ops = Vec::new();
    let mut cursor: Tick = 0;

    for (idx, seg) in active.iter().enumerate() {
        let src_in = (seg.start_tick - pad).max(0);
        let dur = (seg.end_tick + pad - src_in).max(TICKS_PER_MS);
        let mut transform = Transform2D::default();
        if micro_punch_in && idx % 2 == 1 {
            transform.scale = Animatable::Static([1.08, 1.08]);
            transform.anchor = [0.5, 0.35];
        }
        ops.push(IrOp::PlaceClip {
            track_id: track_id.to_string(),
            clip: Box::new(Clip {
                id: format!("nosilence_{asset_id}_{idx:03}"),
                asset_id: asset_id.to_string(),
                timeline_start: cursor,
                duration: dur,
                source_in: src_in,
                speed: Default::default(),
                transform,
                blend_mode: Default::default(),
                fx_graph: Default::default(),
                audio: ClipAudioSpec::default(),
                transition_in: None,
                transition_out: None,
                trigger_anchor: None,
            }),
        });
        cursor += dur;
    }
    ops
}

#[cfg(test)]
mod tests {
    use super::*;
    use aethercut_inference::TranscriptWord;
    use aethercut_ir::TICKS_PER_SEC;

    fn mk_seg(id: &str, start_s: i64, end_s: i64, text: &str) -> TranscriptSegment {
        let words = text
            .split_whitespace()
            .enumerate()
            .map(|(i, w)| TranscriptWord {
                id: format!("{id}_w{i}"),
                text: w.into(),
                start_tick: start_s * TICKS_PER_SEC,
                end_tick: end_s * TICKS_PER_SEC,
                confidence: 0.95,
                is_filler: aethercut_inference::is_filler_word(w),
            })
            .collect();
        TranscriptSegment {
            id: id.into(),
            start_tick: start_s * TICKS_PER_SEC,
            end_tick: end_s * TICKS_PER_SEC,
            text: text.into(),
            words,
            speaker_id: Some("host".into()),
        }
    }

    #[test]
    fn retake_detector_picks_clean_final_take_and_generates_micro_punch_in() {
        let tr = Transcript {
            asset_id: "host_cam".into(),
            language: "de".into(),
            provider: "test".into(),
            segments: vec![
                mk_seg("s1", 0, 2, "Willkommen zum Kurs über KI Videoeditoren."),
                mk_seg("s2", 3, 5, "In diesem Kapitel zeige ich ähm..."),
                mk_seg("s3", 6, 9, "In diesem Kapitel zeige ich euch die GPU Architektur."),
                mk_seg("s4", 10, 12, "Legen wir direkt los."),
            ],
        };
        let retakes = detect_retakes(&tr, 0.55);
        assert_eq!(retakes.len(), 1);
        assert_eq!(retakes[0].recommended_keep_id, "s3");
        assert_eq!(retakes[0].drop_segment_ids, vec!["s2"]);

        let drops: HashSet<String> = retakes[0].drop_segment_ids.iter().cloned().collect();
        let ops = build_cut_by_transcript_ops("v1", "host_cam", &tr, &drops, 50, true);
        assert_eq!(ops.len(), 3); // s1, s3, s4
        if let IrOp::PlaceClip { clip, .. } = &ops[1] {
            assert_eq!(clip.transform.scale, Animatable::Static([1.08, 1.08]));
        } else {
            panic!("expected PlaceClip");
        }
    }
}
