//! AetherCut Media Intelligence & Ingest Layer:
//! VAD + Coarse-to-Fine GCC-PHAT + RANSAC multi-stream audio sync,
//! retake detection & transcript-driven cutting, pure-Rust PDF/Markdown slide ingest,
//! and persistent SQLite-WAL review comment / transcript storage.

pub mod retake;
pub mod review_db;
pub mod slides;
pub mod sync;

pub use retake::{
    RetakeGroup, build_cut_by_transcript_ops, build_remove_silences_ops, detect_retakes,
};
pub use review_db::{IngestDb, ReviewComment};
pub use slides::{
    ImportedSlideDeck, MarkdownSlide, SlideError, import_pdf_slides, parse_markdown_slides,
};
pub use sync::{SyncError, SyncResult, WindowOffsetSample, sync_audio_files, sync_mono_48k};
