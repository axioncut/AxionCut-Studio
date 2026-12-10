//! 1-Click Local AI Model Downloader with Live Progress, Cancellation & Streaming SHA-256 Verification.
//!
//! Security & Policy guarantees:
//! - Enforces `--strict-commercial-licenses` (blocks Non-Commercial / GPL models).
//! - Enforces `offline_local_only` (strict authority check for loopback only, disables redirects in offline mode,
//!   restricts curl protocols to `http,https`).
//! - Validates `http://` / `https://` scheme and passes config to `curl.exe --config -` via stdin.
//! - Prevents path traversal (`.`, `..`, absolute paths, trailing slashes) via `resolve_safe_model_target_path`.
//! - Atomic single-lock job deduplication (by `model_id` OR `target_path`) preventing concurrent write races.
//! - Downloads into `.part` file, verifies streaming SHA-256 (cancellable) before atomic replacement with unique `.bak`.
//! - Zip-Slip-protected extraction via .NET `ZipFile` with per-entry full-path containment validation.

use crate::admin_config::{
    AdminConfig, AiModelProfile, AiProviderKind, escape_curl_val, resolve_safe_model_target_path,
    validate_http_url,
};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DownloadStatus {
    Queued,
    Downloading,
    Verifying,
    Extracting,
    Completed,
    Cancelled,
    Failed,
}

