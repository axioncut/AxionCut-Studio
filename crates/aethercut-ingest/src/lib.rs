//! AetherCut Media Intelligence & Ingest Layer:
//! VAD + Coarse-to-Fine GCC-PHAT + RANSAC multi-stream audio sync,
//! retake detection & transcript-driven cutting, pure-Rust PDF/Markdown slide ingest,
//! and persistent SQLite-WAL review comment / transcript storage.

pub mod pii;
pub mod retake;
pub mod review_db;
pub mod slides;
pub mod smart_zoom;
pub mod sync;

pub use pii::{
    OcrTextBox, PiiDetection, PiiKind, PiiScanReport, frame_diff_ratio, scan_ocr_boxes_for_pii,
};
pub use retake::{
    RetakeGroup, build_cut_by_transcript_ops, build_remove_silences_ops, detect_retakes,
};
pub use review_db::{IngestDb, ReviewComment};
pub use slides::{
    ImportedSlideDeck, MarkdownSlide, SlideError, import_pdf_slides, parse_markdown_slides,
};
pub use smart_zoom::{SmartZoomRoi, build_smart_zoom_transform};
pub use sync::{SyncError, SyncResult, WindowOffsetSample, sync_audio_files, sync_mono_48k};
