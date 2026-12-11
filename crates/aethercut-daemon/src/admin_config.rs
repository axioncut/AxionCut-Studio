//! Persistent Admin & System Configuration for AetherCut Studio.
//!
//! Manages:
//! - Local & Cloud AI Model Profiles (with secret masking & env-var resolution)
//! - Per-task AI Routing (Primary + Fallback)
//! - Hardware, GPU & Performance settings
//! - Video / Audio Broadcast Standards (Rec.709, EBU R128 LUFS, QC)
//! - Security, Commercial License Policy (`--strict-commercial-licenses`), Offline Mode & Paths
//!
//! Persisted atomically to `aethercut.admin.json` (gitignored so local API keys never leak!).

use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Instant;

pub const KEEP_SECRET_SENTINEL: &str = "__KEEP_EXISTING_KEY__";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelLocation {
    Local,
    Cloud,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AiProviderKind {
    LocalFile,
    Ollama,
    LmStudio,
    LlamaCpp,
    CustomLocal,
    Gemini,
    OpenAi,
    Anthropic,
    OpenRouter,
    Deepgram,
    ElevenLabs,
    CustomCloud,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AiModelProfile {
    pub id: String,
    pub label: String,
    pub location: ModelLocation,
    pub provider: AiProviderKind,
    #[serde(default)]
    pub roles: Vec<String>,
    #[serde(default)]
    pub model_name: String,
    #[serde(default)]
    pub base_url: String,
    #[serde(default)]
    pub local_path: String,
    #[serde(default)]
    pub api_key_env: String,
    /// Stored on disk in gitignored `aethercut.admin.json`; masked before sending to browser!
    #[serde(default)]
    pub api_key: String,
    #[serde(default = "default_license")]
    pub license: String,
    #[serde(default)]
    pub estimated_vram_mb: u64,
    #[serde(default)]
    pub estimated_size_mb: u64,
    #[serde(default)]
    pub expected_sha256: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub builtin: bool,
    #[serde(default)]
    pub notes: String,
}

fn default_license() -> String {
    "MIT".into()
}
fn default_true() -> bool {
    true
}

impl AiModelProfile {
    pub fn is_commercial_safe(&self) -> bool {
        let lower = self.license.to_ascii_lowercase();
        let without_lgpl = lower.replace("lgpl", "").replace("lesser gpl", "");
        !without_lgpl.contains("non-commercial")
            && !without_lgpl.contains("noncommercial")
            && !without_lgpl.contains("cc-by-nc")
            && !without_lgpl.contains("gpl")
    }

    pub fn resolve_api_key(&self) -> Option<String> {
        let trimmed = self.api_key.trim();
        if !trimmed.is_empty() && trimmed != KEEP_SECRET_SENTINEL {
            return Some(trimmed.to_string());
        }
        let env_name = self.api_key_env.trim();
        if !env_name.is_empty()
            && let Ok(val) = std::env::var(env_name) {
                let vt = val.trim();
                if !vt.is_empty() {
                    return Some(vt.to_string());
                }
            }
        None
    }

    pub fn env_key_present(&self) -> bool {
        let env_name = self.api_key_env.trim();
        !env_name.is_empty()
            && std::env::var(env_name)
                .map(|v| !v.trim().is_empty())
                .unwrap_or(false)
    }

    pub fn masked_key(&self) -> String {
        let k = self.api_key.trim();
        if k.is_empty() {
            return String::new();
        }
        let chars: Vec<char> = k.chars().collect();
        if chars.len() <= 6 {
            "••••••".into()
        } else {
            let tail: String = chars[chars.len() - 4..].iter().collect();
            format!("••••••••{tail}")
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskRouteSlot {
    pub primary_id: String,
    #[serde(default)]
    pub fallback_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskRoutingConfig {
    pub llm_director: TaskRouteSlot,
    pub stt_transcribe: TaskRouteSlot,
    pub voice_enhance: TaskRouteSlot,
    pub translate_i18n: TaskRouteSlot,
    pub vision_pii: TaskRouteSlot,
    pub tts_voiceover: TaskRouteSlot,
}

impl Default for TaskRoutingConfig {
    fn default() -> Self {
        Self {
            llm_director: TaskRouteSlot {
                primary_id: "local-ollama".into(),
                fallback_id: "cloud-gemini".into(),
            },
            stt_transcribe: TaskRouteSlot {
                primary_id: "whisper-large-v3-turbo-q5_0".into(),
                fallback_id: "cloud-deepgram".into(),
            },
            voice_enhance: TaskRouteSlot {
                primary_id: "deepfilternet3".into(),
                fallback_id: String::new(),
            },
            translate_i18n: TaskRouteSlot {
                primary_id: "local-ollama".into(),
                fallback_id: "cloud-gemini".into(),
            },
            vision_pii: TaskRouteSlot {
                primary_id: "cloud-gemini".into(),
                fallback_id: "local-ollama".into(),
            },
            tts_voiceover: TaskRouteSlot {
                primary_id: "cloud-elevenlabs".into(),
                fallback_id: String::new(),
            },
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HardwareConfig {
    pub vram_budget_mb: u64,
    pub decoder_pool_size: usize,
    pub scrub_preview_width: u32,
    pub prefer_hw_encoder: bool,
    pub default_video_bitrate_mbps: f32,
    pub default_audio_bitrate_kbps: u32,
}

impl Default for HardwareConfig {
    fn default() -> Self {
        Self {
            vram_budget_mb: 3400,
            decoder_pool_size: 4,
            scrub_preview_width: 960,
            prefer_hw_encoder: true,
            default_video_bitrate_mbps: 8.0,
            default_audio_bitrate_kbps: 192,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BroadcastConfig {
    pub default_resolution: String,
    pub default_fps: u32,
    pub output_colorspace: String,
    pub target_lufs: f32,
    pub true_peak_dbtp: f32,
    pub auto_duck_db: f32,
    pub default_language: String,
    pub max_subtitle_cps: f32,
    pub silence_min_ms: u32,
}

impl Default for BroadcastConfig {
    fn default() -> Self {
        Self {
            default_resolution: "1920x1080".into(),
            default_fps: 30,
            output_colorspace: "rec709".into(),
            target_lufs: -16.0,
            true_peak_dbtp: -1.0,
            auto_duck_db: -14.0,
            default_language: "de".into(),
            max_subtitle_cps: 22.0,
            silence_min_ms: 450,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SecurityPathsConfig {
    pub strict_commercial_licenses: bool,
    pub offline_local_only: bool,
    pub require_pii_human_signoff: bool,
    pub models_dir: String,
    pub exports_dir: String,
    pub uploads_dir: String,
}

impl Default for SecurityPathsConfig {
    fn default() -> Self {
        Self {
            strict_commercial_licenses: true,
            offline_local_only: false,
            require_pii_human_signoff: true,
            models_dir: "third_party/models".into(),
            exports_dir: "exports".into(),
            uploads_dir: "imported_media".into(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AdminConfig {
    pub schema_version: u32,
    pub models: Vec<AiModelProfile>,
    pub routing: TaskRoutingConfig,
    pub hardware: HardwareConfig,
    pub broadcast: BroadcastConfig,
    pub security: SecurityPathsConfig,
}

impl Default for AdminConfig {
    fn default() -> Self {
        Self {
            schema_version: 1,
            models: default_ai_profiles(),
            routing: TaskRoutingConfig::default(),
            hardware: HardwareConfig::default(),
            broadcast: BroadcastConfig::default(),
            security: SecurityPathsConfig::default(),
        }
    }
}

fn chrome_headless_platform_tag() -> &'static str {
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    {
        "win64"
    }
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        "mac-arm64"
    }
    #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
    {
        "mac-x64"
    }
    #[cfg(not(any(
        all(target_os = "windows", target_arch = "x86_64"),
        all(target_os = "macos", target_arch = "aarch64"),
        all(target_os = "macos", target_arch = "x86_64")
    )))]
    {
        "linux64"
    }
}

fn chrome_headless_zip_name() -> String {
    format!("chrome-headless-shell-{}.zip", chrome_headless_platform_tag())
}

fn chrome_headless_zip_url() -> String {
    let tag = chrome_headless_platform_tag();
    format!(
        "https://storage.googleapis.com/chrome-for-testing-public/134.0.6998.165/{tag}/chrome-headless-shell-{tag}.zip"
    )
}

pub fn default_ai_profiles() -> Vec<AiModelProfile> {
    vec![
        // --- BUILTIN LOCAL MODELS ---
        AiModelProfile {
            id: "whisper-large-v3-turbo-q5_0".into(),
            label: "Whisper Large v3 Turbo (Lokal)".into(),
            location: ModelLocation::Local,
            provider: AiProviderKind::LocalFile,
            roles: vec!["stt".into()],
            model_name: "ggml-large-v3-turbo-q5_0.bin".into(),
            base_url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-large-v3-turbo-q5_0.bin".into(),
            local_path: "ggml-large-v3-turbo-q5_0.bin".into(),
            api_key_env: String::new(),
            api_key: String::new(),
            license: "MIT".into(),
            estimated_vram_mb: 1650,
            estimated_size_mb: 574,
            expected_sha256: String::new(),
            enabled: true,
            builtin: true,
            notes: "Lokale Offline-Transkription (DE/EN) über whisper-rs auf GTX 1660 Ti (~1,65 GB VRAM).".into(),
        },
        AiModelProfile {
            id: "silero-vad-v5".into(),
            label: "Silero VAD v5 (Sprachaktivität)".into(),
            location: ModelLocation::Local,
            provider: AiProviderKind::LocalFile,
            roles: vec!["stt".into()],
            model_name: "silero_vad.onnx".into(),
            base_url: "https://github.com/snakers4/silero-vad/raw/master/src/silero_vad/data/silero_vad.onnx".into(),
            local_path: "silero_vad.onnx".into(),
            api_key_env: String::new(),
            api_key: String::new(),
            license: "MIT".into(),
            estimated_vram_mb: 16,
            estimated_size_mb: 3,
            expected_sha256: String::new(),
            enabled: true,
            builtin: true,
            notes: "Erkennt Sprechpausen und aktive Sprachsegmente für Auto-Sync & Stille-Schnitt.".into(),
        },
        AiModelProfile {
            id: "wav2vec2-ctc-align-de".into(),
            label: "wav2vec2 CTC Alignment (Lokal ONNX)".into(),
            location: ModelLocation::Local,
            provider: AiProviderKind::LocalFile,
            roles: vec!["stt".into()],
            model_name: "wav2vec2_ctc_quantized.onnx".into(),
            base_url: "https://huggingface.co/onnx-community/wav2vec2-base-960h/resolve/main/onnx/model_quantized.onnx".into(),
            local_path: "wav2vec2_ctc_quantized.onnx".into(),
            api_key_env: String::new(),
            api_key: String::new(),
            license: "Apache-2.0".into(),
            estimated_vram_mb: 240,
            estimated_size_mb: 95,
            expected_sha256: String::new(),
            enabled: true,
            builtin: true,
            notes: "Quantisiertes ONNX-Modell für millisekunden-genaue Wort-Zeitstempel und Wort-Anker.".into(),
        },
        AiModelProfile {
            id: "deepfilternet3".into(),
            label: "DeepFilterNet 3 (Audio-Entrauschung)".into(),
            location: ModelLocation::Local,
            provider: AiProviderKind::LocalFile,
            roles: vec!["voice_enhance".into()],
            model_name: "DeepFilterNet3_onnx.tar.gz".into(),
            base_url: "https://github.com/Rikorose/DeepFilterNet/raw/main/models/DeepFilterNet3_onnx.tar.gz".into(),
            local_path: "DeepFilterNet3_onnx.tar.gz".into(),
            api_key_env: String::new(),
            api_key: String::new(),
            license: "MIT".into(),
            estimated_vram_mb: 0,
            estimated_size_mb: 10,
            expected_sha256: String::new(),
            enabled: true,
            builtin: true,
            notes: "Läuft auf 1 CPU-Kern schneller als Echtzeit (0 MB VRAM) für klare Studio-Sprache.".into(),
        },
        AiModelProfile {
            id: "chrome-headless-shell".into(),
            label: "Chrome Headless Shell (Offline Web-Grafik Bridge)".into(),
            location: ModelLocation::Local,
            provider: AiProviderKind::LocalFile,
            roles: vec!["gfx_web".into()],
            model_name: chrome_headless_zip_name(),
            base_url: chrome_headless_zip_url(),
            local_path: chrome_headless_zip_name(),
            api_key_env: String::new(),
            api_key: String::new(),
            license: "BSD-3-Clause".into(),
            estimated_vram_mb: 0,
            estimated_size_mb: 105,
            expected_sha256: String::new(),
            enabled: true,
            builtin: true,
            notes: "Isolierte Offline-Rendering-Runtime für KaTeX-Formeln, Shiki-Code-Diffs & Mermaid-Diagramme (third_party/chromium/).".into(),
        },
        AiModelProfile {
            id: "crisper-whisper-nc".into(),
            label: "CrisperWhisper (Forschung / Non-Commercial)".into(),
            location: ModelLocation::Local,
            provider: AiProviderKind::LocalFile,
            roles: vec!["stt".into()],
            model_name: "crisper_whisper.bin".into(),
            base_url: "https://huggingface.co/nyrahealth/CrisperWhisper".into(),
            local_path: "crisper_whisper.bin".into(),
            api_key_env: String::new(),
            api_key: String::new(),
            license: "Non-Commercial".into(),
            estimated_vram_mb: 2800,
            estimated_size_mb: 1500,
            expected_sha256: String::new(),
            enabled: false,
            builtin: true,
            notes: "Wird durch --strict-commercial-licenses automatisch gesperrt (nur private Forschung).".into(),
        },
        // --- LOCAL SERVERS (OLLAMA / LM STUDIO) ---
        AiModelProfile {
            id: "local-ollama".into(),
            label: "Ollama (Lokaler LLM-Server)".into(),
            location: ModelLocation::Local,
            provider: AiProviderKind::Ollama,
            roles: vec!["llm".into(), "translate".into(), "vision_pii".into()],
            model_name: "qwen2.5:14b".into(),
            base_url: "http://127.0.0.1:11434".into(),
            local_path: String::new(),
            api_key_env: String::new(),
            api_key: String::new(),
            license: "Apache-2.0".into(),
            estimated_vram_mb: 4500,
            estimated_size_mb: 0,
            expected_sha256: String::new(),
            enabled: true,
            builtin: false,
            notes: "100% lokal & DSGVO-sicher. Verbindungstest liest automatisch alle installierten Ollama-Modelle aus.".into(),
        },
        AiModelProfile {
            id: "local-lmstudio".into(),
            label: "LM Studio (Lokaler OpenAI-Server)".into(),
            location: ModelLocation::Local,
            provider: AiProviderKind::LmStudio,
            roles: vec!["llm".into(), "translate".into()],
            model_name: "local-model".into(),
            base_url: "http://127.0.0.1:1234/v1".into(),
            local_path: String::new(),
            api_key_env: String::new(),
            api_key: String::new(),
            license: "MIT".into(),
            estimated_vram_mb: 4000,
            estimated_size_mb: 0,
            expected_sha256: String::new(),
            enabled: false,
            builtin: false,
            notes: "Lokaler Server über LM Studio (Standardport 1234).".into(),
        },
        // --- CLOUD PROVIDERS ---
        AiModelProfile {
            id: "cloud-gemini".into(),
            label: "Google Gemini (Cloud)".into(),
            location: ModelLocation::Cloud,
            provider: AiProviderKind::Gemini,
            roles: vec!["llm".into(), "translate".into(), "vision_pii".into()],
            model_name: "gemini-2.5-flash".into(),
            base_url: "https://generativelanguage.googleapis.com/v1beta".into(),
            local_path: String::new(),
            api_key_env: "GEMINI_API_KEY".into(),
            api_key: String::new(),
            license: "Commercial-API".into(),
            estimated_vram_mb: 0,
            estimated_size_mb: 0,
            expected_sha256: String::new(),
            enabled: true,
            builtin: false,
            notes: "Schnelle multimodale Cloud-KI für Regie, Video-/Bildanalyse, PII-Erkennung & Übersetzungen.".into(),
        },
        AiModelProfile {
            id: "cloud-openai".into(),
            label: "OpenAI (Cloud)".into(),
            location: ModelLocation::Cloud,
            provider: AiProviderKind::OpenAi,
            roles: vec!["llm".into(), "stt".into(), "translate".into(), "vision_pii".into(), "tts".into()],
            model_name: "gpt-4.1-mini".into(),
            base_url: "https://api.openai.com/v1".into(),
            local_path: String::new(),
            api_key_env: "OPENAI_API_KEY".into(),
            api_key: String::new(),
            license: "Commercial-API".into(),
            estimated_vram_mb: 0,
            estimated_size_mb: 0,
            expected_sha256: String::new(),
            enabled: false,
            builtin: false,
            notes: "OpenAI API für LLM, Whisper-Cloud-STT, Vision und TTS.".into(),
        },
        AiModelProfile {
            id: "cloud-anthropic".into(),
            label: "Anthropic Claude (Cloud)".into(),
            location: ModelLocation::Cloud,
            provider: AiProviderKind::Anthropic,
            roles: vec!["llm".into(), "translate".into(), "vision_pii".into()],
            model_name: "claude-sonnet-4-5".into(),
            base_url: "https://api.anthropic.com/v1".into(),
            local_path: String::new(),
            api_key_env: "ANTHROPIC_API_KEY".into(),
            api_key: String::new(),
            license: "Commercial-API".into(),
            estimated_vram_mb: 0,
            estimated_size_mb: 0,
            expected_sha256: String::new(),
            enabled: false,
            builtin: false,
            notes: "Anthropic Claude für präzise Skript-Bearbeitung, Strukturierung und Übersetzungen.".into(),
        },
        AiModelProfile {
            id: "cloud-openrouter".into(),
            label: "OpenRouter (Multi-Cloud Gateway)".into(),
            location: ModelLocation::Cloud,
            provider: AiProviderKind::OpenRouter,
            roles: vec!["llm".into(), "translate".into(), "vision_pii".into()],
            model_name: "google/gemini-2.5-flash".into(),
            base_url: "https://openrouter.ai/api/v1".into(),
            local_path: String::new(),
            api_key_env: "OPENROUTER_API_KEY".into(),
            api_key: String::new(),
            license: "Commercial-API".into(),
            estimated_vram_mb: 0,
            estimated_size_mb: 0,
            expected_sha256: String::new(),
            enabled: false,
            builtin: false,
            notes: "Ein API-Key für hunderte Cloud-Modelle (Gemini, Claude, GPT, Llama, DeepSeek).".into(),
        },
        AiModelProfile {
            id: "cloud-deepgram".into(),
            label: "Deepgram Nova-3 (Cloud STT)".into(),
            location: ModelLocation::Cloud,
            provider: AiProviderKind::Deepgram,
            roles: vec!["stt".into()],
            model_name: "nova-3".into(),
            base_url: "https://api.deepgram.com/v1".into(),
            local_path: String::new(),
            api_key_env: "DEEPGRAM_API_KEY".into(),
            api_key: String::new(),
            license: "Commercial-API".into(),
            estimated_vram_mb: 0,
            estimated_size_mb: 0,
            expected_sha256: String::new(),
            enabled: false,
            builtin: false,
            notes: "Sehr schnelle Cloud-Transkription inkl. Sprechererkennung (Diarization).".into(),
        },
        AiModelProfile {
            id: "cloud-elevenlabs".into(),
            label: "ElevenLabs (Cloud Voiceover / TTS)".into(),
            location: ModelLocation::Cloud,
            provider: AiProviderKind::ElevenLabs,
            roles: vec!["tts".into()],
            model_name: "eleven_multilingual_v2".into(),
            base_url: "https://api.elevenlabs.io/v1".into(),
            local_path: String::new(),
            api_key_env: "ELEVENLABS_API_KEY".into(),
            api_key: String::new(),
            license: "Commercial-API".into(),
            estimated_vram_mb: 0,
            estimated_size_mb: 0,
            expected_sha256: String::new(),
            enabled: false,
            builtin: false,
            notes: "Natürliche KI-Sprecherstimmen für mehrsprachige Erklärvideos (DE/EN).".into(),
        },
    ]
}

/// Sanitized view of an `AiModelProfile` sent to the browser (never leaks raw API keys!).
#[derive(Debug, Clone, Serialize)]
pub struct AiModelProfileView {
    pub id: String,
    pub label: String,
    pub location: ModelLocation,
    pub provider: AiProviderKind,
    pub roles: Vec<String>,
    pub model_name: String,
    pub base_url: String,
    pub local_path: String,
    pub api_key_env: String,
    pub api_key_masked: String,
    pub has_saved_key: bool,
    pub env_key_present: bool,
    pub license: String,
    pub commercial_safe: bool,
    pub blocked_by_policy: bool,
    pub estimated_vram_mb: u64,
    pub estimated_size_mb: u64,
    pub expected_sha256: String,
    pub enabled: bool,
    pub builtin: bool,
    pub notes: String,
    pub file_installed: Option<bool>,
    pub file_size_mb: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct AdminConfigResponse {
    pub schema_version: u32,
    pub config_path: String,
    pub models: Vec<AiModelProfileView>,
    pub routing: TaskRoutingConfig,
    pub hardware: HardwareConfig,
    pub broadcast: BroadcastConfig,
    pub security: SecurityPathsConfig,
}

#[derive(Debug, Clone, Serialize)]
pub struct ProviderTestResult {
    pub ok: bool,
    pub latency_ms: f64,
    pub status_code: Option<u16>,
    pub message: String,
    pub discovered_models: Vec<String>,
}

pub fn load_or_default(path: &Path) -> AdminConfig {
    if let Ok(text) = std::fs::read_to_string(path)
        && let Ok(cfg) = serde_json::from_str::<AdminConfig>(&text) {
            return cfg;
        }
    AdminConfig::default()
}

pub fn save_atomic(cfg: &AdminConfig, path: &Path) -> anyhow::Result<()> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("json.tmp");
    let bak = path.with_extension("json.bak");
    let json = serde_json::to_string_pretty(cfg)?;
    std::fs::write(&tmp, json)?;
    if path.exists() {
        let _ = std::fs::remove_file(&bak);
        std::fs::rename(path, &bak)?;
    }
    if let Err(e) = std::fs::rename(&tmp, path) {
        if bak.exists() {
            let _ = std::fs::rename(&bak, path);
        }
        return Err(e.into());
    }
    let _ = std::fs::remove_file(&bak);
    Ok(())
}

/// Merge an incoming UI config update while preserving existing API keys whenever
/// `api_key == KEEP_SECRET_SENTINEL` (so masked keys are never overwritten by accident).
pub fn merge_preserving_secrets(existing: &AdminConfig, mut incoming: AdminConfig) -> AdminConfig {
    for m in &mut incoming.models {
        if m.api_key == KEEP_SECRET_SENTINEL {
            if let Some(prev) = existing.models.iter().find(|p| p.id == m.id) {
                m.api_key = prev.api_key.clone();
            } else {
                m.api_key.clear();
            }
        }
    }
    incoming
}

pub fn build_masked_view(cfg: &AdminConfig, config_path: &Path) -> AdminConfigResponse {
    let models = cfg
        .models
        .iter()
        .map(|m| {
            let commercial_safe = m.is_commercial_safe();
            let blocked_by_policy = (cfg.security.strict_commercial_licenses && !commercial_safe)
                || (cfg.security.offline_local_only && m.location == ModelLocation::Cloud);

            let (file_installed, file_size_mb) = if m.provider == AiProviderKind::LocalFile {
                let p = resolve_model_target_path_unchecked(cfg, m);
                if p.is_file() {
                    let mb = std::fs::metadata(&p)
                        .map(|md| md.len() as f64 / (1024.0 * 1024.0))
                        .unwrap_or(0.0);
                    (Some(true), Some((mb * 10.0).round() / 10.0))
                } else {
                    (Some(false), None)
                }
            } else {
                (None, None)
            };

            AiModelProfileView {
                id: m.id.clone(),
                label: m.label.clone(),
                location: m.location,
                provider: m.provider,
                roles: m.roles.clone(),
                model_name: m.model_name.clone(),
                base_url: m.base_url.clone(),
                local_path: m.local_path.clone(),
                api_key_env: m.api_key_env.clone(),
                api_key_masked: m.masked_key(),
                has_saved_key: !m.api_key.trim().is_empty(),
                env_key_present: m.env_key_present(),
                license: m.license.clone(),
                commercial_safe,
                blocked_by_policy,
                estimated_vram_mb: m.estimated_vram_mb,
                estimated_size_mb: m.estimated_size_mb,
                expected_sha256: m.expected_sha256.clone(),
                enabled: m.enabled,
                builtin: m.builtin,
                notes: m.notes.clone(),
                file_installed,
                file_size_mb,
            }
        })
        .collect();

    AdminConfigResponse {
        schema_version: cfg.schema_version,
        config_path: config_path.to_string_lossy().into_owned(),
        models,
        routing: cfg.routing.clone(),
        hardware: cfg.hardware.clone(),
        broadcast: cfg.broadcast.clone(),
        security: cfg.security.clone(),
    }
}

pub fn resolve_local_model_path(models_root: &Path, raw: &str) -> PathBuf {
    let p = PathBuf::from(raw.trim());
    if p.is_absolute() {
        p
    } else {
        models_root.join(p)
    }
}

/// Base directory for a local model profile (`third_party/chromium` for chrome-headless-shell,
/// otherwise `cfg.security.models_dir`), anchored under the writable user data directory when relative.
pub fn model_base_dir(cfg: &AdminConfig, profile: &AiModelProfile) -> PathBuf {
    if profile.id == "chrome-headless-shell" || profile.roles.iter().any(|r| r == "gfx_web") {
        crate::app_paths::resolve_under_data_dir("third_party/chromium")
    } else {
        crate::app_paths::resolve_under_data_dir(&cfg.security.models_dir)
    }
}

pub fn resolve_model_target_path_unchecked(cfg: &AdminConfig, profile: &AiModelProfile) -> PathBuf {
    let base = model_base_dir(cfg, profile);
    resolve_local_model_path(&base, &profile.local_path)
}

/// Resolves a local model target path strictly inside the allowed base directory
/// (rejecting `..` path traversal and arbitrary absolute paths for downloads/deletes).
pub fn resolve_safe_model_target_path(
    cfg: &AdminConfig,
    profile: &AiModelProfile,
) -> Result<PathBuf, String> {
    let raw = profile.local_path.trim();
    if raw.is_empty() {
        return Err("Kein lokaler Dateiname (local_path) konfiguriert.".into());
    }
    if raw.ends_with('/') || raw.ends_with('\\') {
        return Err("Ungültiger Dateipfad: Muss auf eine Datei zeigen, nicht auf einen Ordner.".into());
    }
    let rel = Path::new(raw);
    if rel.is_absolute() {
        return Err("Für den 1-Klick-Downloader sind nur relative Dateinamen im Modell-Ordner erlaubt.".into());
    }
    if rel.file_name().is_none() {
        return Err("Ungültiger Dateiname.".into());
    }
    for comp in rel.components() {
        if matches!(
            comp,
            std::path::Component::CurDir
                | std::path::Component::ParentDir
                | std::path::Component::RootDir
                | std::path::Component::Prefix(_)
        ) {
            return Err("Ungültiger Dateipfad ('.', '..' oder absolute Pfade sind nicht erlaubt).".into());
        }
    }
    Ok(model_base_dir(cfg, profile).join(rel))
}

/// Live connection / installation check for any local or cloud AI profile.
/// Passes secrets to `curl.exe` exclusively via stdin (`--config -`) so keys never appear
/// in OS process command lines!
pub fn test_provider_connection(cfg: &AdminConfig, profile: &AiModelProfile) -> ProviderTestResult {
    let t0 = Instant::now();

    if cfg.security.strict_commercial_licenses && !profile.is_commercial_safe() {
        return ProviderTestResult {
            ok: false,
            latency_ms: t0.elapsed().as_secs_f64() * 1000.0,
            status_code: None,
            message: format!(
                "Gesperrt durch --strict-commercial-licenses (Lizenz: {}).",
                profile.license
            ),
            discovered_models: Vec::new(),
        };
    }

    if cfg.security.offline_local_only && profile.location == ModelLocation::Cloud {
        return ProviderTestResult {
            ok: false,
            latency_ms: t0.elapsed().as_secs_f64() * 1000.0,
            status_code: None,
            message: "Offline-Modus („Nur lokale KI“) ist aktiv — Cloud-Verbindungen sind gesperrt.".into(),
            discovered_models: Vec::new(),
        };
    }

    if profile.provider == AiProviderKind::LocalFile {
        let full = resolve_model_target_path_unchecked(cfg, profile);
        let ms = t0.elapsed().as_secs_f64() * 1000.0;
        if full.is_file() {
            let mb = std::fs::metadata(&full)
                .map(|m| m.len() as f64 / (1024.0 * 1024.0))
                .unwrap_or(0.0);
            return ProviderTestResult {
                ok: true,
                latency_ms: ms,
                status_code: None,
                message: format!("Datei gefunden ({mb:.1} MB): {}", full.display()),
                discovered_models: vec![profile.model_name.clone()],
            };
        } else {
            return ProviderTestResult {
                ok: false,
                latency_ms: ms,
                status_code: None,
                message: format!(
                    "Lokale Modelldatei noch nicht vorhanden: {}",
                    full.display()
                ),
                discovered_models: Vec::new(),
            };
        }
    }

    let base = profile.base_url.trim().trim_end_matches('/');
    if base.is_empty() {
        return ProviderTestResult {
            ok: false,
            latency_ms: t0.elapsed().as_secs_f64() * 1000.0,
            status_code: None,
            message: "Keine Base-URL konfiguriert.".into(),
            discovered_models: Vec::new(),
        };
    }
    if let Err(msg) = validate_http_url(base) {
        return ProviderTestResult {
            ok: false,
            latency_ms: t0.elapsed().as_secs_f64() * 1000.0,
            status_code: None,
            message: msg,
            discovered_models: Vec::new(),
        };
    }

    let api_key = profile.resolve_api_key();
    if profile.location == ModelLocation::Cloud && api_key.is_none() {
        let hint = if !profile.api_key_env.trim().is_empty() {
            format!(
                "Kein API-Key eingetragen und Umgebungsvariable {} ist nicht gesetzt.",
                profile.api_key_env
            )
        } else {
            "Kein API-Key eingetragen.".into()
        };
        return ProviderTestResult {
            ok: false,
            latency_ms: t0.elapsed().as_secs_f64() * 1000.0,
            status_code: None,
            message: hint,
            discovered_models: Vec::new(),
        };
    }

    let (probe_url, extra_headers): (String, Vec<String>) = match profile.provider {
        AiProviderKind::Ollama => (format!("{base}/api/tags"), vec![]),
        AiProviderKind::LmStudio | AiProviderKind::LlamaCpp | AiProviderKind::CustomLocal => {
            let url = if base.ends_with("/v1") {
                format!("{base}/models")
            } else {
                format!("{base}/v1/models")
            };
            (url, vec![])
        }
        AiProviderKind::Gemini => {
            let key = api_key.unwrap_or_default();
            (
                format!("{base}/models?pageSize=20"),
                vec![format!("x-goog-api-key: {key}")],
            )
        }
        AiProviderKind::Anthropic => {
            let key = api_key.unwrap_or_default();
            (
                format!("{base}/models"),
                vec![
                    format!("x-api-key: {key}"),
                    "anthropic-version: 2023-06-01".into(),
                ],
            )
        }
        AiProviderKind::Deepgram => {
            let key = api_key.unwrap_or_default();
            (
                format!("{base}/projects"),
                vec![format!("Authorization: Token {key}")],
            )
        }
        AiProviderKind::ElevenLabs => {
            let key = api_key.unwrap_or_default();
            (
                format!("{base}/models"),
                vec![format!("xi-api-key: {key}")],
            )
        }
        AiProviderKind::OpenAi | AiProviderKind::OpenRouter | AiProviderKind::CustomCloud => {
            let key = api_key.unwrap_or_default();
            (
                format!("{base}/models"),
                vec![format!("Authorization: Bearer {key}")],
            )
        }
        AiProviderKind::LocalFile => unreachable!(),
    };

    let timeout_sec = if profile.location == ModelLocation::Local {
        4
    } else {
        8
    };

    let run_probe = |url: &str, headers: &[String]| -> Result<(u16, String, String), String> {
        let mut cfg_stdin = String::new();
        cfg_stdin.push_str(&format!("url = \"{}\"\n", escape_curl_val(url)));
        cfg_stdin.push_str(&format!("max-time = {timeout_sec}\n"));
        cfg_stdin.push_str("silent\nshow-error\n");
        cfg_stdin.push_str("write-out = \"\\n__HTTP_STATUS__:%{http_code}\"\n");
        for h in headers {
            cfg_stdin.push_str(&format!("header = \"{}\"\n", escape_curl_val(h)));
        }
        let mut child = Command::new(crate::app_paths::curl_binary())
            .args(["--config", "-"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("curl konnte nicht gestartet werden: {e}"))?;
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(cfg_stdin.as_bytes());
        }
        let output = child
            .wait_with_output()
            .map_err(|e| format!("Verbindungstest fehlgeschlagen: {e}"))?;
        let stdout = String::from_utf8_lossy(&output.stdout).to_string();
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let (body, status_code) = match stdout.rsplit_once("__HTTP_STATUS__:") {
            Some((b, code_str)) => (b.trim().to_string(), code_str.trim().parse::<u16>().unwrap_or(0)),
            None => (stdout.trim().to_string(), 0),
        };
        if !output.status.success() && status_code == 0 {
            let msg = if profile.location == ModelLocation::Local {
                format!("Lokaler Server nicht erreichbar unter {base} ({stderr}). Läuft der Dienst?")
            } else {
                format!("Netzwerkfehler: {stderr}")
            };
            return Err(msg);
        }
        Ok((status_code, body, stderr))
    };

    let (mut code, mut body, _stderr) = match run_probe(&probe_url, &extra_headers) {
        Ok(res) => res,
        Err(msg) => {
            return ProviderTestResult {
                ok: false,
                latency_ms: t0.elapsed().as_secs_f64() * 1000.0,
                status_code: None,
                message: msg,
                discovered_models: Vec::new(),
            };
        }
    };

    // ElevenLabs scoped API keys often omit `models_read` and return 401 `missing_permissions`
    // on `/v1/models` even though the key is valid for `/v1/voices`, `/v1/user`, or TTS!
    let mut scoped_key_verified_note: Option<String> = None;
    if profile.provider == AiProviderKind::ElevenLabs
        && (code == 401 || code == 403)
        && is_elevenlabs_missing_permissions(&body)
    {
        let mut verified = false;
        for (alt_path, label) in [("/voices", "Stimmen"), ("/user", "Konto")] {
            let alt_url = format!("{base}{alt_path}");
            if let Ok((alt_code, alt_body, _)) = run_probe(&alt_url, &extra_headers)
                && (200..300).contains(&alt_code)
            {
                code = alt_code;
                body = alt_body;
                scoped_key_verified_note = Some(format!(
                    "Verbunden (HTTP {alt_code}) — Scoped ElevenLabs API-Key gültig ({label}-Zugriff aktiv)."
                ));
                verified = true;
                break;
            }
        }
        // ElevenLabs only returns `missing_permissions` AFTER validating the API key itself
        // (invalid keys return `invalid_api_key`). Treat write-only TTS keys as authenticated!
        if !verified {
            let latency_ms = t0.elapsed().as_secs_f64() * 1000.0;
            let detail = extract_provider_error_detail(&body).unwrap_or_default();
            return ProviderTestResult {
                ok: true,
                latency_ms,
                status_code: Some(code),
                message: format!(
                    "ElevenLabs API-Key authentifiziert (eingeschränkte Scopes — {latency_ms:.0} ms). Hinweis: {detail}"
                ),
                discovered_models: vec![profile.model_name.clone()],
            };
        }
    }

    let latency_ms = t0.elapsed().as_secs_f64() * 1000.0;
    let ok = (200..300).contains(&code);
    let discovered = extract_model_names(&body);
    let err_detail = extract_provider_error_detail(&body);

    let message = if let Some(note) = scoped_key_verified_note {
        format!("{note} ({latency_ms:.0} ms)")
    } else if ok {
        if discovered.is_empty() {
            format!("Verbindung erfolgreich (HTTP {code}, {latency_ms:.0} ms).")
        } else {
            format!(
                "Verbunden (HTTP {code}, {latency_ms:.0} ms) — {} Modell(e) erkannt.",
                discovered.len()
            )
        }
    } else if code == 401 || code == 403 {
        if let Some(detail) = err_detail {
            format!("Authentifizierung fehlgeschlagen (HTTP {code}): {detail}")
        } else {
            format!("Authentifizierung fehlgeschlagen (HTTP {code}) — bitte API-Key prüfen.")
        }
    } else if let Some(detail) = err_detail {
        format!("Server antwortete mit HTTP {code}: {detail}")
    } else {
        format!("Server antwortete mit HTTP {code}.")
    };

    ProviderTestResult {
        ok,
        latency_ms,
        status_code: Some(code),
        message,
        discovered_models: discovered.into_iter().take(24).collect(),
    }
}

fn is_elevenlabs_missing_permissions(body: &str) -> bool {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(body) else {
        return false;
    };
    v.pointer("/detail/status")
        .and_then(|s| s.as_str())
        .is_some_and(|s| s == "missing_permissions")
        || v.pointer("/detail/message")
            .and_then(|s| s.as_str())
            .is_some_and(|m| m.to_ascii_lowercase().contains("missing the permission"))
}

fn extract_provider_error_detail(body: &str) -> Option<String> {
    let v = serde_json::from_str::<serde_json::Value>(body).ok()?;
    for ptr in ["/detail/message", "/error/message", "/detail", "/message", "/error"] {
        if let Some(s) = v.pointer(ptr).and_then(|x| x.as_str()) {
            let trimmed = s.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.chars().take(180).collect());
            }
        }
    }
    None
}

pub fn validate_http_url(url: &str) -> Result<(), String> {
    let trimmed = url.trim();
    if !(trimmed.starts_with("http://") || trimmed.starts_with("https://")) {
        return Err("Ungültige URL: Nur http:// oder https:// sind erlaubt.".into());
    }
    if trimmed.chars().any(|c| c.is_control()) {
        return Err("Ungültige URL: Steuerzeichen oder Zeilenumbrüche sind nicht erlaubt.".into());
    }
    Ok(())
}

pub fn escape_curl_val(s: &str) -> String {
    let sanitized: String = s.chars().filter(|c| !c.is_control()).collect();
    sanitized.replace('\\', "\\\\").replace('"', "\\\"")
}

fn extract_model_names(body: &str) -> Vec<String> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(body) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    if let Some(arr) = v.get("models").and_then(|m| m.as_array()) {
        for item in arr {
            if let Some(name) = item.get("name").and_then(|s| s.as_str()) {
                out.push(name.trim_start_matches("models/").to_string());
            } else if let Some(id) = item.get("model_id").and_then(|s| s.as_str()) {
                out.push(id.to_string());
            }
        }
    }
    if let Some(arr) = v.get("data").and_then(|m| m.as_array()) {
        for item in arr {
            if let Some(id) = item.get("id").and_then(|s| s.as_str()) {
                out.push(id.to_string());
            }
        }
    }
    if let Some(arr) = v.get("voices").and_then(|m| m.as_array()) {
        for item in arr {
            if let Some(name) = item.get("name").and_then(|s| s.as_str()) {
                out.push(name.to_string());
            }
        }
    }
    if let Some(arr) = v.as_array() {
        for item in arr {
            if let Some(id) = item.get("model_id").and_then(|s| s.as_str()) {
                out.push(id.to_string());
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secret_masking_and_sentinel_preservation_work() {
        let mut cfg = AdminConfig::default();
        let idx = cfg
            .models
            .iter()
            .position(|m| m.id == "cloud-gemini")
            .expect("cloud-gemini profile present");
        cfg.models[idx].api_key = "AIzaSySecretKey123456".into();

        let view = build_masked_view(&cfg, Path::new("aethercut.admin.json"));
        assert_eq!(view.models[idx].api_key_masked, "••••••••3456");
        assert!(view.models[idx].has_saved_key);

        let mut incoming = cfg.clone();
        incoming.models[idx].api_key = KEEP_SECRET_SENTINEL.into();
        incoming.broadcast.target_lufs = -23.0;
        let merged = merge_preserving_secrets(&cfg, incoming);
        assert_eq!(merged.models[idx].api_key, "AIzaSySecretKey123456");
        assert_eq!(merged.broadcast.target_lufs, -23.0);
    }

    #[test]
    fn offline_mode_and_commercial_policy_block_disallowed_providers() {
        let mut cfg = AdminConfig::default();
        // CrisperWhisper is Non-Commercial -> blocked by default strict_commercial_licenses
        let nc = cfg
            .models
            .iter()
            .find(|m| m.id == "crisper-whisper-nc")
            .unwrap()
            .clone();
        let res_nc = test_provider_connection(&cfg, &nc);
        assert!(!res_nc.ok);
        assert!(res_nc.message.contains("strict-commercial-licenses"));

        // Enable offline mode -> cloud provider must be blocked immediately
        cfg.security.offline_local_only = true;
        let cloud = cfg
            .models
            .iter()
            .find(|m| m.id == "cloud-gemini")
            .unwrap()
            .clone();
        let res_cloud = test_provider_connection(&cfg, &cloud);
        assert!(!res_cloud.ok);
        assert!(res_cloud.message.contains("Offline-Modus"));

        // LGPL must be commercial-safe (regression test for substring GPL bug #7)
        let mut lgpl_model = nc.clone();
        lgpl_model.license = "LGPL-2.1".into();
        assert!(lgpl_model.is_commercial_safe());

        // Curl config directive injection & URL scheme validation (#2)
        assert!(validate_http_url("https://api.example.com/v1").is_ok());
        assert!(validate_http_url("file:///etc/passwd").is_err());
        assert!(validate_http_url("http://127.0.0.1:11434\noutput = /tmp/x").is_err());
        assert!(!escape_curl_val("abc\r\noutput = x").contains('\n'));
    }
}