impl DownloadStatus {
    pub fn is_active(self) -> bool {
        matches!(
            self,
            Self::Queued | Self::Downloading | Self::Verifying | Self::Extracting
        )
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct DownloadJobView {
    pub job_id: String,
    pub model_id: String,
    pub model_label: String,
    pub status: DownloadStatus,
    pub progress: f32,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub speed_mbps: f32,
    pub target_path: String,
    pub sha256_actual: Option<String>,
    pub sha256_expected: Option<String>,
    pub sha256_verified: Option<bool>,
    pub message: String,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ModelVerifyResult {
    pub model_id: String,
    pub installed: bool,
    pub size_bytes: u64,
    pub sha256_actual: Option<String>,
    pub sha256_expected: Option<String>,
    pub verified: Option<bool>,
    pub target_path: String,
    pub message: String,
}

struct JobEntry {
    view: DownloadJobView,
    cancel: Arc<AtomicBool>,
}

#[derive(Clone, Default)]
pub struct ModelDownloadManager {
    jobs: Arc<Mutex<HashMap<String, JobEntry>>>,
}

impl ModelDownloadManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn list_jobs(&self) -> Vec<DownloadJobView> {
        let guard = self.jobs.lock().unwrap_or_else(|e| e.into_inner());
        let mut out: Vec<DownloadJobView> = guard.values().map(|e| e.view.clone()).collect();
        out.sort_by(|a, b| a.model_id.cmp(&b.model_id));
        out
    }

    #[cfg(test)]
    pub fn get_job(&self, job_id: &str) -> Option<DownloadJobView> {
        let guard = self.jobs.lock().unwrap_or_else(|e| e.into_inner());
        guard.get(job_id).map(|e| e.view.clone())
    }

    pub fn is_active_for(&self, model_id: &str, target_path: &Path) -> bool {
        let tgt_norm = target_path.to_string_lossy().to_ascii_lowercase();
        let guard = self.jobs.lock().unwrap_or_else(|e| e.into_inner());
        guard.values().any(|e| {
            e.view.status.is_active()
                && (e.view.model_id == model_id
                    || e.view.target_path.to_ascii_lowercase() == tgt_norm)
        })
    }

    pub fn cancel_job(&self, job_id: &str) -> bool {
        let guard = self.jobs.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(entry) = guard.get(job_id) {
            entry.cancel.store(true, Ordering::SeqCst);
            true
        } else {
            false
        }
    }

    pub fn start_download(
        &self,
        cfg: &AdminConfig,
        profile: &AiModelProfile,
        expected_sha256_override: Option<String>,
    ) -> Result<DownloadJobView, String> {
        if profile.provider != AiProviderKind::LocalFile {
            return Err("Nur lokale Dateimodelle können heruntergeladen werden.".into());
        }
        if cfg.security.strict_commercial_licenses && !profile.is_commercial_safe() {
            return Err(format!(
                "Download gesperrt durch --strict-commercial-licenses (Lizenz: {}).",
                profile.license
            ));
        }

        let url = profile.base_url.trim().to_string();
        validate_http_url(&url)?;

        let offline_mode = cfg.security.offline_local_only;
        if offline_mode && !is_loopback_url(&url) {
            return Err(
                "Offline-Modus („Nur lokale KI“) ist aktiv — externe Modell-Downloads sind gesperrt."
                    .into(),
            );
        }

        let target_path = resolve_safe_model_target_path(cfg, profile)?;
        let pinned_sha = normalize_sha256(&profile.expected_sha256)?;
        let req_sha = match expected_sha256_override {
            Some(ref s) if !s.trim().is_empty() => normalize_sha256(s)?,
            _ => None,
        };
        // Never allow downgrading or replacing a pinned SHA-256 hash via request override
        let expected_sha = match (pinned_sha, req_sha) {
            (Some(p), Some(r)) if p != r => {
                return Err(
                    "Gepinnter SHA-256-Hash darf nicht über die Download-Anfrage überschrieben werden."
                        .into(),
                );
            }
            (Some(p), _) => Some(p),
            (None, r) => r,
        };

        let target_str = target_path.to_string_lossy().into_owned();
        let target_lower = target_str.to_ascii_lowercase();
        let job_id = Uuid::new_v4().to_string();
        let estimated_total = profile.estimated_size_mb.saturating_mul(1024 * 1024);
        let initial = DownloadJobView {
            job_id: job_id.clone(),
            model_id: profile.id.clone(),
            model_label: profile.label.clone(),
            status: DownloadStatus::Queued,
            progress: 0.0,
            downloaded_bytes: 0,
            total_bytes: estimated_total,
            speed_mbps: 0.0,
            target_path: target_str,
            sha256_actual: None,
            sha256_expected: expected_sha.clone(),
            sha256_verified: None,
            message: "Download wird vorbereitet…".into(),
            error: None,
        };

        let cancel_flag = Arc::new(AtomicBool::new(false));
        // Single atomic critical section: deduplicate by model_id OR target_path, prune only finished jobs, insert!
        {
            let mut guard = self.jobs.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(existing) = guard.values().find(|e| {
                e.view.status.is_active()
                    && (e.view.model_id == profile.id
                        || e.view.target_path.to_ascii_lowercase() == target_lower)
            }) {
                return Ok(existing.view.clone());
            }
            guard.retain(|_, v| v.view.model_id != profile.id || v.view.status.is_active());
            guard.insert(
                job_id.clone(),
                JobEntry {
                    view: initial.clone(),
                    cancel: cancel_flag.clone(),
                },
            );
        }

        let jobs_ref = self.jobs.clone();
        let jid = job_id.clone();
        let is_chromium_zip = profile.id == "chrome-headless-shell"
            && target_path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("zip"));

        std::thread::spawn(move || {
            run_download_worker(
                jobs_ref,
                jid,
                url,
                target_path,
                estimated_total,
                expected_sha,
                is_chromium_zip,
                offline_mode,
                cancel_flag,
            );
        });

        Ok(initial)
    }
}

pub fn verify_installed_model(
    cfg: &AdminConfig,
    profile: &AiModelProfile,
) -> Result<ModelVerifyResult, String> {
    let target_path = resolve_safe_model_target_path(cfg, profile)?;
    let expected = normalize_sha256(&profile.expected_sha256)?;
    if !target_path.is_file() {
        return Ok(ModelVerifyResult {
            model_id: profile.id.clone(),
            installed: false,
            size_bytes: 0,
            sha256_actual: None,
            sha256_expected: expected,
            verified: None,
            target_path: target_path.to_string_lossy().into_owned(),
            message: format!("Datei nicht installiert: {}", target_path.display()),
        });
    }
    let size_bytes = std::fs::metadata(&target_path).map(|m| m.len()).unwrap_or(0);
    let actual = sha256_file_streaming(&target_path, None)
        .map_err(|e| format!("SHA-256-Berechnung fehlgeschlagen: {e}"))?;
    let verified = expected.as_ref().map(|exp| exp == &actual);
    let msg = match verified {
        Some(true) => format!(
            "SHA-256 verifiziert ✓ ({:.1} MB, {}…)",
            size_bytes as f64 / (1024.0 * 1024.0),
            &actual[..16]
        ),
        Some(false) => {
            let exp_str = expected.as_deref().unwrap_or("");
            let exp_prefix = &exp_str[..16.min(exp_str.len())];
            format!(
                "SHA-256 FEHLER! Erwartet {exp_prefix}…, erhalten {}…",
                &actual[..16]
            )
        }
        None => format!(
            "Datei vorhanden ({:.1} MB) · SHA-256: {}…",
            size_bytes as f64 / (1024.0 * 1024.0),
            &actual[..16]
        ),
    };
    Ok(ModelVerifyResult {
        model_id: profile.id.clone(),
        installed: true,
        size_bytes,
        sha256_actual: Some(actual),
        sha256_expected: expected,
        verified,
        target_path: target_path.to_string_lossy().into_owned(),
        message: msg,
    })
}

pub fn delete_installed_model(
    cfg: &AdminConfig,
    profile: &AiModelProfile,
    mgr: &ModelDownloadManager,
) -> Result<String, String> {
    let target_path = resolve_safe_model_target_path(cfg, profile)?;
    if mgr.is_active_for(&profile.id, &target_path) {
        return Err("Download oder Entpacken für dieses Modell läuft noch — bitte zuerst abbrechen.".into());
    }
    if !target_path.is_file() {
        return Err(format!("Modelldatei existiert nicht: {}", target_path.display()));
    }
    std::fs::remove_file(&target_path)
        .map_err(|e| format!("Löschen fehlgeschlagen: {e}"))?;
    Ok(format!("Modelldatei entfernt: {}", target_path.display()))
}

#[allow(clippy::too_many_arguments)]
fn run_download_worker(
    jobs: Arc<Mutex<HashMap<String, JobEntry>>>,
    job_id: String,
    url: String,
    target_path: PathBuf,
    estimated_total: u64,
    expected_sha: Option<String>,
    is_chromium_zip: bool,
    offline_mode: bool,
    cancel: Arc<AtomicBool>,
) {
    let update = |f: &dyn Fn(&mut DownloadJobView)| {
        let mut guard = jobs.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(entry) = guard.get_mut(&job_id) {
            f(&mut entry.view);
        }
    };

    if cancel.load(Ordering::SeqCst) {
        update(&|v| {
            v.status = DownloadStatus::Cancelled;
            v.message = "Download abgebrochen.".into();
        });
        return;
    }

    if let Some(parent) = target_path.parent()
        && !parent.as_os_str().is_empty()
        && let Err(e) = std::fs::create_dir_all(parent)
    {
        update(&|v| {
            v.status = DownloadStatus::Failed;
            v.error = Some(format!("Zielordner konnte nicht erstellt werden: {e}"));
            v.message = "Download fehlgeschlagen".into();
        });
        return;
    }

    // Best-effort HEAD probe for exact Content-Length (strictly honors offline_mode)
    let probed_len = probe_content_length(&url, offline_mode).unwrap_or(0);
    if cancel.load(Ordering::SeqCst) {
        update(&|v| {
            v.status = DownloadStatus::Cancelled;
            v.message = "Download abgebrochen.".into();
        });
        return;
    }
    let total_bytes = if probed_len > 0 {
        probed_len
    } else {
        estimated_total
    };

    let part_path = PathBuf::from(format!(
        "{}.{}.part",
        target_path.to_string_lossy(),
        &job_id[..8]
    ));
    let _ = std::fs::remove_file(&part_path);

    update(&|v| {
        v.status = DownloadStatus::Downloading;
        v.total_bytes = total_bytes;
        v.message = "Lade herunter…".into();
    });

    let mut cfg_stdin = String::new();
    cfg_stdin.push_str(&format!("url = \"{}\"\n", escape_curl_val(&url)));
    cfg_stdin.push_str(&format!(
        "output = \"{}\"\n",
        escape_curl_val(&part_path.to_string_lossy())
    ));
    cfg_stdin.push_str("proto = \"=http,https\"\nproto-redir = \"=http,https\"\n");
    if !offline_mode {
        cfg_stdin.push_str("location\n");
    }
    cfg_stdin.push_str("fail\nsilent\nshow-error\n");
    cfg_stdin.push_str("connect-timeout = 15\n");

    let mut child = match Command::new(crate::app_paths::curl_binary())
        .args(["--config", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(c) => c,
        Err(e) => {
            update(&|v| {
                v.status = DownloadStatus::Failed;
                v.error = Some(format!("curl konnte nicht gestartet werden: {e}"));
                v.message = "Download fehlgeschlagen".into();
            });
            return;
        }
    };

    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(cfg_stdin.as_bytes());
    }
    // Drain stderr asynchronously so the pipe can never fill & deadlock curl
    let stderr_handle = child.stderr.take().map(|mut se| {
        std::thread::spawn(move || {
            let mut buf = String::new();
            let _ = se.read_to_string(&mut buf);
            buf
        })
    });

    let started = Instant::now();
    loop {
        if cancel.load(Ordering::SeqCst) {
            let _ = child.kill();
            let _ = child.wait();
            if let Some(h) = stderr_handle {
                let _ = h.join();
            }
            let _ = std::fs::remove_file(&part_path);
            update(&|v| {
                v.status = DownloadStatus::Cancelled;
                v.message = "Download abgebrochen.".into();
                v.speed_mbps = 0.0;
            });
            return;
        }

        let cur_bytes = std::fs::metadata(&part_path).map(|m| m.len()).unwrap_or(0);
        let elapsed_s = started.elapsed().as_secs_f64().max(0.05);
        let speed_mbps = (cur_bytes as f64 / (1024.0 * 1024.0) / elapsed_s) as f32;
        let prog = if total_bytes > 0 {
            ((cur_bytes as f64 / total_bytes as f64) as f32).clamp(0.0, 0.99)
        } else {
            0.0
        };
        update(&|v| {
            v.downloaded_bytes = cur_bytes;
            v.progress = prog;
            v.speed_mbps = (speed_mbps * 10.0).round() / 10.0;
            v.message = if total_bytes > 0 {
                format!(
                    "Lade herunter… {:.1} / {:.1} MB ({:.1} MB/s)",
                    cur_bytes as f64 / (1024.0 * 1024.0),
                    total_bytes as f64 / (1024.0 * 1024.0),
                    speed_mbps
                )
            } else {
                format!(
                    "Lade herunter… {:.1} MB ({:.1} MB/s)",
                    cur_bytes as f64 / (1024.0 * 1024.0),
                    speed_mbps
                )
            };
        });

        match child.try_wait() {
            Ok(Some(status)) => {
                let err_buf = stderr_handle
                    .and_then(|h| h.join().ok())
                    .unwrap_or_default();
                if !status.success() {
                    let _ = std::fs::remove_file(&part_path);
                    let err_msg = if err_buf.trim().is_empty() {
                        format!("curl beendet mit Code {:?}", status.code())
                    } else {
                        err_buf.trim().to_string()
                    };
                    update(&|v| {
                        v.status = DownloadStatus::Failed;
                        v.error = Some(err_msg.clone());
                        v.message = format!("Download fehlgeschlagen: {err_msg}");
                        v.speed_mbps = 0.0;
                    });
                    return;
                }
                break;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(120)),
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                if let Some(h) = stderr_handle {
                    let _ = h.join();
                }
                let _ = std::fs::remove_file(&part_path);
                update(&|v| {
                    v.status = DownloadStatus::Failed;
                    v.error = Some(format!("Prozessfehler: {e}"));
                    v.message = "Download fehlgeschlagen".into();
                });
                return;
            }
        }
    }

