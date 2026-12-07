//! AetherCut Audio DSP Engine:
//! 48 kHz / 32-bit float bus mixer, `rubato` Sinc resampling & clock-drift compensation,
//! 5 ms equal-power cut crossfades, and J-/L-cut resolution.

pub mod mixer;
pub mod resampler;

pub const INTERNAL_SAMPLE_RATE: u32 = 48_000;

pub use mixer::{AudioMixReport, SourceAudio, db_to_linear, render_timeline_audio};
pub use resampler::{AudioError, resample_stereo_f32};
