//! Model Context Protocol (MCP JSON-RPC 2.0 over STDIO) Server for AetherCut.

use crate::engine::AetherEngine;
use aethercut_ir::{ColorBranch, FrameRate, IrTransaction, ProjectDocument, Tick};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Debug, Deserialize)]
struct RpcRequest {
    #[allow(dead_code)]
    jsonrpc: String,
    id: Option<Value>,
    method: String,
    #[serde(default)]
    params: Value,
}

#[derive(Debug, Serialize)]
struct RpcResponse {
    jsonrpc: &'static str,
    id: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<Value>,
}

/// Run the MCP STDIO JSON-RPC 2.0 loop until EOF.
pub fn run_stdio_server(engine: Arc<AetherEngine>) -> anyhow::Result<()> {
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    let reader = BufReader::new(stdin.lock());
    let mut writer = stdout.lock();

    for line in reader.lines() {
        let line = line?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let req: RpcRequest = match serde_json::from_str(trimmed) {
            Ok(r) => r,
            Err(e) => {
                let err_resp = RpcResponse {
                    jsonrpc: "2.0",
                    id: Value::Null,
                    result: None,
                    error: Some(json!({ "code": -32700, "message": format!("Parse error: {e}") })),
                };
                writeln!(writer, "{}", serde_json::to_string(&err_resp)?)?;
                writer.flush()?;
                continue;
            }
        };

        // Notifications have no `id` and expect no response
        let Some(id) = req.id else {
            continue;
        };

        let resp = match handle_method(&engine, &req.method, req.params) {
            Ok(result) => RpcResponse {
                jsonrpc: "2.0",
                id,
                result: Some(result),
                error: None,
            },
            Err(e) => RpcResponse {
                jsonrpc: "2.0",
                id,
                result: None,
                error: Some(json!({ "code": -32000, "message": e.to_string() })),
            },
        };
        writeln!(writer, "{}", serde_json::to_string(&resp)?)?;
        writer.flush()?;
    }
    Ok(())
}

fn handle_method(engine: &AetherEngine, method: &str, params: Value) -> anyhow::Result<Value> {
    match method {
        "initialize" => Ok(json!({
            "protocolVersion": "2025-03-26",
            "capabilities": {
                "tools": { "listChanged": false },
                "resources": { "subscribe": false, "listChanged": false }
            },
            "serverInfo": {
                "name": "aethercut-mcp",
                "version": env!("CARGO_PKG_VERSION")
            }
        })),
        "tools/list" => Ok(json!({ "tools": tool_catalog() })),
        "resources/list" => Ok(json!({
            "resources": [
                {
                    "uri": "aethercut://schema/project_v1",
                    "name": "AetherCut Project IR JSON Schema v1.0",
                    "mimeType": "application/json"
                },
                {
                    "uri": "aethercut://project/summary",
                    "name": "Active Project Compact Summary",
                    "mimeType": "application/json"
                }
            ]
        })),
        "resources/read" => {
            let uri = params["uri"].as_str().unwrap_or("");
            let text = match uri {
                "aethercut://schema/project_v1" => {
                    serde_json::to_string_pretty(&ProjectDocument::json_schema())?
                }
                "aethercut://project/summary" => {
                    serde_json::to_string_pretty(&engine.project_get_summary())?
                }
                other => anyhow::bail!("Unknown resource URI: {other}"),
            };
            Ok(json!({
                "contents": [{ "uri": uri, "mimeType": "application/json", "text": text }]
            }))
        }
        "tools/call" => {
            let name = params["name"].as_str().unwrap_or("");
            let args = params.get("arguments").cloned().unwrap_or(json!({}));
            let payload = dispatch_tool(engine, name, args)?;
            Ok(json!({
                "content": [{ "type": "text", "text": serde_json::to_string_pretty(&payload)? }],
                "isError": false
            }))
        }
        other => anyhow::bail!("Unsupported MCP method: {other}"),
    }
}