    let final_bytes = std::fs::metadata(&part_path).map(|m| m.len()).unwrap_or(0);
    if final_bytes == 0 {
        let _ = std::fs::remove_file(&part_path);
        update(&|v| {
            v.status = DownloadStatus::Failed;
            v.error = Some("Heruntergeladene Datei ist leer (0 Bytes).".into());
            v.message = "Download fehlgeschlagen (leere Datei)".into();
        });
        return;
    }

    // Verify SHA-256 (cancellable) before moving into final location
    update(&|v| {
        v.status = DownloadStatus::Verifying;
        v.downloaded_bytes = final_bytes;
        v.total_bytes = final_bytes;
        v.progress = 0.99;
        v.speed_mbps = 0.0;
        v.message = "Berechne & prüfe SHA-256 Prüfsumme…".into();
    });

    let actual_sha = match sha256_file_streaming(&part_path, Some(&cancel)) {
        Ok(h) => h,
        Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {
            let _ = std::fs::remove_file(&part_path);
            update(&|v| {
                v.status = DownloadStatus::Cancelled;
                v.message = "Download abgebrochen.".into();
            });
            return;
        }
        Err(e) => {
            let _ = std::fs::remove_file(&part_path);
            update(&|v| {
                v.status = DownloadStatus::Failed;
                v.error = Some(format!("SHA-256 Lesefehler: {e}"));
                v.message = "SHA-256-Prüfung fehlgeschlagen".into();
            });
            return;
        }
    };

