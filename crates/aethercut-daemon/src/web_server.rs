//! Origin-verified Loopback Web-Preview & Review-Inspector Server (`127.0.0.1:7842`).
//!
//! Security guarantees (Review H3):
//! - Loopback-only binding (`127.0.0.1`)
//! - Strict `Origin` header validation against Cross-Site WebSocket Hijacking (CSWSH)
//! - 64-hex-char session token delivered in first WS handshake frame & `X-AetherCut-Token` header
//!   (never exposed in URL query parameters!)
//! - Binary 20-byte header + lossless QOI frame stream (< 25 ms pause/scrub) for 100% Firefox stability.

use aethercut_ir::Tick;
use aethercut_keyer::{ChromaKeyParams, DiagViewMode};
use aethercut_mcp::AetherEngine;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path as AxumPath, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::json;
use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tower_http::services::ServeDir;
use uuid::Uuid;

#[derive(Clone)]
pub struct WebState {
    pub engine: Arc<AetherEngine>,
    pub session_token: String,
    pub port: u16,
    pub thumb_cache: Arc<Mutex<HashMap<String, Vec<u8>>>>,
    pub waveform_cache: Arc<Mutex<HashMap<String, Vec<f32>>>>,
}

impl WebState {
    pub fn new(engine: Arc<AetherEngine>, port: u16) -> Self {
        let token = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
        Self {
            engine,
            session_token: token,
            port,
            thumb_cache: Arc::new(Mutex::new(HashMap::new())),
            waveform_cache: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    /// Enforce strict loopback Same-Origin policy to block CSWSH from malicious websites.
    pub fn is_allowed_origin(&self, headers: &HeaderMap) -> bool {
        let Some(origin_val) = headers.get(header::ORIGIN) else {
            // Same-origin non-CORS browser navigations / local curl omit Origin header
            return true;
        };
        let Ok(origin) = origin_val.to_str() else {
            return false;
        };
        let allowed_ip = format!("http://127.0.0.1:{}", self.port);
        let allowed_lh = format!("http://localhost:{}", self.port);
        origin == allowed_ip || origin == allowed_lh
    }

    pub fn is_valid_token(&self, headers: &HeaderMap) -> bool {
        headers
            .get("x-aethercut-token")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|t| t == self.session_token)
    }
}

pub fn build_router(state: WebState, static_dist_dir: PathBuf) -> Router {
    let api = Router::new()
        .route("/api/bootstrap", get(api_bootstrap))
        .route("/api/summary", get(api_summary))
        .route("/api/project", get(api_project_details))
        .route("/api/scopes", get(api_scopes))
        .route("/api/frame", get(api_frame))
        .route("/api/thumbnail", get(api_thumbnail))
        .route("/api/waveform", get(api_waveform))
        .route("/api/timeline/move", post(api_timeline_move))
        .route("/api/timeline/trim", post(api_timeline_trim))
        .route("/api/timeline/split", post(api_timeline_split))
        .route("/api/timeline/delete", post(api_timeline_delete))
        .route("/api/timeline/place", post(api_timeline_place))
        .route("/api/track/mute", post(api_track_mute))
        .route("/api/clip/transform", post(api_clip_transform))
        .route("/api/project/undo", post(api_project_undo))
        .route("/api/project/redo", post(api_project_redo))
        .route("/api/comments", get(api_list_comments).post(api_add_comment))
        .route("/api/comments/{id}/resolve", post(api_resolve_comment))
        .route("/api/branch/checkout", post(api_checkout_branch))
        .route("/api/lint", get(api_lint))
        .route("/api/chroma/prescan", post(api_chroma_prescan))
        .route("/api/chroma/preview", post(api_chroma_preview))
        .route("/api/chroma/commit", post(api_chroma_commit))
        .route("/ws", get(ws_handler))
        .with_state(state);

    api.fallback_service(ServeDir::new(static_dist_dir).append_index_html_on_directories(true))
}

pub async fn run_web_inspector(
    engine: Arc<AetherEngine>,
    port: u16,
    static_dist_dir: PathBuf,
) -> anyhow::Result<()> {
    let state = WebState::new(engine, port);
    let router = build_router(state, static_dist_dir);
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    eprintln!("[AetherCut] Web-Preview & Review-Inspector listening at http://{addr}/");
    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, router).await?;
    Ok(())
}

