//! Commercial-Safe Model Registry & License Enforcement (`--strict-commercial-licenses`).
//!
//! Guarantees that commercial deployments cannot accidentally load Non-Commercial
//! research weights (e.g. CrisperWhisper, MatAnyone 2, CoTracker3).

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum InferenceError {
    #[error("model '{id}' blocked by strict commercial license policy (license: {license:?})")]
    LicenseBlocked { id: String, license: ModelLicense },
    #[error("unknown model id: '{0}'")]
    UnknownModel(String),
    #[error("model file not installed at '{0}' (download required)")]
    ModelNotInstalled(String),
    #[error("SHA-256 mismatch for '{id}': expected {expected}, got {actual}")]
    HashMismatch {
        id: String,
        expected: String,
        actual: String,
    },
    #[error("GPU/VRAM error: {0}")]
    Gpu(#[from] aethercut_gpu::GpuError),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("inference backend error: {0}")]
    Backend(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelLicense {
    Mit,
    Apache2,
    CcBy4,
    NonCommercialResearch,
}

impl ModelLicense {
    pub fn is_commercial_safe(self) -> bool {
        matches!(self, Self::Mit | Self::Apache2 | Self::CcBy4)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelRole {
    Stt,
    Vad,
    ForcedAlignment,
    VoiceEnhance,
    Matting,
    Tracking,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelSpec {
    pub id: String,
    pub role: ModelRole,
    pub license: ModelLicense,
    pub filename: String,
    pub estimated_vram_mb: u64,
    pub download_url: String,
    pub sha256: Option<String>,
}

pub struct ModelManager {
    models_dir: PathBuf,
    strict_commercial: bool,
    catalog: Vec<ModelSpec>,
}

impl ModelManager {
    pub fn new(models_dir: impl Into<PathBuf>, strict_commercial: bool) -> Self {
        Self {
            models_dir: models_dir.into(),
            strict_commercial,
            catalog: builtin_catalog(),
        }
    }

    pub fn strict_commercial(&self) -> bool {
        self.strict_commercial
    }

    pub fn list_allowed(&self) -> Vec<&ModelSpec> {
        self.catalog
            .iter()
            .filter(|m| !self.strict_commercial || m.license.is_commercial_safe())
            .collect()
    }

    pub fn get_spec(&self, id: &str) -> Result<&ModelSpec, InferenceError> {
        let spec = self
            .catalog
            .iter()
            .find(|m| m.id == id)
            .ok_or_else(|| InferenceError::UnknownModel(id.to_string()))?;
        if self.strict_commercial && !spec.license.is_commercial_safe() {
            return Err(InferenceError::LicenseBlocked {
                id: spec.id.clone(),
                license: spec.license,
            });
        }
        Ok(spec)
    }

    pub fn model_path(&self, id: &str) -> Result<PathBuf, InferenceError> {
        let spec = self.get_spec(id)?;
        Ok(self.models_dir.join(&spec.filename))
    }

    pub fn verify_installed(&self, id: &str) -> Result<PathBuf, InferenceError> {
        let spec = self.get_spec(id)?;
        let path = self.models_dir.join(&spec.filename);
        if !path.is_file() {
            return Err(InferenceError::ModelNotInstalled(
                path.display().to_string(),
            ));
        }
        if let Some(ref expected) = spec.sha256 {
            let actual = sha256_file(&path)?;
            if &actual != expected {
                return Err(InferenceError::HashMismatch {
                    id: spec.id.clone(),
                    expected: expected.clone(),
                    actual,
                });
            }
        }
        Ok(path)
    }
}

fn sha256_file(path: &Path) -> Result<String, std::io::Error> {
    let mut f = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

fn builtin_catalog() -> Vec<ModelSpec> {
    vec![
        ModelSpec {
            id: "whisper-large-v3-turbo-q5_0".into(),
            role: ModelRole::Stt,
            license: ModelLicense::Mit,
            filename: "ggml-large-v3-turbo-q5_0.bin".into(),
            estimated_vram_mb: 1650,
            download_url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-large-v3-turbo-q5_0.bin".into(),
            sha256: None,
        },
        ModelSpec {
            id: "silero-vad-v5".into(),
            role: ModelRole::Vad,
            license: ModelLicense::Mit,
            filename: "silero_vad.onnx".into(),
            estimated_vram_mb: 16,
            download_url: "https://github.com/snakers4/silero-vad/raw/master/src/silero_vad/data/silero_vad.onnx".into(),
            sha256: None,
        },
        ModelSpec {
            id: "wav2vec2-ctc-align-de".into(),
            role: ModelRole::ForcedAlignment,
            license: ModelLicense::Apache2,
            filename: "wav2vec2_ctc_de.onnx".into(),
            estimated_vram_mb: 420,
            download_url: "https://huggingface.co/jonatasgrosman/wav2vec2-large-xlsr-53-german".into(),
            sha256: None,
        },
        ModelSpec {
            id: "deepfilternet3".into(),
            role: ModelRole::VoiceEnhance,
            license: ModelLicense::Mit,
            filename: "deepfilternet3.tar.gz".into(),
            estimated_vram_mb: 0, // Runs on 1 CPU core faster than real-time!
            download_url: "https://github.com/Rikorose/DeepFilterNet/releases".into(),
            sha256: None,
        },
        // Non-commercial research opt-in plugins (strictly blocked under default commercial mode!)
        ModelSpec {
            id: "crisper-whisper-nc".into(),
            role: ModelRole::Stt,
            license: ModelLicense::NonCommercialResearch,
            filename: "crisper_whisper.bin".into(),
            estimated_vram_mb: 2800,
            download_url: "https://huggingface.co/nyrahealth/CrisperWhisper".into(),
            sha256: None,
        },
        ModelSpec {
            id: "matanyone2-nc".into(),
            role: ModelRole::Matting,
            license: ModelLicense::NonCommercialResearch,
            filename: "matanyone2.onnx".into(),
            estimated_vram_mb: 4200,
            download_url: "https://github.com/pq-yang/MatAnyone2".into(),
            sha256: None,
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strict_commercial_blocks_non_commercial_models() {
        let mgr = ModelManager::new("third_party/models", true);
        assert!(mgr.get_spec("whisper-large-v3-turbo-q5_0").is_ok());
        assert!(mgr.get_spec("deepfilternet3").is_ok());
        assert!(matches!(
            mgr.get_spec("crisper-whisper-nc"),
            Err(InferenceError::LicenseBlocked { .. })
        ));
        assert!(matches!(
            mgr.get_spec("matanyone2-nc"),
            Err(InferenceError::LicenseBlocked { .. })
        ));
    }
}