    let sha_ok = match expected_sha.as_ref() {
        Some(exp) => {
            if exp != &actual_sha {
                let _ = std::fs::remove_file(&part_path);
                let msg = format!(
                    "SHA-256 Mismatch! Erwartet {exp}, erhalten {actual_sha}. Datei wurde aus Sicherheitsgründen verworfen."
                );
                update(&|v| {
                    v.status = DownloadStatus::Failed;
                    v.sha256_actual = Some(actual_sha.clone());
                    v.sha256_verified = Some(false);
                    v.error = Some(msg.clone());
                    v.message = "SHA-256 stimmt nicht überein!".into();
                });
                return;
            }
            Some(true)
        }
        None => None,
    };

    if cancel.load(Ordering::SeqCst) {
        let _ = std::fs::remove_file(&part_path);
        update(&|v| {
            v.status = DownloadStatus::Cancelled;
            v.message = "Download abgebrochen.".into();
        });
        return;
    }

    // Atomic replacement on Windows with unique per-job backup file
    if let Err(e) = replace_file_atomic(&part_path, &target_path, &job_id[..8]) {
        let _ = std::fs::remove_file(&part_path);
        update(&|v| {
            v.status = DownloadStatus::Failed;
            v.error = Some(format!("Datei konnte nicht gespeichert werden: {e}"));
            v.message = "Speichern fehlgeschlagen".into();
        });
        return;
    }

