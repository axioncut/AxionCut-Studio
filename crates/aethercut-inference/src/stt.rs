//! Speech-to-Text (STT), Word-Level Alignment, Filler-Word Tagging,
//! and strict VRAM-Sequenced Inference (`VramArbiter::set_phase(IngestAi)` -> Drop -> Idle).

use crate::manifest::{InferenceError, ModelManager};
use crate::vad::{AdaptiveEnergyVad, VadEngine};
use aethercut_gpu::{GpuPhase, VramArbiter};
use aethercut_ir::Tick;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TranscriptWord {
    pub id: String,
    pub text: String,
    pub start_tick: Tick,
    pub end_tick: Tick,
    pub confidence: f32,
    pub is_filler: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TranscriptSegment {
    pub id: String,
    pub start_tick: Tick,
    pub end_tick: Tick,
    pub text: String,
    pub words: Vec<TranscriptWord>,
    pub speaker_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Transcript {
    pub asset_id: String,
    pub language: String,
    pub provider: String,
    pub segments: Vec<TranscriptSegment>,
}

/// Tag German & English disfluency filler words deterministically.
pub fn is_filler_word(raw: &str) -> bool {
    let cleaned: String = raw
        .trim()
        .to_lowercase()
        .chars()
        .filter(|c| c.is_alphabetic())
        .collect();
    matches!(
        cleaned.as_str(),
        "ähm" | "äh" | "hm" | "hmm" | "mhm" | "öhm" | "öh" | "um" | "uh" | "uhm" | "er" | "erm"
    )
}

pub trait TranscriptProvider: Send + Sync {
    fn provider_name(&self) -> &'static str;
    fn model_id(&self) -> &'static str;
    fn transcribe_mono_16k(
        &self,
        asset_id: &str,
        language: &str,
        mono_16k: &[f32],
    ) -> Result<Transcript, InferenceError>;
}

/// Enforces strict VRAM sequencing for 6 GB VRAM GPUs (GTX 1660 Ti):
/// Reserves model VRAM in `VramArbiter` under `GpuPhase::IngestAi`, executes STT,
/// immediately releases VRAM, and tags all DE/EN filler words.
pub fn run_vram_sequenced_stt(
    provider: &dyn TranscriptProvider,
    model_mgr: &ModelManager,
    arbiter: &VramArbiter,
    asset_id: &str,
    language: &str,
    mono_16k: &[f32],
) -> Result<Transcript, InferenceError> {
    let spec = model_mgr.get_spec(provider.model_id())?;
    let vram_bytes = spec.estimated_vram_mb * 1024 * 1024;

    arbiter.set_phase(GpuPhase::IngestAi);
    arbiter.try_reserve(vram_bytes)?;
    let res = provider.transcribe_mono_16k(asset_id, language, mono_16k);
    arbiter.release(vram_bytes);
    arbiter.set_phase(GpuPhase::Idle);

    let mut transcript = res?;
    for seg in &mut transcript.segments {
        for w in &mut seg.words {
            if is_filler_word(&w.text) {
                w.is_filler = true;
            }
        }
    }
    Ok(transcript)
}

/// Offline VAD-segmented fallback provider when Whisper weights are not yet downloaded:
/// produces accurate activity-timed segments so silence removal and timeline tests work immediately.
pub struct VadSegmentFallbackProvider;

impl TranscriptProvider for VadSegmentFallbackProvider {
    fn provider_name(&self) -> &'static str {
        "vad_fallback"
    }

    fn model_id(&self) -> &'static str {
        "silero-vad-v5"
    }

    fn transcribe_mono_16k(
        &self,
        asset_id: &str,
        language: &str,
        mono_16k: &[f32],
    ) -> Result<Transcript, InferenceError> {
        let vad = AdaptiveEnergyVad::default();
        let active = vad.detect_activity(mono_16k, 16_000);
        let segments = active
            .into_iter()
            .enumerate()
            .map(|(idx, seg)| {
                let wid = format!("{asset_id}_w{idx:04}");
                let label = format!("[speech_{idx}]");
                TranscriptSegment {
                    id: format!("{asset_id}_s{idx:04}"),
                    start_tick: seg.start_tick,
                    end_tick: seg.end_tick,
                    text: label.clone(),
                    words: vec![TranscriptWord {
                        id: wid,
                        text: label,
                        start_tick: seg.start_tick,
                        end_tick: seg.end_tick,
                        confidence: 1.0,
                        is_filler: false,
                    }],
                    speaker_id: Some("speaker_0".into()),
                }
            })
            .collect();
        Ok(Transcript {
            asset_id: asset_id.to_string(),
            language: language.to_string(),
            provider: self.provider_name().into(),
            segments,
        })
    }
}

