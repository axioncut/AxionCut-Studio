//! Optimistic Concurrency Control (OCC), Immutable CoW Snapshots, Undo-Tree & Branching.

use crate::ops::{IrError, IrTransaction, apply_op};
use crate::schema::ProjectDocument;
use indexmap::IndexMap;
use std::sync::Arc;

#[derive(Debug, Clone)]
pub struct HistoryNode {
    pub id: u64,
    pub parent: Option<u64>,
    pub children: Vec<u64>,
    pub reason: String,
    pub doc: Arc<ProjectDocument>,
}

/// Thread-local/Mutex-guarded store managing an active project with full undo-tree & A/B branches.
#[derive(Debug, Clone)]
pub struct IrStore {
    nodes: IndexMap<u64, HistoryNode>,
    branches: IndexMap<String, u64>,
    active_branch: String,
    next_revision: u64,
}

impl IrStore {
    pub fn new(initial: ProjectDocument) -> Self {
        let rev = initial.revision_id;
        let root = HistoryNode {
            id: rev,
            parent: None,
            children: Vec::new(),
            reason: "initial".into(),
            doc: Arc::new(initial),
        };
        let mut nodes = IndexMap::new();
        nodes.insert(rev, root);
        let mut branches = IndexMap::new();
        branches.insert("main".into(), rev);
        Self {
            nodes,
            branches,
            active_branch: "main".into(),
            next_revision: rev + 1,
        }
    }

    pub fn active_branch(&self) -> &str {
        &self.active_branch
    }

    pub fn head_id(&self) -> u64 {
        self.branches[&self.active_branch]
    }

    /// Cheap immutable Copy-on-Write snapshot for background render/export jobs.
    pub fn snapshot_cow(&self) -> Arc<ProjectDocument> {
        Arc::clone(&self.nodes[&self.head_id()].doc)
    }

    /// Validate a transaction without mutating store state.
    pub fn dry_run(&self, tx: &IrTransaction) -> Result<ProjectDocument, IrError> {
        let current = self.snapshot_cow();
        if tx.base_revision_id != current.revision_id {
            return Err(IrError::RevisionConflict {
                expected: tx.base_revision_id,
                actual: current.revision_id,
            });
        }
        let mut draft = (*current).clone();
        for op in tx.ops.clone() {
            apply_op(&mut draft, op)?;
        }
        draft.revision_id = self.next_revision;
        Ok(draft)
    }

    /// Atomically validate and commit a transaction under OCC (`base_revision_id`).
    pub fn apply_transaction(&mut self, tx: IrTransaction) -> Result<Arc<ProjectDocument>, IrError> {
        let draft = self.dry_run(&tx)?;
        let parent_id = self.head_id();
        let new_id = draft.revision_id;
        self.next_revision = new_id + 1;

        let arc_doc = Arc::new(draft);
        self.nodes.insert(
            new_id,
            HistoryNode {
                id: new_id,
                parent: Some(parent_id),
                children: Vec::new(),
                reason: tx.reason,
                doc: Arc::clone(&arc_doc),
            },
        );
        if let Some(parent) = self.nodes.get_mut(&parent_id) {
            parent.children.push(new_id);
        }
        self.branches.insert(self.active_branch.clone(), new_id);
        Ok(arc_doc)
    }

    pub fn undo(&mut self) -> Result<Arc<ProjectDocument>, IrError> {
        let head = self.head_id();
        let parent = self.nodes[&head].parent.ok_or(IrError::NothingToUndo)?;
        self.branches.insert(self.active_branch.clone(), parent);
        Ok(self.snapshot_cow())
    }

    pub fn redo(&mut self) -> Result<Arc<ProjectDocument>, IrError> {
        let head = self.head_id();
        let child = *self.nodes[&head]
            .children
            .last()
            .ok_or(IrError::NothingToRedo)?;
        self.branches.insert(self.active_branch.clone(), child);
        Ok(self.snapshot_cow())
    }