    // Zip-Slip-protected extraction for chrome-headless-shell ZIP bundle
    let mut extra_note = String::new();
    if is_chromium_zip
        && !cancel.load(Ordering::SeqCst)
        && let Some(parent) = target_path.parent()
    {
        update(&|v| {
            v.status = DownloadStatus::Extracting;
            v.message = "Entpacke chrome-headless-shell sicher (Zip-Slip-geprüft)…".into();
        });
        let out = extract_zip_safely(&target_path, parent);
        match out {
            Ok(o) if o.status.success() => {
                extra_note = " · sicher entpackt nach third_party/chromium/".into();
            }
            Ok(o) => {
                let err_txt = String::from_utf8_lossy(&o.stderr).trim().to_string();
                if err_txt.contains("Zip Slip") {
                    let _ = std::fs::remove_file(&target_path);
                    update(&|v| {
                        v.status = DownloadStatus::Failed;
                        v.error = Some(format!("Unsicheres ZIP-Archiv abgelehnt: {err_txt}"));
                        v.message = "ZIP-Sicherheitsprüfung fehlgeschlagen!".into();
                    });
                    return;
                }
                extra_note = " · ZIP gespeichert (manuell entpackbar)".into();
            }
            Err(_) => {
                extra_note = " · ZIP gespeichert (manuell entpackbar)".into();
            }
        }
    }

    let mb = final_bytes as f64 / (1024.0 * 1024.0);
    let sha_tag = match sha_ok {
        Some(true) => format!("SHA-256 verifiziert ✓ ({}…)", &actual_sha[..12]),
        _ => format!("SHA-256: {}…", &actual_sha[..12]),
    };

