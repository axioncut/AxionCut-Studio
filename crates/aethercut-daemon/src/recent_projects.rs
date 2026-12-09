//! Persistent Recent-Projects Store (`aethercut.recent.json`), Project Metadata Inspector,
//! and Native OS File Manager Dialogs (Open / Save As / Reveal in Explorer).

use aethercut_ir::{ProjectDocument, TICKS_PER_SEC};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_RECENT_ENTRIES: usize = 24;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecentProjectEntry {
    pub name: String,
    pub path: String,
    pub last_opened_unix: u64,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default = "def_w")]
    pub width: u32,
    #[serde(default = "def_h")]
    pub height: u32,
    #[serde(default = "def_fps_num")]
    pub fps_num: u32,
    #[serde(default = "def_fps_den")]
    pub fps_den: u32,
    #[serde(default)]
    pub duration_sec: f64,
    #[serde(default)]
    pub track_count: usize,
    #[serde(default)]
    pub clip_count: usize,
}

fn def_w() -> u32 {
    1920
}
fn def_h() -> u32 {
    1080
}
fn def_fps_num() -> u32 {
    30
}
fn def_fps_den() -> u32 {
    1
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RecentProjectsData {
    #[serde(default)]
    pub entries: Vec<RecentProjectEntry>,
}

#[derive(Debug, Clone, Serialize)]
pub struct InspectedProjectInfo {
    pub name: String,
    pub path: String,
    pub exists: bool,
    pub pinned: bool,
    pub last_opened_unix: u64,
    pub modified_unix: u64,
    pub file_size_bytes: u64,
    pub width: u32,
    pub height: u32,
    pub fps_num: u32,
    pub fps_den: u32,
    pub duration_sec: f64,
    pub track_count: usize,
    pub clip_count: usize,
}

pub fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn normalize_path_string(p: &Path) -> String {
    let abs = std::fs::canonicalize(p).unwrap_or_else(|_| {
        if p.is_absolute() {
            p.to_path_buf()
        } else {
            std::env::current_dir()
                .map(|cwd| cwd.join(p))
                .unwrap_or_else(|_| p.to_path_buf())
        }
    });
    abs.to_string_lossy()
        .trim_start_matches(r"\\?\")
        .to_string()
}

pub fn load_recent(path: &Path) -> RecentProjectsData {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str::<RecentProjectsData>(&s).ok())
        .unwrap_or_default()
}

pub fn save_recent(path: &Path, data: &RecentProjectsData) -> anyhow::Result<()> {
    let tmp = path.with_extension("recent.tmp");
    let json = serde_json::to_string_pretty(data)?;
    std::fs::write(&tmp, json)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

/// Record a project as recently opened/saved (moves to top while preserving `pinned` status).
pub fn record_project(
    store_path: &Path,
    data: &mut RecentProjectsData,
    doc: &ProjectDocument,
    project_path: &Path,
) {
    let norm = normalize_path_string(project_path);
    let norm_lower = norm.to_lowercase();
    let prev_pinned = data
        .entries
        .iter()
        .find(|e| e.path.to_lowercase() == norm_lower)
        .map(|e| e.pinned)
        .unwrap_or(false);

    data.entries
        .retain(|e| e.path.to_lowercase() != norm_lower);

    let clip_count: usize = doc.tracks.iter().map(|t| t.clips.len()).sum();
    let duration_sec = (doc.total_duration_ticks() as f64) / (TICKS_PER_SEC as f64);

    data.entries.insert(
        0,
        RecentProjectEntry {
            name: doc.name.clone(),
            path: norm,
            last_opened_unix: now_unix(),
            pinned: prev_pinned,
            width: doc.canvas.width,
            height: doc.canvas.height,
            fps_num: doc.canvas.fps.num,
            fps_den: doc.canvas.fps.den,
            duration_sec,
            track_count: doc.tracks.len(),
            clip_count,
        },
    );

    // Keep all pinned entries plus the newest unpinned entries up to MAX_RECENT_ENTRIES
    if data.entries.len() > MAX_RECENT_ENTRIES {
        let mut kept = Vec::with_capacity(MAX_RECENT_ENTRIES);
        for e in &data.entries {
            if e.pinned || kept.len() < MAX_RECENT_ENTRIES {
                kept.push(e.clone());
            }
        }
        data.entries = kept;
    }
    let _ = save_recent(store_path, data);
}

pub fn set_pinned(
    store_path: &Path,
    data: &mut RecentProjectsData,
    project_path: &str,
    pinned: bool,
) -> bool {
    let target = project_path.to_lowercase();
    if let Some(entry) = data.entries.iter_mut().find(|e| e.path.to_lowercase() == target) {
        entry.pinned = pinned;
        let _ = save_recent(store_path, data);
        return true;
    }
    // If the project was discovered on disk and not yet in recent list, inspect & insert it pinned
    let p = Path::new(project_path);
    if let Some(info) = inspect_project_file(p, pinned, now_unix()) {
        data.entries.push(RecentProjectEntry {
            name: info.name,
            path: info.path,
            last_opened_unix: info.last_opened_unix,
            pinned,
            width: info.width,
            height: info.height,
            fps_num: info.fps_num,
            fps_den: info.fps_den,
            duration_sec: info.duration_sec,
            track_count: info.track_count,
            clip_count: info.clip_count,
        });
        let _ = save_recent(store_path, data);
        return true;
    }
    false
}

pub fn remove_recent(store_path: &Path, data: &mut RecentProjectsData, project_path: &str) -> bool {
    let target = project_path.to_lowercase();
    let before = data.entries.len();
    data.entries.retain(|e| e.path.to_lowercase() != target);
    let changed = data.entries.len() != before;
    if changed {
        let _ = save_recent(store_path, data);
    }
    changed
}

/// Inspect an AetherCut project `.json` file on disk and extract studio metadata safely.
pub fn inspect_project_file(
    path: &Path,
    pinned: bool,
    last_opened_unix: u64,
) -> Option<InspectedProjectInfo> {
    let meta = std::fs::metadata(path).ok()?;
    let file_size_bytes = meta.len();
    let modified_unix = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);

    let txt = std::fs::read_to_string(path).ok()?;
    let val: serde_json::Value = serde_json::from_str(&txt).ok()?;
    if val.get("schema_version").is_none() || val.get("tracks").is_none() {
        return None;
    }

    let name = val
        .get("name")
        .and_then(|n| n.as_str())
        .unwrap_or("Unbenanntes Projekt")
        .to_string();
    let canvas = val.get("canvas");
    let width = canvas
        .and_then(|c| c.get("width"))
        .and_then(|x| x.as_u64())
        .unwrap_or(1920) as u32;
    let height = canvas
        .and_then(|c| c.get("height"))
        .and_then(|x| x.as_u64())
        .unwrap_or(1080) as u32;
    let fps_num = canvas
        .and_then(|c| c.get("fps"))
        .and_then(|f| f.get("num"))
        .and_then(|x| x.as_u64())
        .unwrap_or(30) as u32;
    let fps_den = canvas
        .and_then(|c| c.get("fps"))
        .and_then(|f| f.get("den"))
        .and_then(|x| x.as_u64())
        .unwrap_or(1)
        .max(1) as u32;

    let tracks = val.get("tracks").and_then(|t| t.as_array());
    let track_count = tracks.map(|a| a.len()).unwrap_or(0);
    let mut clip_count = 0usize;
    let mut max_end_ticks: i64 = 0;
    if let Some(trs) = tracks {
        for tr in trs {
            if let Some(clips) = tr.get("clips").and_then(|c| c.as_array()) {
                clip_count += clips.len();
                for c in clips {
                    let s = c.get("timeline_start").and_then(|v| v.as_i64()).unwrap_or(0);
                    let d = c.get("duration").and_then(|v| v.as_i64()).unwrap_or(0);
                    max_end_ticks = max_end_ticks.max(s.saturating_add(d));
                }
            }
        }
    }
    let duration_sec = (max_end_ticks as f64) / (TICKS_PER_SEC as f64);

    Some(InspectedProjectInfo {
        name,
        path: normalize_path_string(path),
        exists: true,
        pinned,
        last_opened_unix: if last_opened_unix > 0 {
            last_opened_unix
        } else {
            modified_unix
        },
        modified_unix,
        file_size_bytes,
        width,
        height,
        fps_num,
        fps_den,
        duration_sec,
        track_count,
        clip_count,
    })
}

/// Convert a persisted `RecentProjectEntry` into live `InspectedProjectInfo` (handles missing files gracefully).
pub fn enrich_recent_entry(entry: &RecentProjectEntry) -> InspectedProjectInfo {
    let p = Path::new(&entry.path);
    if let Some(live) = inspect_project_file(p, entry.pinned, entry.last_opened_unix) {
        live
    } else {
        InspectedProjectInfo {
            name: entry.name.clone(),
            path: entry.path.clone(),
            exists: false,
            pinned: entry.pinned,
            last_opened_unix: entry.last_opened_unix,
            modified_unix: 0,
            file_size_bytes: 0,
            width: entry.width,
            height: entry.height,
            fps_num: entry.fps_num,
            fps_den: entry.fps_den,
            duration_sec: entry.duration_sec,
            track_count: entry.track_count,
            clip_count: entry.clip_count,
        }
    }
}

fn escape_ps_single_quoted(s: &str) -> String {
    s.replace('\'', "''")
}

/// Open a native Windows Explorer Open-File Dialog (always brought to front over Firefox!).
pub fn open_native_project_dialog(initial_dir: Option<&Path>) -> anyhow::Result<Option<PathBuf>> {
    #[cfg(target_os = "windows")]
    {
        let init_line = initial_dir
            .filter(|d| d.is_dir())
            .map(|d| {
                format!(
                    "$dlg.InitialDirectory = '{}';",
                    escape_ps_single_quoted(&normalize_path_string(d))
                )
            })
            .unwrap_or_default();

        let script = format!(
            "[Console]::OutputEncoding = [System.Text.Encoding]::UTF8; \
             Add-Type -AssemblyName System.Windows.Forms; \
             $owner = New-Object System.Windows.Forms.Form; \
             $owner.TopMost = $true; $owner.StartPosition = 'CenterScreen'; \
             $owner.ShowInTaskbar = $false; $owner.Opacity = 0; $owner.Width = 1; $owner.Height = 1; \
             $dlg = New-Object System.Windows.Forms.OpenFileDialog; \
             $dlg.Title = 'AetherCut Projekt öffnen'; \
             $dlg.Filter = 'AetherCut Projekte (*.aethercut.json;*.json)|*.aethercut.json;*.json|Alle Dateien (*.*)|*.*'; \
             $dlg.CheckFileExists = $true; \
             {init_line} \
             $owner.Show(); $owner.Activate(); \
             $res = $dlg.ShowDialog($owner); \
             $owner.Close(); $owner.Dispose(); \
             if ($res -eq [System.Windows.Forms.DialogResult]::OK) {{ Write-Output $dlg.FileName }}"
        );

        let output = std::process::Command::new("powershell.exe")
            .args(["-NoProfile", "-STA", "-WindowStyle", "Hidden", "-Command", &script])
            .output()?;
        if !output.status.success() {
            let err = String::from_utf8_lossy(&output.stderr);
            anyhow::bail!("Windows-Dateidialog fehlgeschlagen: {err}");
        }
        let chosen = String::from_utf8_lossy(&output.stdout).trim().to_string();
        if chosen.is_empty() {
            Ok(None)
        } else {
            Ok(Some(PathBuf::from(chosen)))
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = initial_dir;
        anyhow::bail!("Nativer Dateidialog wird aktuell auf Windows unterstützt")
    }
}

/// Open a native Windows Explorer Save-File Dialog for Save As / New Project location.
pub fn save_native_project_dialog(
    initial_dir: Option<&Path>,
    default_name: Option<&str>,
) -> anyhow::Result<Option<PathBuf>> {
    #[cfg(target_os = "windows")]
    {
        let init_line = initial_dir
            .filter(|d| d.is_dir())
            .map(|d| {
                format!(
                    "$dlg.InitialDirectory = '{}';",
                    escape_ps_single_quoted(&normalize_path_string(d))
                )
            })
            .unwrap_or_default();
        let file_line = default_name
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .map(|s| format!("$dlg.FileName = '{}';", escape_ps_single_quoted(s)))
            .unwrap_or_else(|| "$dlg.FileName = 'projekt.aethercut.json';".to_string());

        let script = format!(
            "[Console]::OutputEncoding = [System.Text.Encoding]::UTF8; \
             Add-Type -AssemblyName System.Windows.Forms; \
             $owner = New-Object System.Windows.Forms.Form; \
             $owner.TopMost = $true; $owner.StartPosition = 'CenterScreen'; \
             $owner.ShowInTaskbar = $false; $owner.Opacity = 0; $owner.Width = 1; $owner.Height = 1; \
             $dlg = New-Object System.Windows.Forms.SaveFileDialog; \
             $dlg.Title = 'AetherCut Projekt speichern unter'; \
             $dlg.Filter = 'AetherCut Projekt (*.aethercut.json)|*.aethercut.json|JSON Datei (*.json)|*.json'; \
             $dlg.DefaultExt = 'json'; \
             $dlg.OverwritePrompt = $true; \
             {init_line} \
             {file_line} \
             $owner.Show(); $owner.Activate(); \
             $res = $dlg.ShowDialog($owner); \
             $owner.Close(); $owner.Dispose(); \
             if ($res -eq [System.Windows.Forms.DialogResult]::OK) {{ Write-Output $dlg.FileName }}"
        );

        let output = std::process::Command::new("powershell.exe")
            .args(["-NoProfile", "-STA", "-WindowStyle", "Hidden", "-Command", &script])
            .output()?;
        if !output.status.success() {
            let err = String::from_utf8_lossy(&output.stderr);
            anyhow::bail!("Windows-Speicherdialog fehlgeschlagen: {err}");
        }
        let chosen = String::from_utf8_lossy(&output.stdout).trim().to_string();
        if chosen.is_empty() {
            Ok(None)
        } else {
            Ok(Some(PathBuf::from(chosen)))
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (initial_dir, default_name);
        anyhow::bail!("Nativer Speicherdialog wird aktuell auf Windows unterstützt")
    }
}

/// Reveal a project file in Windows Explorer (selects the file directly).
pub fn reveal_in_explorer(path: &Path) -> anyhow::Result<()> {
    #[cfg(target_os = "windows")]
    {
        let norm = normalize_path_string(path);
        if path.exists() {
            std::process::Command::new("explorer.exe")
                .arg(format!("/select,{norm}"))
                .spawn()?;
        } else if let Some(parent) = path.parent().filter(|p| p.exists()) {
            std::process::Command::new("explorer.exe")
                .arg(normalize_path_string(parent))
                .spawn()?;
        } else {
            anyhow::bail!("Pfad existiert nicht: {norm}");
        }
        Ok(())
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = path;
        anyhow::bail!("Explorer-Anzeige nur auf Windows unterstützt")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aethercut_ir::{CanvasSpec, save_atomic};
    use uuid::Uuid;

    #[test]
    fn recent_projects_records_orders_pins_and_removes() {
        let dir = std::env::temp_dir().join(format!("aethercut_recent_{}", Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        let store_path = dir.join("aethercut.recent.json");

        let p1 = dir.join("p1.aethercut.json");
        let p2 = dir.join("p2.aethercut.json");
        let p3 = dir.join("p3.aethercut.json");
        let p4 = dir.join("p4.aethercut.json");

        let d1 = ProjectDocument::new("Projekt Eins", CanvasSpec::default());
        let d2 = ProjectDocument::new("Projekt Zwei", CanvasSpec::default());
        let d3 = ProjectDocument::new("Projekt Drei", CanvasSpec::default());
        let d4 = ProjectDocument::new("Projekt Vier", CanvasSpec::default());
        save_atomic(&d1, &p1).unwrap();
        save_atomic(&d2, &p2).unwrap();
        save_atomic(&d3, &p3).unwrap();
        save_atomic(&d4, &p4).unwrap();

        let mut data = load_recent(&store_path);
        record_project(&store_path, &mut data, &d1, &p1);
        record_project(&store_path, &mut data, &d2, &p2);
        record_project(&store_path, &mut data, &d3, &p3);
        record_project(&store_path, &mut data, &d4, &p4);

        let reloaded = load_recent(&store_path);
        assert_eq!(reloaded.entries.len(), 4);
        assert_eq!(reloaded.entries[0].name, "Projekt Vier");
        assert_eq!(reloaded.entries[1].name, "Projekt Drei");
        assert_eq!(reloaded.entries[2].name, "Projekt Zwei");
        assert_eq!(reloaded.entries[3].name, "Projekt Eins");

        // Pin Projekt Eins and verify persistence
        assert!(set_pinned(&store_path, &mut data, &normalize_path_string(&p1), true));
        let reloaded2 = load_recent(&store_path);
        assert!(reloaded2.entries.iter().find(|e| e.name == "Projekt Eins").unwrap().pinned);

        // Remove Projekt Zwei
        assert!(remove_recent(&store_path, &mut data, &normalize_path_string(&p2)));
        assert_eq!(load_recent(&store_path).entries.len(), 3);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