    /// Create a named branch (for A/B edit variants) pointing at current HEAD.
    pub fn create_branch(&mut self, name: impl Into<String>) -> Result<(), IrError> {
        let name = name.into();
        if self.branches.contains_key(&name) {
            return Err(IrError::DuplicateId {
                scope: "branch",
                id: name,
            });
        }
        let head = self.head_id();
        self.branches.insert(name, head);
        Ok(())
    }

    pub fn checkout_branch(&mut self, name: &str) -> Result<Arc<ProjectDocument>, IrError> {
        if !self.branches.contains_key(name) {
            return Err(IrError::BranchNotFound(name.to_string()));
        }
        self.active_branch = name.to_string();
        Ok(self.snapshot_cow())
    }

    pub fn list_branches(&self) -> Vec<(String, u64)> {
        self.branches.iter().map(|(k, v)| (k.clone(), *v)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ops::IrOp;
    use crate::schema::{AssetKind, AssetRecord, CanvasSpec, Clip, ColorBranch, TrackKind};
    use crate::time::TICKS_PER_SEC;

    #[test]
    fn occ_conflict_and_undo_branching_work() {
        let doc = ProjectDocument::new("Test", CanvasSpec::default());
        let mut store = IrStore::new(doc);

        let rev1 = store
            .apply_transaction(IrTransaction {
                base_revision_id: 0,
                reason: "add track and asset".into(),
                ops: vec![
                    IrOp::AddTrack {
                        id: "v1".into(),
                        name: "Main Video".into(),
                        kind: TrackKind::Video,
                    },
                    IrOp::UpsertAsset {
                        asset: AssetRecord {
                            id: "a1".into(),
                            path: "clip.mp4".into(),
                            sha256: "deadbeef".into(),
                            kind: AssetKind::Video,
                            color_branch: ColorBranch::Camera,
                            duration_ticks: 10 * TICKS_PER_SEC,
                            width: Some(1920),
                            height: Some(1080),
                            fps: None,
                            is_vfr: false,
                            audio_sample_rate: Some(48_000),
                            audio_channels: Some(2),
                        },
                    },
                ],
            })
            .unwrap();
        assert_eq!(rev1.revision_id, 1);

        // Stale base_revision_id must fail with OCC conflict
        let conflict = store.apply_transaction(IrTransaction {
            base_revision_id: 0,
            reason: "stale write".into(),
            ops: vec![],
        });
        assert!(matches!(conflict, Err(IrError::RevisionConflict { expected: 0, actual: 1 })));

        // Branch for A/B comparison
        store.create_branch("variant_b").unwrap();
        store.checkout_branch("variant_b").unwrap();
        let rev2 = store
            .apply_transaction(IrTransaction {
                base_revision_id: 1,
                reason: "place clip on variant_b".into(),
                ops: vec![IrOp::PlaceClip {
                    track_id: "v1".into(),
                    clip: Box::new(Clip {
                        id: "c1".into(),
                        asset_id: "a1".into(),
                        timeline_start: TICKS_PER_SEC,
                        duration: 4 * TICKS_PER_SEC,
                        source_in: TICKS_PER_SEC,
                        speed: Default::default(),
                        transform: Default::default(),
                        blend_mode: Default::default(),
                        fx_graph: Default::default(),
                        audio: Default::default(),
                        transition_in: None,
                        transition_out: None,
                        trigger_anchor: None,
                    }),
                }],
            })
            .unwrap();
        assert_eq!(rev2.tracks[0].clips.len(), 1);

        // Undo and Redo
        let undone = store.undo().unwrap();
        assert_eq!(undone.tracks[0].clips.len(), 0);
        let redone = store.redo().unwrap();
        assert_eq!(redone.tracks[0].clips.len(), 1);

        // Main branch still untouched
        let main_doc = store.checkout_branch("main").unwrap();
        assert_eq!(main_doc.tracks[0].clips.len(), 0);
    }

    #[test]
    fn move_clip_across_tracks_and_track_mute_work() {
        let doc = ProjectDocument::new("MoveTest", CanvasSpec::default());
        let mut store = IrStore::new(doc);

        store
            .apply_transaction(IrTransaction {
                base_revision_id: 0,
                reason: "setup".into(),
                ops: vec![
                    IrOp::AddTrack {
                        id: "v1".into(),
                        name: "V1".into(),
                        kind: TrackKind::Video,
                    },
                    IrOp::AddTrack {
                        id: "v2".into(),
                        name: "V2".into(),
                        kind: TrackKind::Video,
                    },
                    IrOp::AddTrack {
                        id: "a1".into(),
                        name: "A1".into(),
                        kind: TrackKind::Audio,
                    },
                    IrOp::UpsertAsset {
                        asset: AssetRecord {
                            id: "a1".into(),
                            path: "clip.mp4".into(),
                            sha256: "abc123".into(),
                            kind: AssetKind::Video,
                            color_branch: ColorBranch::Camera,
                            duration_ticks: 10 * TICKS_PER_SEC,
                            width: Some(1920),
                            height: Some(1080),
                            fps: None,
                            is_vfr: false,
                            audio_sample_rate: None,
                            audio_channels: None,
                        },
                    },
                    IrOp::PlaceClip {
                        track_id: "v1".into(),
                        clip: Box::new(Clip {
                            id: "c1".into(),
                            asset_id: "a1".into(),
                            timeline_start: 0,
                            duration: 2 * TICKS_PER_SEC,
                            source_in: 0,
                            speed: Default::default(),
                            transform: Default::default(),
                            blend_mode: Default::default(),
                            fx_graph: Default::default(),
                            audio: Default::default(),
                            transition_in: None,
                            transition_out: None,
                            trigger_anchor: None,
                        }),
                    },
                ],
            })
            .unwrap();

        // Cross-track move V1 -> V2 and mute V1
        let rev2 = store
            .apply_transaction(IrTransaction {
                base_revision_id: 1,
                reason: "move and mute".into(),
                ops: vec![
                    IrOp::MoveClip {
                        clip_id: "c1".into(),
                        target_track_id: Some("v2".into()),
                        new_timeline_start: 3 * TICKS_PER_SEC,
                    },
                    IrOp::SetTrackMuted {
                        track_id: "v1".into(),
                        muted: true,
                    },
                ],
            })
            .unwrap();
        assert!(rev2.tracks[0].muted);
        assert_eq!(rev2.tracks[0].clips.len(), 0);
        assert_eq!(rev2.tracks[1].clips.len(), 1);
        assert_eq!(rev2.tracks[1].clips[0].timeline_start, 3 * TICKS_PER_SEC);

        // Moving video clip onto audio track must be rejected
        let bad = store.apply_transaction(IrTransaction {
            base_revision_id: 2,
            reason: "bad cross-kind move".into(),
            ops: vec![IrOp::MoveClip {
                clip_id: "c1".into(),
                target_track_id: Some("a1".into()),
                new_timeline_start: 0,
            }],
        });
        assert!(matches!(bad, Err(IrError::InvalidRange(_))));

        // Undo reverts both move and mute atomically
        let undone = store.undo().unwrap();
        assert!(!undone.tracks[0].muted);
        assert_eq!(undone.tracks[0].clips.len(), 1);
        assert_eq!(undone.tracks[1].clips.len(), 0);
    }

    #[test]
    fn blend_mode_audio_bus_and_transitions_are_undoable() {
        use crate::anim::Animatable;
        use crate::schema::{AudioBusId, BlendMode, ClipAudioSpec, TransitionKind, TransitionSpec};
        use crate::time::TICKS_PER_MS;

        let doc = ProjectDocument::new("StudioV4IrTest", CanvasSpec::default());
        let mut store = IrStore::new(doc);

        store
            .apply_transaction(IrTransaction {
                base_revision_id: 0,
                reason: "setup".into(),
                ops: vec![
                    IrOp::AddTrack {
                        id: "v1".into(),
                        name: "V1".into(),
                        kind: TrackKind::Video,
                    },
                    IrOp::UpsertAsset {
                        asset: AssetRecord {
                            id: "a1".into(),
                            path: "clip.mp4".into(),
                            sha256: "v4hash".into(),
                            kind: AssetKind::Video,
                            color_branch: ColorBranch::Camera,
                            duration_ticks: 10 * TICKS_PER_SEC,
                            width: Some(1920),
                            height: Some(1080),
                            fps: None,
                            is_vfr: false,
                            audio_sample_rate: Some(48_000),
                            audio_channels: Some(2),
                        },
                    },
                    IrOp::PlaceClip {
                        track_id: "v1".into(),
                        clip: Box::new(Clip {
                            id: "c1".into(),
                            asset_id: "a1".into(),
                            timeline_start: 0,
                            duration: 5 * TICKS_PER_SEC,
                            source_in: 0,
                            speed: Default::default(),
                            transform: Default::default(),
                            blend_mode: BlendMode::Normal,
                            fx_graph: Default::default(),
                            audio: ClipAudioSpec::default(),
                            transition_in: None,
                            transition_out: None,
                            trigger_anchor: None,
                        }),
                    },
                ],
            })
            .unwrap();

        let custom_audio = ClipAudioSpec {
            bus: AudioBusId::Music,
            gain_db: Animatable::Static(-4.5),
            fade_in_ticks: 500 * TICKS_PER_MS,
            ..Default::default()
        };

        let rev2 = store
            .apply_transaction(IrTransaction {
                base_revision_id: 1,
                reason: "apply blend, transition & audio bus".into(),
                ops: vec![
                    IrOp::SetClipBlendMode {
                        clip_id: "c1".into(),
                        blend_mode: BlendMode::Screen,
                    },
                    IrOp::SetTransitionIn {
                        clip_id: "c1".into(),
                        transition: Some(TransitionSpec {
                            kind: TransitionKind::CrossDissolve,
                            duration_ticks: 750 * TICKS_PER_MS,
                        }),
                    },
                    IrOp::SetClipAudio {
                        clip_id: "c1".into(),
                        audio: custom_audio,
                    },
                    IrOp::SetAudioBus {
                        bus: AudioBusId::Music,
                        gain_db: -9.5,
                        muted: true,
                    },
                ],
            })
            .unwrap();

        assert_eq!(rev2.tracks[0].clips[0].blend_mode, BlendMode::Screen);
        assert_eq!(
            rev2.tracks[0].clips[0]
                .transition_in
                .as_ref()
                .unwrap()
                .duration_ticks,
            750 * TICKS_PER_MS
        );
        assert_eq!(rev2.tracks[0].clips[0].audio.bus, AudioBusId::Music);
        let bus = rev2.audio_buses.get(&AudioBusId::Music).unwrap();
        assert!((bus.gain_db - (-9.5)).abs() < 1e-4);
        assert!(bus.muted);

        // Undo reverts everything cleanly
        let undone = store.undo().unwrap();
        assert_eq!(undone.tracks[0].clips[0].blend_mode, BlendMode::Normal);
        assert!(undone.tracks[0].clips[0].transition_in.is_none());
        assert!(!undone.audio_buses.get(&AudioBusId::Music).unwrap().muted);
    }

    #[test]
    fn ripple_delete_generates_unique_ids_and_empty_keyframes_do_not_panic() {
        use crate::anim::Animatable;
        use crate::time::{FrameRate, TICKS_PER_MS};

        // Empty keyframes must never panic (#4)
        let empty: Animatable<f32> = Animatable::Keyframed { keyframes: vec![] };
        assert_eq!(empty.evaluate(0), 0.0);

        // Zero FPS must return InvalidRate instead of dividing by zero (#4)
        let bad_fps = FrameRate { num: 0, den: 1 };
        assert!(bad_fps.frame_to_ticks(1).is_err());
        assert!(bad_fps.ticks_to_frame_floor(100).is_err());

        // Multiple RippleDeletes splitting the same clip must produce strictly unique IDs (#3)
        let doc = ProjectDocument::new("RippleIdTest", CanvasSpec::default());
        let mut store = IrStore::new(doc);
        store
            .apply_transaction(IrTransaction {
                base_revision_id: 0,
                reason: "setup".into(),
                ops: vec![
                    IrOp::AddTrack {
                        id: "a1".into(),
                        name: "A1".into(),
                        kind: TrackKind::Audio,
                    },
                    IrOp::UpsertAsset {
                        asset: AssetRecord {
                            id: "aud1".into(),
                            path: "a.wav".into(),
                            sha256: "h1".into(),
                            kind: AssetKind::Audio,
                            color_branch: ColorBranch::Camera,
                            duration_ticks: 10 * TICKS_PER_SEC,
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
                            id: "c1".into(),
                            asset_id: "aud1".into(),
                            timeline_start: 0,
                            duration: 10 * TICKS_PER_SEC,
                            source_in: 0,
                            speed: Default::default(),
                            transform: Default::default(),
                            blend_mode: Default::default(),
                            fx_graph: Default::default(),
                            audio: Default::default(),
                            transition_in: None,
                            transition_out: None,
                            trigger_anchor: None,
                        }),
                    },
                ],
            })
            .unwrap();

        let rev = store
            .apply_transaction(IrTransaction {
                base_revision_id: 1,
                reason: "two ripple deletes".into(),
                ops: vec![
                    IrOp::RippleDelete {
                        track_id: "a1".into(),
                        range_start: 6000 * TICKS_PER_MS,
                        range_end: 7000 * TICKS_PER_MS,
                    },
                    IrOp::RippleDelete {
                        track_id: "a1".into(),
                        range_start: 2000 * TICKS_PER_MS,
                        range_end: 3000 * TICKS_PER_MS,
                    },
                ],
            })
            .unwrap();
        let ids: std::collections::HashSet<&str> =
            rev.tracks[0].clips.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(rev.tracks[0].clips.len(), 3);
        assert_eq!(ids.len(), 3, "RippleDelete produced duplicate clip IDs!");
    }

    #[test]
    fn master_audio_dsp_is_backward_compatible_and_undoable() {
        // Legacy project JSON without `master_audio` field must deserialize with disabled default
        let doc = ProjectDocument::new("LegacyProj", CanvasSpec::default());
        let mut json_val = serde_json::to_value(&doc).unwrap();
        json_val.as_object_mut().unwrap().remove("master_audio");
        let legacy: ProjectDocument = serde_json::from_value(json_val).unwrap();
        assert!(!legacy.master_audio.enabled);

        let mut store = IrStore::new(legacy);
        let pro = crate::schema::MasterBusDsp {
            enabled: true,
            profile: "youtube".into(),
            target_lufs: -14.0,
            denoise_strength: 0.45,
            multiband_enabled: true,
            multiband_amount: 0.5,
            eq_bands: vec![crate::schema::MasterEqBand {
                freq_hz: 210.0,
                gain_db: -2.0,
                q: 1.2,
                kind: "peak".into(),
            }],
            ..Default::default()
        };

        let rev1 = store
            .apply_transaction(IrTransaction {
                base_revision_id: 0,
                reason: "enable pro master".into(),
                ops: vec![IrOp::SetMasterAudioDsp {
                    master_audio: Box::new(pro.clone()),
                }],
            })
            .unwrap();
        assert!(rev1.master_audio.enabled);
        assert_eq!(rev1.master_audio.target_lufs, -14.0);
        assert_eq!(rev1.master_audio.eq_bands.len(), 1);

        let undone = store.undo().unwrap();
        assert!(!undone.master_audio.enabled);

        let redone = store.redo().unwrap();
        assert!(redone.master_audio.enabled);
        assert_eq!(redone.master_audio, pro);
    }
}
