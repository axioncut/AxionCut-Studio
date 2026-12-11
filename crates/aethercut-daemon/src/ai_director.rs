//! Live AI Director Assistant wired to Admin Center AI Routing (`AdminConfig.routing.llm_director`).
//!
//! - Respects `security.offline_mode_only` (blocks Cloud APIs when DSGVO offline mode is enabled)
//! - Calls configured local servers (Ollama, LM Studio, llama.cpp) or Cloud LLMs (Gemini, OpenAI,
//!   Anthropic, OpenRouter) using `curl.exe --config -` so API keys never appear on the command line
//! - Includes a deterministic Zero-Dependency Offline Director Engine fallback so natural German &
//!   English editing instructions always work immediately, even before an LLM server/key is added
//! - Executes every edit as an atomic, Undo-able OCC patch on `AetherEngine`.

use crate::admin_config::{AdminConfig, AiModelProfile, AiProviderKind, ModelLocation};
use aethercut_gpu::ColorGradeParams;
use aethercut_ir::{
    AudioBusId, BlendMode, Clip, ClipAudioSpec, IrOp, IrTransaction, Marker, TICKS_PER_MS, Tick,
    TrackKind, TransitionKind, TransitionSpec, format_timecode,
};
use aethercut_mcp::{AetherEngine, dispatch_tool};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::io::Write;
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AiDirectorStatus {
    pub primary_id: String,
    pub primary_label: String,
    pub primary_provider: String,
    pub primary_location: String,
    pub primary_model: String,
    pub primary_ready: bool,
    pub fallback_id: String,
    pub fallback_label: String,
    pub offline_mode_only: bool,
    pub active_mode_hint: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AiActionExecution {
    pub action: String,
    pub ok: bool,
    pub summary: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AiDirectorResponse {
    pub reply: String,
    pub engine_used: String,
    pub provider_label: String,
    pub latency_ms: f64,
    pub actions: Vec<AiActionExecution>,
    pub project_changed: bool,
    pub revision_id: u64,
}

#[derive(Debug, Clone, Deserialize)]
struct PlannedPlan {
    #[serde(default)]
    reply: String,
    #[serde(default)]
    actions: Vec<PlannedAction>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum PlannedAction {
    SetTransition {
        #[serde(default)]
        clip_id: Option<String>,
        #[serde(default = "default_trans_kind")]
        kind: String,
        #[serde(default = "default_trans_ms")]
        duration_ms: i64,
        #[serde(default = "default_both")]
        side: String,
    },
    SetBlendMode {
        #[serde(default)]
        clip_id: Option<String>,
        mode: String,
    },
    SetColorPreset {
        #[serde(default)]
        clip_id: Option<String>,
        preset: String,
    },
    SetAudioBus {
        bus: String,
        gain_db: f32,
        #[serde(default)]
        muted: bool,
    },
    MasterAudioLufs {
        #[serde(default)]
        target_lufs: Option<f32>,
        #[serde(default)]
        profile: Option<String>,
    },
    AddTrack {
        kind: String,
        #[serde(default)]
        name: Option<String>,
    },
    AddMarker {
        label: String,
        #[serde(default = "default_true")]
        is_chapter: bool,
    },
    CreateLowerThird {
        title: String,
        #[serde(default)]
        subtitle: String,
        #[serde(default = "default_accent")]
        accent_hex: String,
        #[serde(default = "default_lt_dur_ms")]
        duration_ms: i64,
    },
    CreateCallout {
        #[serde(default = "default_callout_badge")]
        badge: String,
        text: String,
        /// `"top_right"` | `"top_left"` | `"bottom_right"` | `"bottom_left"` | `"center"`
        #[serde(default = "default_callout_position")]
        position: String,
        #[serde(default = "default_accent")]
        accent_hex: String,
        /// Duration in ms (`0` = full remaining timeline duration).
        #[serde(default)]
        duration_ms: i64,
    },
    SplitClip {
        #[serde(default)]
        clip_id: Option<String>,
    },
    RunQc,
    Undo,
    Redo,
}

fn default_trans_kind() -> String {
    "cross_dissolve".into()
}
fn default_trans_ms() -> i64 {
    1000
}
fn default_both() -> String {
    "both".into()
}
fn default_true() -> bool {
    true
}
fn default_accent() -> String {
    "#F59E0B".into()
}
fn default_lt_dur_ms() -> i64 {
    4500
}
fn default_callout_badge() -> String {
    "HINWEIS".into()
}
fn default_callout_position() -> String {
    "top_right".into()
}

/// Fast (~150 ms) TCP reachability check for local HTTP LLM servers (Ollama / LM Studio / llama.cpp).
fn is_local_http_reachable(base_url: &str) -> bool {
    let trimmed = base_url.trim();
    let without_scheme = trimmed
        .strip_prefix("http://")
        .or_else(|| trimmed.strip_prefix("https://"))
        .unwrap_or(trimmed);
    let authority = without_scheme.split('/').next().unwrap_or("");
    if authority.is_empty() {
        return false;
    }
    let host_port = if authority.contains(':') {
        authority.to_string()
    } else if trimmed.starts_with("https://") {
        format!("{authority}:443")
    } else {
        format!("{authority}:80")
    };
    let Ok(addrs) = host_port.to_socket_addrs() else {
        return false;
    };
    let timeout = Duration::from_millis(160);
    for addr in addrs.collect::<Vec<SocketAddr>>() {
        if TcpStream::connect_timeout(&addr, timeout).is_ok() {
            return true;
        }
    }
    false
}

/// Query an OpenAI-compatible local server (`/v1/models`) to resolve the first chat model id
/// when `model_name` is empty or the placeholder `"local-model"`.
fn resolve_local_openai_model(base_url: &str, configured: &str) -> String {
    let cfg_trim = configured.trim();
    if !cfg_trim.is_empty() && cfg_trim != "local-model" {
        return cfg_trim.to_string();
    }
    let base = base_url.trim().trim_end_matches('/');
    let endpoint = if base.ends_with("/v1") {
        format!("{base}/models")
    } else {
        format!("{base}/v1/models")
    };
    if crate::admin_config::validate_http_url(&endpoint).is_err() {
        return cfg_trim.to_string();
    }
    let out = Command::new(crate::app_paths::curl_binary())
        .args(["-s", "--max-time", "2", &endpoint])
        .output();
    if let Ok(o) = out
        && o.status.success()
        && let Ok(val) = serde_json::from_slice::<Value>(&o.stdout)
        && let Some(arr) = val.pointer("/data").and_then(|v| v.as_array())
    {
        for item in arr {
            if let Some(id) = item.get("id").and_then(|v| v.as_str()) {
                let low = id.to_ascii_lowercase();
                if !low.contains("embed") && !low.contains("whisper") && !low.contains("rerank") {
                    return id.to_string();
                }
            }
        }
    }
    cfg_trim.to_string()
}

pub fn director_status(cfg: &AdminConfig) -> AiDirectorStatus {
    let slot = &cfg.routing.llm_director;
    let primary = cfg.models.iter().find(|m| m.id == slot.primary_id);
    let fallback = cfg.models.iter().find(|m| m.id == slot.fallback_id);

    let primary_configured = primary.is_some_and(|m| profile_can_run(m, cfg));
    let primary_live = primary.is_some_and(|m| {
        profile_can_run(m, cfg)
            && (m.location == ModelLocation::Cloud || is_local_http_reachable(&m.base_url))
    });
    let fallback_live = fallback.is_some_and(|m| {
        profile_can_run(m, cfg)
            && (m.location == ModelLocation::Cloud || is_local_http_reachable(&m.base_url))
    });

    let primary_model_resolved = primary
        .map(|m| {
            if primary_live
                && matches!(
                    m.provider,
                    AiProviderKind::LmStudio | AiProviderKind::LlamaCpp | AiProviderKind::CustomLocal
                )
            {
                resolve_local_openai_model(&m.base_url, &m.model_name)
            } else {
                m.model_name.clone()
            }
        })
        .unwrap_or_default();

    let lmstudio_hint = if !primary_live
        && primary.is_some_and(|m| m.provider == AiProviderKind::Ollama)
        && is_local_http_reachable("http://127.0.0.1:1234")
    {
        Some("LM Studio läuft auf Port 1234 — im Admin-Center (Routing) auf „LM Studio“ umstellen!")
    } else {
        None
    };

    let active_mode_hint = if primary_live {
        format!(
            "Live-LLM aktiv: {} ({})",
            primary.map(|m| m.label.as_str()).unwrap_or("-"),
            primary_model_resolved
        )
    } else if fallback_live {
        format!(
            "Fallback-LLM aktiv: {} ({})",
            fallback.map(|m| m.label.as_str()).unwrap_or("-"),
            fallback.map(|m| m.model_name.as_str()).unwrap_or("-")
        )
    } else if let Some(hint) = lmstudio_hint {
        format!(
            "{} nicht erreichbar · {hint}",
            primary.map(|m| m.label.as_str()).unwrap_or("Lokaler LLM-Server")
        )
    } else if primary_configured {
        format!(
            "{} nicht erreichbar ({}) · Offline-Regie-Engine aktiv",
            primary.map(|m| m.label.as_str()).unwrap_or("LLM"),
            primary.map(|m| m.base_url.as_str()).unwrap_or("-")
        )
    } else if cfg.security.offline_local_only {
        "DSGVO-Offline-Modus · Lokale Regie-Engine aktiv (LM Studio / Ollama im Admin-Center)".into()
    } else {
        "Offline-Regie-Engine aktiv (im Admin-Center LM Studio/Ollama starten oder API-Key eintragen)".into()
    };

    AiDirectorStatus {
        primary_id: slot.primary_id.clone(),
        primary_label: primary
            .map(|m| m.label.clone())
            .unwrap_or_else(|| "Nicht gesetzt".into()),
        primary_provider: primary
            .map(|m| format!("{:?}", m.provider).to_lowercase())
            .unwrap_or_else(|| "none".into()),
        primary_location: primary
            .map(|m| format!("{:?}", m.location).to_lowercase())
            .unwrap_or_else(|| "local".into()),
        primary_model: primary_model_resolved,
        primary_ready: primary_live,
        fallback_id: slot.fallback_id.clone(),
        fallback_label: fallback
            .map(|m| m.label.clone())
            .unwrap_or_else(|| "Kein Fallback".into()),
        offline_mode_only: cfg.security.offline_local_only,
        active_mode_hint,
    }
}

fn profile_can_run(profile: &AiModelProfile, cfg: &AdminConfig) -> bool {
    if !profile.enabled {
        return false;
    }
    if cfg.security.strict_commercial_licenses && !profile.is_commercial_safe() {
        return false;
    }
    if cfg.security.offline_local_only && profile.location == ModelLocation::Cloud {
        return false;
    }
    match profile.location {
        ModelLocation::Cloud => profile.resolve_api_key().is_some() && !profile.base_url.trim().is_empty(),
        ModelLocation::Local => {
            !matches!(profile.provider, AiProviderKind::LocalFile) && !profile.base_url.trim().is_empty()
        }
    }
}

pub fn handle_director_chat(
    engine: &AetherEngine,
    cfg: &AdminConfig,
    prompt: &str,
    playhead_tick: Tick,
    selected_clip_id: Option<&str>,
) -> AiDirectorResponse {
    let t0 = Instant::now();
    let trimmed = prompt.trim();
    if trimmed.is_empty() {
        let rev = engine.project_snapshot().revision_id;
        return AiDirectorResponse {
            reply: "Bitte gib eine Regie-Anweisung ein (z. B. „Setze 1s CrossDissolve“, „Warmes Kino-Grading“ oder „Bauchbinde erstellen“).".into(),
            engine_used: "offline_director".into(),
            provider_label: "AetherCut Regie-Engine".into(),
            latency_ms: t0.elapsed().as_secs_f64() * 1000.0,
            actions: Vec::new(),
            project_changed: false,
            revision_id: rev,
        };
    }

    let doc = engine.project_snapshot();
    let context_summary = build_context_summary(&doc, playhead_tick, selected_clip_id);

    // 1. Try routed primary -> fallback LLM from AdminConfig
    let slot = &cfg.routing.llm_director;
    let candidates: Vec<&AiModelProfile> = [slot.primary_id.as_str(), slot.fallback_id.as_str()]
        .into_iter()
        .filter(|id| !id.is_empty())
        .filter_map(|id| cfg.models.iter().find(|m| m.id == id))
        .filter(|m| profile_can_run(m, cfg))
        .collect();

    let mut llm_plan: Option<(PlannedPlan, String)> = None;
    let mut llm_errors: Vec<String> = Vec::new();
    for profile in candidates {
        match call_llm_for_plan(profile, trimmed, &context_summary) {
            Ok((plan, used_model)) => {
                llm_plan = Some((plan, format!("{} ({})", profile.label, used_model)));
                break;
            }
            Err(err) => {
                llm_errors.push(format!("{}: {err}", profile.label));
            }
        }
    }

    // 2. Fallback to deterministic Offline Director Engine if no LLM responded
    let (plan, engine_used, provider_label) = match llm_plan {
        Some((p, label)) => (p, "routed_llm".to_string(), label),
        None => {
            let label = if let Some(first_err) = llm_errors.first() {
                let short = first_err.chars().take(90).collect::<String>();
                format!("Offline-Regie-Engine (Fallback · {short})")
            } else {
                "Offline-Regie-Engine (lokal)".to_string()
            };
            (
                parse_offline_director_plan(trimmed, &doc, selected_clip_id, cfg.broadcast.target_lufs),
                "offline_director".to_string(),
                label,
            )
        }
    };

    // 3. Execute all planned actions atomically on AetherEngine
    let rev_before = engine.project_snapshot().revision_id;
    let mut results = Vec::new();
    for act in plan.actions {
        results.push(execute_planned_action(
            engine,
            cfg,
            act,
            playhead_tick,
            selected_clip_id,
        ));
    }
    let rev_after = engine.project_snapshot().revision_id;

    let reply = if !plan.reply.trim().is_empty() {
        plan.reply
    } else if results.is_empty() {
        "Ich habe deine Anfrage analysiert. Nutze z. B. Befehle für Blenden („1s CrossDissolve“), Grading („wärmer / cinematic / kühler“), Bauchbinden („Bauchbinde 'Titel'“), Audio-Mastering („Audio auf -16 LUFS“), Kapitelmarker oder QC-Prüfung.".into()
    } else {
        let ok_cnt = results.iter().filter(|r| r.ok).count();
        format!(
            "{ok_cnt}/{} Regie-Aktion(en) erfolgreich ausgeführt.",
            results.len()
        )
    };

    AiDirectorResponse {
        reply,
        engine_used,
        provider_label,
        latency_ms: t0.elapsed().as_secs_f64() * 1000.0,
        actions: results,
        project_changed: rev_after != rev_before,
        revision_id: rev_after,
    }
}

fn build_context_summary(
    doc: &aethercut_ir::ProjectDocument,
    playhead_tick: Tick,
    selected_clip_id: Option<&str>,
) -> String {
    let tc = format_timecode(playhead_tick, doc.canvas.fps);
    let clips_brief: Vec<String> = doc
        .tracks
        .iter()
        .flat_map(|t| {
            t.clips.iter().map(move |c| {
                format!(
                    "{}@{}({:.1}s..{:.1}s)",
                    c.id,
                    t.id,
                    aethercut_ir::ticks_to_seconds(c.timeline_start),
                    aethercut_ir::ticks_to_seconds(c.timeline_end())
                )
            })
        })
        .take(24)
        .collect();
    format!(
        "Project='{}' {}x{} @{}/{}fps, Playhead={}, SelectedClip={}, TargetLUFS={:.1}, Tracks={}, Clips=[{}]",
        doc.name,
        doc.canvas.width,
        doc.canvas.height,
        doc.canvas.fps.num,
        doc.canvas.fps.den,
        tc,
        selected_clip_id.unwrap_or("none"),
        doc.canvas.loudness_target_lufs,
        doc.tracks.len(),
        clips_brief.join(", ")
    )
}

fn director_system_prompt() -> &'static str {
    r##"Du bist der KI-Regie-Assistent in AetherCut Studio (Pro-Videoeditor).
Antworte AUSSCHLIESSLICH mit einem validen JSON-Objekt im Format:
{"reply": "Kurze deutsche Antwort", "actions": [ ... ]}
Erlaubte Action-Objekte in "actions":
- {"type":"set_transition","clip_id":null,"kind":"cross_dissolve"|"dip_to_color"|"wipe"|"slide"|"zoom"|"whip_pan"|"luma_matte"|"none","duration_ms":1000,"side":"both"|"in"|"out"}
- {"type":"set_blend_mode","clip_id":null,"mode":"normal"|"screen"|"add"|"multiply"|"overlay"}
- {"type":"set_color_preset","clip_id":null,"preset":"warm"|"cinema"|"cool"|"vivid"|"bw"|"reset"}
- {"type":"set_audio_bus","bus":"voice"|"screencast"|"music"|"sfx"|"ambience","gain_db":-6.0,"muted":false}
- {"type":"master_audio_lufs","profile":"youtube"|"podcast"|"broadcast_ebu"|"reels"|"cinema"|"music","target_lufs":-16.0}
- {"type":"add_track","kind":"video"|"audio","name":"Video Neu"}
- {"type":"add_marker","label":"Kapitelname","is_chapter":true}
- {"type":"create_lower_third","title":"Titel","subtitle":"Untertitel","accent_hex":"#F59E0B","duration_ms":4500}
- {"type":"create_callout","badge":"HINWEIS","text":"KI generiert","position":"top_right"|"top_left"|"bottom_right"|"bottom_left"|"center","accent_hex":"#F59E0B","duration_ms":0}
- {"type":"split_clip","clip_id":null}
- {"type":"run_qc"}
- {"type":"undo"} / {"type":"redo"}
Bei normalen Fragen/Begrüßungen antworte freundlich in "reply" mit "actions":[]. Gib nur JSON ohne Markdown-Codeblock zurück."##
}

fn call_llm_for_plan(
    profile: &AiModelProfile,
    user_prompt: &str,
    context_summary: &str,
) -> anyhow::Result<(PlannedPlan, String)> {
    let base = profile.base_url.trim().trim_end_matches('/');
    crate::admin_config::validate_http_url(base).map_err(|e| anyhow::anyhow!(e))?;
    if profile.location == ModelLocation::Local && !is_local_http_reachable(base) {
        anyhow::bail!("Server unter {base} nicht erreichbar");
    }
    let api_key = profile.resolve_api_key();
    let sys = director_system_prompt();
    let user_msg = format!("KONTEXT: {context_summary}\nANWEISUNG: {user_prompt}");

    let resolved_model = if matches!(
        profile.provider,
        AiProviderKind::LmStudio | AiProviderKind::LlamaCpp | AiProviderKind::CustomLocal
    ) {
        resolve_local_openai_model(base, &profile.model_name)
    } else {
        profile.model_name.clone()
    };

    let (url, headers, body_json): (String, Vec<String>, Value) = match profile.provider {
        AiProviderKind::Ollama => (
            format!("{base}/api/chat"),
            vec!["Content-Type: application/json".into()],
            json!({
                "model": resolved_model,
                "stream": false,
                "format": "json",
                "messages": [
                    {"role": "system", "content": sys},
                    {"role": "user", "content": user_msg}
                ]
            }),
        ),
        AiProviderKind::LmStudio | AiProviderKind::LlamaCpp | AiProviderKind::CustomLocal => {
            let endpoint = if base.ends_with("/v1") {
                format!("{base}/chat/completions")
            } else {
                format!("{base}/v1/chat/completions")
            };
            (
                endpoint,
                vec!["Content-Type: application/json".into()],
                json!({
                    "model": resolved_model,
                    "temperature": 0.2,
                    "max_tokens": 1200,
                    "messages": [
                        {"role": "system", "content": sys},
                        {"role": "user", "content": user_msg}
                    ]
                }),
            )
        }
        AiProviderKind::Gemini => {
            let key = api_key.ok_or_else(|| anyhow::anyhow!("missing Gemini API key"))?;
            let model = if profile.model_name.trim().is_empty() {
                "gemini-2.5-flash"
            } else {
                profile.model_name.trim()
            };
            (
                format!("{base}/models/{model}:generateContent"),
                vec![
                    "Content-Type: application/json".into(),
                    format!("x-goog-api-key: {key}"),
                ],
                json!({
                    "systemInstruction": {"parts": [{"text": sys}]},
                    "contents": [{"role": "user", "parts": [{"text": user_msg}]}],
                    "generationConfig": {"responseMimeType": "application/json", "temperature": 0.2}
                }),
            )
        }
        AiProviderKind::Anthropic => {
            let key = api_key.ok_or_else(|| anyhow::anyhow!("missing Anthropic API key"))?;
            (
                format!("{base}/messages"),
                vec![
                    "Content-Type: application/json".into(),
                    format!("x-api-key: {key}"),
                    "anthropic-version: 2023-06-01".into(),
                ],
                json!({
                    "model": profile.model_name,
                    "max_tokens": 800,
                    "system": sys,
                    "messages": [{"role": "user", "content": user_msg}]
                }),
            )
        }
        AiProviderKind::OpenAi | AiProviderKind::OpenRouter | AiProviderKind::CustomCloud => {
            let key = api_key.ok_or_else(|| anyhow::anyhow!("missing API key"))?;
            (
                format!("{base}/chat/completions"),
                vec![
                    "Content-Type: application/json".into(),
                    format!("Authorization: Bearer {key}"),
                ],
                json!({
                    "model": profile.model_name,
                    "temperature": 0.2,
                    "response_format": {"type": "json_object"},
                    "messages": [
                        {"role": "system", "content": sys},
                        {"role": "user", "content": user_msg}
                    ]
                }),
            )
        }
        _ => anyhow::bail!("provider {:?} does not support chat director", profile.provider),
    };

    // Write JSON body to a short-lived temp file so curl reads UTF-8 cleanly on Windows
    let tmp_body = std::env::temp_dir().join(format!(
        "aethercut_ai_req_{}.json",
        uuid::Uuid::new_v4().simple()
    ));
    std::fs::write(&tmp_body, serde_json::to_vec(&body_json)?)?;

    let timeout_sec = if profile.location == ModelLocation::Local {
        60
    } else {
        30
    };
    let mut cfg_stdin = String::new();
    cfg_stdin.push_str(&format!(
        "url = \"{}\"\n",
        crate::admin_config::escape_curl_val(&url)
    ));
    cfg_stdin.push_str("request = \"POST\"\n");
    cfg_stdin.push_str(&format!("max-time = {timeout_sec}\n"));
    cfg_stdin.push_str("silent\nshow-error\n");
    cfg_stdin.push_str(&format!(
        "data-binary = \"@{}\"\n",
        crate::admin_config::escape_curl_val(&tmp_body.to_string_lossy())
    ));
    for h in &headers {
        cfg_stdin.push_str(&format!(
            "header = \"{}\"\n",
            crate::admin_config::escape_curl_val(h)
        ));
    }

    let mut child = Command::new(crate::app_paths::curl_binary())
        .args(["--config", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(cfg_stdin.as_bytes());
    }
    let output = child.wait_with_output();
    let _ = std::fs::remove_file(&tmp_body);
    let output = output?;
    if !output.status.success() {
        anyhow::bail!("curl failed: {}", String::from_utf8_lossy(&output.stderr));
    }

    let raw_json: Value = serde_json::from_slice(&output.stdout)?;
    if let Some(err_msg) = raw_json
        .pointer("/error/message")
        .or_else(|| raw_json.pointer("/error"))
        .and_then(|x| x.as_str())
    {
        anyhow::bail!("LLM API error: {err_msg}");
    }
    let content = extract_llm_text(&raw_json)
        .ok_or_else(|| anyhow::anyhow!("empty LLM response"))?;
    let plan: PlannedPlan = if let Some(json_slice) = extract_json_object(&content) {
        serde_json::from_str(json_slice).unwrap_or_else(|_| PlannedPlan {
            reply: content.trim().to_string(),
            actions: Vec::new(),
        })
    } else {
        PlannedPlan {
            reply: content.trim().to_string(),
            actions: Vec::new(),
        }
    };
    Ok((plan, resolved_model))
}

fn extract_llm_text(v: &Value) -> Option<String> {
    // Ollama /api/chat
    if let Some(s) = v.pointer("/message/content").and_then(|x| x.as_str())
        && !s.trim().is_empty()
    {
        return Some(s.to_string());
    }
    // OpenAI / LM Studio / OpenRouter
    if let Some(s) = v
        .pointer("/choices/0/message/content")
        .and_then(|x| x.as_str())
        && !s.trim().is_empty()
    {
        return Some(s.to_string());
    }
    // Reasoning models (e.g. Gemma 4 / DeepSeek R1 in LM Studio) if content stayed empty
    if let Some(s) = v
        .pointer("/choices/0/message/reasoning_content")
        .and_then(|x| x.as_str())
        && !s.trim().is_empty()
    {
        return Some(s.to_string());
    }
    // Gemini generateContent
    if let Some(s) = v
        .pointer("/candidates/0/content/parts/0/text")
        .and_then(|x| x.as_str())
        && !s.trim().is_empty()
    {
        return Some(s.to_string());
    }
    // Anthropic /messages
    if let Some(s) = v.pointer("/content/0/text").and_then(|x| x.as_str())
        && !s.trim().is_empty()
    {
        return Some(s.to_string());
    }
    None
}

fn extract_json_object(s: &str) -> Option<&str> {
    let start = s.find('{')?;
    let end = s.rfind('}')?;
    if end >= start {
        Some(&s[start..=end])
    } else {
        None
    }
}

/// Deterministic local German/English director intent parser (zero external dependencies).
fn parse_offline_director_plan(
    prompt: &str,
    _doc: &aethercut_ir::ProjectDocument,
    selected_clip_id: Option<&str>,
    default_lufs: f32,
) -> PlannedPlan {
    let low = prompt.to_lowercase();
    let mut actions = Vec::new();
    let mut notes: Vec<String> = Vec::new();
    let cid = selected_clip_id.map(|s| s.to_string());

    // Undo / Redo
    if low.contains("rückgängig") || low.contains("undo") {
        return PlannedPlan {
            reply: "Letzte Bearbeitung rückgängig gemacht.".into(),
            actions: vec![PlannedAction::Undo],
        };
    }
    if low.contains("wiederholen") || low.contains("redo") {
        return PlannedPlan {
            reply: "Rückgängig gemachte Bearbeitung wiederhergestellt.".into(),
            actions: vec![PlannedAction::Redo],
        };
    }

    // Transitions (CrossDissolve / DipToColor / Wipe / Slide / Zoom / WhipPan / LumaMatte)
    if low.contains("blende")
        || low.contains("übergang")
        || low.contains("uebergang")
        || low.contains("dissolve")
        || low.contains("fade")
        || low.contains("transition")
        || low.contains("whip")
        || low.contains("luma")
        || low.contains("wipe")
        || low.contains("slide")
        || (low.contains("zoom") && !low.contains("smart"))
    {
        let dur_ms = extract_duration_ms(&low).unwrap_or(1000);
        let kind = if low.contains("entfern") || low.contains("kein") || low.contains("none") {
            "none"
        } else if low.contains("whip") {
            "whip_pan"
        } else if low.contains("luma") {
            "luma_matte"
        } else if low.contains("zoom") {
            "zoom"
        } else if low.contains("slide") || low.contains("schieb") {
            "slide"
        } else if low.contains("wipe") || low.contains("wisch") {
            "wipe"
        } else if low.contains("schwarz") || low.contains("dip") || low.contains("black") {
            "dip_to_color"
        } else {
            "cross_dissolve"
        };
        let side = if low.contains("einblend") || low.contains("fade-in") || low.contains("fade in") {
            "in"
        } else if low.contains("ausblend") || low.contains("fade-out") || low.contains("fade out") {
            "out"
        } else {
            "both"
        };
        actions.push(PlannedAction::SetTransition {
            clip_id: cid.clone(),
            kind: kind.into(),
            duration_ms: dur_ms,
            side: side.into(),
        });
        notes.push(format!("Übergang ({kind}, {dur_ms} ms) gesetzt"));
    }

    // Blend mode
    if low.contains("blend") || low.contains("screen") || low.contains("additiv") || low.contains("multiply") || low.contains("overlay") {
        let mode = if low.contains("screen") {
            Some("screen")
        } else if low.contains("add") {
            Some("add")
        } else if low.contains("multiply") {
            Some("multiply")
        } else if low.contains("overlay") {
            Some("overlay")
        } else if low.contains("normal") {
            Some("normal")
        } else {
            None
        };
        if let Some(m) = mode {
            actions.push(PlannedAction::SetBlendMode {
                clip_id: cid.clone(),
                mode: m.into(),
            });
            notes.push(format!("BlendMode auf '{m}' gestellt"));
        }
    }

    // Color grading presets
    if low.contains("wärmer")
        || low.contains("waermer")
        || low.contains("warm")
        || low.contains("kamin")
    {
        actions.push(PlannedAction::SetColorPreset {
            clip_id: cid.clone(),
            preset: "warm".into(),
        });
        notes.push("Warmes Gold-/Kerzenlicht-Grading aktiviert".into());
    } else if low.contains("kino") || low.contains("cinema") || low.contains("film") || low.contains("kontrast") {
        actions.push(PlannedAction::SetColorPreset {
            clip_id: cid.clone(),
            preset: "cinema".into(),
        });
        notes.push("Cinematic Kontrast-Grading aktiviert".into());
    } else if low.contains("kühl") || low.contains("kalt") || low.contains("cool") || low.contains("winter") {
        actions.push(PlannedAction::SetColorPreset {
            clip_id: cid.clone(),
            preset: "cool".into(),
        });
        notes.push("Kühles Winter-Grading aktiviert".into());
    } else if low.contains("schwarzweiß") || low.contains("schwarz-weiß") || low.contains("b&w") || low.contains("s/w") {
        actions.push(PlannedAction::SetColorPreset {
            clip_id: cid.clone(),
            preset: "bw".into(),
        });
        notes.push("Schwarz-Weiß-Look aktiviert".into());
    } else if low.contains("vivid") || low.contains("kräftig") || low.contains("sättigung") {
        actions.push(PlannedAction::SetColorPreset {
            clip_id: cid.clone(),
            preset: "vivid".into(),
        });
        notes.push("Lebendiges Vivid-Grading aktiviert".into());
    } else if low.contains("grading zurück") || low.contains("grade reset") || low.contains("farbe reset") {
        actions.push(PlannedAction::SetColorPreset {
            clip_id: cid.clone(),
            preset: "reset".into(),
        });
        notes.push("Color-Grading zurückgesetzt".into());
    }

    // Pro AI Broadcast / EBU R128 Audio Mastering
    if low.contains("lufs")
        || low.contains("master")
        || low.contains("lautheit")
        || low.contains("normalisier")
        || low.contains("entrausch")
        || low.contains("denoise")
        || low.contains("profi audio")
    {
        let profile = if low.contains("youtube") || low.contains("yt") {
            Some("youtube".to_string())
        } else if low.contains("podcast") || low.contains("stimme") || low.contains("voice") {
            Some("podcast".to_string())
        } else if low.contains("broadcast") || low.contains("ebu") || low.contains("tv") || low.contains("radio") {
            Some("broadcast_ebu".to_string())
        } else if low.contains("reel") || low.contains("short") || low.contains("tiktok") || low.contains("social") {
            Some("reels".to_string())
        } else if low.contains("kino") || low.contains("cinema") || low.contains("doku") || low.contains("film") {
            Some("cinema".to_string())
        } else if low.contains("musik") || low.contains("music") || low.contains("soundtrack") {
            Some("music".to_string())
        } else {
            None
        };
        let explicit_lufs = extract_signed_number(&low).filter(|v| (-24.0..=-10.0).contains(v));
        let target = explicit_lufs.or_else(|| if profile.is_some() { None } else { Some(default_lufs) });
        actions.push(PlannedAction::MasterAudioLufs {
            target_lufs: target,
            profile: profile.clone(),
        });
        let label = profile.as_deref().unwrap_or("EBU R128");
        notes.push(format!("Fairlight KI Profi-Auto-Mastering ({label})"));
    } else if (low.contains("musik") || low.contains("music") || low.contains("stimme") || low.contains("voice") || low.contains("atmo"))
        && let Some(db) = extract_signed_number(&low) {
            let bus = if low.contains("musik") || low.contains("music") {
                "music"
            } else if low.contains("atmo") || low.contains("ambience") {
                "ambience"
            } else if low.contains("sfx") {
                "sfx"
            } else {
                "voice"
            };
            actions.push(PlannedAction::SetAudioBus {
                bus: bus.into(),
                gain_db: db.clamp(-60.0, 24.0),
                muted: low.contains("mute") || low.contains("stumm"),
            });
            notes.push(format!("Audio-Bus '{bus}' auf {db:+.1} dB gestellt"));
        }

    // Native Lower Third / Bauchbinde
    if low.contains("bauchbinde") || low.contains("lower third") || low.contains("lower-third") || low.contains("titel") {
        let (title, subtitle) = extract_quoted_title_subtitle(prompt);
        actions.push(PlannedAction::CreateLowerThird {
            title: title.clone(),
            subtitle,
            accent_hex: "#F59E0B".into(),
            duration_ms: extract_duration_ms(&low).unwrap_or(4500),
        });
        notes.push(format!("Native Bauchbinde „{title}“ gerendert & platziert"));
    }

    // Corner Vermerk / Hinweis / Badge / Wasserzeichen / Callout
    if low.contains("vermerk")
        || low.contains("hinweis")
        || low.contains("badge")
        || low.contains("stempel")
        || low.contains("wasserzeichen")
        || low.contains("callout")
        || low.contains("einblendung")
    {
        let (txt, sub) = extract_quoted_title_subtitle(prompt);
        let text = if txt == "AetherCut Titel" {
            "KI generiert".to_string()
        } else if !sub.is_empty() {
            format!("{txt} — {sub}")
        } else {
            txt
        };
        let position = if low.contains("oben links") || low.contains("top left") {
            "top_left"
        } else if low.contains("unten rechts") || low.contains("bottom right") {
            "bottom_right"
        } else if low.contains("unten links") || low.contains("bottom left") {
            "bottom_left"
        } else if low.contains("mitte") || low.contains("center") || low.contains("zentrier") {
            "center"
        } else {
            "top_right"
        };
        let badge = if low.contains("ki") || low.contains("ai") {
            "KI-HINWEIS"
        } else {
            "HINWEIS"
        };
        actions.push(PlannedAction::CreateCallout {
            badge: badge.into(),
            text: text.clone(),
            position: position.into(),
            accent_hex: "#F59E0B".into(),
            duration_ms: extract_duration_ms(&low).unwrap_or(0),
        });
        notes.push(format!("Vermerk „{text}“ ({position}) gerendert & platziert"));
    }

    // Chapter Marker
    if low.contains("marker") || low.contains("kapitel") {
        let (label, _) = extract_quoted_title_subtitle(prompt);
        let final_lbl = if label == "AetherCut Titel" {
            "Neues Kapitel".into()
        } else {
            label
        };
        actions.push(PlannedAction::AddMarker {
            label: final_lbl.clone(),
            is_chapter: true,
        });
        notes.push(format!("Kapitelmarker „{final_lbl}“ am Playhead gesetzt"));
    }

    // Add Track
    if low.contains("neue spur") || low.contains("video-spur") || low.contains("videospur") || low.contains("audio-spur") || low.contains("audiospur") || low.contains("add track") {
        let kind = if low.contains("audio") { "audio" } else { "video" };
        actions.push(PlannedAction::AddTrack {
            kind: kind.into(),
            name: None,
        });
        notes.push(format!("Neue {kind}-Spur angelegt"));
    }

    // Split clip at playhead
    if low.contains("schneide") || low.contains("split") || low.contains("teile") {
        actions.push(PlannedAction::SplitClip {
            clip_id: cid.clone(),
        });
        notes.push("Clip am Playhead geteilt".into());
    }

    // QC / Linter
    if low.contains("qc") || low.contains("lint") || low.contains("prüf") || low.contains("pruef") || low.contains("qualität") {
        actions.push(PlannedAction::RunQc);
        notes.push("Broadcast-QC-Prüfung ausgeführt".into());
    }

    let reply = if notes.is_empty() {
        "Befehl nicht eindeutig erkannt. Beispiele: „Setze 1s CrossDissolve“, „Warmes Kino-Grading“, „Erstelle Bauchbinde 'Epoche V' · 'Zukunft'“, „Audio auf -16 LUFS mastern“, „Musik auf -8 dB“, „Kapitelmarker 'Intro'“ oder „QC prüfen“.".into()
    } else {
        format!("Erledigt: {}.", notes.join(" · "))
    };

    PlannedPlan { reply, actions }
}

fn extract_duration_ms(low: &str) -> Option<i64> {
    let tokens: Vec<&str> = low.split_whitespace().collect();
    for tok in tokens {
        let clean = tok.trim_matches(|c: char| !c.is_alphanumeric() && c != '.' && c != ',');
        if let Some(num) = clean.strip_suffix("ms") {
            if let Ok(v) = num.replace(',', ".").parse::<f64>() {
                return Some((v as i64).clamp(100, 10_000));
            }
        } else if let Some(num) = clean.strip_suffix('s')
            && !num.is_empty()
                && let Ok(v) = num.replace(',', ".").parse::<f64>() {
                    return Some(((v * 1000.0).round() as i64).clamp(100, 10_000));
                }
    }
    None
}

fn extract_signed_number(low: &str) -> Option<f32> {
    for tok in low.split_whitespace() {
        let clean = tok
            .trim_end_matches("db")
            .trim_end_matches("lufs")
            .trim_matches(|c: char| !c.is_ascii_digit() && c != '-' && c != '+' && c != '.' && c != ',');
        if clean.is_empty() || clean == "-" || clean == "+" {
            continue;
        }
        if let Ok(v) = clean.replace(',', ".").parse::<f32>() {
            return Some(v);
        }
    }
    None
}

fn extract_quoted_title_subtitle(prompt: &str) -> (String, String) {
    let mut quoted: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut in_q: Option<char> = None;
    for ch in prompt.chars() {
        match in_q {
            None => {
                if ch == '"' || ch == '\'' || ch == '„' || ch == '«' {
                    in_q = Some(match ch {
                        '„' => '“',
                        '«' => '»',
                        other => other,
                    });
                    cur.clear();
                }
            }
            Some(close) => {
                if ch == close || (close == '“' && ch == '"') {
                    if !cur.trim().is_empty() {
                        quoted.push(cur.trim().to_string());
                    }
                    in_q = None;
                } else {
                    cur.push(ch);
                }
            }
        }
    }
    match quoted.len() {
        0 => ("AetherCut Titel".into(), "AetherCut Studio".into()),
        1 => (quoted[0].clone(), "AetherCut Studio".into()),
        _ => (quoted[0].clone(), quoted[1].clone()),
    }
}

fn resolve_target_clip_id(
    engine: &AetherEngine,
    explicit: Option<&str>,
    selected_clip_id: Option<&str>,
    playhead_tick: Tick,
) -> Option<String> {
    let doc = engine.project_snapshot();
    if let Some(id) = explicit.or(selected_clip_id)
        && doc.tracks.iter().any(|t| t.clips.iter().any(|c| c.id == id)) {
            return Some(id.to_string());
        }
    // Prefer clip under playhead on a video track
    for t in doc.tracks.iter().rev() {
        if matches!(t.kind, TrackKind::Audio) {
            continue;
        }
        if let Some(c) = t
            .clips
            .iter()
            .find(|c| playhead_tick >= c.timeline_start && playhead_tick < c.timeline_end())
        {
            return Some(c.id.clone());
        }
    }
    // Fallback: first video clip in project
    doc.tracks
        .iter()
        .filter(|t| !matches!(t.kind, TrackKind::Audio))
        .flat_map(|t| t.clips.iter())
        .next()
        .map(|c| c.id.clone())
}

fn execute_planned_action(
    engine: &AetherEngine,
    cfg: &AdminConfig,
    action: PlannedAction,
    playhead_tick: Tick,
    selected_clip_id: Option<&str>,
) -> AiActionExecution {
    match action {
        PlannedAction::SetTransition {
            clip_id,
            kind,
            duration_ms,
            side,
        } => {
            let Some(cid) = resolve_target_clip_id(engine, clip_id.as_deref(), selected_clip_id, playhead_tick) else {
                return AiActionExecution {
                    action: "set_transition".into(),
                    ok: false,
                    summary: "Kein Ziel-Clip auf der Timeline gefunden.".into(),
                };
            };
            let kind_l = kind.trim().to_ascii_lowercase();
            let spec = if kind_l == "none" {
                None
            } else {
                let k = match kind_l.as_str() {
                    "dip_to_color" | "dip_to_black" => TransitionKind::DipToColor {
                        rgba: [0.0, 0.0, 0.0, 1.0],
                    },
                    "wipe" => TransitionKind::Wipe { angle_deg: 0.0 },
                    "slide" => TransitionKind::Slide {
                        direction: "left".into(),
                    },
                    "zoom" | "zoom_blur" => TransitionKind::Zoom {
                        scale_factor: 1.85,
                        blur_strength: 0.45,
                    },
                    "whip_pan" | "whippan" => TransitionKind::WhipPan {
                        direction: "left".into(),
                        blur_strength: 0.65,
                    },
                    "luma_matte" | "lumamatte" => TransitionKind::LumaMatte {
                        softness: 0.18,
                        invert: false,
                    },
                    _ => TransitionKind::CrossDissolve,
                };
                Some(TransitionSpec {
                    kind: k,
                    duration_ticks: duration_ms.clamp(100, 10_000) * TICKS_PER_MS,
                })
            };
            let tr_in = if side == "in" || side == "both" { Some(spec.clone()) } else { None };
            let tr_out = if side == "out" || side == "both" { Some(spec) } else { None };
            match engine.clip_set_properties(&cid, None, tr_in, tr_out, None) {
                Ok(_) => AiActionExecution {
                    action: "set_transition".into(),
                    ok: true,
                    summary: format!("Clip '{cid}': Übergang {kind} ({duration_ms} ms, {side}) gesetzt."),
                },
                Err(e) => AiActionExecution {
                    action: "set_transition".into(),
                    ok: false,
                    summary: e.to_string(),
                },
            }
        }
        PlannedAction::SetBlendMode { clip_id, mode } => {
            let Some(cid) = resolve_target_clip_id(engine, clip_id.as_deref(), selected_clip_id, playhead_tick) else {
                return AiActionExecution {
                    action: "set_blend_mode".into(),
                    ok: false,
                    summary: "Kein Ziel-Clip gefunden.".into(),
                };
            };
            let bm = match mode.to_lowercase().as_str() {
                "multiply" => BlendMode::Multiply,
                "screen" => BlendMode::Screen,
                "overlay" => BlendMode::Overlay,
                "add" => BlendMode::Add,
                "soft_light" => BlendMode::SoftLight,
                _ => BlendMode::Normal,
            };
            match engine.clip_set_properties(&cid, Some(bm), None, None, None) {
                Ok(_) => AiActionExecution {
                    action: "set_blend_mode".into(),
                    ok: true,
                    summary: format!("Clip '{cid}': BlendMode = {bm:?}."),
                },
                Err(e) => AiActionExecution {
                    action: "set_blend_mode".into(),
                    ok: false,
                    summary: e.to_string(),
                },
            }
        }
        PlannedAction::SetColorPreset { clip_id, preset } => {
            let Some(cid) = resolve_target_clip_id(engine, clip_id.as_deref(), selected_clip_id, playhead_tick) else {
                return AiActionExecution {
                    action: "set_color_preset".into(),
                    ok: false,
                    summary: "Kein Ziel-Clip für Color Grading gefunden.".into(),
                };
            };
            let params = match preset.to_lowercase().as_str() {
                "warm" => ColorGradeParams {
                    exposure_ev: 0.05,
                    contrast: 1.06,
                    saturation: 1.08,
                    temperature: 0.14,
                    tint: 0.01,
                    lift: [0.008, 0.002, -0.006],
                    gamma: [1.02, 1.0, 0.96],
                    gain: [1.06, 1.01, 0.92],
                    ..Default::default()
                },
                "cinema" => ColorGradeParams {
                    exposure_ev: 0.02,
                    contrast: 1.18,
                    saturation: 0.94,
                    temperature: 0.05,
                    tint: -0.02,
                    lift: [-0.01, 0.0, 0.012],
                    gamma: [1.01, 1.0, 0.99],
                    gain: [1.05, 1.01, 0.94],
                    ..Default::default()
                },
                "cool" => ColorGradeParams {
                    exposure_ev: 0.0,
                    contrast: 1.06,
                    saturation: 0.95,
                    temperature: -0.15,
                    tint: -0.02,
                    lift: [-0.005, 0.0, 0.012],
                    gamma: [0.97, 1.0, 1.04],
                    gain: [0.94, 0.99, 1.07],
                    ..Default::default()
                },
                "vivid" => ColorGradeParams {
                    exposure_ev: 0.08,
                    contrast: 1.12,
                    saturation: 1.28,
                    ..Default::default()
                },
                "bw" => ColorGradeParams {
                    exposure_ev: 0.04,
                    contrast: 1.22,
                    saturation: 0.0,
                    ..Default::default()
                },
                _ => ColorGradeParams::default(),
            };
            match engine.fx_set_color_grade(&cid, &params) {
                Ok(_) => AiActionExecution {
                    action: "set_color_preset".into(),
                    ok: true,
                    summary: format!("Clip '{cid}': GPU-Color-Preset '{preset}' angewendet."),
                },
                Err(e) => AiActionExecution {
                    action: "set_color_preset".into(),
                    ok: false,
                    summary: e.to_string(),
                },
            }
        }
        PlannedAction::SetAudioBus { bus, gain_db, muted } => {
            let bus_id = match bus.to_lowercase().as_str() {
                "screencast" => AudioBusId::Screencast,
                "music" => AudioBusId::Music,
                "sfx" => AudioBusId::Sfx,
                "ambience" => AudioBusId::Ambience,
                _ => AudioBusId::Voice,
            };
            match engine.audio_set_bus(bus_id, gain_db, muted) {
                Ok(_) => AiActionExecution {
                    action: "set_audio_bus".into(),
                    ok: true,
                    summary: format!("Audio-Bus {bus_id:?}: {gain_db:+.1} dB (muted={muted})."),
                },
                Err(e) => AiActionExecution {
                    action: "set_audio_bus".into(),
                    ok: false,
                    summary: e.to_string(),
                },
            }
        }
        PlannedAction::MasterAudioLufs {
            target_lufs,
            profile,
        } => {
            let target = if profile.is_some() {
                target_lufs
            } else {
                Some(target_lufs.unwrap_or(cfg.broadcast.target_lufs))
            };
            match engine.audio_ai_auto_master(profile.as_deref(), target, None) {
                Ok(val) => AiActionExecution {
                    action: "master_audio_lufs".into(),
                    ok: true,
                    summary: val["message"]
                        .as_str()
                        .unwrap_or("KI Profi-Mastering abgeschlossen.")
                        .to_string(),
                },
                Err(e) => AiActionExecution {
                    action: "master_audio_lufs".into(),
                    ok: false,
                    summary: e.to_string(),
                },
            }
        }
        PlannedAction::AddTrack { kind, name } => {
            let tk = if kind.eq_ignore_ascii_case("audio") {
                TrackKind::Audio
            } else {
                TrackKind::Video
            };
            match engine.track_add(tk, name) {
                Ok(v) => AiActionExecution {
                    action: "add_track".into(),
                    ok: true,
                    summary: format!(
                        "Spur '{}' ({kind}) hinzugefügt.",
                        v["track_name"].as_str().unwrap_or("Neu")
                    ),
                },
                Err(e) => AiActionExecution {
                    action: "add_track".into(),
                    ok: false,
                    summary: e.to_string(),
                },
            }
        }
        PlannedAction::AddMarker { label, is_chapter } => {
            let doc = engine.project_snapshot();
            let mid = format!("m_{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
            let tx = IrTransaction {
                base_revision_id: doc.revision_id,
                reason: format!("ai_director.add_marker {label}"),
                ops: vec![IrOp::AddMarker {
                    marker: Marker {
                        id: mid,
                        tick: playhead_tick.max(0),
                        label: label.clone(),
                        is_chapter,
                    },
                }],
            };
            match engine.project_apply_patch(tx, false) {
                Ok(_) => AiActionExecution {
                    action: "add_marker".into(),
                    ok: true,
                    summary: format!(
                        "Marker „{label}“ bei {} erstellt.",
                        format_timecode(playhead_tick, doc.canvas.fps)
                    ),
                },
                Err(e) => AiActionExecution {
                    action: "add_marker".into(),
                    ok: false,
                    summary: e.to_string(),
                },
            }
        }
        PlannedAction::CreateLowerThird {
            title,
            subtitle,
            accent_hex,
            duration_ms,
        } => {
            let doc = engine.project_snapshot();
            let base_dir = engine
                .project_dir()
                .unwrap_or_else(crate::app_paths::resolve_data_dir)
                .join("ai_gfx");
            let _ = std::fs::create_dir_all(&base_dir);
            let uid = &uuid::Uuid::new_v4().simple().to_string()[..8];
            let aid = format!("ai_lt_{uid}");
            let out_png = base_dir.join(format!("{aid}.png"));

            let render_res = dispatch_tool(
                engine,
                "gfx.render_native_overlay",
                json!({
                    "template": {
                        "kind": "lower_third",
                        "title": title,
                        "subtitle": subtitle,
                        "accent_hex": accent_hex,
                        "progress": 1.0
                    },
                    "width": doc.canvas.width,
                    "height": doc.canvas.height,
                    "out_path": out_png.to_string_lossy(),
                    "register_asset_id": aid
                }),
            );
            if let Err(e) = render_res {
                return AiActionExecution {
                    action: "create_lower_third".into(),
                    ok: false,
                    summary: format!("Bauchbinde konnte nicht gerendert werden: {e}"),
                };
            }
            let doc_now = engine.project_snapshot();
            // Place on topmost Graphics/Video track or create a new Graphics track
            let target_track = doc_now
                .tracks
                .iter()
                .rev()
                .find(|t| matches!(t.kind, TrackKind::GraphicsNative))
                .map(|t| t.id.clone());
            let mut ops = Vec::new();
            let tid = match target_track {
                Some(id) => id,
                None => {
                    let id = format!("gfx_{uid}");
                    ops.push(IrOp::AddTrack {
                        id: id.clone(),
                        name: "KI-Bauchbinden".into(),
                        kind: TrackKind::GraphicsNative,
                    });
                    id
                }
            };
            ops.push(IrOp::PlaceClip {
                track_id: tid,
                clip: Box::new(Clip {
                    id: format!("c_lt_{uid}"),
                    asset_id: aid,
                    timeline_start: playhead_tick.max(0),
                    duration: duration_ms.clamp(1000, 15_000) * TICKS_PER_MS,
                    source_in: 0,
                    speed: Default::default(),
                    transform: Default::default(),
                    blend_mode: BlendMode::Normal,
                    fx_graph: Default::default(),
                    audio: ClipAudioSpec {
                        muted: true,
                        ..Default::default()
                    },
                    transition_in: Some(TransitionSpec {
                        kind: TransitionKind::CrossDissolve,
                        duration_ticks: 400 * TICKS_PER_MS,
                    }),
                    transition_out: Some(TransitionSpec {
                        kind: TransitionKind::CrossDissolve,
                        duration_ticks: 400 * TICKS_PER_MS,
                    }),
                    trigger_anchor: None,
                }),
            });
            match engine.project_apply_patch(
                IrTransaction {
                    base_revision_id: doc_now.revision_id,
                    reason: format!("ai_director.create_lower_third {title}"),
                    ops,
                },
                false,
            ) {
                Ok(_) => AiActionExecution {
                    action: "create_lower_third".into(),
                    ok: true,
                    summary: format!("Bauchbinde „{title}“ ({duration_ms} ms) auf der Timeline platziert."),
                },
                Err(e) => AiActionExecution {
                    action: "create_lower_third".into(),
                    ok: false,
                    summary: e.to_string(),
                },
            }
        }
        PlannedAction::CreateCallout {
            badge,
            text,
            position,
            accent_hex,
            duration_ms,
        } => {
            let doc = engine.project_snapshot();
            let base_dir = engine
                .project_dir()
                .unwrap_or_else(crate::app_paths::resolve_data_dir)
                .join("ai_gfx");
            let _ = std::fs::create_dir_all(&base_dir);
            let uid = &uuid::Uuid::new_v4().simple().to_string()[..8];
            let aid = format!("ai_callout_{uid}");
            let out_png = base_dir.join(format!("{aid}.png"));

            let pos_norm: [f32; 2] = match position.to_ascii_lowercase().as_str() {
                "top_left" | "oben_links" => [0.0, 0.0],
                "bottom_right" | "unten_rechts" => [1.0, 1.0],
                "bottom_left" | "unten_links" => [0.0, 1.0],
                "center" | "mitte" => [0.28, 0.38],
                _ => [1.0, 0.0], // top_right
            };

            let render_res = dispatch_tool(
                engine,
                "gfx.render_native_overlay",
                json!({
                    "template": {
                        "kind": "callout_box",
                        "badge": badge,
                        "body": text,
                        "pos_norm": pos_norm,
                        "accent_hex": accent_hex,
                        "progress": 1.0
                    },
                    "width": doc.canvas.width,
                    "height": doc.canvas.height,
                    "out_path": out_png.to_string_lossy(),
                    "register_asset_id": aid
                }),
            );
            if let Err(e) = render_res {
                return AiActionExecution {
                    action: "create_callout".into(),
                    ok: false,
                    summary: format!("Vermerk konnte nicht gerendert werden: {e}"),
                };
            }
            let doc_now = engine.project_snapshot();
            let target_track = doc_now
                .tracks
                .iter()
                .rev()
                .find(|t| matches!(t.kind, TrackKind::GraphicsNative))
                .map(|t| t.id.clone());
            let mut ops = Vec::new();
            let tid = match target_track {
                Some(id) => id,
                None => {
                    let id = format!("gfx_{uid}");
                    ops.push(IrOp::AddTrack {
                        id: id.clone(),
                        name: "KI-Einblendungen".into(),
                        kind: TrackKind::GraphicsNative,
                    });
                    id
                }
            };
            let start_tick = playhead_tick.max(0);
            let total_ticks = doc_now.total_duration_ticks();
            let clip_dur = if duration_ms > 0 {
                duration_ms.clamp(1000, 600_000) * TICKS_PER_MS
            } else if total_ticks > start_tick {
                (total_ticks - start_tick).max(4000 * TICKS_PER_MS)
            } else {
                5000 * TICKS_PER_MS
            };
            ops.push(IrOp::PlaceClip {
                track_id: tid,
                clip: Box::new(Clip {
                    id: format!("c_co_{uid}"),
                    asset_id: aid,
                    timeline_start: start_tick,
                    duration: clip_dur,
                    source_in: 0,
                    speed: Default::default(),
                    transform: Default::default(),
                    blend_mode: BlendMode::Normal,
                    fx_graph: Default::default(),
                    audio: ClipAudioSpec {
                        muted: true,
                        ..Default::default()
                    },
                    transition_in: Some(TransitionSpec {
                        kind: TransitionKind::CrossDissolve,
                        duration_ticks: 350 * TICKS_PER_MS,
                    }),
                    transition_out: Some(TransitionSpec {
                        kind: TransitionKind::CrossDissolve,
                        duration_ticks: 350 * TICKS_PER_MS,
                    }),
                    trigger_anchor: None,
                }),
            });
            match engine.project_apply_patch(
                IrTransaction {
                    base_revision_id: doc_now.revision_id,
                    reason: format!("ai_director.create_callout {text}"),
                    ops,
                },
                false,
            ) {
                Ok(_) => AiActionExecution {
                    action: "create_callout".into(),
                    ok: true,
                    summary: format!("Vermerk „{text}“ ({position}) auf der Timeline platziert."),
                },
                Err(e) => AiActionExecution {
                    action: "create_callout".into(),
                    ok: false,
                    summary: e.to_string(),
                },
            }
        }
        PlannedAction::SplitClip { clip_id } => {
            let Some(cid) = resolve_target_clip_id(engine, clip_id.as_deref(), selected_clip_id, playhead_tick) else {
                return AiActionExecution {
                    action: "split_clip".into(),
                    ok: false,
                    summary: "Kein Clip zum Teilen am Playhead gefunden.".into(),
                };
            };
            match engine.timeline_split_clip(&cid, playhead_tick) {
                Ok(_) => AiActionExecution {
                    action: "split_clip".into(),
                    ok: true,
                    summary: format!("Clip '{cid}' am Playhead geteilt."),
                },
                Err(e) => AiActionExecution {
                    action: "split_clip".into(),
                    ok: false,
                    summary: e.to_string(),
                },
            }
        }
        PlannedAction::RunQc => {
            let rep = engine.inspect_lint_project(None);
            AiActionExecution {
                action: "run_qc".into(),
                ok: rep.passed,
                summary: format!(
                    "QC-Linter: {} Fehler, {} Warnungen ({}).",
                    rep.error_count,
                    rep.warning_count,
                    if rep.passed { "PASS" } else { "AKTION ERFORDERLICH" }
                ),
            }
        }
        PlannedAction::Undo => match engine.project_undo() {
            Ok(_) => AiActionExecution {
                action: "undo".into(),
                ok: true,
                summary: "Rückgängig (Undo) ausgeführt.".into(),
            },
            Err(e) => AiActionExecution {
                action: "undo".into(),
                ok: false,
                summary: e.to_string(),
            },
        },
        PlannedAction::Redo => match engine.project_redo() {
            Ok(_) => AiActionExecution {
                action: "redo".into(),
                ok: true,
                summary: "Wiederholen (Redo) ausgeführt.".into(),
            },
            Err(e) => AiActionExecution {
                action: "redo".into(),
                ok: false,
                summary: e.to_string(),
            },
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aethercut_ir::FrameRate;

    #[test]
    fn offline_director_executes_marker_track_and_audio_bus_actions() {
        let engine = AetherEngine::new(None).expect("engine");
        engine
            .project_create_studio("DirectorTest", 1280, 720, FrameRate::FPS_30, -16.0, None)
            .unwrap();

        let mut cfg = AdminConfig::default();
        cfg.security.offline_local_only = true;
        // Disable local ollama so test runs deterministically offline without network latency
        for m in &mut cfg.models {
            if m.id == "local-ollama" {
                m.enabled = false;
            }
        }

        let st = director_status(&cfg);
        assert!(st.offline_mode_only);
        assert!(!st.primary_ready);

        let r1 = handle_director_chat(
            &engine,
            &cfg,
            "Füge Kapitelmarker 'Weihnachts-Intro' ein und stelle Musik auf -8 dB",
            2_000 * TICKS_PER_MS,
            None,
        );
        assert_eq!(r1.engine_used, "offline_director");
        assert!(r1.project_changed);
        assert_eq!(r1.actions.len(), 2);
        assert!(r1.actions.iter().all(|a| a.ok));

        let doc = engine.project_snapshot();
        assert_eq!(doc.markers.len(), 1);
        assert_eq!(doc.markers[0].label, "Weihnachts-Intro");
        let music_bus = doc.audio_buses.get(&AudioBusId::Music).unwrap();
        assert!((music_bus.gain_db - (-8.0)).abs() < 0.05);

        // Undo via director
        let r2 = handle_director_chat(&engine, &cfg, "rückgängig", 0, None);
        assert!(r2.project_changed);
    }
}