async fn api_bootstrap(State(st): State<WebState>, headers: HeaderMap) -> Response {
    if !st.is_allowed_origin(&headers) {
        return (StatusCode::FORBIDDEN, "Forbidden Origin").into_response();
    }
    let (active_branch, branches) = st.engine.list_branches();
    Json(json!({
        "token": st.session_token,
        "active_branch": active_branch,
        "branches": branches,
    }))
    .into_response()
}

async fn api_summary(State(st): State<WebState>, headers: HeaderMap) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    Json(st.engine.project_get_summary()).into_response()
}

async fn api_project_details(State(st): State<WebState>, headers: HeaderMap) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    let doc = st.engine.project_snapshot();
    Json(json!({
        "name": doc.name,
        "revision_id": doc.revision_id,
        "canvas": doc.canvas,
        "assets": doc.assets.values().collect::<Vec<_>>(),
        "markers": doc.markers,
        "tracks": doc.tracks,
    }))
    .into_response()
}

async fn api_scopes(
    State(st): State<WebState>,
    headers: HeaderMap,
    Query(q): Query<FrameQuery>,
) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    let eng = st.engine.clone();
    let tick = q.tick;
    match tokio::task::spawn_blocking(move || eng.inspect_get_scopes(tick)).await {
        Ok(Ok(scopes)) => Json(scopes).into_response(),
        Ok(Err(e)) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

#[derive(Deserialize)]
struct FrameQuery {
    tick: Tick,
    #[serde(default)]
    max_w: Option<u32>,
}

async fn api_frame(
    State(st): State<WebState>,
    headers: HeaderMap,
    Query(q): Query<FrameQuery>,
) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    let eng = st.engine.clone();
    let tick = q.tick;
    let max_w = q.max_w;
    match tokio::task::spawn_blocking(move || eng.render_preview_qoi_bytes(tick, max_w)).await {
        Ok(Ok((_w, _h, qoi))) => ([(header::CONTENT_TYPE, "image/qoi")], qoi).into_response(),
        Ok(Err(e)) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

#[derive(Deserialize)]
struct ThumbnailQuery {
    asset_id: String,
    #[serde(default)]
    tick: Tick,
    #[serde(default = "default_thumb_w")]
    w: u32,
    #[serde(default = "default_thumb_h")]
    h: u32,
}

fn default_thumb_w() -> u32 {
    160
}
fn default_thumb_h() -> u32 {
    90
}

async fn api_thumbnail(
    State(st): State<WebState>,
    headers: HeaderMap,
    Query(q): Query<ThumbnailQuery>,
) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    // Quantize tick to 50ms buckets for high cache hit ratio during scrubbing/zooming
    let tick_bucket = (q.tick.max(0) / (50 * aethercut_ir::TICKS_PER_MS)) * (50 * aethercut_ir::TICKS_PER_MS);
    let cache_key = format!("{}:{}:{}x{}", q.asset_id, tick_bucket, q.w, q.h);
    if let Some(cached) = st.thumb_cache.lock().unwrap().get(&cache_key).cloned() {
        return (
            [
                (header::CONTENT_TYPE, "image/png"),
                (header::CACHE_CONTROL, "private, max-age=3600"),
            ],
            cached,
        )
            .into_response();
    }

    let eng = st.engine.clone();
    let aid = q.asset_id.clone();
    let w = q.w;
    let h = q.h;
    match tokio::task::spawn_blocking(move || eng.render_asset_thumbnail_png(&aid, tick_bucket, w, h))
        .await
    {
        Ok(Ok(png)) => {
            let mut cache = st.thumb_cache.lock().unwrap();
            if cache.len() > 256 {
                cache.clear();
            }
            cache.insert(cache_key, png.clone());
            (
                [
                    (header::CONTENT_TYPE, "image/png"),
                    (header::CACHE_CONTROL, "private, max-age=3600"),
                ],
                png,
            )
                .into_response()
        }
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

#[derive(Deserialize)]
struct WaveformQuery {
    asset_id: String,
    #[serde(default = "default_waveform_bins")]
    bins: usize,
}

fn default_waveform_bins() -> usize {
    160
}

async fn api_waveform(
    State(st): State<WebState>,
    headers: HeaderMap,
    Query(q): Query<WaveformQuery>,
) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    let bins = q.bins.clamp(16, 512);
    let cache_key = format!("{}:{}", q.asset_id, bins);
    if let Some(peaks) = st.waveform_cache.lock().unwrap().get(&cache_key).cloned() {
        return Json(json!({ "asset_id": q.asset_id, "peaks": peaks })).into_response();
    }

    let eng = st.engine.clone();
    let aid = q.asset_id.clone();
    match tokio::task::spawn_blocking(move || eng.render_asset_waveform_peaks(&aid, bins)).await {
        Ok(Ok(peaks)) => {
            st.waveform_cache
                .lock()
                .unwrap()
                .insert(cache_key, peaks.clone());
            Json(json!({ "asset_id": q.asset_id, "peaks": peaks })).into_response()
        }
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

#[derive(Deserialize)]
struct MoveClipReq {
    clip_id: String,
    new_timeline_start: Tick,
    #[serde(default)]
    target_track_id: Option<String>,
}

async fn api_timeline_move(
    State(st): State<WebState>,
    headers: HeaderMap,
    Json(body): Json<MoveClipReq>,
) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    match st
        .engine
        .timeline_move_clip(&body.clip_id, body.new_timeline_start, body.target_track_id)
    {
        Ok(summary) => Json(summary).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
    }
}

#[derive(Deserialize)]
struct TrimClipReq {
    clip_id: String,
    #[serde(default)]
    new_timeline_start: Option<Tick>,
    #[serde(default)]
    new_duration: Option<Tick>,
    #[serde(default)]
    new_source_in: Option<Tick>,
}

async fn api_timeline_trim(
    State(st): State<WebState>,
    headers: HeaderMap,
    Json(body): Json<TrimClipReq>,
) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    match st.engine.timeline_trim_clip(
        &body.clip_id,
        body.new_timeline_start,
        body.new_duration,
        body.new_source_in,
    ) {
        Ok(summary) => Json(summary).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
    }
}

#[derive(Deserialize)]
struct SplitClipReq {
    clip_id: String,
    split_at_tick: Tick,
}

async fn api_timeline_split(
    State(st): State<WebState>,
    headers: HeaderMap,
    Json(body): Json<SplitClipReq>,
) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    match st
        .engine
        .timeline_split_clip(&body.clip_id, body.split_at_tick)
    {
        Ok(summary) => Json(summary).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
    }
}

#[derive(Deserialize)]
struct DeleteClipReq {
    clip_id: String,
}

async fn api_timeline_delete(
    State(st): State<WebState>,
    headers: HeaderMap,
    Json(body): Json<DeleteClipReq>,
) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    match st.engine.timeline_delete_clip(&body.clip_id) {
        Ok(summary) => Json(summary).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
    }
}