pub fn dispatch_tool(engine: &AetherEngine, name: &str, args: Value) -> anyhow::Result<Value> {
    match name {
        "system.capabilities" => Ok(serde_json::to_value(engine.system_capabilities()?)?),
        "project.create" => {
            let pname = args["name"].as_str().unwrap_or("Untitled");
            let width = args["width"].as_u64().unwrap_or(1920) as u32;
            let height = args["height"].as_u64().unwrap_or(1080) as u32;
            let fps_num = args["fps_num"].as_u64().unwrap_or(30) as u32;
            let fps_den = args["fps_den"].as_u64().unwrap_or(1) as u32;
            let save_path = args["save_path"].as_str().map(PathBuf::from);
            engine.project_create(pname, width, height, FrameRate::new(fps_num, fps_den)?, save_path)
        }
        "project.open" => {
            let path = args["path"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("missing 'path'"))?;
            engine.project_open(PathBuf::from(path))
        }
        "project.get_summary" => Ok(engine.project_get_summary()),
        "project.apply_patch" => {
            let tx: IrTransaction = serde_json::from_value(args["transaction"].clone())?;
            let dry_run = args["dry_run"].as_bool().unwrap_or(false);
            engine.project_apply_patch(tx, dry_run)
        }
        "project.undo" => engine.project_undo(),
        "project.redo" => engine.project_redo(),
        "project.branch" => {
            let b = args["name"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("missing 'name'"))?;
            engine.project_create_branch(b)
        }
        "project.checkout_branch" => {
            let b = args["name"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("missing 'name'"))?;
            engine.project_checkout_branch(b)
        }
        "media.import" => {
            let path = args["path"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("missing 'path'"))?;
            let asset_id = args["asset_id"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("missing 'asset_id'"))?;
            let branch = match args["color_branch"].as_str().unwrap_or("camera") {
                "graphics" => ColorBranch::Graphics,
                _ => ColorBranch::Camera,
            };
            engine.media_import(&PathBuf::from(path), asset_id, branch)
        }
        "inspect.render_frame" => {
            let tick = args["tick"].as_i64().unwrap_or(0) as Tick;
            let format = args["format"].as_str().unwrap_or("qoi");
            let out_path = args["out_path"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("missing 'out_path'"))?;
            Ok(serde_json::to_value(
                engine.inspect_render_frame(tick, format, &PathBuf::from(out_path))?,
            )?)
        }
        "inspect.render_contact_sheet" => {
            let start = args["start_tick"].as_i64().unwrap_or(0) as Tick;
            let end = args["end_tick"]
                .as_i64()
                .unwrap_or_else(|| engine.project_snapshot().total_duration_ticks())
                as Tick;
            let cols = args["cols"].as_u64().unwrap_or(4) as u32;
            let rows = args["rows"].as_u64().unwrap_or(3) as u32;
            let out_path = args["out_path"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("missing 'out_path'"))?;
            Ok(serde_json::to_value(engine.inspect_render_contact_sheet(
                start,
                end,
                cols,
                rows,
                &PathBuf::from(out_path),
            )?)?)
        }
        "render.export_video" => {
            let out_path = args["out_path"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("missing 'out_path'"))?;
            Ok(serde_json::to_value(
                engine.export_video_sync(&PathBuf::from(out_path))?,
            )?)
        }
        "jobs.status" => {
            let jid = args["job_id"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("missing 'job_id'"))?;
            Ok(serde_json::to_value(engine.job_status(jid))?)
        }
        "jobs.cancel" => {
            let jid = args["job_id"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("missing 'job_id'"))?;
            Ok(json!({ "cancelled": engine.job_cancel(jid) }))
        }
        "media.sync_streams" => {
            let r = args["ref_asset_id"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("missing 'ref_asset_id'"))?;
            let t = args["target_asset_id"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("missing 'target_asset_id'"))?;
            Ok(serde_json::to_value(engine.media_sync_streams(r, t)?)?)
        }
        "media.transcribe" => {
            let a = args["asset_id"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("missing 'asset_id'"))?;
            let lang = args["language"].as_str().unwrap_or("de");
            Ok(serde_json::to_value(engine.media_transcribe(a, lang)?)?)
        }
        "media.detect_retakes" => {
            let a = args["asset_id"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("missing 'asset_id'"))?;
            let th = args["similarity_threshold"].as_f64().unwrap_or(0.55) as f32;
            Ok(serde_json::to_value(engine.media_detect_retakes(a, th)?)?)
        }
        "media.import_slides" => {
            let pdf = args["pdf_path"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("missing 'pdf_path'"))?;
            let out_dir = args["out_dir"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("missing 'out_dir'"))?;
            let prefix = args["deck_prefix"].as_str().unwrap_or("slide");
            let tw = args["target_width"].as_u64().unwrap_or(1920) as u32;
            Ok(serde_json::to_value(engine.media_import_slides(
                &PathBuf::from(pdf),
                &PathBuf::from(out_dir),
                prefix,
                tw,
            )?)?)
        }
        "timeline.remove_silences" => {
            let trk = args["track_id"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("missing 'track_id'"))?;
            let a = args["asset_id"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("missing 'asset_id'"))?;
            let pad = args["pad_ms"].as_i64().unwrap_or(60);
            let punch = args["micro_punch_in"].as_bool().unwrap_or(true);
            engine.timeline_remove_silences(trk, a, pad, punch)
        }
        "timeline.cut_by_transcript" => {
            let trk = args["track_id"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("missing 'track_id'"))?;
            let a = args["asset_id"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("missing 'asset_id'"))?;
            let drops: Vec<String> = args["drop_segment_ids"]
                .as_array()
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str().map(String::from))
                        .collect()
                })
                .unwrap_or_default();
            let pad = args["pad_ms"].as_i64().unwrap_or(50);
            let punch = args["micro_punch_in"].as_bool().unwrap_or(true);
            engine.timeline_cut_by_transcript(trk, a, &drops, pad, punch)
        }
        "review.add_comment" => {
            let tick = args["tick"].as_i64().unwrap_or(0) as Tick;
            let x = args["x_norm"].as_f64().unwrap_or(0.5) as f32;
            let y = args["y_norm"].as_f64().unwrap_or(0.5) as f32;
            let text = args["text"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("missing 'text'"))?;
            let author = args["author"].as_str().unwrap_or("human_reviewer");
            Ok(serde_json::to_value(
                engine.review_add_comment(tick, x, y, text, author)?,
            )?)
        }
        "review.get_human_comments" => {
            let only_open = args["only_open"].as_bool().unwrap_or(true);
            Ok(serde_json::to_value(engine.review_get_comments(only_open)?)?)
        }
        "review.resolve_comment" => {
            let cid = args["comment_id"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("missing 'comment_id'"))?;
            Ok(json!({ "resolved": engine.review_resolve_comment(cid)? }))
        }
        "media.scan_greenscreen" => {
            let aid = args["asset_id"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("missing 'asset_id'"))?;
            let tick = args["tick"].as_i64().unwrap_or(0) as Tick;
            Ok(serde_json::to_value(engine.media_scan_greenscreen(aid, tick)?)?)
        }
        "fx.set_chroma_key" => {
            let cid = args["clip_id"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("missing 'clip_id'"))?;
            let params: aethercut_keyer::ChromaKeyParams =
                serde_json::from_value(args["params"].clone()).unwrap_or_default();
            engine.fx_set_chroma_key(cid, &params)
        }
        "fx.set_presenter_layout" => {
            let cid = args["clip_id"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("missing 'clip_id'"))?;
            let preset: aethercut_keyer::PresenterLayoutPreset =
                serde_json::from_value(args["preset"].clone())?;
            let bbox: aethercut_keyer::AlphaBoundingBox = serde_json::from_value(args["bbox"].clone())
                .unwrap_or(aethercut_keyer::AlphaBoundingBox {
                    min_x_norm: 0.25,
                    max_x_norm: 0.75,
                    min_y_norm: 0.15,
                    max_y_norm: 1.0,
                    valid: true,
                });
            engine.fx_set_presenter_layout(cid, preset, bbox)
        }
        "inspect.chroma_diagnostic" => {
            let fg = args["fg_asset_id"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("missing 'fg_asset_id'"))?;
            let bg = args["bg_asset_id"].as_str();
            let tick = args["tick"].as_i64().unwrap_or(0) as Tick;
            let params: aethercut_keyer::ChromaKeyParams =
                serde_json::from_value(args["params"].clone()).unwrap_or_default();
            let mode: aethercut_keyer::DiagViewMode =
                serde_json::from_value(args["view_mode"].clone()).unwrap_or(aethercut_keyer::DiagViewMode::FourUpSplit);
            let out_p = args["out_path"].as_str().map(PathBuf::from);
            let (metrics, qoi) =
                engine.inspect_chroma_diagnostic(fg, bg, tick, &params, mode, out_p.as_deref())?;
            Ok(json!({
                "metrics": metrics,
                "qoi_bytes": qoi.len(),
                "out_path": out_p.map(|p| p.to_string_lossy().into_owned()),
            }))
        }
        "inspect.get_scopes" => {
            let tick = args["tick"].as_i64().unwrap_or(0) as Tick;
            Ok(serde_json::to_value(engine.inspect_get_scopes(tick)?)?)
        }
        "inspect.lint_project" => Ok(serde_json::to_value(engine.inspect_lint_project(None))?),
        "gfx.render_native_overlay" => {
            let tpl: aethercut_gfx_native::NativeOverlayTemplate =
                serde_json::from_value(args["template"].clone())?;
            let w = args["width"].as_u64().unwrap_or(1920) as u32;
            let h = args["height"].as_u64().unwrap_or(1080) as u32;
            let out_p = args["out_path"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("missing 'out_path'"))?;
            let reg_id = args["register_asset_id"].as_str();
            engine.gfx_render_native_overlay(&tpl, w, h, &PathBuf::from(out_p), reg_id)
        }
        "gfx.render_web_template" => {
            let spec: aethercut_gfx_web::WebTemplateSpec =
                serde_json::from_value(args["spec"].clone())?;
            let w = args["width"].as_u64().unwrap_or(1920) as u32;
            let h = args["height"].as_u64().unwrap_or(1080) as u32;
            let out_p = args["out_path"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("missing 'out_path'"))?;
            engine.gfx_render_web_template(&spec, w, h, &PathBuf::from(out_p))
        }
        "audio.master_broadcast" => {
            let v_id = args["voice_asset_id"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("missing 'voice_asset_id'"))?;
            let m_id = args["music_asset_id"].as_str();
            let cfg: aethercut_audio::BroadcastChainConfig =
                serde_json::from_value(args["config"].clone()).unwrap_or_default();
            Ok(serde_json::to_value(
                engine.audio_master_broadcast(v_id, m_id, &cfg)?,
            )?)
        }
        "audio.ai_auto_master" => {
            let profile = args["profile"].as_str();
            let target_lufs = args["target_lufs"].as_f64().map(|v| v as f32);
            let ref_clip = args["reference_clip_id"].as_str();
            engine.audio_ai_auto_master(profile, target_lufs, ref_clip)
        }
        "fx.smart_zoom_roi" => {
            let cid = args["clip_id"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("missing 'clip_id'"))?;
            let rois: Vec<aethercut_ingest::SmartZoomRoi> =
                serde_json::from_value(args["rois"].clone())?;
            engine.fx_smart_zoom_roi(cid, &rois)
        }
        "inspect.scan_pii" => {
            let tick = args["tick"].as_i64().unwrap_or(0) as Tick;
            let boxes: Vec<aethercut_ingest::OcrTextBox> =
                serde_json::from_value(args["ocr_boxes"].clone())?;
            Ok(serde_json::to_value(engine.inspect_scan_pii(tick, &boxes))?)
        }
        "review.signoff_pii" => {
            let ids: Option<Vec<String>> = args["pii_ids"].as_array().map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(String::from))
                    .collect()
            });
            let approved = engine.review_signoff_pii(ids.as_deref());
            Ok(json!({ "approved_count": approved }))
        }
        "project.create_locale_variant" => {
            let locale = args["locale"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("missing 'locale'"))?;
            let translations: std::collections::HashMap<String, String> =
                serde_json::from_value(args["translations"].clone()).unwrap_or_default();
            engine.project_create_locale_variant(locale, &translations)
        }
        "export.subtitles_and_chapters" => {
            let cues: Vec<aethercut_ir::SubtitleCue> =
                serde_json::from_value(args["cues"].clone()).unwrap_or_default();
            let out_dir = args["out_dir"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("missing 'out_dir'"))?;
            let stem = args["stem"].as_str().unwrap_or("video");
            engine.export_subtitles_and_chapters(&cues, &PathBuf::from(out_dir), stem)
        }
        "project.collect_archive" => {
            let dir = args["archive_dir"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("missing 'archive_dir'"))?;
            Ok(serde_json::to_value(
                engine.project_collect_archive(&PathBuf::from(dir))?,
            )?)
        }
        other => anyhow::bail!("Unknown AetherCut MCP tool: {other}"),
    }
}

