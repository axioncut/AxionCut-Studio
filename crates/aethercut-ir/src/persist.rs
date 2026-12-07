//! Crash-safe atomic project persistence (`.tmp` -> `sync_all` -> `rename`).

use crate::ops::IrError;
use crate::schema::ProjectDocument;
use std::fs::{self, File};
use std::io::Write;
use std::path::Path;

pub fn save_atomic(doc: &ProjectDocument, path: impl AsRef<Path>) -> Result<(), IrError> {
    let path = path.as_ref();
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    let tmp_path = path.with_extension("aethercut.tmp");
    let json = serde_json::to_vec_pretty(doc)?;
    {
        let mut file = File::create(&tmp_path)?;
        file.write_all(&json)?;
        file.sync_all()?;
    }
    // On Windows, fs::rename fails if target exists; remove target atomically or replace.
    if path.exists() {
        let backup = path.with_extension("aethercut.bak");
        let _ = fs::remove_file(&backup);
        fs::rename(path, &backup)?;
        if let Err(e) = fs::rename(&tmp_path, path) {
            let _ = fs::rename(&backup, path);
            return Err(IrError::Io(e));
        }
        let _ = fs::remove_file(&backup);
    } else {
        fs::rename(&tmp_path, path)?;
    }
    Ok(())
}

pub fn load_project(path: impl AsRef<Path>) -> Result<ProjectDocument, IrError> {
    let bytes = fs::read(path)?;
    let doc: ProjectDocument = serde_json::from_slice(&bytes)?;
    // Validate all effect DAGs on load
    for track in &doc.tracks {
        for clip in &track.clips {
            clip.fx_graph.topological_order()?;
        }
    }
    Ok(doc)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::CanvasSpec;

    #[test]
    fn atomic_save_and_reload_roundtrip() {
        let dir = std::env::temp_dir().join("aethercut_ir_persist_test");
        let _ = fs::remove_dir_all(&dir);
        let file = dir.join("project.json");
        let doc = ProjectDocument::new("Persist Demo", CanvasSpec::default());
        save_atomic(&doc, &file).unwrap();
        // Second save tests overwrite path on Windows
        save_atomic(&doc, &file).unwrap();
        let loaded = load_project(&file).unwrap();
        assert_eq!(loaded.project_id, doc.project_id);
        assert_eq!(loaded.name, "Persist Demo");
        let _ = fs::remove_dir_all(&dir);
    }
}
