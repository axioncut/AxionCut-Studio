//! AetherCut Deterministic Video Linter (M10):
//! Automatically catches technical, chroma-keying, layout, anchor, audio, and visual-pacing
//! defects BEFORE final hardware export and emits actionable fix hints for AI agents.

use aethercut_ir::{ProjectDocument, TICKS_PER_MS, TICKS_PER_SEC, Tick, TrackKind};
use aethercut_keyer::{AlphaBoundingBox, ChromaDiagMetrics};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LintSeverity {
    Error,
    Warning,
    Info,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct LintIssue {
    pub code: String,
    pub severity: LintSeverity,
    pub tick: Option<Tick>,
    pub clip_id: Option<String>,
    pub message: String,
    pub suggested_fix_tool: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct LintReport {
    pub passed: bool,
    pub error_count: usize,
    pub warning_count: usize,
    pub issues: Vec<LintIssue>,
}

#[derive(Debug, Clone, Default)]
pub struct LintContext {
    /// Optional chroma QA metrics measured on keyed presenter clips `(clip_id, metrics)`.
    pub chroma_metrics: Vec<(String, ChromaDiagMetrics)>,
    /// Optional peak audio dBFS measured from the audio mixer.
    pub audio_peak_dbfs: Option<f32>,
    /// Optional overlay bounding boxes `[min_x, min_y, max_x, max_y]` to check against presenter silhouettes.
    pub overlay_boxes: Vec<(String, [f32; 4])>,
    /// Maximum allowed static visual span in seconds before Visual-Pacing warning (default 18s).
    pub max_static_pacing_sec: Option<f64>,
    /// Whether unreviewed PII detections require human signoff before export.
    pub unresolved_pii_count: usize,
}

/// Run all deterministic lint checks on a `ProjectDocument` snapshot.
pub fn lint_project(doc: &ProjectDocument, ctx: &LintContext) -> LintReport {
    let mut issues = Vec::new();

    // 1. Offline / Missing Assets Check
    for (aid, asset) in &doc.assets {
        if !Path::new(&asset.path).exists() {
            issues.push(LintIssue {
                code: "ASSET_MISSING_ON_DISK".into(),
                severity: LintSeverity::Error,
                tick: None,
                clip_id: None,
                message: format!("Asset '{aid}' not found at '{}'", asset.path),
                suggested_fix_tool: Some("media.import".into()),
            });
        }
    }

    // 2. Timeline Gaps (Black Frames), Clip Overlaps & Orphaned Word Anchors
    let all_clip_ids: std::collections::HashSet<&str> = doc
        .tracks
        .iter()
        .flat_map(|t| t.clips.iter().map(|c| c.id.as_str()))
        .collect();

    let max_static_ticks =
        (ctx.max_static_pacing_sec.unwrap_or(18.0) * TICKS_PER_SEC as f64) as Tick;

    for track in &doc.tracks {
        if track.muted {
            continue;
        }
        let mut sorted = track.clips.clone();
        sorted.sort_by_key(|c| c.timeline_start);

        if matches!(track.kind, TrackKind::Video) && !sorted.is_empty() {
            // Check gaps >= 1 frame between consecutive clips on primary video tracks
            for pair in sorted.windows(2) {
                let gap = pair[1].timeline_start - pair[0].timeline_end();
                if gap > TICKS_PER_MS {
                    issues.push(LintIssue {
                        code: "TIMELINE_GAP".into(),
                        severity: LintSeverity::Warning,
                        tick: Some(pair[0].timeline_end()),
                        clip_id: Some(pair[1].id.clone()),
                        message: format!(
                            "Unintended gap of {} ms between '{}' and '{}' on track '{}'",
                            gap / TICKS_PER_MS,
                            pair[0].id,
                            pair[1].id,
                            track.id
                        ),
                        suggested_fix_tool: Some("project.apply_patch".into()),
                    });
                }
            }

            // Visual Pacing Check: warn on single unbroken static clip > 18s without FX/markers
            for clip in &sorted {
                if clip.duration > max_static_ticks {
                    issues.push(LintIssue {
                        code: "VISUAL_PACING_STATIC".into(),
                        severity: LintSeverity::Warning,
                        tick: Some(clip.timeline_start),
                        clip_id: Some(clip.id.clone()),
                        message: format!(
                            "Clip '{}' runs {:.1}s without a cut or visual impulse (> {:.0}s pacing threshold)",
                            clip.id,
                            aethercut_ir::ticks_to_seconds(clip.duration),
                            ctx.max_static_pacing_sec.unwrap_or(18.0)
                        ),
                        suggested_fix_tool: Some("timeline.add_smart_zoom".into()),
                    });
                }
            }
        }

        // Orphaned Word-Anchor check
        for clip in &sorted {
            if let Some(ref anchor) = clip.trigger_anchor {
                if !all_clip_ids.contains(anchor.clip_id.as_str()) {
                    issues.push(LintIssue {
                        code: "ORPHANED_ANCHOR".into(),
                        severity: LintSeverity::Error,
                        tick: Some(clip.timeline_start),
                        clip_id: Some(clip.id.clone()),
                        message: format!(
                            "Clip '{}' trigger_anchor references missing clip '{}' (word '{}')",
                            clip.id, anchor.clip_id, anchor.word_id
                        ),
                        suggested_fix_tool: Some("project.apply_patch".into()),
                    });
                }
            }
        }
    }

    // 3. Chroma Keying Quality & Presenter-Overlay Collision Checks
    for (clip_id, m) in &ctx.chroma_metrics {
        if m.bg_residual_alpha_pct > 0.5 {
            issues.push(LintIssue {
                code: "CHROMA_BG_NOISE".into(),
                severity: LintSeverity::Error,
                tick: None,
                clip_id: Some(clip_id.clone()),
                message: format!(
                    "Chroma background residual alpha is {:.2}% (> 0.50%)",
                    m.bg_residual_alpha_pct
                ),
                suggested_fix_tool: Some("fx.set_chroma_key".into()),
            });
        }
        if m.fg_core_hole_pct > 0.2 {
            issues.push(LintIssue {
                code: "CHROMA_CORE_HOLES".into(),
                severity: LintSeverity::Error,
                tick: None,
                clip_id: Some(clip_id.clone()),
                message: format!(
                    "Chroma foreground core has {:.2}% holes (> 0.20%)",
                    m.fg_core_hole_pct
                ),
                suggested_fix_tool: Some("fx.set_chroma_key".into()),
            });
        }
        if m.edge_spill_score > 0.18 {
            issues.push(LintIssue {
                code: "CHROMA_HIGH_SPILL".into(),
                severity: LintSeverity::Warning,
                tick: None,
                clip_id: Some(clip_id.clone()),
                message: format!("Elevated green/blue edge spill score ({:.3})", m.edge_spill_score),
                suggested_fix_tool: Some("fx.set_chroma_key".into()),
            });
        }

        // Check presenter silhouette collision against graphics overlays
        if m.alpha_bbox.valid {
            for (ov_id, ov_box) in &ctx.overlay_boxes {
                if boxes_overlap(m.alpha_bbox, *ov_box) {
                    issues.push(LintIssue {
                        code: "PRESENTER_OVERLAY_COLLISION".into(),
                        severity: LintSeverity::Warning,
                        tick: None,
                        clip_id: Some(clip_id.clone()),
                        message: format!(
                            "Keyed presenter '{}' overlaps with graphic overlay '{}'",
                            clip_id, ov_id
                        ),
                        suggested_fix_tool: Some("fx.set_presenter_layout".into()),
                    });
                }
            }
        }
    }

    // 4. Audio Clipping Check (> -0.5 dBFS / dBTP)
    if let Some(peak_db) = ctx.audio_peak_dbfs {
        if peak_db > -0.5 {
            issues.push(LintIssue {
                code: "AUDIO_CLIPPING".into(),
                severity: LintSeverity::Error,
                tick: None,
                clip_id: None,
                message: format!("Audio peak {:.2} dBFS exceeds -0.5 dBTP safety ceiling", peak_db),
                suggested_fix_tool: Some("audio.normalize_loudness".into()),
            });
        }
    }

    // 5. Mandatory Human Signoff Gate when PII was detected in screencasts
    if ctx.unresolved_pii_count > 0 {
        issues.push(LintIssue {
            code: "PII_HUMAN_SIGNOFF_REQUIRED".into(),
            severity: LintSeverity::Error,
            tick: None,
            clip_id: None,
            message: format!(
                "{} PII redaction region(s) require human signoff in Web-Inspector before export",
                ctx.unresolved_pii_count
            ),
            suggested_fix_tool: Some("review.get_human_comments".into()),
        });
    }

    let error_count = issues
        .iter()
        .filter(|i| i.severity == LintSeverity::Error)
        .count();
    let warning_count = issues
        .iter()
        .filter(|i| i.severity == LintSeverity::Warning)
        .count();

    LintReport {
        passed: error_count == 0,
        error_count,
        warning_count,
        issues,
    }
}

fn boxes_overlap(a: AlphaBoundingBox, b: [f32; 4]) -> bool {
    let x_overlap = a.min_x_norm < b[2] && a.max_x_norm > b[0];
    let y_overlap = a.min_y_norm < b[3] && a.max_y_norm > b[1];
    x_overlap && y_overlap
}

#[cfg(test)]
mod tests {
    use super::*;
    use aethercut_ir::{CanvasSpec, Clip, Track, WordAnchor};

    #[test]
    fn linter_detects_gaps_orphaned_anchors_chroma_errors_and_collisions() {
        let mut doc = ProjectDocument::new("LintTest", CanvasSpec::default());
        doc.tracks.push(Track {
            id: "v1".into(),
            name: "Main".into(),
            kind: TrackKind::Video,
            muted: false,
            locked: false,
            clips: vec![
                Clip {
                    id: "c1".into(),
                    asset_id: "a1".into(),
                    timeline_start: 0,
                    duration: 20 * TICKS_PER_SEC, // triggers VISUAL_PACING_STATIC
                    source_in: 0,
                    speed: Default::default(),
                    transform: Default::default(),
                    blend_mode: Default::default(),
                    fx_graph: Default::default(),
                    audio: Default::default(),
                    transition_in: None,
                    transition_out: None,
                    trigger_anchor: None,
                },
                Clip {
                    id: "c2".into(),
                    asset_id: "a1".into(),
                    timeline_start: 21 * TICKS_PER_SEC, // 1s gap -> triggers TIMELINE_GAP
                    duration: 2 * TICKS_PER_SEC,
                    source_in: 0,
                    speed: Default::default(),
                    transform: Default::default(),
                    blend_mode: Default::default(),
                    fx_graph: Default::default(),
                    audio: Default::default(),
                    transition_in: None,
                    transition_out: None,
                    trigger_anchor: Some(WordAnchor {
                        clip_id: "deleted_clip".into(), // triggers ORPHANED_ANCHOR
                        word_id: "w_99".into(),
                        offset_ticks: 0,
                    }),
                },
            ],
        });

        let ctx = LintContext {
            chroma_metrics: vec![(
                "c1".into(),
                ChromaDiagMetrics {
                    bg_residual_alpha_pct: 1.2,
                    fg_core_hole_pct: 0.0,
                    edge_spill_score: 0.05,
                    fg_coverage_pct: 30.0,
                    alpha_bbox: AlphaBoundingBox {
                        min_x_norm: 0.5,
                        max_x_norm: 0.9,
                        min_y_norm: 0.3,
                        max_y_norm: 0.95,
                        valid: true,
                    },
                    suggested_adjustments: vec![],
                },
            )],
            audio_peak_dbfs: Some(-0.1),
            overlay_boxes: vec![("code_box".into(), [0.4, 0.2, 0.7, 0.6])],
            max_static_pacing_sec: Some(18.0),
            unresolved_pii_count: 0,
        };

        let report = lint_project(&doc, &ctx);
        assert!(!report.passed);
        let codes: Vec<&str> = report.issues.iter().map(|i| i.code.as_str()).collect();
        assert!(codes.contains(&"TIMELINE_GAP"));
        assert!(codes.contains(&"VISUAL_PACING_STATIC"));
        assert!(codes.contains(&"ORPHANED_ANCHOR"));
        assert!(codes.contains(&"CHROMA_BG_NOISE"));
        assert!(codes.contains(&"PRESENTER_OVERLAY_COLLISION"));
        assert!(codes.contains(&"AUDIO_CLIPPING"));
    }
}