/// Real `whisper-rs` (`whisper.cpp`, `large-v3-turbo-q5_0` MIT) provider compiled when
/// `--features whisper` is enabled.
#[cfg(feature = "whisper")]
pub struct WhisperRsProvider {
    pub model_path: std::path::PathBuf,
}

#[cfg(feature = "whisper")]
impl TranscriptProvider for WhisperRsProvider {
    fn provider_name(&self) -> &'static str {
        "whisper_rs_large_v3_turbo"
    }

    fn model_id(&self) -> &'static str {
        "whisper-large-v3-turbo-q5_0"
    }

    fn transcribe_mono_16k(
        &self,
        asset_id: &str,
        language: &str,
        mono_16k: &[f32],
    ) -> Result<Transcript, InferenceError> {
        use aethercut_ir::TICKS_PER_MS;
        let ctx = whisper_rs::WhisperContext::new_with_params(
            self.model_path.to_str().unwrap_or_default(),
            whisper_rs::WhisperContextParameters::default(),
        )
        .map_err(|e| InferenceError::Backend(e.to_string()))?;

        let mut state = ctx
            .create_state()
            .map_err(|e| InferenceError::Backend(e.to_string()))?;

        let mut params = whisper_rs::FullParams::new(whisper_rs::SamplingStrategy::Greedy {
            best_of: 1,
        });
        params.set_language(Some(language));
        params.set_token_timestamps(true);
        params.set_print_special(false);
        params.set_print_progress(false);
        params.set_print_realtime(false);
        params.set_print_timestamps(false);

        state
            .full(params, mono_16k)
            .map_err(|e| InferenceError::Backend(e.to_string()))?;

        let num_seg = state.full_n_segments();
        let mut segments = Vec::with_capacity(num_seg as usize);
        let mut word_counter = 0usize;

        for s in 0..num_seg {
            let Some(seg) = state.get_segment(s) else {
                continue;
            };
            let text = seg.to_str_lossy().unwrap_or_default().trim().to_string();
            let start_cs = seg.start_timestamp(); // centiseconds (10 ms)
            let end_cs = seg.end_timestamp();
            let start_tick = start_cs * 10 * TICKS_PER_MS;
            let end_tick = end_cs * 10 * TICKS_PER_MS;

            // Proportional word timestamp fallback when token-level spans are merged
            let raw_words: Vec<&str> = text.split_whitespace().collect();
            let w_count = raw_words.len().max(1) as i64;
            let seg_dur = (end_tick - start_tick).max(1);
            let mut words = Vec::with_capacity(raw_words.len());
            for (wi, w_txt) in raw_words.into_iter().enumerate() {
                let ws = start_tick + (seg_dur * wi as i64) / w_count;
                let we = start_tick + (seg_dur * (wi as i64 + 1)) / w_count;
                words.push(TranscriptWord {
                    id: format!("{asset_id}_w{word_counter:04}"),
                    text: w_txt.to_string(),
                    start_tick: ws,
                    end_tick: we,
                    confidence: 0.9,
                    is_filler: is_filler_word(w_txt),
                });
                word_counter += 1;
            }

            segments.push(TranscriptSegment {
                id: format!("{asset_id}_s{s:04}"),
                start_tick,
                end_tick,
                text,
                words,
                speaker_id: None,
            });
        }
        // Dropping `state` and `ctx` immediately frees all GPU VRAM before returning!
        Ok(Transcript {
            asset_id: asset_id.to_string(),
            language: language.to_string(),
            provider: self.provider_name().into(),
            segments,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vram_sequencer_releases_vram_after_stt_and_tags_fillers() {
        let mgr = ModelManager::new("third_party/models", true);
        let arbiter = VramArbiter::new(VramArbiter::DEFAULT_BUDGET_BYTES);
        let provider = VadSegmentFallbackProvider;
        let mono_16k = vec![0.0f32; 16_000];
        let _tr = run_vram_sequenced_stt(&provider, &mgr, &arbiter, "a1", "de", &mono_16k).unwrap();
        assert_eq!(arbiter.allocated_bytes(), 0);
        assert_eq!(arbiter.current_phase(), GpuPhase::Idle);
        assert!(is_filler_word("Ähm,"));
        assert!(is_filler_word("um..."));
        assert!(!is_filler_word("Architektur"));
    }
}
