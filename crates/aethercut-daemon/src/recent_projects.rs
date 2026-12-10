//! Persistent Recent-Projects Store (`aethercut.recent.json`), Project Metadata Inspector,
//! and Native OS File Manager Dialogs (Open / Save As / Reveal in Explorer).

use aethercut_ir::{ProjectDocument, TICKS_PER_SEC};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_RECENT_ENTRIES: usize = 24;
static NATIVE_DIALOG_BUSY: AtomicBool = AtomicBool::new(false);

struct DialogBusyGuard;
impl DialogBusyGuard {
    fn acquire() -> anyhow::Result<Self> {
        if NATIVE_DIALOG_BUSY
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            anyhow::bail!("Ein Windows-Dateidialog ist bereits geöffnet.");
        }
        Ok(Self)
    }
}
impl Drop for DialogBusyGuard {
    fn drop(&mut self) {
        NATIVE_DIALOG_BUSY.store(false, Ordering::SeqCst);
    }
}

/// Query the current Windows desktop name (e.g. `"Default"` on the visible user desktop,
/// or `"exebox-..."` / `"Service-..."` on an isolated background desktop).
pub fn current_desktop_name() -> String {
    #[cfg(target_os = "windows")]
    {
        use std::ffi::c_void;
        const UOI_NAME: u32 = 2;
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetCurrentThreadId() -> u32;
        }
        #[link(name = "user32")]
        unsafe extern "system" {
            fn GetThreadDesktop(dw_thread_id: u32) -> *mut c_void;
            fn GetUserObjectInformationW(
                h_obj: *mut c_void,
                n_index: u32,
                pv_info: *mut c_void,
                n_length: u32,
                lpn_length_needed: *mut u32,
            ) -> i32;
        }
        unsafe {
            let h_desk = GetThreadDesktop(GetCurrentThreadId());
            if h_desk.is_null() {
                return "unknown".to_string();
            }
            let mut buf = [0u16; 256];
            let mut needed: u32 = 0;
            let ok = GetUserObjectInformationW(
                h_desk,
                UOI_NAME,
                buf.as_mut_ptr() as *mut c_void,
                (buf.len() * std::mem::size_of::<u16>()) as u32,
                &mut needed,
            );
            if ok != 0 {
                let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
                return String::from_utf16_lossy(&buf[..len]);
            }
            "unknown".to_string()
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        "non-windows".to_string()
    }
}