    update(&|v| {
        v.status = DownloadStatus::Completed;
        v.progress = 1.0;
        v.downloaded_bytes = final_bytes;
        v.total_bytes = final_bytes;
        v.sha256_actual = Some(actual_sha.clone());
        v.sha256_verified = sha_ok;
        v.error = None;
        v.message = format!("Installiert ({mb:.1} MB) · {sha_tag}{extra_note}");
    });
}

fn extract_zip_safely(zip_path: &Path, dest_dir: &Path) -> std::io::Result<std::process::Output> {
    #[cfg(target_os = "windows")]
    {
        let ps_script = r#"
Add-Type -AssemblyName System.IO.Compression.FileSystem
$src = $env:AC_ZIP_SRC
$dst = [System.IO.Path]::GetFullPath($env:AC_ZIP_DST)
if (-not $dst.EndsWith([System.IO.Path]::DirectorySeparatorChar)) { $dst += [System.IO.Path]::DirectorySeparatorChar }
$maxBytes = 1073741824
$totalBytes = [int64]0
$zip = [System.IO.Compression.ZipFile]::OpenRead($src)
try {
  foreach ($entry in $zip.Entries) {
    $totalBytes += $entry.Length
    if ($totalBytes -gt $maxBytes) {
      throw "Zip Slip / Bomb blocked: archive exceeds 1 GiB limit"
    }
    $full = [System.IO.Path]::GetFullPath((Join-Path $dst $entry.FullName))
    if (-not $full.StartsWith($dst, [System.StringComparison]::OrdinalIgnoreCase)) {
      throw "Zip Slip blocked: $($entry.FullName)"
    }
    if ([string]::IsNullOrEmpty($entry.Name)) {
      [System.IO.Directory]::CreateDirectory($full) | Out-Null
    } else {
      $dir = [System.IO.Path]::GetDirectoryName($full)
      if ($dir) { [System.IO.Directory]::CreateDirectory($dir) | Out-Null }
      [System.IO.Compression.ZipFileExtensions]::ExtractToFile($entry, $full, $true)
    }
  }
} finally {
  $zip.Dispose()
}
"#;
        Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command", ps_script])
            .env("AC_ZIP_SRC", zip_path)
            .env("AC_ZIP_DST", dest_dir)
            .output()
    }
    #[cfg(not(target_os = "windows"))]
    {
        // Native macOS/Linux `unzip`: pre-validate all entries for Zip-Slip (`..` / absolute paths)
        // before extracting (preserves Unix executable bits `0o755` without requiring Python!).
        let sh_script = r#"
set -e
list="$(unzip -Z -1 "$AC_ZIP_SRC")"
while IFS= read -r entry; do
  case "$entry" in
    /*|*../*|*/..|..)
      echo "Zip Slip blocked: $entry" >&2
      exit 2
      ;;
  esac
done <<EOF
$list
EOF
unzip -o -q "$AC_ZIP_SRC" -d "$AC_ZIP_DST"
"#;
        Command::new("/bin/sh")
            .args(["-c", sh_script])
            .env("AC_ZIP_SRC", zip_path)
            .env("AC_ZIP_DST", dest_dir)
            .output()
    }
}

fn replace_file_atomic(src_part: &Path, dst: &Path, tag: &str) -> std::io::Result<()> {
    let bak = PathBuf::from(format!("{}.{tag}.bak", dst.to_string_lossy()));
    let had_dst = dst.exists();
    if had_dst {
        let _ = std::fs::remove_file(&bak);
        std::fs::rename(dst, &bak)?;
    }
    if let Err(e) = std::fs::rename(src_part, dst) {
        if had_dst && bak.exists() {
            let _ = std::fs::rename(&bak, dst);
        }
        return Err(e);
    }
    if had_dst {
        let _ = std::fs::remove_file(&bak);
    }
    Ok(())
}

