//! AetherCut Audio DSP Engine:
//! 48 kHz / 32-bit float bus mixer, `rubato` Sinc resampling & clock-drift compensation,
//! 5 ms equal-power cut crossfades, and J-/L-cut resolution.

pub mod broadcast;
pub mod mastering;
pub mod mixer;
pub mod resampler;

pub const INTERNAL_SAMPLE_RATE: u32 = 48_000;

pub use broadcast::{
    BeatGridReport, Biquad, BroadcastChainConfig, CpuNoiseGateDenoiser, LoudnessReport,
    SilenceRegion, VoiceDenoiser, apply_sidechain_ducking, detect_beat_grid,
    detect_silence_regions, master_broadcast_ebu_r128, measure_ebu_r128_lufs,
    measure_true_peak_dbtp, process_clip_dsp, process_voice_chain,
};
pub use mastering::{
    AiMasterDiagnostic, AiMasterPlan, AudioAnalysisReport, MasterProcessReport, MasteringProfile,
    analyze_master_audio, apply_auto_leveler, apply_voice_carve_eq, master_true_peak_limiter,
    measure_loudness_dynamics, plan_ai_mastering, process_master_chain,
    spectral_denoise_stereo_48k,
};
pub use mixer::{
    AudioMixReport, SourceAudio, db_to_linear, render_timeline_audio,
    render_timeline_audio_with_options,
};
pub use resampler::{AudioError, resample_stereo_f32};