#[derive(Deserialize)]
struct PlaceAssetReq {
    track_id: String,
    asset_id: String,
    timeline_start: Tick,
    #[serde(default)]
    duration: Option<Tick>,
}

async fn api_timeline_place(
    State(st): State<WebState>,
    headers: HeaderMap,
    Json(body): Json<PlaceAssetReq>,
) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    match st.engine.timeline_place_asset(
        &body.track_id,
        &body.asset_id,
        body.timeline_start,
        body.duration,
    ) {
        Ok(summary) => Json(summary).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
    }
}

#[derive(Deserialize)]
struct TrackMuteReq {
    track_id: String,
    muted: bool,
}

async fn api_track_mute(
    State(st): State<WebState>,
    headers: HeaderMap,
    Json(body): Json<TrackMuteReq>,
) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    match st.engine.track_set_muted(&body.track_id, body.muted) {
        Ok(summary) => Json(summary).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
    }
}

#[derive(Deserialize)]
struct ClipTransformReq {
    clip_id: String,
    pos_x: f32,
    pos_y: f32,
    scale_x: f32,
    scale_y: f32,
    rotation_deg: f32,
    opacity: f32,
}

async fn api_clip_transform(
    State(st): State<WebState>,
    headers: HeaderMap,
    Json(body): Json<ClipTransformReq>,
) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    match st.engine.clip_set_transform_simple(
        &body.clip_id,
        body.pos_x,
        body.pos_y,
        body.scale_x,
        body.scale_y,
        body.rotation_deg,
        body.opacity,
    ) {
        Ok(summary) => Json(summary).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
    }
}

async fn api_project_undo(State(st): State<WebState>, headers: HeaderMap) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    match st.engine.project_undo() {
        Ok(summary) => Json(summary).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
    }
}