fn probe_content_length(url: &str, offline_mode: bool) -> Option<u64> {
    let mut cfg_stdin = String::new();
    cfg_stdin.push_str(&format!("url = \"{}\"\n", escape_curl_val(url)));
    cfg_stdin.push_str("proto = \"=http,https\"\nproto-redir = \"=http,https\"\n");
    cfg_stdin.push_str("head\nsilent\nmax-time = 8\n");
    if !offline_mode {
        cfg_stdin.push_str("location\n");
    }

    let mut child = Command::new(crate::app_paths::curl_binary())
        .args(["--config", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(cfg_stdin.as_bytes());
    }
    let out = child.wait_with_output().ok()?;
    let txt = String::from_utf8_lossy(&out.stdout);
    let mut found = None;
    for line in txt.lines() {
        let lower = line.trim().to_ascii_lowercase();
        if let Some(rest) = lower.strip_prefix("content-length:")
            && let Ok(n) = rest.trim().parse::<u64>()
            && n > 0
        {
            found = Some(n);
        }
    }
    found
}

pub fn sha256_file_streaming(
    path: &Path,
    cancel: Option<&AtomicBool>,
) -> std::io::Result<String> {
    let mut f = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        if cancel.is_some_and(|c| c.load(Ordering::SeqCst)) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::Interrupted,
                "cancelled",
            ));
        }
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

fn normalize_sha256(raw: &str) -> Result<Option<String>, String> {
    let t = raw.trim().to_ascii_lowercase();
    if t.is_empty() {
        return Ok(None);
    }
    if t.len() != 64 || !t.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err("Erwarteter SHA-256 Hash muss exakt 64 Hex-Zeichen enthalten.".into());
    }
    Ok(Some(t))
}

