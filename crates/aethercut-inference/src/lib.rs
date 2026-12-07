//! AetherCut Pure-Rust Inference Core:
//! Commercial-safe ModelManager (`--strict-commercial-licenses`), adaptive VAD,
//! STT `TranscriptProvider` with strict VRAM sequencing for 6 GB GPUs.

pub mod manifest;
pub mod stt;
pub mod vad;

pub use manifest::{InferenceError, ModelLicense, ModelManager, ModelRole, ModelSpec};
pub use stt::{
    Transcript, TranscriptProvider, TranscriptSegment, TranscriptWord, VadSegmentFallbackProvider,
    is_filler_word, run_vram_sequenced_stt,
};
pub use vad::{ActivitySegment, AdaptiveEnergyVad, VadConfig, VadEngine, stereo_to_mono};