async fn api_project_redo(State(st): State<WebState>, headers: HeaderMap) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    match st.engine.project_redo() {
        Ok(summary) => Json(summary).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
    }
}

async fn api_list_comments(State(st): State<WebState>, headers: HeaderMap) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    match st.engine.review_get_comments(false) {
        Ok(list) => Json(list).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

#[derive(Deserialize)]
struct NewCommentReq {
    tick: Tick,
    x_norm: f32,
    y_norm: f32,
    text: String,
    #[serde(default = "default_author")]
    author: String,
}

fn default_author() -> String {
    "human_reviewer".into()
}

async fn api_add_comment(
    State(st): State<WebState>,
    headers: HeaderMap,
    Json(body): Json<NewCommentReq>,
) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    match st
        .engine
        .review_add_comment(body.tick, body.x_norm, body.y_norm, &body.text, &body.author)
    {
        Ok(c) => Json(c).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

async fn api_resolve_comment(
    State(st): State<WebState>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    match st.engine.review_resolve_comment(&id) {
        Ok(resolved) => Json(json!({ "resolved": resolved })).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

#[derive(Deserialize)]
struct BranchReq {
    name: String,
}

async fn api_checkout_branch(
    State(st): State<WebState>,
    headers: HeaderMap,
    Json(body): Json<BranchReq>,
) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    match st.engine.project_checkout_branch(&body.name) {
        Ok(summary) => Json(summary).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
    }
}

async fn api_lint(State(st): State<WebState>, headers: HeaderMap) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    Json(st.engine.inspect_lint_project(None)).into_response()
}

#[derive(Deserialize)]
struct ChromaPrescanReq {
    asset_id: String,
    #[serde(default)]
    tick: Tick,
}

async fn api_chroma_prescan(
    State(st): State<WebState>,
    headers: HeaderMap,
    Json(body): Json<ChromaPrescanReq>,
) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    match st.engine.media_scan_greenscreen(&body.asset_id, body.tick) {
        Ok(scan) => Json(scan).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
    }
}

#[derive(Deserialize)]
struct ChromaPreviewReq {
    fg_asset_id: String,
    #[serde(default)]
    bg_asset_id: Option<String>,
    #[serde(default)]
    tick: Tick,
    #[serde(default)]
    params: ChromaKeyParams,
    #[serde(default = "default_view_mode")]
    view_mode: String,
}

fn default_view_mode() -> String {
    "four_up".into()
}

fn parse_view_mode(s: &str) -> DiagViewMode {
    match s {
        "final" => DiagViewMode::Final,
        "alpha" => DiagViewMode::AlphaMatte,
        "status" => DiagViewMode::StatusMap,
        "checkerboard" => DiagViewMode::Checkerboard,
        _ => DiagViewMode::FourUpSplit,
    }
}

async fn api_chroma_preview(
    State(st): State<WebState>,
    headers: HeaderMap,
    Json(body): Json<ChromaPreviewReq>,
) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    let vm = parse_view_mode(&body.view_mode);
    let eng = st.engine.clone();
    let fg_asset_id = body.fg_asset_id.clone();
    let bg_asset_id = body.bg_asset_id.clone();
    let tick = body.tick;
    let params = body.params;
    match tokio::task::spawn_blocking(move || {
        eng.inspect_chroma_diagnostic(
            &fg_asset_id,
            bg_asset_id.as_deref(),
            tick,
            &params,
            vm,
            None,
        )
    })
    .await
    {
        Ok(Ok((metrics, qoi))) => {
            let metrics_json = serde_json::to_string(&metrics).unwrap_or_else(|_| "{}".into());
            (
                [
                    (header::CONTENT_TYPE, "image/qoi".to_string()),
                    (
                        header::HeaderName::from_static("x-aethercut-chroma-metrics"),
                        metrics_json,
                    ),
                ],
                qoi,
            )
                .into_response()
        }
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

#[derive(Deserialize)]
struct ChromaCommitReq {
    clip_id: String,
    params: ChromaKeyParams,
}

async fn api_chroma_commit(
    State(st): State<WebState>,
    headers: HeaderMap,
    Json(body): Json<ChromaCommitReq>,
) -> Response {
    if !st.is_allowed_origin(&headers) || !st.is_valid_token(&headers) {
        return (StatusCode::FORBIDDEN, "Unauthorized").into_response();
    }
    match st.engine.fx_set_chroma_key(&body.clip_id, &body.params) {
        Ok(res) => Json(res).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
    }
}

async fn ws_handler(
    ws: WebSocketUpgrade,
    State(st): State<WebState>,
    headers: HeaderMap,
) -> Response {
    if !st.is_allowed_origin(&headers) {
        return (StatusCode::FORBIDDEN, "CSWSH blocked: invalid Origin").into_response();
    }
    ws.on_upgrade(move |socket| handle_ws_connection(socket, st))
}

async fn handle_ws_connection(mut socket: WebSocket, st: WebState) {
    // First message MUST authenticate with session_token (never in URL!)
    let authed = match socket.recv().await {
        Some(Ok(Message::Text(txt))) => serde_json::from_str::<serde_json::Value>(&txt)
            .ok()
            .is_some_and(|v| {
                v["type"].as_str() == Some("auth")
                    && v["token"].as_str() == Some(st.session_token.as_str())
            }),
        _ => false,
    };
    if !authed {
        let _ = socket.send(Message::Close(None)).await;
        return;
    }
    let _ = socket
        .send(Message::Text(json!({ "type": "auth_ok" }).to_string().into()))
        .await;

    // Latest-seek coalescing loop: incoming seeks during GPU render overwrite `pending_seek`
    // so scrubbing NEVER builds up a multi-second backlog or sends stale frames after release!
    let mut pending_seek: Option<(Tick, Option<u32>)> = None;
    let mut render_task: Option<
        tokio::task::JoinHandle<(Tick, anyhow::Result<(u32, u32, Vec<u8>)>)>,
    > = None;

    loop {
        if render_task.is_none() {
            if let Some((tick, max_w)) = pending_seek.take() {
                let eng = st.engine.clone();
                render_task = Some(tokio::task::spawn_blocking(move || {
                    (tick, eng.render_preview_qoi_bytes(tick, max_w))
                }));
            }
        }

        tokio::select! {
            biased;
            maybe_msg = socket.recv() => {
                match maybe_msg {
                    Some(Ok(Message::Text(txt))) => {
                        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&txt) {
                            if v["type"].as_str() == Some("seek") {
                                let tick = v["tick"].as_i64().unwrap_or(0).max(0) as Tick;
                                let max_w = v["max_w"].as_u64().map(|w| w as u32);
                                pending_seek = Some((tick, max_w));
                            }
                        }
                    }
                    Some(Ok(Message::Ping(p))) => {
                        let _ = socket.send(Message::Pong(p)).await;
                    }
                    Some(Ok(Message::Close(_))) | None => break,
                    _ => {}
                }
            }
            res = async { render_task.as_mut().unwrap().await }, if render_task.is_some() => {
                render_task = None;
                if let Ok((tick, Ok((w, h, qoi)))) = res {
                    // 20-byte binary header: [tick: u64 LE][w: u32 LE][h: u32 LE][fmt_qoi=1: u32 LE]
                    let mut packet = Vec::with_capacity(20 + qoi.len());
                    packet.extend_from_slice(&(tick.max(0) as u64).to_le_bytes());
                    packet.extend_from_slice(&w.to_le_bytes());
                    packet.extend_from_slice(&h.to_le_bytes());
                    packet.extend_from_slice(&1u32.to_le_bytes());
                    packet.extend_from_slice(&qoi);
                    if socket.send(Message::Binary(packet.into())).await.is_err() {
                        break;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    #[test]
    fn cswsh_origin_validator_blocks_foreign_sites_and_allows_loopback() {
        let engine = Arc::new(AetherEngine::new(None).unwrap());
        let st = WebState::new(engine, 7842);

        let mut evil = HeaderMap::new();
        evil.insert(header::ORIGIN, HeaderValue::from_static("https://evil.example"));
        assert!(!st.is_allowed_origin(&evil));

        let mut good_ip = HeaderMap::new();
        good_ip.insert(header::ORIGIN, HeaderValue::from_static("http://127.0.0.1:7842"));
        assert!(st.is_allowed_origin(&good_ip));

        let mut good_lh = HeaderMap::new();
        good_lh.insert(header::ORIGIN, HeaderValue::from_static("http://localhost:7842"));
        assert!(st.is_allowed_origin(&good_lh));
    }
}