/// Strictly validates that an `http://` URL targets a loopback host (`127.0.0.1`, `localhost`, `[::1]`)
/// with NO userinfo (`@`) and only an optional numeric port.
pub fn is_loopback_url(url: &str) -> bool {
    let trimmed = url.trim();
    let rest = if let Some(r) = trimmed.strip_prefix("http://") {
        r
    } else if trimmed.len() >= 7 && trimmed[..7].eq_ignore_ascii_case("http://") {
        &trimmed[7..]
    } else {
        return false;
    };
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..end];
    if authority.is_empty() || authority.contains('@') {
        return false;
    }
    let (host, port_opt) = if let Some(after_open) = authority.strip_prefix('[') {
        let Some(close_idx) = after_open.find(']') else {
            return false;
        };
        let host = &after_open[..close_idx];
        let tail = &after_open[close_idx + 1..];
        let port = if tail.is_empty() {
            None
        } else if let Some(p) = tail.strip_prefix(':') {
            Some(p)
        } else {
            return false;
        };
        (host, port)
    } else if let Some((h, p)) = authority.split_once(':') {
        (h, Some(p))
    } else {
        (authority, None)
    };
    if let Some(p) = port_opt
        && (p.is_empty() || p.parse::<u16>().is_err())
    {
        return false;
    }
    host.eq_ignore_ascii_case("localhost") || host == "127.0.0.1" || host == "::1"
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    fn spawn_oneshot_http_server(payload: Vec<u8>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            for _ in 0..2 {
                let Ok((mut stream, _)) = listener.accept() else {
                    break;
                };
                let mut req_buf = [0u8; 1024];
                let n = stream.read(&mut req_buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&req_buf[..n]);
                let is_head = req.starts_with("HEAD ");
                let hdr = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    payload.len()
                );
                let _ = stream.write_all(hdr.as_bytes());
                if !is_head {
                    let _ = stream.write_all(&payload);
                }
                let _ = stream.flush();
                if !is_head {
                    break;
                }
            }
        });
        format!("http://{addr}/model.bin")
    }

    #[test]
    fn loopback_url_blocks_userinfo_and_foreign_hosts() {
        assert!(is_loopback_url("http://127.0.0.1:8080/model.bin"));
        assert!(is_loopback_url("http://localhost/model.bin"));
        assert!(is_loopback_url("http://[::1]:9000/model.bin"));
        assert!(!is_loopback_url("http://localhost:80@evil.com/model.bin"));
        assert!(!is_loopback_url("http://127.0.0.1@evil.com/model.bin"));
        assert!(!is_loopback_url("https://localhost/model.bin"));
        assert!(!is_loopback_url("http://localhost.evil.com/model.bin"));
        assert!(!is_loopback_url("http://127.0.0.1:abc/model.bin"));
    }

    #[test]
    fn downloader_verifies_sha256_and_rejects_mismatch_and_policies() {
        let work_dir = std::env::temp_dir().join(format!("ac_dl_test_{}", Uuid::new_v4().simple()));
        std::fs::create_dir_all(&work_dir).unwrap();

        let mut cfg = AdminConfig::default();
        cfg.security.models_dir = work_dir.to_string_lossy().into_owned();
        let mgr = ModelDownloadManager::new();

        // 1. Strict commercial license blocks Non-Commercial model
        let nc = cfg
            .models
            .iter()
            .find(|m| m.id == "crisper-whisper-nc")
            .unwrap()
            .clone();
        assert!(mgr.start_download(&cfg, &nc, None).is_err());

        // 2. Path traversal & CurDir in local_path are rejected
        let mut evil_path = cfg.models[0].clone();
        evil_path.local_path = "..\\escape.bin".into();
        assert!(mgr.start_download(&cfg, &evil_path, None).is_err());
        evil_path.local_path = ".".into();
        assert!(mgr.start_download(&cfg, &evil_path, None).is_err());

        // 3. Offline mode blocks userinfo bypass URL
        let mut offline_cfg = cfg.clone();
        offline_cfg.security.offline_local_only = true;
        let mut bypass = cfg.models[0].clone();
        bypass.base_url = "http://localhost:80@evil.com/model.bin".into();
        assert!(mgr.start_download(&offline_cfg, &bypass, None).is_err());

        // 4. Real local HTTP download with exact SHA-256 verification
        let payload = b"AetherCut-Deterministic-Model-Weights-Payload-v1".to_vec();
        let expected_hash = hex::encode(Sha256::digest(&payload));
        let url_ok = spawn_oneshot_http_server(payload.clone());

        let mut prof = cfg.models[0].clone();
        prof.id = "test-local-model".into();
        prof.local_path = "test_model.bin".into();
        prof.base_url = url_ok;
        prof.expected_sha256 = expected_hash.clone();

        // Pinned SHA-256 downgrade via different override must be rejected
        assert!(
            mgr.start_download(&cfg, &prof, Some("f".repeat(64)))
                .is_err()
        );

        let job = mgr.start_download(&cfg, &prof, None).unwrap();
        let mut final_view = job.clone();
        for _ in 0..80 {
            if let Some(v) = mgr.get_job(&job.job_id) {
                final_view = v;
                if !final_view.status.is_active() {
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(final_view.status, DownloadStatus::Completed, "dl err: {:?}", final_view.error);
        assert_eq!(final_view.sha256_verified, Some(true));
        assert_eq!(final_view.sha256_actual.as_deref(), Some(expected_hash.as_str()));

        let ver = verify_installed_model(&cfg, &prof).unwrap();
        assert!(ver.installed);
        assert_eq!(ver.verified, Some(true));

        // 5. SHA-256 mismatch MUST fail and NOT write target file
        let url_bad = spawn_oneshot_http_server(payload);
        let mut prof_bad = prof.clone();
        prof_bad.id = "test-bad-sha".into();
        prof_bad.local_path = "bad_model.bin".into();
        prof_bad.base_url = url_bad;
        prof_bad.expected_sha256 = "0".repeat(64);
        let job_bad = mgr.start_download(&cfg, &prof_bad, None).unwrap();
        let mut bad_view = job_bad.clone();
        for _ in 0..80 {
            if let Some(v) = mgr.get_job(&job_bad.job_id) {
                bad_view = v;
                if !bad_view.status.is_active() {
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(bad_view.status, DownloadStatus::Failed);
        assert_eq!(bad_view.sha256_verified, Some(false));
        assert!(!work_dir.join("bad_model.bin").exists());

        // 6. Delete installed model works cleanly
        assert!(delete_installed_model(&cfg, &prof, &mgr).is_ok());
        assert!(!work_dir.join("test_model.bin").exists());

        let _ = std::fs::remove_dir_all(&work_dir);
    }
}