/// Returns `true` only when the server is attached to the visible interactive Windows desktop
/// (`Default`). Background/isolated sessions (e.g. `exebox-*` or Windows services) cannot display
/// visible native WinForms dialogs on the user's screen and must use the built-in Studio Explorer.
pub fn is_interactive_desktop() -> bool {
    #[cfg(target_os = "windows")]
    {
        current_desktop_name().eq_ignore_ascii_case("Default")
    }
    #[cfg(not(target_os = "windows"))]
    {
        false
    }
}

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
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("recent.tmp");
    let bak = path.with_extension("recent.bak");
    let json = serde_json::to_string_pretty(data)?;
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
    if !path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("json"))
    {
        return None;
    }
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
    if !val.get("schema_version").is_some_and(|v| v.is_string())
        || !val.get("tracks").is_some_and(|v| v.is_array())
        || !val.get("canvas").is_some_and(|v| v.is_object())
        || !val.get("assets").is_some_and(|v| v.is_object())
    {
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

/// Open a native Windows Explorer Open-File Dialog (only when attached to the interactive desktop).
pub fn open_native_project_dialog(initial_dir: Option<&Path>) -> anyhow::Result<Option<PathBuf>> {
    #[cfg(target_os = "windows")]
    {
        if !is_interactive_desktop() {
            anyhow::bail!(
                "Nativer Windows-Dialog nicht verfügbar (Hintergrund-Desktop '{}') — bitte den Studio Datei-Explorer verwenden.",
                current_desktop_name()
            );
        }
        let _busy = DialogBusyGuard::acquire()?;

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
             [System.Windows.Forms.Application]::EnableVisualStyles(); \
             $owner = New-Object System.Windows.Forms.Form; \
             $owner.TopMost = $true; $owner.StartPosition = 'Manual'; \
             $owner.Location = New-Object System.Drawing.Point(-32000, -32000); \
             $owner.Size = New-Object System.Drawing.Size(1, 1); \
             $owner.ShowInTaskbar = $true; $owner.Text = 'AetherCut Projekt öffnen'; \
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
        if !is_interactive_desktop() {
            anyhow::bail!(
                "Nativer Windows-Speicherdialog nicht verfügbar (Hintergrund-Desktop '{}') — bitte den Studio Datei-Explorer verwenden.",
                current_desktop_name()
            );
        }
        let _busy = DialogBusyGuard::acquire()?;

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
             [System.Windows.Forms.Application]::EnableVisualStyles(); \
             $owner = New-Object System.Windows.Forms.Form; \
             $owner.TopMost = $true; $owner.StartPosition = 'Manual'; \
             $owner.Location = New-Object System.Drawing.Point(-32000, -32000); \
             $owner.Size = New-Object System.Drawing.Size(1, 1); \
             $owner.ShowInTaskbar = $true; $owner.Text = 'AetherCut Projekt speichern'; \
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

#[derive(Debug, Clone, Serialize)]
pub struct RevealResult {
    pub ok: bool,
    pub native_opened: bool,
    pub desktop_isolated: bool,
    pub path: String,
    pub parent_dir: String,
}

/// Reveal a project file in Windows Explorer when on an interactive desktop, or return
/// structured location info so the Studio File Explorer can open directly on that folder.
pub fn reveal_in_explorer(path: &Path) -> anyhow::Result<RevealResult> {
    let norm = normalize_path_string(path);
    let target_exists = path.exists();
    let parent_dir = if path.is_dir() {
        norm.clone()
    } else if let Some(parent) = path.parent().filter(|p| p.exists()) {
        normalize_path_string(parent)
    } else if target_exists {
        norm.clone()
    } else {
        anyhow::bail!("Pfad existiert nicht: {norm}");
    };

    #[cfg(target_os = "windows")]
    {
        if !is_interactive_desktop() {
            return Ok(RevealResult {
                ok: true,
                native_opened: false,
                desktop_isolated: true,
                path: norm,
                parent_dir,
            });
        }
        if target_exists {
            std::process::Command::new("explorer.exe")
                .arg(format!("/select,{norm}"))
                .spawn()?;
        } else {
            std::process::Command::new("explorer.exe")
                .arg(&parent_dir)
                .spawn()?;
        }
        Ok(RevealResult {
            ok: true,
            native_opened: true,
            desktop_isolated: false,
            path: norm,
            parent_dir,
        })
    }
    #[cfg(target_os = "macos")]
    {
        if target_exists {
            std::process::Command::new("open")
                .args(["-R", &norm])
                .spawn()?;
        } else {
            std::process::Command::new("open")
                .arg(&parent_dir)
                .spawn()?;
        }
        Ok(RevealResult {
            ok: true,
            native_opened: true,
            desktop_isolated: false,
            path: norm,
            parent_dir,
        })
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        Ok(RevealResult {
            ok: true,
            native_opened: false,
            desktop_isolated: true,
            path: norm,
            parent_dir,
        })
    }
}

// ============================================================================
// Built-in Studio File Explorer (Drives, Quick Links, Directory Browser, Mkdir)
// Works 100% reliably in Firefox regardless of OS desktop session!
// ============================================================================

#[derive(Debug, Clone, Serialize)]
pub struct FsDriveEntry {
    pub label: String,
    pub path: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct FsQuickLink {
    pub label: String,
    pub path: String,
    pub icon: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct FsProjectMeta {
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub fps_num: u32,
    pub fps_den: u32,
    pub duration_sec: f64,
    pub track_count: usize,
    pub clip_count: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct FsDirEntry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub is_project: bool,
    pub size_bytes: u64,
    pub modified_unix: u64,
    pub project_meta: Option<FsProjectMeta>,
}

#[derive(Debug, Clone, Serialize)]
pub struct FsListResponse {
    pub current_dir: String,
    pub parent_dir: Option<String>,
    pub highlight_path: Option<String>,
    pub native_dialogs_available: bool,
    pub desktop_name: String,
    pub drives: Vec<FsDriveEntry>,
    pub quick_links: Vec<FsQuickLink>,
    pub entries: Vec<FsDirEntry>,
}

fn enumerate_drives() -> Vec<FsDriveEntry> {
    let mut out = Vec::new();
    #[cfg(target_os = "windows")]
    {
        for letter in b'A'..=b'Z' {
            let root = format!("{}:\\", letter as char);
            if Path::new(&root).exists() {
                out.push(FsDriveEntry {
                    label: format!("Laufwerk ({}:)", letter as char),
                    path: root,
                });
            }
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        out.push(FsDriveEntry {
            label: "Root (/)".to_string(),
            path: "/".to_string(),
        });
    }
    out
}

fn build_quick_links(active_project_dir: Option<&Path>) -> Vec<FsQuickLink> {
    let mut links: Vec<FsQuickLink> = Vec::new();
    let mut seen = std::collections::HashSet::new();

    let mut push_if_dir = |label: &str, icon: &str, candidate: PathBuf| {
        if candidate.is_dir() {
            let norm = normalize_path_string(&candidate);
            if seen.insert(norm.to_lowercase()) {
                links.push(FsQuickLink {
                    label: label.to_string(),
                    path: norm,
                    icon: icon.to_string(),
                });
            }
        }
    };

    if let Some(dir) = active_project_dir {
        push_if_dir("Aktiver Ordner", "📌", dir.to_path_buf());
    }
    let data_dir = crate::app_paths::resolve_data_dir();
    push_if_dir("AetherCut Datenordner", "🎬", data_dir.clone());
    push_if_dir("Projekte (projects)", "📁", data_dir.join("projects"));
    push_if_dir("Demo Output", "🎞", data_dir.join("demo_output"));
    if let Ok(home) = std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")) {
        let hp = PathBuf::from(home);
        push_if_dir("Desktop", "🖥", hp.join("Desktop"));
        push_if_dir("Dokumente", "📄", hp.join("Documents"));
        push_if_dir("Downloads", "⬇", hp.join("Downloads"));
        push_if_dir("Benutzerordner", "🏠", hp);
    }

    links
}

/// List a local filesystem directory for the embedded Studio File Explorer.
/// `filter_mode`: `"projects"` (default — folders + `.json` / `.aethercut.json`) or `"all"`.
pub fn list_filesystem_dir(
    requested_path: Option<&str>,
    active_project_dir: Option<&Path>,
    filter_mode: &str,
) -> anyhow::Result<FsListResponse> {
    let mut highlight_path: Option<String> = None;
    let target_dir: PathBuf = if let Some(raw) = requested_path.map(str::trim).filter(|s| !s.is_empty()) {
        let p = PathBuf::from(raw);
        if p.is_dir() {
            p
        } else if p.is_file() {
            highlight_path = Some(normalize_path_string(&p));
            p.parent()
                .map(|par| par.to_path_buf())
                .unwrap_or_else(|| PathBuf::from("."))
        } else if let Some(par) = p.parent().filter(|par| par.is_dir()) {
            par.to_path_buf()
        } else {
            anyhow::bail!("Ordner nicht gefunden: {}", p.display());
        }
    } else if let Some(dir) = active_project_dir.filter(|d| d.is_dir()) {
        dir.to_path_buf()
    } else {
        let data_dir = crate::app_paths::resolve_data_dir();
        let proj = data_dir.join("projects");
        if proj.is_dir() {
            proj
        } else {
            data_dir
        }
    };

    let current_dir = normalize_path_string(&target_dir);
    let current_path_buf = PathBuf::from(&current_dir);
    let parent_dir = current_path_buf
        .parent()
        .map(normalize_path_string)
        .filter(|p| !p.eq_ignore_ascii_case(&current_dir));

    let show_all = filter_mode.eq_ignore_ascii_case("all");
    let mut entries: Vec<FsDirEntry> = Vec::new();

    let read_iter = std::fs::read_dir(&current_path_buf)
        .map_err(|e| anyhow::anyhow!("Ordner konnte nicht gelesen werden ({current_dir}): {e}"))?;

    for ent in read_iter.flatten() {
        let path = ent.path();
        let name = ent.file_name().to_string_lossy().into_owned();
        let Ok(meta) = ent.metadata() else {
            continue;
        };
        let is_dir = meta.is_dir();
        let modified_unix = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);

        if is_dir {
            entries.push(FsDirEntry {
                name,
                path: normalize_path_string(&path),
                is_dir: true,
                is_project: false,
                size_bytes: 0,
                modified_unix,
                project_meta: None,
            });
            continue;
        }

        let name_lower = name.to_lowercase();
        let is_json = name_lower.ends_with(".json");
        if !show_all && !is_json {
            continue;
        }

        let size_bytes = meta.len();
        let mut is_project = false;
        let mut project_meta = None;
        if is_json && size_bytes <= 2 * 1024 * 1024
            && let Some(info) = inspect_project_file(&path, false, 0) {
                is_project = true;
                project_meta = Some(FsProjectMeta {
                    name: info.name,
                    width: info.width,
                    height: info.height,
                    fps_num: info.fps_num,
                    fps_den: info.fps_den,
                    duration_sec: info.duration_sec,
                    track_count: info.track_count,
                    clip_count: info.clip_count,
                });
            }

        entries.push(FsDirEntry {
            name,
            path: normalize_path_string(&path),
            is_dir: false,
            is_project,
            size_bytes,
            modified_unix,
            project_meta,
        });
    }

    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| b.is_project.cmp(&a.is_project))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });

    Ok(FsListResponse {
        current_dir,
        parent_dir,
        highlight_path,
        native_dialogs_available: is_interactive_desktop(),
        desktop_name: current_desktop_name(),
        drives: enumerate_drives(),
        quick_links: build_quick_links(active_project_dir),
        entries,
    })
}

/// Create a new subfolder inside `parent_dir` (validated single path component).
pub fn create_directory(parent_dir: &str, folder_name: &str) -> anyhow::Result<String> {
    let parent = PathBuf::from(parent_dir.trim());
    if !parent.is_dir() {
        anyhow::bail!("Übergeordneter Ordner existiert nicht: {}", parent.display());
    }
    let clean = folder_name.trim();
    if clean.is_empty()
        || clean == "."
        || clean == ".."
        || clean.chars().any(|c| matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
    {
        anyhow::bail!("Ungültiger Ordnername: '{clean}'");
    }
    let target = parent.join(clean);
    if target.exists() {
        anyhow::bail!("Ordner existiert bereits: {}", target.display());
    }
    std::fs::create_dir(&target)?;
    Ok(normalize_path_string(&target))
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

    #[test]
    fn filesystem_explorer_lists_projects_dirs_and_creates_folders() {
        let dir = std::env::temp_dir().join(format!("aethercut_fs_{}", Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        let proj_path = dir.join("demo.aethercut.json");
        let doc = ProjectDocument::new("FS Explorer Test", CanvasSpec::default());
        save_atomic(&doc, &proj_path).unwrap();
        std::fs::write(dir.join("notes.txt"), "hello").unwrap();

        let created = create_directory(&normalize_path_string(&dir), "Unterordner_A").unwrap();
        assert!(Path::new(&created).is_dir());
        assert!(create_directory(&normalize_path_string(&dir), "../escape").is_err());

        // Filter = projects: includes subdir + demo.aethercut.json, excludes notes.txt
        let listed = list_filesystem_dir(Some(&normalize_path_string(&dir)), Some(&dir), "projects").unwrap();
        assert!(!listed.drives.is_empty());
        assert_eq!(listed.entries.len(), 2);
        assert!(listed.entries[0].is_dir);
        assert_eq!(listed.entries[0].name, "Unterordner_A");
        assert!(listed.entries[1].is_project);
        assert_eq!(
            listed.entries[1].project_meta.as_ref().unwrap().name,
            "FS Explorer Test"
        );

        // Filter = all: includes notes.txt too
        let listed_all = list_filesystem_dir(Some(&normalize_path_string(&dir)), Some(&dir), "all").unwrap();
        assert_eq!(listed_all.entries.len(), 3);

        // Passing a file path resolves parent dir + highlight_path
        let listed_file = list_filesystem_dir(Some(&normalize_path_string(&proj_path)), Some(&dir), "projects").unwrap();
        assert_eq!(
            listed_file.highlight_path.as_deref(),
            Some(normalize_path_string(&proj_path).as_str())
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
