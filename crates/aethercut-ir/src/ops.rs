//! Transactional IR mutations with structured agent-actionable errors.

use crate::dag::{DagError, EffectDag};
use crate::schema::{
    AssetRecord, AudioBusId, AudioBusSettings, BlendMode, BrandKit, Clip, ClipAudioSpec, Marker,
    MasterBusDsp, ProjectDocument, SidechainDuckConfig, Track, TrackKind, Transform2D,
    TransitionSpec,
};
use crate::time::Tick;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum IrError {
    #[error("revision conflict: expected {expected}, current is {actual}")]
    RevisionConflict { expected: u64, actual: u64 },
    #[error("duplicate id '{id}' in {scope}")]
    DuplicateId { scope: &'static str, id: String },
    #[error("not found: {scope} '{id}'")]
    NotFound { scope: &'static str, id: String },
    #[error("invalid range or duration: {0}")]
    InvalidRange(String),
    #[error("invalid effect DAG: {0}")]
    InvalidDag(#[from] DagError),
    #[error("track '{0}' is locked")]
    TrackLocked(String),
    #[error("branch '{0}' not found")]
    BranchNotFound(String),
    #[error("nothing to undo")]
    NothingToUndo,
    #[error("nothing to redo")]
    NothingToRedo,
    #[error("persistence I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("serialization error: {0}")]
    Serde(#[from] serde_json::Error),
}

impl IrError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::RevisionConflict { .. } => "ERR_REVISION_CONFLICT",
            Self::DuplicateId { .. } => "ERR_DUPLICATE_ID",
            Self::NotFound { .. } => "ERR_NOT_FOUND",
            Self::InvalidRange(_) => "ERR_INVALID_RANGE",
            Self::InvalidDag(_) => "ERR_INVALID_DAG",
            Self::TrackLocked(_) => "ERR_TRACK_LOCKED",
            Self::BranchNotFound(_) => "ERR_BRANCH_NOT_FOUND",
            Self::NothingToUndo => "ERR_NOTHING_TO_UNDO",
            Self::NothingToRedo => "ERR_NOTHING_TO_REDO",
            Self::Io(_) => "ERR_IO",
            Self::Serde(_) => "ERR_SERDE",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum IrOp {
    UpsertAsset {
        asset: AssetRecord,
    },
    AddTrack {
        id: String,
        name: String,
        kind: TrackKind,
    },
    RemoveTrack {
        track_id: String,
    },
    PlaceClip {
        track_id: String,
        clip: Box<Clip>,
    },
    RemoveClip {
        clip_id: String,
    },
    MoveClip {
        clip_id: String,
        target_track_id: Option<String>,
        new_timeline_start: Tick,
    },
    SetTrackMuted {
        track_id: String,
        muted: bool,
    },
    TrimClip {
        clip_id: String,
        new_timeline_start: Option<Tick>,
        new_duration: Option<Tick>,
        new_source_in: Option<Tick>,
    },
    SplitClip {
        clip_id: String,
        split_at_tick: Tick,
        right_clip_id: String,
    },
    RippleDelete {
        track_id: String,
        range_start: Tick,
        range_end: Tick,
    },
    ApplyJCut {
        clip_id: String,
        pre_roll_ticks: Tick,
    },
    ApplyLCut {
        clip_id: String,
        tail_ticks: Tick,
    },
    SetClipTransform {
        clip_id: String,
        transform: Transform2D,
    },
    SetClipEffectDag {
        clip_id: String,
        fx_graph: EffectDag,
    },
    SetTransitionIn {
        clip_id: String,
        transition: Option<TransitionSpec>,
    },
    SetTransitionOut {
        clip_id: String,
        transition: Option<TransitionSpec>,
    },
    SetClipBlendMode {
        clip_id: String,
        blend_mode: BlendMode,
    },
    SetClipAudio {
        clip_id: String,
        audio: ClipAudioSpec,
    },
    SetAudioBus {
        bus: AudioBusId,
        gain_db: f32,
        muted: bool,
    },
    SetAudioBusDucking {
        bus: AudioBusId,
        sidechain_duck: Option<SidechainDuckConfig>,
    },
    SetMasterAudioDsp {
        master_audio: Box<MasterBusDsp>,
    },
    SetBrandKit {
        brand_kit: BrandKit,
    },
    AddMarker {
        marker: Marker,
    },
    RenameProject {
        name: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct IrTransaction {
    pub base_revision_id: u64,
    pub reason: String,
    pub ops: Vec<IrOp>,
}

/// Apply a single validated operation to a mutable `ProjectDocument`.
pub fn apply_op(doc: &mut ProjectDocument, op: IrOp) -> Result<(), IrError> {
    match op {
        IrOp::UpsertAsset { asset } => {
            if asset.duration_ticks < 0 {
                return Err(IrError::InvalidRange("asset duration must be >= 0".into()));
            }
            doc.assets.insert(asset.id.clone(), asset);
            Ok(())
        }
        IrOp::AddTrack { id, name, kind } => {
            if doc.tracks.iter().any(|t| t.id == id) {
                return Err(IrError::DuplicateId { scope: "track", id });
            }
            doc.tracks.push(Track {
                id,
                name,
                kind,
                muted: false,
                locked: false,
                clips: Vec::new(),
            });
            Ok(())
        }
        IrOp::RemoveTrack { track_id } => {
            let pos = doc
                .tracks
                .iter()
                .position(|t| t.id == track_id)
                .ok_or_else(|| IrError::NotFound {
                    scope: "track",
                    id: track_id.clone(),
                })?;
            if doc.tracks[pos].locked {
                return Err(IrError::TrackLocked(track_id));
            }
            doc.tracks.remove(pos);
            Ok(())
        }
        IrOp::PlaceClip { track_id, clip } => {
            if clip.duration <= 0 {
                return Err(IrError::InvalidRange("clip duration must be > 0".into()));
            }
            if clip.timeline_start < 0 || clip.source_in < 0 {
                return Err(IrError::InvalidRange(
                    "timeline_start and source_in must be >= 0".into(),
                ));
            }
            if !doc.assets.contains_key(&clip.asset_id) {
                return Err(IrError::NotFound {
                    scope: "asset",
                    id: clip.asset_id.clone(),
                });
            }
            clip.fx_graph.topological_order()?;
            if doc
                .tracks
                .iter()
                .flat_map(|t| t.clips.iter())
                .any(|c| c.id == clip.id)
            {
                return Err(IrError::DuplicateId {
                    scope: "clip",
                    id: clip.id.clone(),
                });
            }
            let track = doc
                .tracks
                .iter_mut()
                .find(|t| t.id == track_id)
                .ok_or_else(|| IrError::NotFound {
                    scope: "track",
                    id: track_id.clone(),
                })?;
            if track.locked {
                return Err(IrError::TrackLocked(track_id));
            }
            track.clips.push(*clip);
            track.clips.sort_by_key(|c| c.timeline_start);
            Ok(())
        }
        IrOp::RemoveClip { clip_id } => {
            for track in &mut doc.tracks {
                if let Some(idx) = track.clips.iter().position(|c| c.id == clip_id) {
                    if track.locked {
                        return Err(IrError::TrackLocked(track.id.clone()));
                    }
                    track.clips.remove(idx);
                    return Ok(());
                }
            }
            Err(IrError::NotFound {
                scope: "clip",
                id: clip_id,
            })
        }
        IrOp::MoveClip {
            clip_id,
            target_track_id,
            new_timeline_start,
        } => {
            if new_timeline_start < 0 {
                return Err(IrError::InvalidRange(
                    "new_timeline_start must be >= 0".into(),
                ));
            }
            let mut found: Option<(usize, usize)> = None;
            for (ti, track) in doc.tracks.iter().enumerate() {
                if let Some(ci) = track.clips.iter().position(|c| c.id == clip_id) {
                    found = Some((ti, ci));
                    break;
                }
            }
            let (src_ti, src_ci) = found.ok_or_else(|| IrError::NotFound {
                scope: "clip",
                id: clip_id.clone(),
            })?;
            if doc.tracks[src_ti].locked {
                return Err(IrError::TrackLocked(doc.tracks[src_ti].id.clone()));
            }
            let dst_ti = match target_track_id {
                Some(ref tid) if tid != &doc.tracks[src_ti].id => {
                    let idx = doc
                        .tracks
                        .iter()
                        .position(|t| &t.id == tid)
                        .ok_or_else(|| IrError::NotFound {
                            scope: "track",
                            id: tid.clone(),
                        })?;
                    if doc.tracks[idx].locked {
                        return Err(IrError::TrackLocked(tid.clone()));
                    }
                    let src_is_audio = matches!(doc.tracks[src_ti].kind, TrackKind::Audio);
                    let dst_is_audio = matches!(doc.tracks[idx].kind, TrackKind::Audio);
                    if src_is_audio != dst_is_audio {
                        return Err(IrError::InvalidRange(
                            "cannot move clip between audio and video tracks".into(),
                        ));
                    }
                    idx
                }
                _ => src_ti,
            };

            if dst_ti == src_ti {
                doc.tracks[src_ti].clips[src_ci].timeline_start = new_timeline_start;
                doc.tracks[src_ti].clips.sort_by_key(|c| c.timeline_start);
            } else {
                let mut clip = doc.tracks[src_ti].clips.remove(src_ci);
                clip.timeline_start = new_timeline_start;
                doc.tracks[dst_ti].clips.push(clip);
                doc.tracks[dst_ti].clips.sort_by_key(|c| c.timeline_start);
            }
            Ok(())
        }
        IrOp::SetTrackMuted { track_id, muted } => {
            let track = doc
                .tracks
                .iter_mut()
                .find(|t| t.id == track_id)
                .ok_or_else(|| IrError::NotFound {
                    scope: "track",
                    id: track_id.clone(),
                })?;
            track.muted = muted;
            Ok(())
        }
        IrOp::TrimClip {
            clip_id,
            new_timeline_start,
            new_duration,
            new_source_in,
        } => {
            let mut target_track_idx: Option<usize> = None;
            for (ti, track) in doc.tracks.iter_mut().enumerate() {
                if let Some(clip) = track.clips.iter_mut().find(|c| c.id == clip_id) {
                    if track.locked {
                        return Err(IrError::TrackLocked(track.id.clone()));
                    }
                    if let Some(s) = new_timeline_start {
                        if s < 0 {
                            return Err(IrError::InvalidRange(
                                "timeline_start must be >= 0".into(),
                            ));
                        }
                        clip.timeline_start = s;
                    }
                    if let Some(d) = new_duration {
                        if d <= 0 {
                            return Err(IrError::InvalidRange("duration must be > 0".into()));
                        }
                        clip.duration = d;
                    }
                    if let Some(si) = new_source_in {
                        if si < 0 {
                            return Err(IrError::InvalidRange("source_in must be >= 0".into()));
                        }
                        clip.source_in = si;
                    }
                    target_track_idx = Some(ti);
                    break;
                }
            }
            let Some(ti) = target_track_idx else {
                return Err(IrError::NotFound {
                    scope: "clip",
                    id: clip_id,
                });
            };
            doc.tracks[ti].clips.sort_by_key(|c| c.timeline_start);
            Ok(())
        }
        IrOp::SplitClip {
            clip_id,
            split_at_tick,
            right_clip_id,
        } => {
            if doc
                .tracks
                .iter()
                .flat_map(|t| t.clips.iter())
                .any(|c| c.id == right_clip_id)
            {
                return Err(IrError::DuplicateId {
                    scope: "clip",
                    id: right_clip_id,
                });
            }
            for track in &mut doc.tracks {
                if let Some(idx) = track.clips.iter().position(|c| c.id == clip_id) {
                    if track.locked {
                        return Err(IrError::TrackLocked(track.id.clone()));
                    }
                    let left = &mut track.clips[idx];
                    if split_at_tick <= left.timeline_start || split_at_tick >= left.timeline_end()
                    {
                        return Err(IrError::InvalidRange(format!(
                            "split_at_tick {split_at_tick} is outside clip [{}, {}]",
                            left.timeline_start,
                            left.timeline_end()
                        )));
                    }
                    let left_dur = split_at_tick - left.timeline_start;
                    let right_dur = left.duration - left_dur;
                    let mut right = left.clone();
                    right.id = right_clip_id;
                    right.timeline_start = split_at_tick;
                    right.duration = right_dur;
                    right.source_in = left.source_in + left_dur;
                    right.transition_in = None;
                    left.duration = left_dur;
                    left.transition_out = None;
                    track.clips.insert(idx + 1, right);
                    return Ok(());
                }
            }
            Err(IrError::NotFound {
                scope: "clip",
                id: clip_id,
            })
        }
        IrOp::RippleDelete {
            track_id,
            range_start,
            range_end,
        } => {
            if range_end <= range_start || range_start < 0 {
                return Err(IrError::InvalidRange(
                    "ripple_delete requires 0 <= range_start < range_end".into(),
                ));
            }
            let delta = range_end - range_start;
            let mut existing_ids: std::collections::HashSet<String> = doc
                .tracks
                .iter()
                .flat_map(|t| t.clips.iter().map(|c| c.id.clone()))
                .collect();
            let track = doc
                .tracks
                .iter_mut()
                .find(|t| t.id == track_id)
                .ok_or_else(|| IrError::NotFound {
                    scope: "track",
                    id: track_id.clone(),
                })?;
            if track.locked {
                return Err(IrError::TrackLocked(track_id));
            }
            let mut next_clips = Vec::with_capacity(track.clips.len());
            for mut clip in track.clips.drain(..) {
                let c_start = clip.timeline_start;
                let c_end = clip.timeline_end();
                if c_end <= range_start {
                    next_clips.push(clip);
                } else if c_start >= range_end {
                    clip.timeline_start -= delta;
                    next_clips.push(clip);
                } else if c_start >= range_start && c_end <= range_end {
                    // Fully inside deleted interval -> drop
                } else if c_start < range_start && c_end > range_end {
                    // Split around deleted middle with globally unique right-side clip ID
                    let left_dur = range_start - c_start;
                    let right_dur = c_end - range_end;
                    let mut right = clip.clone();
                    let mut candidate = format!("{}_r", clip.id);
                    let mut suffix = 2u32;
                    while !existing_ids.insert(candidate.clone()) {
                        candidate = format!("{}_r{}", clip.id, suffix);
                        suffix += 1;
                    }
                    right.id = candidate;
                    right.timeline_start = range_start;
                    right.duration = right_dur;
                    right.source_in = clip.source_in + (range_end - c_start);
                    clip.duration = left_dur;
                    next_clips.push(clip);
                    next_clips.push(right);
                } else if c_start < range_start {
                    // Trim right end
                    clip.duration = range_start - c_start;
                    next_clips.push(clip);
                } else {
                    // Trim left start and shift
                    let trim = range_end - c_start;
                    clip.source_in += trim;
                    clip.duration -= trim;
                    clip.timeline_start = range_start;
                    next_clips.push(clip);
                }
            }
            track.clips = next_clips;
            track.clips.sort_by_key(|c| c.timeline_start);
            Ok(())
        }
        IrOp::ApplyJCut {
            clip_id,
            pre_roll_ticks,
        } => {
            if pre_roll_ticks < 0 {
                return Err(IrError::InvalidRange(
                    "pre_roll_ticks must be >= 0 (positive magnitude)".into(),
                ));
            }
            let (locked, track_id, clip) = find_clip_mut(doc, &clip_id)?;
            if locked {
                return Err(IrError::TrackLocked(track_id));
            }
            if clip.source_in < pre_roll_ticks || clip.timeline_start < pre_roll_ticks {
                return Err(IrError::InvalidRange(
                    "insufficient media/timeline head handle for J-cut pre-roll".into(),
                ));
            }
            clip.audio.audio_in_offset_ticks = -pre_roll_ticks;
            Ok(())
        }
        IrOp::ApplyLCut {
            clip_id,
            tail_ticks,
        } => {
            if tail_ticks < 0 {
                return Err(IrError::InvalidRange("tail_ticks must be >= 0".into()));
            }
            let (locked, track_id, clip) = find_clip_mut(doc, &clip_id)?;
            if locked {
                return Err(IrError::TrackLocked(track_id));
            }
            clip.audio.audio_out_offset_ticks = tail_ticks;
            Ok(())
        }
        IrOp::SetClipTransform { clip_id, transform } => {
            let (locked, track_id, clip) = find_clip_mut(doc, &clip_id)?;
            if locked {
                return Err(IrError::TrackLocked(track_id));
            }
            clip.transform = transform;
            Ok(())
        }
        IrOp::SetClipEffectDag { clip_id, fx_graph } => {
            fx_graph.topological_order()?;
            let (locked, track_id, clip) = find_clip_mut(doc, &clip_id)?;
            if locked {
                return Err(IrError::TrackLocked(track_id));
            }
            clip.fx_graph = fx_graph;
            Ok(())
        }
        IrOp::SetTransitionIn {
            clip_id,
            transition,
        } => {
            if let Some(ref tr) = transition
                && tr.duration_ticks <= 0 {
                    return Err(IrError::InvalidRange(
                        "transition duration must be > 0".into(),
                    ));
                }
            let (locked, track_id, clip) = find_clip_mut(doc, &clip_id)?;
            if locked {
                return Err(IrError::TrackLocked(track_id));
            }
            clip.transition_in = transition;
            Ok(())
        }
        IrOp::SetTransitionOut {
            clip_id,
            transition,
        } => {
            if let Some(ref tr) = transition
                && tr.duration_ticks <= 0 {
                    return Err(IrError::InvalidRange(
                        "transition duration must be > 0".into(),
                    ));
                }
            let (locked, track_id, clip) = find_clip_mut(doc, &clip_id)?;
            if locked {
                return Err(IrError::TrackLocked(track_id));
            }
            clip.transition_out = transition;
            Ok(())
        }
        IrOp::SetClipBlendMode {
            clip_id,
            blend_mode,
        } => {
            let (locked, track_id, clip) = find_clip_mut(doc, &clip_id)?;
            if locked {
                return Err(IrError::TrackLocked(track_id));
            }
            clip.blend_mode = blend_mode;
            Ok(())
        }
        IrOp::SetClipAudio { clip_id, audio } => {
            if audio.fade_in_ticks < 0 || audio.fade_out_ticks < 0 {
                return Err(IrError::InvalidRange(
                    "audio fade durations must be >= 0".into(),
                ));
            }
            let (locked, track_id, clip) = find_clip_mut(doc, &clip_id)?;
            if locked {
                return Err(IrError::TrackLocked(track_id));
            }
            clip.audio = audio;
            Ok(())
        }
        IrOp::SetAudioBus {
            bus,
            gain_db,
            muted,
        } => {
            if !gain_db.is_finite() || !(-60.0..=24.0).contains(&gain_db) {
                return Err(IrError::InvalidRange(
                    "bus gain_db must be finite within [-60.0, 24.0]".into(),
                ));
            }
            let entry = doc.audio_buses.entry(bus).or_insert(AudioBusSettings {
                gain_db: 0.0,
                muted: false,
                voice_enhance: None,
                sidechain_duck: None,
            });
            entry.gain_db = gain_db;
            entry.muted = muted;
            Ok(())
        }
        IrOp::SetAudioBusDucking {
            bus,
            sidechain_duck,
        } => {
            if let Some(ref cfg) = sidechain_duck
                && (!cfg.depth_db.is_finite() || !(-36.0..=0.0).contains(&cfg.depth_db)) {
                    return Err(IrError::InvalidRange(
                        "sidechain depth_db must be finite within [-36.0, 0.0]".into(),
                    ));
                }
            let entry = doc.audio_buses.entry(bus).or_default();
            entry.sidechain_duck = sidechain_duck;
            Ok(())
        }
        IrOp::SetMasterAudioDsp { master_audio } => {
            let m = *master_audio;
            if !m.target_lufs.is_finite() || !(-30.0..=-6.0).contains(&m.target_lufs) {
                return Err(IrError::InvalidRange(
                    "master target_lufs must be finite within [-30.0, -6.0]".into(),
                ));
            }
            if !m.ceiling_dbtp.is_finite() || !(-6.0..=-0.1).contains(&m.ceiling_dbtp) {
                return Err(IrError::InvalidRange(
                    "master ceiling_dbtp must be finite within [-6.0, -0.1]".into(),
                ));
            }
            if !m.stereo_width.is_finite() || !(0.0..=2.0).contains(&m.stereo_width) {
                return Err(IrError::InvalidRange(
                    "master stereo_width must be finite within [0.0, 2.0]".into(),
                ));
            }
            if m.eq_bands.len() > 12 {
                return Err(IrError::InvalidRange(
                    "master eq_bands cannot exceed 12 bands".into(),
                ));
            }
            for b in &m.eq_bands {
                if !b.freq_hz.is_finite()
                    || !(20.0..=20_000.0).contains(&b.freq_hz)
                    || !b.gain_db.is_finite()
                    || !(-18.0..=18.0).contains(&b.gain_db)
                    || !b.q.is_finite()
                    || !(0.2..=20.0).contains(&b.q)
                {
                    return Err(IrError::InvalidRange(
                        "invalid master eq band parameters".into(),
                    ));
                }
            }
            doc.master_audio = m;
            Ok(())
        }
        IrOp::SetBrandKit { brand_kit } => {
            doc.brand_kit = brand_kit;
            Ok(())
        }
        IrOp::AddMarker { marker } => {
            if marker.tick < 0 {
                return Err(IrError::InvalidRange("marker tick must be >= 0".into()));
            }
            if doc.markers.iter().any(|m| m.id == marker.id) {
                return Err(IrError::DuplicateId {
                    scope: "marker",
                    id: marker.id,
                });
            }
            doc.markers.push(marker);
            doc.markers.sort_by_key(|m| m.tick);
            Ok(())
        }
        IrOp::RenameProject { name } => {
            let trimmed = name.trim();
            if trimmed.is_empty() {
                return Err(IrError::InvalidRange(
                    "project name cannot be empty".into(),
                ));
            }
            doc.name = trimmed.to_string();
            Ok(())
        }
    }
}

fn find_clip_mut<'a>(
    doc: &'a mut ProjectDocument,
    clip_id: &str,
) -> Result<(bool, String, &'a mut Clip), IrError> {
    for track in &mut doc.tracks {
        let locked = track.locked;
        let track_id = track.id.clone();
        if let Some(clip) = track.clips.iter_mut().find(|c| c.id == clip_id) {
            return Ok((locked, track_id, clip));
        }
    }
    Err(IrError::NotFound {
        scope: "clip",
        id: clip_id.to_string(),
    })
}
