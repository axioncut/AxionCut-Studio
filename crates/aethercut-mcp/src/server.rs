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
    ]
}
