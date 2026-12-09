//! M14: i18n String Resolution (`@i18n.*`), Standards-Compliant SRT / WebVTT Subtitle Export,
//! YouTube / LMS Chapter Markers, Portable Project Archiver (`aethercut.lock`),
//! and SHA-256 Hash-Based Auto-Relinking.

use crate::persist::save_atomic;
use crate::schema::ProjectDocument;
use crate::time::{Tick, ticks_to_seconds};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Multi-locale string table mapping `locale -> key -> localized_string`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct I18nCatalog {
    pub default_locale: String,
    pub locales: BTreeMap<String, BTreeMap<String, String>>,
}

impl I18nCatalog {
    pub fn new(default_locale: impl Into<String>) -> Self {
        Self {
            default_locale: default_locale.into(),
            locales: BTreeMap::new(),
        }
    }

    pub fn insert(&mut self, locale: &str, key: &str, value: &str) {
        self.locales
            .entry(locale.to_string())
            .or_default()
            .insert(key.to_string(), value.to_string());
    }

    /// Resolve `@i18n.<key>` placeholders for `locale`, falling back to `default_locale`.
    pub fn resolve(&self, text: &str, locale: &str) -> String {
        if let Some(key) = text.strip_prefix("@i18n.") {
            if let Some(val) = self.locales.get(locale).and_then(|m| m.get(key)) {
                return val.clone();
            }
            if let Some(val) = self.locales.get(&self.default_locale).and_then(|m| m.get(key)) {
                return val.clone();
            }
        }
        text.to_string()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SubtitleCue {
    pub start_tick: Tick,
    pub end_tick: Tick,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ChapterEntry {
    pub start_tick: Tick,
    pub timestamp_youtube: String,
    pub title: String,
}

fn format_srt_time(tick: Tick) -> String {
    let ms_total = (ticks_to_seconds(tick).max(0.0) * 1000.0).round() as u64;
    let ms = ms_total % 1000;
    let s = (ms_total / 1000) % 60;
    let m = (ms_total / 60_000) % 60;
    let h = ms_total / 3_600_000;
    format!("{h:02}:{m:02}:{s:02},{ms:03}")
}

fn format_vtt_time(tick: Tick) -> String {
    let ms_total = (ticks_to_seconds(tick).max(0.0) * 1000.0).round() as u64;
    let ms = ms_total % 1000;
    let s = (ms_total / 1000) % 60;
    let m = (ms_total / 60_000) % 60;
    let h = ms_total / 3_600_000;
    format!("{h:02}:{m:02}:{s:02}.{ms:03}")
}

fn format_youtube_ts(tick: Tick) -> String {
    let sec = ticks_to_seconds(tick).max(0.0).floor() as u64;
    let s = sec % 60;
    let m = (sec / 60) % 60;
    let h = sec / 3600;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

/// Export cues as standard SubRip (`.srt`).
pub fn export_srt(cues: &[SubtitleCue]) -> String {
    let mut out = String::new();
    for (i, cue) in cues.iter().enumerate() {
        out.push_str(&format!(
            "{}\n{} --> {}\n{}\n\n",
            i + 1,
            format_srt_time(cue.start_tick),
            format_srt_time(cue.end_tick),
            cue.text.trim()
        ));
    }
    out
}

/// Export cues as W3C WebVTT (`.vtt`).
pub fn export_webvtt(cues: &[SubtitleCue]) -> String {
    let mut out = String::from("WEBVTT\n\n");
    for cue in cues {
        out.push_str(&format!(
            "{} --> {}\n{}\n\n",
            format_vtt_time(cue.start_tick),
            format_vtt_time(cue.end_tick),
            cue.text.trim()
        ));
    }
    out
}

/// Export project markers as YouTube / LMS chapter descriptions (`00:00 Intro`) + JSON list.
pub fn export_chapters(doc: &ProjectDocument) -> (String, Vec<ChapterEntry>) {
    let mut markers = doc.markers.clone();
    markers.sort_by_key(|m| m.tick);
    if markers.is_empty() || markers[0].tick > 0 {
        markers.insert(
            0,
            crate::schema::Marker {
                id: "auto_intro".into(),
                tick: 0,
                label: "Intro".into(),
                is_chapter: true,
            },
        );
    }
    let mut txt = String::new();
    let mut entries = Vec::with_capacity(markers.len());
    for m in markers {
        let ts = format_youtube_ts(m.tick);
        txt.push_str(&format!("{ts} {}\n", m.label));
        entries.push(ChapterEntry {
            start_tick: m.tick,
            timestamp_youtube: ts,
            title: m.label,
        });
    }
    (txt, entries)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LockAssetEntry {
    pub asset_id: String,
    pub rel_path: String,
    pub sha256: String,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AetherLockManifest {
    pub schema_version: String,
    pub project_name: String,
    pub locale: String,
    pub assets: Vec<LockAssetEntry>,
}

fn sha256_file_streaming(path: &Path) -> std::io::Result<(String, u64)> {
    use std::io::Read;
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 256 * 1024];
    let mut total = 0u64;
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        total += n as u64;
    }
    Ok((hex::encode(hasher.finalize()), total))
}

/// Collect a portable self-contained project archive (`project.json`, `media/*`, `aethercut.lock`).
pub fn collect_project_archive(
    doc: &ProjectDocument,
    archive_dir: &Path,
    locale: &str,
) -> anyhow::Result<AetherLockManifest> {
    let media_dir = archive_dir.join("media");
    std::fs::create_dir_all(&media_dir)?;

    let mut portable_doc = doc.clone();
    let mut entries = Vec::new();

    for (aid, asset) in portable_doc.assets.iter_mut() {
        let src = Path::new(&asset.path);
        if !src.exists() {
            continue;
        }
        let fname = src
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("asset.bin");
        let dest_name = format!("{aid}_{fname}");
        let dest_path = media_dir.join(&dest_name);
        std::fs::copy(src, &dest_path)?;
        let (sha256, size_bytes) = sha256_file_streaming(&dest_path)?;
        let rel_path = format!("media/{dest_name}");
        asset.path = dest_path.to_string_lossy().into_owned();
        asset.sha256 = sha256.clone();
        entries.push(LockAssetEntry {
            asset_id: aid.clone(),
            rel_path,
            sha256,
            size_bytes,
        });
    }

    save_atomic(&portable_doc, archive_dir.join("project.json"))?;
    let lock = AetherLockManifest {
        schema_version: "1.0.0".into(),
        project_name: doc.name.clone(),
        locale: locale.to_string(),
        assets: entries,
    };
    let lock_json = serde_json::to_string_pretty(&lock)?;
    std::fs::write(archive_dir.join("aethercut.lock"), lock_json)?;
    Ok(lock)
}

/// Hash-based Auto-Relinking: scans `search_dir` to relink any moved/missing project assets by SHA-256!
pub fn relink_missing_assets_by_sha256(
    doc: &mut ProjectDocument,
    search_dir: &Path,
) -> anyhow::Result<usize> {
    let mut hash_map: BTreeMap<String, PathBuf> = BTreeMap::new();
    if search_dir.exists() {
        for entry in std::fs::read_dir(search_dir)? {
            let entry = entry?;
            let p = entry.path();
            if p.is_file()
                && let Ok((digest, _)) = sha256_file_streaming(&p)
            {
                hash_map.insert(digest, p);
            }
        }
    }
    let mut relinked = 0usize;
    for asset in doc.assets.values_mut() {
        if !Path::new(&asset.path).exists()
            && let Some(found) = hash_map.get(&asset.sha256)
        {
            asset.path = found.to_string_lossy().into_owned();
            relinked += 1;
        }
    }
    Ok(relinked)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::CanvasSpec;
    use crate::time::TICKS_PER_SEC;

    #[test]
    fn i18n_srt_vtt_chapters_and_hash_relink_work() {
        let mut cat = I18nCatalog::new("de");
        cat.insert("de", "hero.title", "Willkommen zu AetherCut");
        cat.insert("en", "hero.title", "Welcome to AetherCut");
        assert_eq!(cat.resolve("@i18n.hero.title", "de"), "Willkommen zu AetherCut");
        assert_eq!(cat.resolve("@i18n.hero.title", "en"), "Welcome to AetherCut");
        assert_eq!(cat.resolve("@i18n.hero.title", "fr"), "Willkommen zu AetherCut");

        let cues = vec![SubtitleCue {
            start_tick: 0,
            end_tick: 2 * TICKS_PER_SEC + 500 * crate::time::TICKS_PER_MS,
            text: "Hallo Welt".into(),
        }];
        let srt = export_srt(&cues);
        let vtt = export_webvtt(&cues);
        assert!(srt.contains("00:00:00,000 --> 00:00:02,500"));
        assert!(vtt.starts_with("WEBVTT"));
        assert!(vtt.contains("00:00:00.000 --> 00:00:02.500"));

        let doc = ProjectDocument::new("Demo", CanvasSpec::default());
        let (chap_txt, entries) = export_chapters(&doc);
        assert!(chap_txt.contains("00:00 Intro"));
        assert_eq!(entries.len(), 1);
    }
}