pub fn tool_catalog() -> Vec<Value> {
    vec![
        json!({ "name": "system.capabilities", "description": "Inspect GPU, VRAM budget, hardware encoders, and 10-frame 1080p micro-benchmark.", "inputSchema": { "type": "object", "properties": {} } }),
        json!({ "name": "project.create", "description": "Create a new AetherCut project with rational timebase.", "inputSchema": { "type": "object", "properties": { "name": { "type": "string" }, "width": { "type": "integer" }, "height": { "type": "integer" }, "fps_num": { "type": "integer" }, "fps_den": { "type": "integer" }, "save_path": { "type": "string" } } } }),
        json!({ "name": "project.open", "description": "Open an existing project JSON and rebuild VFR frame indices.", "inputSchema": { "type": "object", "required": ["path"], "properties": { "path": { "type": "string" } } } }),
        json!({ "name": "project.get_summary", "description": "Return a compact, LLM-token-efficient project summary.", "inputSchema": { "type": "object", "properties": {} } }),
        json!({ "name": "project.apply_patch", "description": "Atomically apply an OCC-checked IrTransaction (tracks, clips, J/L-cuts, transitions, transforms) with optional dry_run.", "inputSchema": { "type": "object", "required": ["transaction"], "properties": { "transaction": { "type": "object" }, "dry_run": { "type": "boolean" } } } }),
        json!({ "name": "project.undo", "description": "Undo the last committed transaction on the active branch.", "inputSchema": { "type": "object", "properties": {} } }),
        json!({ "name": "project.redo", "description": "Redo the last undone transaction.", "inputSchema": { "type": "object", "properties": {} } }),
        json!({ "name": "project.branch", "description": "Create a named A/B variant branch at current HEAD.", "inputSchema": { "type": "object", "required": ["name"], "properties": { "name": { "type": "string" } } } }),
        json!({ "name": "project.checkout_branch", "description": "Switch active branch.", "inputSchema": { "type": "object", "required": ["name"], "properties": { "name": { "type": "string" } } } }),
        json!({ "name": "media.import", "description": "Probe, SHA-256 hash, build mandatory SQLite VFR-PTS index, and register media asset.", "inputSchema": { "type": "object", "required": ["path", "asset_id"], "properties": { "path": { "type": "string" }, "asset_id": { "type": "string" }, "color_branch": { "type": "string", "enum": ["camera", "graphics"] } } } }),
        json!({ "name": "inspect.render_frame", "description": "Render a single timeline frame on GPU and export lossless QOI (<25ms) or PNG.", "inputSchema": { "type": "object", "required": ["tick", "out_path"], "properties": { "tick": { "type": "integer" }, "format": { "type": "string", "enum": ["qoi", "png"] }, "out_path": { "type": "string" } } } }),
        json!({ "name": "inspect.render_contact_sheet", "description": "Render a 4x3 filmstrip grid with burned-in timecodes for low-token multimodal inspection.", "inputSchema": { "type": "object", "required": ["out_path"], "properties": { "start_tick": { "type": "integer" }, "end_tick": { "type": "integer" }, "cols": { "type": "integer" }, "rows": { "type": "integer" }, "out_path": { "type": "string" } } } }),
        json!({ "name": "render.export_video", "description": "Export active timeline snapshot to Rec.709 (1-1-1) MP4 with 48 kHz mixed audio.", "inputSchema": { "type": "object", "required": ["out_path"], "properties": { "out_path": { "type": "string" } } } }),
        json!({ "name": "jobs.status", "description": "Poll export job status (fallback for clients without SEP-2663 Tasks).", "inputSchema": { "type": "object", "required": ["job_id"], "properties": { "job_id": { "type": "string" } } } }),
        json!({ "name": "jobs.cancel", "description": "Cancel a running export job.", "inputSchema": { "type": "object", "required": ["job_id"], "properties": { "job_id": { "type": "string" } } } }),
        json!({ "name": "media.sync_streams", "description": "Auto-sync camera, external mic, or screencast via VAD + Coarse-to-Fine GCC-PHAT + RANSAC drift regression.", "inputSchema": { "type": "object", "required": ["ref_asset_id", "target_asset_id"], "properties": { "ref_asset_id": { "type": "string" }, "target_asset_id": { "type": "string" } } } }),
        json!({ "name": "media.transcribe", "description": "Transcribe asset with strict VRAM sequencing and filler-word tagging.", "inputSchema": { "type": "object", "required": ["asset_id"], "properties": { "asset_id": { "type": "string" }, "language": { "type": "string" } } } }),
        json!({ "name": "media.detect_retakes", "description": "Group repeated takes and recommend the cleanest take.", "inputSchema": { "type": "object", "required": ["asset_id"], "properties": { "asset_id": { "type": "string" }, "similarity_threshold": { "type": "number" } } } }),
        json!({ "name": "media.import_slides", "description": "Render PDF slide deck via pure-Rust hayro into Graphics-branch PNG assets.", "inputSchema": { "type": "object", "required": ["pdf_path", "out_dir"], "properties": { "pdf_path": { "type": "string" }, "out_dir": { "type": "string" }, "deck_prefix": { "type": "string" }, "target_width": { "type": "integer" } } } }),
        json!({ "name": "timeline.remove_silences", "description": "VAD-based silence removal with optional 108% micro-punch-in on jump cuts.", "inputSchema": { "type": "object", "required": ["track_id", "asset_id"], "properties": { "track_id": { "type": "string" }, "asset_id": { "type": "string" }, "pad_ms": { "type": "integer" }, "micro_punch_in": { "type": "boolean" } } } }),
        json!({ "name": "timeline.cut_by_transcript", "description": "Assemble timeline keeping non-dropped transcript segments.", "inputSchema": { "type": "object", "required": ["track_id", "asset_id"], "properties": { "track_id": { "type": "string" }, "asset_id": { "type": "string" }, "drop_segment_ids": { "type": "array", "items": { "type": "string" } }, "pad_ms": { "type": "integer" }, "micro_punch_in": { "type": "boolean" } } } }),
        json!({ "name": "review.add_comment", "description": "Add a spatial timecode comment to the review queue.", "inputSchema": { "type": "object", "required": ["tick", "text"], "properties": { "tick": { "type": "integer" }, "x_norm": { "type": "number" }, "y_norm": { "type": "number" }, "text": { "type": "string" }, "author": { "type": "string" } } } }),
        json!({ "name": "review.get_human_comments", "description": "Fetch open human review comments placed in the Firefox Web-Inspector.", "inputSchema": { "type": "object", "properties": { "only_open": { "type": "boolean" } } } }),
        json!({ "name": "review.resolve_comment", "description": "Mark a human review comment as resolved.", "inputSchema": { "type": "object", "required": ["comment_id"], "properties": { "comment_id": { "type": "string" } } } }),
        json!({ "name": "media.scan_greenscreen", "description": "Auto-scan greenscreen border strips to estimate key color, illumination spread, and IBK recommendation.", "inputSchema": { "type": "object", "required": ["asset_id"], "properties": { "asset_id": { "type": "string" }, "tick": { "type": "integer" } } } }),
        json!({ "name": "fx.set_chroma_key", "description": "Attach or update the 8-pass GPU Chroma Keyer parameters in a clip's EffectDag.", "inputSchema": { "type": "object", "required": ["clip_id", "params"], "properties": { "clip_id": { "type": "string" }, "params": { "type": "object" } } } }),
        json!({ "name": "fx.set_presenter_layout", "description": "Auto-place keyed presenter using GPU alpha bounding box (presenter_full, pip_bottom_right, pip_bottom_left, split_explain_right).", "inputSchema": { "type": "object", "required": ["clip_id", "preset"], "properties": { "clip_id": { "type": "string" }, "preset": { "type": "string" }, "bbox": { "type": "object" } } } }),
        json!({ "name": "inspect.chroma_diagnostic", "description": "Run the 8-pass GPU Chroma Keyer and return deterministic u32 QA metrics, suggested adjustments, and 4-Up QOI/PNG diagnostic view.", "inputSchema": { "type": "object", "required": ["fg_asset_id"], "properties": { "fg_asset_id": { "type": "string" }, "bg_asset_id": { "type": "string" }, "tick": { "type": "integer" }, "params": { "type": "object" }, "view_mode": { "type": "string" }, "out_path": { "type": "string" } } } }),
        json!({ "name": "inspect.get_scopes", "description": "Compute LLM-readable JSON color scopes (IRE exposure, clipping, RGB balance, 16-bin luma histogram).", "inputSchema": { "type": "object", "properties": { "tick": { "type": "integer" } } } }),
        json!({ "name": "inspect.lint_project", "description": "Run the deterministic Video Linter (gaps, missing assets, orphaned anchors, chroma QA, pacing, audio clipping, mandatory PII signoff).", "inputSchema": { "type": "object", "properties": {} } }),
        json!({ "name": "gfx.render_native_overlay", "description": "Render native SIMD vello_cpu explainer template (lower_third, chapter_card, callout_box, word_subtitle, trim_path_arrow, highlight_box, shortcut_badge, click_ripple, progress_bar).", "inputSchema": { "type": "object", "required": ["template", "out_path"], "properties": { "template": { "type": "object" }, "width": { "type": "integer" }, "height": { "type": "integer" }, "out_path": { "type": "string" }, "register_asset_id": { "type": "string" } } } }),
        json!({ "name": "gfx.render_web_template", "description": "Render offline-isolated deterministic HTML/SVG/Canvas template (katex_formula, code_diff, chart_bars, data_table) with SHA-256 state-hash cache.", "inputSchema": { "type": "object", "required": ["spec", "out_path"], "properties": { "spec": { "type": "object" }, "width": { "type": "integer" }, "height": { "type": "integer" }, "out_path": { "type": "string" } } } }),
        json!({ "name": "audio.master_broadcast", "description": "Run Broadcast Voice Chain (HPF 80 Hz, CPU denoise, 4-band EQ, Comp, De-Esser), optional Music Sidechain Auto-Ducking, and 2-Pass EBU R128 (-16 LUFS / -1.0 dBTP) mastering.", "inputSchema": { "type": "object", "required": ["voice_asset_id"], "properties": { "voice_asset_id": { "type": "string" }, "music_asset_id": { "type": "string" }, "config": { "type": "object" } } } }),
        json!({ "name": "audio.ai_auto_master", "description": "Analyze timeline audio (STFT spectrum, SNR, 50/60 Hz hum, LRA, sibilance, phase, voice/music masking) and apply non-destructive Pro AI Master Chain (HPF, De-Hum, Wiener Denoiser, Vocal Rider, Match EQ, 3-Band LR4 Multiband, De-Esser, M/S Imager, Tape Warmth, Voice-Carve, 4x True-Peak Limiter) in 1 atomic Undo patch.", "inputSchema": { "type": "object", "properties": { "profile": { "type": "string", "enum": ["youtube", "podcast", "broadcast_ebu", "reels", "cinema", "music"] }, "target_lufs": { "type": "number" }, "reference_clip_id": { "type": "string" } } } }),
        json!({ "name": "fx.smart_zoom_roi", "description": "Generate smooth eased Smart-Zoom & Pan Transform2D keyframes clamped to canvas edges for screencast ROIs.", "inputSchema": { "type": "object", "required": ["clip_id", "rois"], "properties": { "clip_id": { "type": "string" }, "rois": { "type": "array" } } } }),
        json!({ "name": "inspect.scan_pii", "description": "Scan screencast OCR boxes for API keys/emails/JWTs/IBANs and arm the mandatory Human-Signoff Gate in the linter.", "inputSchema": { "type": "object", "required": ["ocr_boxes"], "properties": { "tick": { "type": "integer" }, "ocr_boxes": { "type": "array" } } } }),
        json!({ "name": "review.signoff_pii", "description": "Human reviewer approves redacted PII boxes to unblock final export.", "inputSchema": { "type": "object", "properties": { "pii_ids": { "type": "array", "items": { "type": "string" } } } } }),
        json!({ "name": "project.create_locale_variant", "description": "Create a named i18n locale branch (e.g. 'en') with @i18n.* string table entries.", "inputSchema": { "type": "object", "required": ["locale"], "properties": { "locale": { "type": "string" }, "translations": { "type": "object" } } } }),
        json!({ "name": "export.subtitles_and_chapters", "description": "Export standards-compliant SRT, WebVTT, and YouTube/LMS chapter markers (TXT + JSON).", "inputSchema": { "type": "object", "required": ["out_dir"], "properties": { "cues": { "type": "array" }, "out_dir": { "type": "string" }, "stem": { "type": "string" } } } }),
        json!({ "name": "project.collect_archive", "description": "Bundle project JSON, media, bundled fonts, and SHA-256 aethercut.lock into a portable archive.", "inputSchema": { "type": "object", "required": ["archive_dir"], "properties": { "archive_dir": { "type": "string" } } } }),
    ]
}
