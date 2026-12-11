//! AetherCut Intermediate Representation (IR):
//! Exact rational ticks (`7_056_000_000` ticks/sec, `i128` math),
//! declarative ProjectDocument, DAG validation, OCC transactions, undo tree,
//! and crash-safe persistence.

pub mod anim;
pub mod dag;
pub mod i18n;
pub mod ops;
pub mod persist;
pub mod schema;
pub mod time;
pub mod undo;

pub use anim::{Animatable, Interpolate, Interpolation, Keyframe};
pub use dag::{DagError, EffectDag, EffectEdge, EffectNode, EffectOp};
pub use i18n::{
    AetherLockManifest, ChapterEntry, I18nCatalog, LockAssetEntry, SubtitleCue,
    collect_project_archive, export_chapters, export_srt, export_webvtt,
    relink_missing_assets_by_sha256,
};
pub use ops::{IrError, IrOp, IrTransaction};
pub use persist::{load_project, save_atomic};
pub use schema::{
    AssetKind, AssetRecord, AudioBusId, AudioBusSettings, BlendMode, BrandKit, CanvasSpec, Clip,
    ClipAudioDsp, ClipAudioSpec, ColorBranch, Marker, MasterBusDsp, MasterEqBand, OutputColorSpace,
    ProjectDocument, SidechainDuckConfig, Track, TrackKind, Transform2D, TransitionKind,
    TransitionSpec, WordAnchor, WorkingColorSpace, IR_SCHEMA_VERSION,
};
pub use time::{
    AudioCadenceAccumulator, FrameRate, Tick, TimeError, TICKS_PER_MS, TICKS_PER_SEC, TICKS_PER_US,
    format_timecode, micros_to_ticks, millis_to_ticks, rational_pts_to_ticks, samples_to_ticks,
    seconds_to_ticks, ticks_to_micros, ticks_to_samples_floor, ticks_to_seconds,
};
pub use undo::{HistoryNode, IrStore};
